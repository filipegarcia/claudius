//! `/api/mcp/**`: ports of `app/api/mcp/route.ts` (GET, POST),
//! `app/api/mcp/[name]/route.ts` (DELETE) and its `toggle` / `reconnect`
//! (POST), over [`claudius_core::mcp_config`] and the live sessions.
//!
//! * `GET /api/mcp?cwd=&sessionId=`: the configured servers of a trusted
//!   cwd (400 `unknown cwd` otherwise) and, for a live session, the CLI's
//!   status list (`status`, left out when the CLI's reply has none) or why
//!   it failed (`statusError`). A file that doesn't load is Next's empty 500.
//! * `POST /api/mcp {scope, name, config, cwd?}`: add a server (409
//!   when the scope has another one of that name; the TS replaces it, GF365).
//! * `DELETE /api/mcp/:name?scope=&cwd=`: 404 `not found` when the scope's
//!   file doesn't have it.
//!
//!   Adds and removes on one file wait for each other (the core's per-file
//!   lock), so overlapping requests keep every server.
//! * `POST /api/mcp/:name/toggle {sessionId, enabled}` and
//!   `POST /api/mcp/:name/reconnect?sessionId=`: the `mcp_toggle` /
//!   `mcp_reconnect` control request on that one live session (404 for any
//!   other id, 500 with the CLI's error), which also queues the `mcp-delta`
//!   reminder for its next turn.
//!
//! The bodies are bare `await req.json()`s (an empty or malformed body is
//! the empty 500), read as `JSON.parse` reads them: a number literal past
//! f64 is Infinity, truthy, and `String(Infinity)` as a key, but `null`
//! where `JSON.stringify` writes it into a file, and a lone surrogate is kept
//! ([`js_string`]).

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, RawQuery, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use claudius_agent::js;
use claudius_core::mcp_config::{self, McpConfigError};
use claudius_core::settings::Scope;
use claudius_core::{js_string, log, trusted_cwd};
use serde_json::{Map, Value, json};

use crate::AppState;
use crate::body::{JsonBody, thrown};
use crate::session_transcript::search_param;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/mcp", get(list).post(upsert))
        .route("/api/mcp/{name}", delete(remove))
        .route("/api/mcp/{name}/toggle", post(toggle))
        .route("/api/mcp/{name}/reconnect", post(reconnect))
        .route("/api/mcp/{name}/sign-in", post(sign_in))
        .route("/api/mcp/{name}/sign-in/callback", post(finish_sign_in))
}

/// `NextResponse.json(body, {status})`.
fn json_text(status: StatusCode, body: &Value) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/json")],
        js_string::stringify(body),
    )
        .into_response()
}

fn error(status: StatusCode, msg: &str) -> Response {
    json_text(status, &json!({"error": msg}))
}

fn ok() -> Response {
    json_text(StatusCode::OK, &json!({"ok": true}))
}

/// A config call that failed: log and return JSON `{error}` with `status`.
fn failed_json(route: &str, status: StatusCode, e: &McpConfigError) -> Response {
    tracing::error!(target: log::API, "[api/{route}] {e}");
    error(status, &e.message())
}

fn scope_str(scope: Scope) -> &'static str {
    match scope {
        Scope::User => "user",
        Scope::Project => "project",
        Scope::Local => "local",
    }
}

/// `await req.json()`, uncaught: `None` is the empty 500 (V8's
/// `SyntaxError` logged, as Next logs it). The second value reads each
/// overflowing number literal (`1e400`, Infinity in JS) as `infinite`
/// instead of `null`, for the checks that only see its truthiness or its
/// `String()`.
fn read_body(route: &str, bytes: &[u8], infinite: &Value) -> Option<(Value, Value)> {
    let parsed = match JsonBody::parse_js_overflow(bytes, &Value::Null) {
        Ok(v) => v,
        Err(msg) => {
            tracing::error!(target: log::API, "[api/{route}] SyntaxError: {msg}");
            return None;
        }
    };
    let checked = JsonBody::parse_js_overflow(bytes, infinite).unwrap_or_else(|_| parsed.clone());
    Some((parsed, checked))
}

