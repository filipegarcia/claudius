//! The disk-only session routes beside `/api/sessions/:id/*` (D19), ports
//! of `app/api/sessions/`:
//!
//! - `GET all` (`all/route.ts`): the SDK's listing plus the DB-only rows
//!   history shows (CC 2.1.309: an untitled one only while it is live),
//!   with Claudius titles and account pins ([`sessions_all::list_all`]);
//!   `?dir=` scopes it, `?limit=` is `Number(…) || 200`. A throw from the
//!   rows or titles is `500 {error}`.
//! - `GET info/:id` (`info/[id]/route.ts`): `getSessionInfo`
//!   ([`sessions_store::info`]) or `404 {"error":"session not found"}`, with
//!   `claudiusTitle` when the session's cwd (else `?dir=`) has a truthy
//!   title through `getSessionTitle` (which opens the database read-write,
//!   so it creates and migrates it; a BLOB title is a `Buffer`; its errors
//!   read as no title).
//! - `GET export/:id` (`export/[id]/route.ts`): the plain-text export as an
//!   attachment named `claudius-session-<id>.txt` (written as latin1, as
//!   Node writes headers). Where the TS throws, in the export or because
//!   the id can't be a header byte string, `500 failed to export session`.
//! - `GET transcript/:id` (`transcript/[id]/route.ts`, the session
//!   viewer): `{messages}`, the whole history across compactions
//!   ([`compacted_history::full_history`]), with system messages unless
//!   `?system=0`. Where that read throws, the post-compact chain
//!   (`getSessionMessages`) with the error as `historyError`:
//!   `{messages, historyError}`. That reader never throws, so the TS
//!   `500 {error}` can't happen. (The chat's paginated
//!   `/api/sessions/:id/transcript` stays on the post-compact chain.)
//! - `DELETE file/:id` (`file/[id]/route.ts`, CC 2.1.314): a live copy that
//!   isn't idle is a `409 {error}` (as moving a workspace's sessions); an
//!   idle one is ended first, so its CLI can't write the transcript again.
//!   Then [`sessions_store::delete_session`]: the transcript, the legacy
//!   title, the index row and the saved tabs. `{ok: true}`, or `500
//!   {error}` with the SDK's message.
//!
//! Only the delete reads the live sessions (the TS doesn't either). Each
//! runs its disk and database work off the async runtime.

use axum::Router;
use axum::extract::{Path, RawQuery, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use claudius_agent::js;
use claudius_core::same_folder::Spellings;
use claudius_core::{compacted_history, in_use, log, sessions_all, sessions_db, sessions_store};
use serde_json::{Value, json};

use crate::AppState;
use crate::body::thrown;
use crate::session_transcript::search_param;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/sessions/all", get(all))
        .route("/api/sessions/info/{id}", get(info))
        .route("/api/sessions/export/{id}", get(export))
        .route("/api/sessions/transcript/{id}", get(transcript))
        .route("/api/sessions/file/{id}", delete(remove))
}

fn json_text(status: StatusCode, body: &Value) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/json")],
        js::stringify(body),
    )
        .into_response()
}

/// `searchParams.get("dir") || undefined`.
fn dir_param(query: Option<&str>) -> Option<String> {
    search_param(query, "dir").filter(|d| !d.is_empty())
}

/// `f` off the async runtime (`None`: it panicked, Next's empty 500).
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    tokio::task::spawn_blocking(f).await.ok()
}

async fn all(State(app): State<AppState>, RawQuery(query): RawQuery) -> Response {
    let dir = dir_param(query.as_deref());
    let limit = sessions_all::limit_param(search_param(query.as_deref(), "limit").as_deref());
    // CC 2.1.309: `(id) => sessionManager.get(id) !== undefined` keeps an
    // untitled DB-only row out of history unless its tab is still open.
    let mgr = app.mgr.clone();
    let live = move |id: &str| mgr.get(id).is_some();
    match blocking(move || sessions_all::list_all(dir.as_deref(), limit, &live)).await {
        Some(Ok(body)) => json_text(StatusCode::OK, &body),
        Some(Err(error)) => json_text(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({ "error": error }),
        ),
        None => thrown(),
    }
}

async fn info(Path(id): Path<String>, RawQuery(query): RawQuery) -> Response {
    let dir = dir_param(query.as_deref());
    let found = blocking(move || {
        let meta = sessions_store::info(&id, dir.as_deref())?;
        let mut body = serde_json::to_value(&meta).ok()?;
        let cwd = meta.cwd.clone().or(dir).filter(|c| !c.is_empty());
        if let Some(cwd) = cwd
            && let Value::Object(m) = &mut body
        {
            // The page compares it with its workspace's (GF803).
            let spellings = Spellings::read();
            let root = spellings.of(&cwd);
            if root != cwd {
                m.insert("cwd".into(), json!(root));
            }
            let title = [cwd.as_str(), root]
                .into_iter()
                .find_map(|cwd| sessions_db::get_session_title_cell(cwd, &id).ok().flatten());
            if let Some(title) = title {
                m.insert("claudiusTitle".into(), title.to_json());
            }
        }
        Some(body)
    })
    .await;
    match found {
        Some(Some(body)) => json_text(StatusCode::OK, &body),
        Some(None) => json_text(
            StatusCode::NOT_FOUND,
            &json!({ "error": "session not found" }),
        ),
        None => thrown(),
    }
}

