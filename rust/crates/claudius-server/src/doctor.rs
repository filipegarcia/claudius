//! `GET /api/doctor` and `POST /api/doctor/fix`: ports of
//! `app/api/doctor/route.ts` and `app/api/doctor/fix/route.ts` over
//! [`claudius_core::doctor`] (D22).
//!
//! * `GET` answers the report (`{runtime, sdk, checks}`), read off this
//!   process: `paths::home_dir()` (which `CLAUDIUS_STATE_HOME` moves; TS:
//!   `homedir()`), the cwd, the env and `node` / `git` on `PATH`. What the
//!   TS throws (a `null` workspace entry, a non-string `rootPath`, a rule
//!   file that can't be read, an id that can't be a string) is Next's empty
//!   500, logged.
//! * `POST {id}` makes `~/.claude` (`claude-dir`) or `~/.claude/projects`
//!   (`projects-dir`), `mkdir -p` style: 200 `{ok, id, path}`, or 500
//!   `{ok: false, id, error}` with Node's message. A body `req.json()`
//!   can't parse is 400 `Invalid JSON body`; any other id 400 `Unknown or
//!   non-fixable check id` (see the core module for `Object.prototype`'s
//!   names).

use axum::Router;
use axum::body::Bytes;
use axum::extract::{RawQuery, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use claudius_core::api_connectivity::{self, API_CONNECTIVITY_TIMEOUT_MS, probe_with_https_client};
use claudius_core::config_file_problems::{
    self, ConfigFileWorkspace, ProblemSet, config_file_checks, list_config_file_problems,
};
use claudius_core::doctor::{self, FixAnswer, Host};
use claudius_core::{engine_env, js_string, log, managed_settings, paths, workspaces};
use serde_json::{Value, json};

use crate::AppState;
use crate::body::{JsonBody, thrown};
use crate::session_transcript::search_param;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/doctor", get(report))
        .route("/api/doctor/connectivity", get(connectivity))
        .route("/api/doctor/files", get(files))
        .route("/api/doctor/fix", post(fix))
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

async fn report(State(state): State<AppState>) -> Response {
    let host = Host {
        in_app: state.in_app,
        ..Host::current()
    };
    match doctor::report(&host).await {
        Ok(body) => json_text(StatusCode::OK, &body),
        Err(e) => {
            tracing::error!(target: log::API, "[api/doctor] GET failed: {e}");
            thrown()
        }
    }
}

async fn connectivity(State(state): State<AppState>) -> Response {
    let home = paths::home_dir().to_string_lossy().into_owned();
    let (env, did_not_load) = tokio::task::spawn_blocking(move || {
        let env = engine_env::engine_env();
        let did_not_load = !managed_settings::resolve_machine_policy(&home).is_empty();
        (env, did_not_load)
    })
    .await
    .unwrap_or_else(|_| (engine_env::engine_env(), false));

    let https = state.https.clone();
    let report = api_connectivity::run_api_connectivity(
        &env,
        did_not_load,
        API_CONNECTIVITY_TIMEOUT_MS,
        move |url, timeout_ms| async move { probe_with_https_client(&https, url, timeout_ms).await },
    )
    .await;
    json_text(StatusCode::OK, &report.to_json())
}

async fn files(RawQuery(query): RawQuery) -> Response {
    let workspace_id = search_param(query.as_deref(), "workspaceId").filter(|s| !s.is_empty());
    // CC 2.1.354 — `?kind=memory`: only the over-limit MEMORY.md problems.
    let only = if search_param(query.as_deref(), "kind").as_deref() == Some("memory") {
        ProblemSet::MemoryOnly
    } else {
        ProblemSet::All
    };
    let home = paths::home_dir().to_string_lossy().into_owned();
    let body = tokio::task::spawn_blocking(move || {
        // Best-effort workspace lookup — still report user scope and keybindings.json on error.
        let ws_list: Vec<ConfigFileWorkspace> = match workspace_id.as_deref() {
            Some(id) => workspaces::get(id)
                .ok()
                .flatten()
                .map(|ws| vec![ConfigFileWorkspace::of(&ws)])
                .unwrap_or_default(),
            None => workspaces::list()
                .unwrap_or_default()
                .iter()
                .map(ConfigFileWorkspace::of)
                .collect(),
        };
        let env = engine_env::engine_env();
        let problems = list_config_file_problems(&home, &ws_list, Some(&env), only);
        let checks = config_file_checks(&problems);
        let problems_json: Vec<Value> = problems
            .iter()
            .map(config_file_problems::ConfigFileProblem::to_json)
            .collect();
        let checks_json: Vec<Value> = checks
            .iter()
            .map(config_file_problems::ConfigFileCheck::to_json)
            .collect();
        json!({ "problems": problems_json, "checks": checks_json })
    })
    .await
    .unwrap_or_else(|_| json!({ "problems": [], "checks": [] }));
    json_text(StatusCode::OK, &body)
}

async fn fix(body: Bytes) -> Response {
    let home = paths::home_dir().to_string_lossy().into_owned();
    let parsed = JsonBody::parse_or_message(&body);
    let answer = tokio::task::spawn_blocking(move || doctor::fix(&home, parsed)).await;
    match answer {
        Ok(FixAnswer::Json(status, body)) => json_text(
            StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            &body,
        ),
        Ok(FixAnswer::Thrown(e)) => {
            tracing::error!(target: log::API, "[api/doctor/fix] POST failed: {e}");
            thrown()
        }
        Err(e) => {
            tracing::error!(target: log::API, "[api/doctor/fix] POST failed: {e}");
            thrown()
        }
    }
}