/// `GET /api/mcp`.
async fn list(State(app): State<AppState>, RawQuery(query): RawQuery) -> Response {
    let q = query.as_deref();
    let Some(cwd) = trusted_cwd::trust(search_param(q, "cwd").as_deref()).await else {
        return error(StatusCode::BAD_REQUEST, "unknown cwd");
    };
    let session_id = search_param(q, "sessionId");
    let listed = match mcp_config::list_configured_with_errors(&cwd) {
        Ok(c) => c,
        Err(e) => return failed_json("mcp", StatusCode::INTERNAL_SERVER_ERROR, &e),
    };
    // `status` starts as `null`; `None` is the SDK's `undefined`, which
    // `JSON.stringify` leaves out.
    let mut status = Some(Value::Null);
    let mut status_error = Value::Null;
    if let Some(s) = session_id
        .filter(|id| !id.is_empty())
        .and_then(|id| app.mgr.get(&id))
    {
        match s.mcp_server_status_reply().await {
            Ok(data) => status = data,
            Err(e) => status_error = Value::String(e),
        }
    }
    let configured_json = Value::Array(listed.servers.iter().map(|s| s.to_json()).collect());
    let file_errors_json = Value::Array(listed.file_errors.iter().map(|e| e.to_json()).collect());
    // The `~/.claude.json` servers left out of `configured`, which another
    // scope has the name of.
    let same_name: Vec<Value> = mcp_config::cli_servers_not_in(&listed.servers, &cwd)
        .iter()
        .map(|s| s.to_json())
        .collect();
    let mut body = Map::new();
    body.insert("cwd".into(), Value::String(cwd));
    // CC 2.1.346 — redact header and env values in both `configured` and `status`.
    body.insert(
        "configured".into(),
        mcp_config::redact_mcp_server_list(&configured_json),
    );
    if !same_name.is_empty() {
        body.insert(
            "sameName".into(),
            mcp_config::redact_mcp_server_list(&Value::Array(same_name)),
        );
    }
    // CC 2.1.349 — config files that didn't parse; their servers are missing.
    body.insert("configFileErrors".into(), file_errors_json);
    if let Some(status) = status {
        body.insert("status".into(), mcp_config::redact_mcp_server_list(&status));
    }
    body.insert("statusError".into(), status_error);
    json_text(StatusCode::OK, &Value::Object(body))
}

/// `POST /api/mcp`.
async fn upsert(body: Bytes) -> Response {
    let Some((b, checked)) = read_body("mcp", &body, &json!("Infinity")) else {
        return error(StatusCode::BAD_REQUEST, "invalid JSON body");
    };
    // `!body?.scope || !SCOPES.includes(body.scope)`
    let Some(scope) = b["scope"].as_str().and_then(Scope::parse) else {
        return error(StatusCode::BAD_REQUEST, "invalid scope");
    };
    if !js::truthy(&checked["name"]) || !js::truthy(&checked["config"]) {
        return error(StatusCode::BAD_REQUEST, "name and config required");
    }
    // `resolveTrustedCwd(body.cwd)`: anything but a string is no input.
    let Some(cwd) = trusted_cwd::trust(b["cwd"].as_str()).await else {
        return error(StatusCode::BAD_REQUEST, "unknown cwd");
    };
    // `[name]: config`: the key is `String(name)`, which can throw.
    let upserted = match mcp_config::property_key(&checked["name"]) {
        Ok(name) => mcp_config::add_server(scope, &cwd, &name, &b["config"]).await,
        Err(e) => Err(e),
    };
    match upserted {
        Ok(()) => ok(),
        Err(e @ (McpConfigError::JsonShape | McpConfigError::Exists(_))) => {
            error(StatusCode::CONFLICT, &e.message())
        }
        Err(e) => failed_json("mcp", StatusCode::INTERNAL_SERVER_ERROR, &e),
    }
}

/// `DELETE /api/mcp/:name`.
async fn remove(Path(name): Path<String>, RawQuery(query): RawQuery) -> Response {
    let q = query.as_deref();
    let scope = search_param(q, "scope");
    let Some(cwd) = trusted_cwd::trust(search_param(q, "cwd").as_deref()).await else {
        return error(StatusCode::BAD_REQUEST, "unknown cwd");
    };
    let Some(scope) = scope.as_deref().and_then(Scope::parse) else {
        return error(StatusCode::BAD_REQUEST, "invalid scope");
    };
    match mcp_config::remove_server(scope, &cwd, &name).await {
        Ok(true) => ok(),
        Ok(false) => error(
            StatusCode::NOT_FOUND,
            &format!(
                "\"{name}\" isn't in the {} config any more. Refresh to see the current list.",
                scope_str(scope)
            ),
        ),
        Err(e) if e.is_settings_parse() => {
            failed_json("mcp/[name]", StatusCode::UNPROCESSABLE_ENTITY, &e)
        }
        Err(e) => failed_json("mcp/[name]", StatusCode::INTERNAL_SERVER_ERROR, &e),
    }
}

