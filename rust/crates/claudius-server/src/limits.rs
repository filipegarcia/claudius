//! `/api/limits`: port of `app/api/limits/route.ts` (GET, PUT, POST) over
//! [`claudius_core::limits_store`].
//!
//! Every verb first resolves `?cwd=` to a trusted cwd (400 `unknown cwd`),
//! then reads the body with `try { await req.json() } catch { 400 invalid
//! JSON }`, as `JSON.parse` reads it (`1e400` is Infinity, lone surrogates
//! survive; a `null` body makes `body.x` throw: Next's empty 500).
//! - `GET`: the state, `{limits, overrides, audit}`.
//! - `PUT {projectDailyUsd?, sessionUsd?, maxWebSearches?, maxSubagents?}`:
//!   in that order, replace the stored caps. One that is there but isn't a
//!   number of 0 or more is a 400 that names it, and nothing is saved.
//! - `POST {action: "audit", event}` appends `event` (any value; the newest
//!   200 kept); `{action: "override", sessionId, on}` sets (truthy `on`) or
//!   clears `session:${sessionId}:<local date>`; else 400 `unknown action`.
//!
//! The store lives under `paths::home_dir()`, which `CLAUDIUS_STATE_HOME`
//! moves (TS: `homedir()`). A call that throws is logged and answers Next's
//! empty 500.

use axum::Router;
use axum::body::Bytes;
use axum::extract::RawQuery;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use claudius_core::caps::LIMIT_CAPS;
use claudius_core::limits_store::{self as store, Thrown};
use claudius_core::{db_agents, log, paths, trusted_cwd};
use serde_json::{Map, Value, json};

use crate::AppState;
use crate::body::{JsonBody, thrown};
use crate::session_transcript::search_param;

pub fn router() -> Router<AppState> {
    Router::new().route(
        "/api/limits",
        get(get_limits).put(put_limits).post(post_limits),
    )
}

/// `NextResponse.json(body, {status})`, with the store's text.
fn json_text(status: StatusCode, text: String) -> Response {
    (status, [(header::CONTENT_TYPE, "application/json")], text).into_response()
}

fn error(status: StatusCode, msg: &str) -> Response {
    json_text(status, json!({ "error": msg }).to_string())
}

fn failed(t: &Thrown) -> Response {
    tracing::error!(target: log::API, "[api/limits] {t}");
    thrown()
}

fn answer(r: Result<Value, Thrown>) -> Response {
    match r {
        Ok(state) => json_text(StatusCode::OK, store::to_text(&state, false)),
        Err(t) => failed(&t),
    }
}

/// `homedir()`.
fn home() -> String {
    paths::home_dir().to_string_lossy().into_owned()
}

/// `resolveTrustedCwd(url.searchParams.get("cwd"))`, and the folder whose
/// caps apply there: a worktree's are its workspace's (GF512).
fn trusted(q: Option<&str>) -> Option<String> {
    trusted_cwd::resolve_trusted_cwd(search_param(q, "cwd").as_deref())
        .map(|cwd| store::caps_folder(&home(), &cwd))
}

/// `try { body = await req.json() } catch { return 400 }`.
fn parse(bytes: &[u8]) -> Option<Value> {
    db_agents::json_parse_js(&JsonBody::text(bytes)).ok()
}

/// Run a handler's blocking work (the trust check, the store) off the
/// async runtime.
async fn blocking(f: impl FnOnce() -> Response + Send + 'static) -> Response {
    tokio::task::spawn_blocking(f)
        .await
        .unwrap_or_else(|_| thrown())
}

/// `GET /api/limits`.
async fn get_limits(RawQuery(query): RawQuery) -> Response {
    blocking(move || {
        let Some(cwd) = trusted(query.as_deref()) else {
            return error(StatusCode::BAD_REQUEST, "unknown cwd");
        };
        answer(store::read_limits(&home(), &cwd))
    })
    .await
}

/// `PUT /api/limits`.
async fn put_limits(RawQuery(query): RawQuery, body: Bytes) -> Response {
    blocking(move || {
        let Some(cwd) = trusted(query.as_deref()) else {
            return error(StatusCode::BAD_REQUEST, "unknown cwd");
        };
        let Some(b) = parse(&body) else {
            return error(StatusCode::BAD_REQUEST, "invalid JSON");
        };
        // `body.projectDailyUsd` throws on a `null` body.
        if b.is_null() {
            return failed(
                &"TypeError: Cannot read properties of null (reading 'projectDailyUsd')".into(),
            );
        }
        let mut next = Map::new();
        for cap in LIMIT_CAPS {
            let Some(v) = b.as_object().and_then(|o| o.get(cap)) else {
                continue;
            };
            let finite = db_agents::number(v).is_some_and(f64::is_finite);
            let Some(v) = store::non_negative(Some(v)).filter(|_| finite) else {
                let why = format!("{cap} must be a number of 0 or more");
                return error(StatusCode::BAD_REQUEST, &why);
            };
            next.insert(cap.into(), v);
        }
        match store::write_limits_from(&home(), &cwd, Value::Object(next), b.get("base")) {
            Ok(state) => json_text(StatusCode::OK, store::to_text(&state, false)),
            Err(t) => {
                tracing::error!(target: log::API, "[api/limits] PUT failed: {t}");
                let message = store::error_message(&t);
                error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &format!("Couldn't save limits: {message}"),
                )
            }
        }
    })
    .await
}

/// `POST /api/limits`.
async fn post_limits(RawQuery(query): RawQuery, body: Bytes) -> Response {
    blocking(move || {
        let Some(cwd) = trusted(query.as_deref()) else {
            return error(StatusCode::BAD_REQUEST, "unknown cwd");
        };
        let Some(b) = parse(&body) else {
            return error(StatusCode::BAD_REQUEST, "invalid JSON");
        };
        // `body.action` throws on a `null` body.
        if b.is_null() {
            return failed(&"TypeError: Cannot read properties of null (reading 'action')".into());
        }
        let field = |k: &str| b.as_object().and_then(|o| o.get(k));
        match field("action").and_then(Value::as_str) {
            Some("audit") => answer(store::append_audit(&home(), &cwd, field("event").cloned())),
            Some("override") => {
                // `sessionOverrideKey(body.sessionId)` runs before the store.
                let id = match store::template_string(field("sessionId")) {
                    Ok(id) => id,
                    Err(t) => return failed(&t),
                };
                let key = store::session_override_key(&id);
                answer(store::set_override(
                    &home(),
                    &cwd,
                    &key,
                    store::truthy(field("on")),
                ))
            }
            _ => error(StatusCode::BAD_REQUEST, "unknown action"),
        }
    })
    .await
}
