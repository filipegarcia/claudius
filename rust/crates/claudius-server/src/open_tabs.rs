//! `GET/PUT /api/sessions/open-tabs`: port of
//! `app/api/sessions/open-tabs/route.ts`, the persisted session-tab strip
//! ([`claudius_core::open_tabs`]).
//!
//! Both scope to the active context's cwd ([`resolve_active_cwd`]: the
//! `claudius.customization` cookie, else the `claudius.workspace` cookie or
//! the store's hint, else this process's cwd), read from the request's
//! cookies as Next's `RequestCookies` parses them ([`request_cookies`]).
//!
//! GET returns `{tabs, activeId, labelMaxWidth, titles, pinned}`: the stored
//! values (nothing stored, or a cwd that isn't a string: `[]`, `null`, 180,
//! `{}`, `[]`), with each tab's trimmed title from the sessions table (the
//! `{cwd}:{id}` key, else `*:{id}`), else from its transcript
//! ([`tab_titles`]). PUT checks and writes each present field in turn (`tabs`,
//! `activeId`, `pinned`, `labelMaxWidth`), so a bad later field is a 400
//! after the earlier ones were saved.
//!
//! Ids are JS strings: the body keeps lone-surrogate escapes
//! ([`JsonBody::parse_js_overflow`]), the rows store them as `JSON.stringify`
//! does, and the answer writes them back as `\udXXX` escapes.

use axum::Router;
use axum::body::Bytes;
use axum::extract::RawQuery;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::get;
use claudius_core::active_cwd::resolve_active_cwd;
use claudius_core::session_titles::resolve_session_title;
use claudius_core::{
    customizations, js_num, log, open_tabs, sessions_db, sessions_store, unread, workspaces,
};
use serde_json::{Map, Value, json};

use crate::AppState;
use crate::body::{JsonBody, js_member, thrown};
use crate::session_transcript::search_param;
use crate::tri;
use crate::workspaces::{COOKIE, COOKIE_CUST, cookie, json_text, request_cookies};

pub fn router() -> Router<AppState> {
    Router::new().route("/api/sessions/open-tabs", get(get_tabs).put(put_tabs))
}

fn bad_request(error: &str) -> Response {
    json_text(StatusCode::BAD_REQUEST, &json!({"error": error}))
}

/// A write that threw in TS, or a read of a DB that fails: Next's empty
/// 500.
fn failed(e: &anyhow::Error) -> Response {
    tracing::error!(target: log::API, "[api/sessions/open-tabs] {e}");
    thrown()
}

/// `resolveActiveCwd().cwd` for this request ([`resolve_active_cwd`]
/// passes over an empty cookie).
fn active_cwd(headers: &HeaderMap) -> Option<Value> {
    let cookies = request_cookies(headers);
    resolve_active_cwd(cookie(&cookies, COOKIE_CUST), cookie(&cookies, COOKIE)).cwd
}

/// Resolve the scope cwd: `?customizationId=` > `?workspaceId=` > active
/// context cookie. Unknown id returns `Err(error_message)` (404).
fn resolve_scope(headers: &HeaderMap, query: Option<&str>) -> Result<Option<Value>, &'static str> {
    if let Some(cust_id) = search_param(query, "customizationId").filter(|s| !s.is_empty()) {
        return match customizations::get_customization(&cust_id) {
            Ok(Some(cust)) => {
                let id = cust.get("id").and_then(Value::as_str).unwrap_or(&cust_id);
                Ok(Some(Value::String(customizations::customization_src_dir(
                    id,
                ))))
            }
            _ => Err("unknown customization"),
        };
    }
    if let Some(ws_id) = search_param(query, "workspaceId").filter(|s| !s.is_empty()) {
        return match workspaces::get(&ws_id) {
            Ok(Some(ws)) => Ok(Some(Value::String(ws.root_path))),
            _ => Err("unknown workspace"),
        };
    }
    Ok(active_cwd(headers))
}

fn strings(ids: &[String]) -> Value {
    Value::Array(ids.iter().cloned().map(Value::String).collect())
}

/// Each tab's title, in tab order: the stored one, else its transcript's
/// `customTitle` (a rename, or the CLI's AI title; never the prompt text
/// `summary` falls back to). A stored-title lookup that throws counts as
/// no stored titles.
fn tab_titles(cwd: &str, tabs: &[String]) -> Map<String, Value> {
    let pairs: Vec<(Option<&str>, &str)> = tabs.iter().map(|id| (Some(cwd), id.as_str())).collect();
    let stored = sessions_db::get_session_titles_by_cwd(&pairs).unwrap_or_default();
    let info = sessions_store::infos(cwd);
    let mut titles = Map::new();
    for id in tabs {
        // `titles[id] = …` on a plain object: `__proto__` sets the
        // prototype (to nothing, for a string) instead of a key.
        if id == "__proto__" {
            continue;
        }
        let local = stored
            .get(&format!("{cwd}:{id}"))
            .or_else(|| stored.get(&format!("*:{id}")));
        let custom = match local {
            Some(_) => None,
            None => info(id).and_then(|i| i.custom_title),
        };
        if let Some(t) = resolve_session_title(local.map(String::as_str), custom.as_deref()) {
            titles.insert(id.clone(), Value::String(t));
        }
    }
    titles
}

async fn get_tabs(headers: HeaderMap, RawQuery(query): RawQuery) -> Response {
    // Every workspace's database, transcript reads, and a `git` run.
    tokio::task::spawn_blocking(move || strip(&headers, query.as_deref()))
        .await
        .unwrap_or_else(|_| thrown())
}