/// `POST /api/mcp/:name/toggle`.
async fn toggle(State(app): State<AppState>, Path(name): Path<String>, body: Bytes) -> Response {
    // Infinity is truthy, and no session's id.
    let Some((_, b)) = read_body("mcp/[name]/toggle", &body, &json!(true)) else {
        return thrown();
    };
    if !js::truthy(&b["sessionId"]) {
        return error(StatusCode::BAD_REQUEST, "sessionId required");
    }
    // `sessionManager.get(body.sessionId)`: a Map lookup, so only a string
    // can match.
    let Some(s) = b["sessionId"].as_str().and_then(|id| app.mgr.get(id)) else {
        return error(StatusCode::NOT_FOUND, "session not found");
    };
    match s.toggle_mcp(&name, js::truthy(&b["enabled"])).await {
        Ok(()) => ok(),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, &e),
    }
}

/// `POST /api/mcp/:name/reconnect`.
async fn reconnect(
    State(app): State<AppState>,
    Path(name): Path<String>,
    RawQuery(query): RawQuery,
) -> Response {
    let Some(id) = search_param(query.as_deref(), "sessionId").filter(|id| !id.is_empty()) else {
        return error(StatusCode::BAD_REQUEST, "sessionId required");
    };
    let Some(s) = app.mgr.get(&id) else {
        return error(StatusCode::NOT_FOUND, "session not found");
    };
    match s.reconnect_mcp(&name).await {
        Ok(()) => ok(),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, &e),
    }
}

/// `POST /api/mcp/:name/sign-in {sessionId}`, the native app's own (GF505,
/// the web has no such button): starts a sign-in on that live session.
/// `{authUrl, requiresUserAction}` as the CLI answers, `authUrl` `null` when
/// there is no page to open.
async fn sign_in(State(app): State<AppState>, Path(name): Path<String>, body: Bytes) -> Response {
    let Ok(b) = serde_json::from_slice::<Value>(&body) else {
        return error(StatusCode::BAD_REQUEST, "invalid JSON");
    };
    let s = match live_session(&app, &b) {
        Ok(s) => s,
        Err(res) => return res,
    };
    match s.sign_in_mcp(&name).await {
        Ok(reply) => json_text(
            StatusCode::OK,
            &json!({
                "authUrl": reply["authUrl"],
                "requiresUserAction": js::truthy(&reply["requiresUserAction"]),
            }),
        ),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, &e),
    }
}

/// `POST /api/mcp/:name/sign-in/callback {sessionId, callbackUrl}`: ends it
/// with the address the browser was sent to. That address is the CLI's alone:
/// it goes in the body, and no log or reply has it.
async fn finish_sign_in(
    State(app): State<AppState>,
    Path(name): Path<String>,
    body: Bytes,
) -> Response {
    let Ok(b) = serde_json::from_slice::<Value>(&body) else {
        return error(StatusCode::BAD_REQUEST, "invalid JSON");
    };
    let Some(url) = b["callbackUrl"].as_str().filter(|u| !u.is_empty()) else {
        return error(StatusCode::BAD_REQUEST, "callbackUrl required");
    };
    let s = match live_session(&app, &b) {
        Ok(s) => s,
        Err(res) => return res,
    };
    match s.finish_mcp_sign_in(&name, url).await {
        Ok(()) => ok(),
        // The CLI's own words, unless they quote the address.
        Err(e) if e.contains(url) => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "The sign-in couldn't be finished with that address.",
        ),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, &e),
    }
}

/// The body's `sessionId`, live, as [`toggle`] answers without one.
#[allow(clippy::result_large_err)]
fn live_session(
    app: &AppState,
    b: &Value,
) -> Result<std::sync::Arc<claudius_core::session::Session>, Response> {
    let Some(id) = b["sessionId"].as_str().filter(|id| !id.is_empty()) else {
        return Err(error(StatusCode::BAD_REQUEST, "sessionId required"));
    };
    let found = app.mgr.get(id);
    found.ok_or_else(|| error(StatusCode::NOT_FOUND, "session not found"))
}