/// `attachment; filename="claudius-session-<id>.txt"` as the bytes Node
/// writes, or `None` where `new Response(…, {headers})` (a ByteString: no
/// char past U+00FF, no NUL / CR / LF) or Node's header check (no other
/// control char) refuses it.
fn disposition(id: &str) -> Option<HeaderValue> {
    let value = format!("attachment; filename=\"claudius-session-{id}.txt\"");
    let bytes: Vec<u8> = value
        .chars()
        .map(|c| u8::try_from(u32::from(c)).ok())
        .collect::<Option<_>>()?;
    HeaderValue::from_bytes(&bytes).ok()
}

async fn export(Path(id): Path<String>, RawQuery(query): RawQuery) -> Response {
    let dir = dir_param(query.as_deref());
    let key = id.clone();
    let text = match blocking(move || sessions_store::export_plain_text(&key, dir.as_deref())).await
    {
        Some(text) => text,
        None => return thrown(),
    };
    match (text, disposition(&id)) {
        (Some(text), Some(disposition)) => (
            [
                (
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("text/plain; charset=utf-8"),
                ),
                (header::CONTENT_DISPOSITION, disposition),
            ],
            text,
        )
            .into_response(),
        (text, _) => {
            let why = if text.is_some() {
                "the id can't be sent in a header"
            } else {
                "the transcript can't be exported"
            };
            tracing::error!(target: log::API, "[export-session] failed {{ id: {id:?} }}: {why}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                [(header::CONTENT_TYPE, "text/plain;charset=UTF-8")],
                "failed to export session",
            )
                .into_response()
        }
    }
}

/// What `GET /api/sessions/transcript/:id` answers as `messages`, for the app
/// around this server: as they are, not as JSON.
pub async fn transcript_messages(id: String) -> Vec<Value> {
    let read = move || {
        compacted_history::full_history(&id, None, true)
            .unwrap_or_else(|_| sessions_store::messages(&id, None, true))
    };
    blocking(read).await.unwrap_or_default()
}

async fn transcript(Path(id): Path<String>, RawQuery(query): RawQuery) -> Response {
    let dir = dir_param(query.as_deref());
    let include_system = search_param(query.as_deref(), "system").as_deref() != Some("0");
    // `NextResponse.json({ messages })`, or with the post-compact chain
    // `{ messages, historyError }`.
    let body = blocking(move || {
        let mut body = String::from(r#"{"messages":"#);
        match compacted_history::full_history(&id, dir.as_deref(), include_system) {
            Ok(list) => body.push_str(&js::stringify(&Value::Array(list))),
            Err(history_error) => {
                sessions_store::write_messages_json(&id, dir.as_deref(), include_system, &mut body);
                body.push_str(r#","historyError":"#);
                body.push_str(&js::stringify(&Value::String(history_error)));
            }
        }
        body.push('}');
        body
    });
    match body.await {
        Some(body) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json")],
            body,
        )
            .into_response(),
        None => thrown(),
    }
}

/// The 409 for a delete of a chat that is mid-turn or waiting on a prompt.
const STILL_WORKING: &str =
    "This chat is still working. Wait for it to finish (or stop it), then delete again.";

async fn remove(
    State(app): State<AppState>,
    Path(id): Path<String>,
    RawQuery(query): RawQuery,
) -> Response {
    let dir = dir_param(query.as_deref());
    // Another Claudius's `claude` would go on writing to it (GF423).
    let (chat, me) = (id.clone(), app.mgr.lock_identity());
    match blocking(move || in_use::chat(&chat, &me)).await {
        Some(None) => {}
        Some(Some(other)) => {
            let error = other.refusal("this one can't be deleted");
            return json_text(StatusCode::CONFLICT, &json!({ "error": error }));
        }
        None => return thrown(),
    }
    // A chat that's mid-turn or waiting on a prompt isn't killed by a delete
    // (same rule as moving a workspace's sessions).
    // An agent in the background counts, which the TS's doesn't (GF423).
    if app.mgr.get(&id).is_some_and(|s| in_use::is_working(&s)) {
        return json_text(StatusCode::CONFLICT, &json!({ "error": STILL_WORKING }));
    }
    // CC 2.1.314: end an idle live copy first, so its CLI can't write the
    // transcript again after the unlink. Held until then, so a tab that
    // reconnects meanwhile can't resume the chat.
    let Ok(hold) = app.mgr.hold(&id).await else {
        return json_text(StatusCode::CONFLICT, &json!({ "error": STILL_WORKING }));
    };
    match blocking(move || {
        // Kept by the delete itself, which runs on if this request is dropped.
        let _hold = hold;
        sessions_store::delete_session(&id, dir.as_deref())
    })
    .await
    {
        Some(Ok(())) => json_text(StatusCode::OK, &json!({ "ok": true })),
        Some(Err(error)) => json_text(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({ "error": error }),
        ),
        None => thrown(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disposition_is_a_latin1_byte_string() {
        let v = disposition("a b \"q\" caf\u{e9}\ty").unwrap();
        assert_eq!(
            v.as_bytes(),
            b"attachment; filename=\"claudius-session-a b \"q\" caf\xe9\ty.txt\""
        );
        for bad in ["\u{4e2d}", "x\ny", "x\ry", "x\0y", "x\u{1}y", "x\u{7f}y"] {
            assert!(disposition(bad).is_none(), "{bad:?}");
        }
        assert!(disposition("\u{ff}").is_some());
    }
}
