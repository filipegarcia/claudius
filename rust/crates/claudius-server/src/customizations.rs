//! The customization store's routes: port of `app/api/customizations/route.ts`
//! (GET; its POST, the bootstrap, is [`crate::customization_actions`], D14),
//! `[id]/route.ts` (GET/PATCH/DELETE), `[id]/select/route.ts` (POST),
//! `[id]/publishes/route.ts` (GET) and `[id]/diff/route.ts` (GET), over
//! [`claudius_core::customizations`].
//!
//! Anything the TS lets throw (an unreadable or `null` index, a store entry
//! that is `null`, a `null` PATCH body) is Next's bare 500. Every answer is
//! `JSON.stringify` of the TS value ([`js_string::stringify`]).
//!
//! `select` writes the `claudius.customization` cookie and deletes
//! `claudius.workspace` (the two are exclusive), serialized and ordered as
//! Next's `ResponseCookies` sends them ([`crate::workspaces`]); a missing
//! customization deletes the customization cookie.
//!
//! `DELETE` answers 409 while a chat works in the customization, another
//! Claudius has a chat there, or its app is being built. Otherwise it ends
//! the chats, waits for the preview to stop, removes the folder and then the
//! entry, which stays if the folder can't be removed (GF445). The TS only
//! signals the preview, and drops the entry in any case.
//!
//! Path safety: `DELETE` removes `<root>/<id>` and `diff` walks
//! `<root>/<id>/src` only when that is strictly inside the customizations
//! root ([`claudius_core::customizations::Store`]). TS removes or walks
//! whatever an id like `../x` or `x/..` names; here the removal is skipped
//! (logged, the record still goes) and the diff answers 403.

use std::borrow::Cow;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use claudius_agent::js;
use claudius_core::customization_build::get_build_state;
use claudius_core::customizations::{RemoveError, Store};
use claudius_core::{
    customization_files, in_use, js_string, log, node_path, now_ms, preview_server, runtime_dir,
};
use serde_json::{Map, Value, json};

use crate::AppState;
use crate::body::{JsonBody, js_member, replace_overflowing_numbers, thrown};
use crate::customization_actions::start_change;
use crate::tri;
use crate::workspaces::{
    COOKIE, COOKIE_CUST, MAX_AGE, deleted_cookie, in_next_order, json_text, utc_string,
    with_cookies,
};

pub fn router() -> Router<AppState> {
    Router::new()
        // POST is the bootstrap (D14's module).
        .route(
            "/api/customizations",
            get(list).post(crate::customization_actions::bootstrap),
        )
        .route(
            "/api/customizations/{id}",
            get(get_one).patch(patch_one).delete(delete_one),
        )
        .route("/api/customizations/{id}/select", post(select))
        .route("/api/customizations/{id}/publishes", get(publishes))
        .route("/api/customizations/{id}/diff", get(diff))
}

fn error(status: StatusCode, msg: &str) -> Response {
    json_text(status, &json!({"error": msg}))
}

/// What the TS let throw: Next's empty 500.
fn failed(route: &str, e: impl std::fmt::Display) -> Response {
    tracing::error!(target: log::API, "[api/customizations{route}] {e:#}");
    thrown()
}

/// `const c = await getCustomization(id); if (!c) return 404`.
fn existing(store: &Store, id: &str, route: &str) -> Result<Value, Box<Response>> {
    match store.get_customization(id) {
        Ok(Some(c)) => Ok(c),
        Ok(None) => Err(Box::new(error(StatusCode::NOT_FOUND, "not found"))),
        Err(e) => Err(Box::new(failed(route, e))),
    }
}

// ---- /api/customizations ------------------------------------------------------

async fn list() -> Response {
    let store = Store::from_env();
    let customizations = match store.list_customizations() {
        Ok(c) => c,
        Err(e) => return failed("", e),
    };
    let publishes = match store.list_publishes(None) {
        Ok(p) => p,
        Err(e) => return failed("", e),
    };
    json_text(
        StatusCode::OK,
        &json!({"customizations": customizations, "publishes": publishes}),
    )
}