fn strip(headers: &HeaderMap, query: Option<&str>) -> Response {
    let cwd = match resolve_scope(headers, query) {
        Ok(c) => c,
        Err(msg) => return json_text(StatusCode::NOT_FOUND, &json!({"error": msg})),
    };
    // `openDb` rejects a cwd that isn't a string, which every getter
    // catches: the defaults.
    let (saved_tabs, saved_active_id, label_width, saved_pinned) =
        match cwd.as_ref().and_then(Value::as_str) {
            Some(cwd) => match open_tabs::read_saved(cwd) {
                Ok(s) => (s.open, s.active, s.label_max_width, s.pinned),
                // The TS answers an empty strip here, which the page's next
                // save puts over the tabs the file may still hold (GF145).
                Err(e) => return failed(&e),
            },
            None => (Vec::new(), None, None, Vec::new()),
        };
    // Drop another workspace's sessions from the strip (read-time heal).
    let (tabs, pinned, active_id) = match cwd.as_ref().and_then(Value::as_str) {
        Some(cwd) if !saved_tabs.is_empty() => {
            let foreign = open_tabs::foreign_tab_ids(cwd, &saved_tabs);
            if foreign.is_empty() {
                (saved_tabs, saved_pinned, saved_active_id)
            } else {
                let tabs = saved_tabs
                    .into_iter()
                    .filter(|id| !foreign.contains(id))
                    .collect();
                let pinned = saved_pinned
                    .into_iter()
                    .filter(|id| !foreign.contains(id))
                    .collect();
                let active_id = saved_active_id.filter(|id| !foreign.contains(id));
                (tabs, pinned, active_id)
            }
        }
        _ => (saved_tabs, saved_pinned, saved_active_id),
    };
    let titles = match cwd.as_ref().and_then(Value::as_str) {
        Some(cwd) if !tabs.is_empty() => tab_titles(cwd, &tabs),
        _ => Map::new(),
    };
    json_text(
        StatusCode::OK,
        &json!({
            "tabs": strings(&tabs),
            "activeId": active_id,
            "labelMaxWidth": js_num(label_width.unwrap_or(open_tabs::TAB_LABEL_DEFAULT)),
            "titles": titles,
            "pinned": strings(&pinned),
        }),
    )
}

/// `body.tabs.filter((x) => typeof x === "string")`.
fn string_items(items: &[Value]) -> Vec<&str> {
    items.iter().filter_map(Value::as_str).collect()
}

async fn put_tabs(headers: HeaderMap, RawQuery(query): RawQuery, body: Bytes) -> Response {
    // `try { body = await req.json() } catch { 400 }`. `1e400` is Infinity
    // there; `false` stands in for it, failing every check it fails.
    let Ok(b) = JsonBody::parse_js_overflow(&body, &Value::Bool(false)) else {
        return bad_request("invalid JSON");
    };
    let cwd = match resolve_scope(&headers, query.as_deref()) {
        Ok(c) => c,
        Err(msg) => return json_text(StatusCode::NOT_FOUND, &json!({"error": msg})),
    };
    // `openDb(cwd)` on a cwd that isn't a string rejects, uncaught.
    let write_cwd = || -> anyhow::Result<&str> {
        cwd.as_ref()
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("absPath.replace is not a function"))
    };
    // A page that couldn't read the strip saves one without its tabs (GF895).
    let ids = |k: &str| b.get(k).and_then(Value::as_array).map(|a| string_items(a));
    let (open, pinned) = (ids("tabs"), ids("pinned"));
    if (open.is_some() || pinned.is_some() || b.get("activeId").is_some())
        && let Some(cwd) = cwd.as_ref().and_then(Value::as_str)
        && !open_tabs::may_replace(cwd, open.as_deref(), pinned.as_deref())
    {
        return json_text(StatusCode::CONFLICT, &json!({"error": unread::REFUSED}));
    }
    // `body.tabs` (no `?.`): a `null` body throws here.
    if let Some(tabs) = tri!(js_member(&b, "tabs")) {
        let Value::Array(items) = tabs else {
            return bad_request("tabs must be an array of strings");
        };
        if let Err(e) = write_cwd().and_then(|c| open_tabs::save_open_tabs(c, &string_items(items)))
        {
            return failed(&e);
        }
    }
    if let Some(active) = tri!(js_member(&b, "activeId")) {
        let id = match active {
            Value::Null => None,
            Value::String(s) => Some(s.as_str()),
            _ => return bad_request("activeId must be a string or null"),
        };
        if let Err(e) = write_cwd().and_then(|c| open_tabs::set_active_tab(c, id)) {
            return failed(&e);
        }
    }
    if let Some(pinned) = tri!(js_member(&b, "pinned")) {
        let Value::Array(items) = pinned else {
            return bad_request("pinned must be an array of strings");
        };
        if let Err(e) =
            write_cwd().and_then(|c| open_tabs::save_pinned_tabs(c, &string_items(items)))
        {
            return failed(&e);
        }
    }
    if let Some(width) = tri!(js_member(&b, "labelMaxWidth")) {
        // A JSON number is finite here (an overflowing one is the stand-in).
        let Some(width) = width.as_f64() else {
            return bad_request("labelMaxWidth must be a number");
        };
        if let Err(e) = write_cwd().and_then(|c| open_tabs::set_tab_label_max_width(c, width)) {
            return failed(&e);
        }
    }
    json_text(StatusCode::OK, &json!({"ok": true}))
}