// ---- /api/customizations/:id ------------------------------------------------------

/// `{ ...c, srcDir: customizationSrcDir(id) }` (N03a): the customization chat
/// is a client page and reads its cwd from here. A match is always an
/// object (`c.id === id`); a `srcDir` key it already has keeps its place.
async fn get_one(Path(id): Path<String>) -> Response {
    let store = Store::from_env();
    match existing(&store, &id, "/[id]") {
        Ok(mut c) => {
            if let Value::Object(m) = &mut c {
                m.insert("srcDir".into(), json!(store.customization_src_dir(&id)));
            }
            json_text(StatusCode::OK, &c)
        }
        Err(r) => *r,
    }
}

/// `try { body = await req.json() } catch { return 400 }`: the text
/// `Body.json()` parses, lone surrogates kept; a number past the f64 range
/// (JS ±Infinity, never a string) reads as `0`.
pub(crate) fn patch_body(bytes: &[u8]) -> Option<Value> {
    let text = JsonBody::text(bytes);
    let text = replace_overflowing_numbers(&text, "0").map_or(text, Cow::Owned);
    js_string::parse(&text).ok()
}

async fn patch_one(Path(id): Path<String>, body: Bytes) -> Response {
    let store = Store::from_env();
    if let Err(r) = existing(&store, &id, "/[id]") {
        return *r;
    }
    let Some(b) = patch_body(&body) else {
        return error(StatusCode::BAD_REQUEST, "invalid body");
    };
    // `typeof body.name === "string"` (no `?.`: a `null` body throws).
    let mut patch = Map::new();
    if let Some(Value::String(name)) = tri!(js_member(&b, "name")) {
        let trimmed = js::trim(name);
        if trimmed.is_empty() {
            return error(StatusCode::BAD_REQUEST, "name cannot be empty");
        }
        patch.insert("name".into(), json!(trimmed));
    }
    if patch.is_empty() {
        return error(StatusCode::BAD_REQUEST, "no fields to update");
    }
    match store.update_customization_record(&id, &Value::Object(patch)) {
        Ok(updated) => json_text(StatusCode::OK, &updated.unwrap_or(Value::Null)),
        Err(e) => failed("/[id]", e),
    }
}

async fn delete_one(State(app): State<AppState>, Path(id): Path<String>) -> Response {
    let store = Store::from_env();
    if let Err(r) = existing(&store, &id, "/[id]") {
        return *r;
    }
    let _job = crate::finish::job();
    let _change = match start_change("delete").await {
        Ok(c) => c,
        Err(r) => return *r,
    };
    // Deleting would strand an active publish's snapshot (and its revert).
    let publishes = match store.list_publishes(Some(&id)) {
        Ok(p) => p,
        Err(e) => return failed("/[id]", e),
    };
    let active = publishes
        .iter()
        .filter(|p| p.get("revertedAt").is_none_or(Value::is_null))
        .count();
    if active > 0 {
        let s = if active == 1 { "" } else { "es" };
        return error(
            StatusCode::CONFLICT,
            &format!("cannot delete: {active} active publish{s}. Revert first."),
        );
    }
    // What still runs in the folder would lose its work, or write it anew.
    let busy = |why: &str| error(StatusCode::CONFLICT, &format!("cannot delete: {why}"));
    if get_build_state(&id).is_some_and(|b| b["status"] == "building") {
        return busy("its app is still being built. Wait for the build to finish.");
    }
    let src = store.customization_src_dir(&id);
    let chat = "a chat is still working in it. Wait for it to finish, or stop it.";
    let live = app.mgr.sessions_by_cwd(&src);
    if live.iter().any(in_use::is_working) {
        return busy(chat);
    }
    let (at, me) = (src.clone(), app.mgr.lock_identity());
    match tokio::task::spawn_blocking(move || in_use::folder(&at, &me)).await {
        Ok(None) => {}
        Ok(Some(other)) => {
            return error(
                StatusCode::CONFLICT,
                &other.refusal("this customization can't be deleted"),
            );
        }
        Err(e) => return failed("/[id]", e),
    }
    // Held to the end, so a tab that reconnects doesn't start one again.
    let mut _holds = Vec::new();
    loop {
        let ids = app.mgr.ids_in_cwd(&src);
        if ids.is_empty() {
            break;
        }
        for chat_id in ids {
            match app.mgr.hold(&chat_id).await {
                Ok(hold) => _holds.push(hold),
                Err(_) => return busy(chat),
            }
        }
    }
    let Some(_stopped) = preview_server::stop_for_delete(&store, &id).await else {
        return busy("its preview is starting, or doesn't stop. Try again in a moment.");
    };
    // The entry goes last: without it nobody finds what is left.
    let (at, of) = (store.clone(), id.clone());
    match tokio::task::spawn_blocking(move || at.remove_customization_dir(&of)).await {
        Ok(Ok(())) => {}
        Ok(Err(e @ RemoveError::Outside(_))) => {
            tracing::warn!(target: log::API, "[customizations] {e}");
        }
        Ok(Err(e)) => {
            tracing::warn!(target: log::API, "[customizations] {e}");
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!(
                    "The customization wasn't deleted completely, so it stays in the list: {e}"
                ),
            );
        }
        Err(e) => return failed("/[id]", e),
    }
    if let Err(e) = store.delete_customization_record(&id) {
        return failed("/[id]", e);
    }
    json_text(StatusCode::OK, &json!({"ok": true}))
}

// ---- /api/customizations/:id/select -------------------------------------------------

async fn select(Path(id): Path<String>, headers: HeaderMap) -> Response {
    match Store::from_env().get_customization(&id) {
        Ok(Some(_)) => {}
        // `clearActiveCustomizationCookie()`.
        Ok(None) => {
            return with_cookies(
                error(StatusCode::NOT_FOUND, "not found"),
                vec![deleted_cookie(COOKIE_CUST)],
            );
        }
        Err(e) => return failed("/[id]/select", e),
    }
    // `writeActiveCustomizationCookie`: set (Max-Age plus the Expires Next
    // derives from it), then delete the workspace cookie.
    let Some(value) = js_string::encode_uri_component(&id) else {
        return failed("/[id]/select", "URIError: URI malformed");
    };
    let set = format!(
        "{COOKIE_CUST}={value}; Path=/; Expires={}; Max-Age={MAX_AGE}; SameSite=lax",
        utc_string(now_ms() + MAX_AGE * 1000)
    );
    let cookies = in_next_order(
        &headers,
        vec![(COOKIE_CUST, set), (COOKIE, deleted_cookie(COOKIE))],
    );
    with_cookies(
        json_text(StatusCode::OK, &json!({"ok": true, "id": id})),
        cookies,
    )
}

// ---- /api/customizations/:id/publishes and /diff ------------------------------------

async fn publishes(Path(id): Path<String>) -> Response {
    let store = Store::from_env();
    if let Err(r) = existing(&store, &id, "/[id]/publishes") {
        return *r;
    }
    match store.list_publishes(Some(&id)) {
        Ok(p) => json_text(StatusCode::OK, &json!({"publishes": p})),
        Err(e) => failed("/[id]/publishes", e),
    }
}

async fn diff(Path(id): Path<String>) -> Response {
    let store = Store::from_env();
    if let Err(r) = existing(&store, &id, "/[id]/diff") {
        return *r;
    }
    let live = runtime_dir::live_source_dir();
    // `computeDiff`, without the files that only the live source changed: the
    // page shows this as what a publish will do (GF248).
    let src = node_path::resolve(&[&store.customization_src_dir(&id)]);
    if !src.starts_with(&format!("{}/", store.root())) {
        return error(StatusCode::FORBIDDEN, "path outside allowed root");
    }
    let res = tokio::task::spawn_blocking(move || customization_files::plan(&store, &live, &id));
    match res.await {
        Ok(Ok(plan)) => json_text(StatusCode::OK, &plan.to_diff()),
        Ok(Err(e)) => error(StatusCode::INTERNAL_SERVER_ERROR, &format!("{e}")),
        Err(e) => failed("/[id]/diff", e),
    }
}
