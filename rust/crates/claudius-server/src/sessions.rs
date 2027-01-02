//! `/api/sessions/**` — ports of `app/api/sessions/**/route.ts`.
//!
//! Live sessions exist only in this process, so every `/api/sessions/:id/*`
//! route is served here: ported ones mirror the TS handlers' status codes
//! and JSON shapes; the rest answer 501 rather than being proxied (Next would
//! otherwise resume a *second* CLI for the same session id).

use std::collections::HashMap;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, RawQuery, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, patch, post};
use claudius_core::managed_settings;
use claudius_core::same_folder::Spellings;
use claudius_core::session::create_options;
use claudius_core::session::{
    NewMessage, PermissionDecision, PlanDecision, Session, SetModelError, Submitted, Subscription,
    TodoItemAction, TodosClearReason,
};
use claudius_core::worktree_owner::Owners;
use claudius_core::{
    fork_worktrees, is_uuid, js_string, sessions_db, sessions_store, settings, trusted_cwd,
    workspace_start, workspaces,
};
use futures::StreamExt;
use serde_json::{Map, Value, json};
use std::sync::Arc;

use crate::AppState;
use crate::body::{JsonBody, Rejection, js_member, js_truthy};
use crate::dev::{DevRefusal, dev_only};
use crate::tri;
use claudius_core::log;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/sessions", get(list).post(create))
        .route("/api/sessions/rename", post(rename))
        .route("/api/sessions/{id}/stream", get(stream))
        .route("/api/sessions/{id}/input", post(input))
        .route("/api/sessions/{id}/interrupt", post(interrupt))
        .route("/api/sessions/{id}/permission", post(permission))
        .route("/api/sessions/{id}/ask-answer", post(ask_answer))
        .route("/api/sessions/{id}/plan", post(plan))
        .route("/api/sessions/{id}/elicitation", post(elicitation))
        .route("/api/sessions/{id}/mode", get(mode_get).post(mode_post))
        .route("/api/sessions/{id}/model", get(model_get).post(model_post))
        .route("/api/sessions/{id}/effort", post(effort_post))
        .route("/api/sessions/{id}/fast", post(fast_post))
        .route("/api/sessions/{id}/ultracode", post(ultracode_post))
        .route("/api/sessions/{id}/agent", get(agent_get).post(agent_post))
        .route("/api/sessions/{id}/agents", get(agents_get))
        .route("/api/sessions/{id}/clear-todos", post(clear_todos))
        .route("/api/sessions/{id}/todos/{item_id}", post(todo_item))
        .route(
            "/api/sessions/{id}/output-style",
            get(output_style_get).patch(output_style_patch),
        )
        .route("/api/sessions/{id}/goal", post(goal))
        .route("/api/sessions/{id}/holder", patch(holder))
        .route("/api/sessions/{id}/pending-prompts", get(pending_prompts))
        .route("/api/sessions/{id}/queue/send-all", post(queue_send_all))
        .route(
            "/api/sessions/{id}/queue/{uuid}",
            axum::routing::delete(queue_delete),
        )
        .route("/api/sessions/{id}/queue/{uuid}/move", post(queue_move))
        .route(
            "/api/sessions/{id}/queue/{uuid}/send-now",
            post(queue_send_now),
        )
        .route("/api/sessions/{id}/commands", get(commands))
        .route("/api/sessions/{id}/context", get(context))
        .route("/api/sessions/{id}/usage-behaviors", get(usage_behaviors))
        .route("/api/sessions/{id}/denials", get(denials))
        .route("/api/sessions/{id}/stop-task", post(stop_task))
        .route("/api/sessions/{id}/mcp-dynamic", post(mcp_dynamic))
        .route("/api/sessions/{id}/background-task", post(background_task))
        .route("/api/sessions/{id}/bash", post(bash))
        .route("/api/sessions/{id}/recap", post(recap))
        .route("/api/sessions/{id}/rewind", post(rewind))
        .route(
            "/api/sessions/{id}/transcript",
            get(crate::session_transcript::transcript),
        )
        .route(
            "/api/sessions/{id}/search",
            get(crate::session_transcript::search),
        )
        .route(
            "/api/sessions/{id}/prompt-draft",
            get(prompt_draft_get)
                .put(prompt_draft_put)
                .delete(prompt_draft_delete),
        )
        .route("/api/sessions/{id}/goal-messages", get(goal_messages))
        .route(
            "/api/sessions/{id}/suggested-messages",
            get(suggested_messages),
        )
        .route(
            "/api/sessions/{id}/prompt-color",
            get(prompt_color_get).post(prompt_color_post),
        )
        .route(
            "/api/sessions/{id}/notification-prefs",
            get(crate::notification_prefs::get).post(crate::notification_prefs::post),
        )
        .route(
            "/api/sessions/{id}/advisor",
            get(advisor_get).post(advisor_post),
        )
        .route("/api/sessions/{id}/dev-broadcast", post(dev_broadcast))
        .route("/api/sessions/{id}/dev-reap", post(dev_reap))
        .route(
            "/api/sessions/{id}/dev-inject-denial",
            post(dev_inject_denial),
        )
        // The collection routes are `sessions_collection` (D19) and
        // `worktrees` (`/api/sessions/fork`, D05).
        .route("/api/sessions/{id}/{*rest}", any(not_ported))
}

fn json(status: StatusCode, v: Value) -> Response {
    let text = claudius_agent::js::escape_lone(v.to_string());
    (status, [(header::CONTENT_TYPE, "application/json")], text).into_response()
}
fn ok(v: Value) -> Response {
    json(StatusCode::OK, v)
}
/// A 200 whose body is `JSON.stringify(v)`: for bodies built from parsed
/// CLI data, which JS re-prints (number forms, array-index keys first).
fn js_ok(v: &Value) -> Response {
    js_json(StatusCode::OK, v)
}
/// [`js_ok`] with another status.
fn js_json(status: StatusCode, v: &Value) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/json")],
        claudius_agent::js::stringify_lone(v),
    )
        .into_response()
}
fn err(status: StatusCode, msg: &str) -> Response {
    json(status, json!({"error": msg}))
}
fn not_found() -> Response {
    err(StatusCode::NOT_FOUND, "session not found")
}

/// `deadSessionResponse(live)`: what the write routes answer when
/// `restart_if_dead` couldn't hand back a live session (CC 2.1.311).
fn dead_session(reason: &claudius_core::session_manager::DeadReason) -> Response {
    let (message, status) = claudius_core::session_manager::dead_session_response(reason);
    err(
        StatusCode::from_u16(status).unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
        &message,
    )
}

fn session(app: &AppState, id: &str) -> Option<Arc<Session>> {
    app.mgr.get(id)
}

async fn not_ported(Path((id, rest)): Path<(String, String)>) -> Response {
    json(
        StatusCode::NOT_IMPLEMENTED,
        json!({"error": format!("/api/sessions/{{id}}/{rest} is not yet ported to the Rust backend"), "notPorted": true, "sessionId": id}),
    )
}

fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|kv| {
            let (k, v) = kv.trim().split_once('=')?;
            (k == name && !v.is_empty()).then(|| v.to_owned())
        })
}

// ─────────────────────────────── list / create ───────────────────────────────

async fn list(State(app): State<AppState>, RawQuery(q): RawQuery) -> Response {
    // `url.searchParams.get(…)`: the first pair of that name.
    let param = |k: &str| {
        crate::session_transcript::search_param(q.as_deref(), k).filter(|s| !s.is_empty())
    };
    let filter: Option<String> = if let Some(c) = param("customizationId") {
        Some(claudius_core::customizations::customization_src_dir(&c))
    } else if let Some(w) = param("workspaceId") {
        workspaces::get(&w).ok().flatten().map(|w| w.root_path)
    } else {
        None
    };
    let live = app.mgr.list();
    let owned = tokio::task::spawn_blocking(move || live_rows(live, filter));
    owned.await.unwrap_or_else(|_| crate::body::thrown())
}

fn live_rows(live: Vec<Arc<Session>>, filter: Option<String>) -> Response {
    // A page takes a chat for its workspace's if the two texts are equal.
    let spellings = Spellings::read();
    let owners = Owners::read(&spellings);
    let out: Vec<Value> = live
        .into_iter()
        // A worktree's chat is in its workspace's list too (GF517).
        .filter(|s| {
            filter.as_ref().is_none_or(|f| {
                let cwd = spellings.of(&s.cwd);
                *f == s.cwd || f == cwd || owners.of(cwd).as_ref() == Some(f)
            })
        })
        .map(|s| {
            // `model: s.model` as the body or a switch gave it (left out
            // while unset), then the account the session is pinned to, each
            // only when it's a non-empty string.
            let mut row = Map::new();
            row.insert("id".into(), json!(s.id));
            row.insert("cwd".into(), json!(spellings.of(&s.cwd)));
            let model = s.model_value();
            if !model.is_null() {
                row.insert("model".into(), model);
            }
            row.insert("title".into(), json!(s.title()));
            row.insert("createdAt".into(), json!(s.created_at));
            row.insert("status".into(), json!(s.status().as_str()));
            let pin = s.account_pin();
            if let Some(a) = pin.id.filter(|a| !a.is_empty()) {
                row.insert("accountId".into(), json!(a));
            }
            if let Some(l) = pin.label.filter(|l| !l.is_empty()) {
                row.insert("accountLabel".into(), json!(l));
            }
            owners.mark(&mut row, spellings.of(&s.cwd));
            Value::Object(row)
        })
        .collect();
    ok(Value::Array(out))
}

const MAX_INITIAL_DRAFT_TEXT: usize = 200_000;

/// JS `s.length > max ? s.slice(0, max) : s` — lengths in UTF-16 units.
fn js_truncate(s: &str, max: usize) -> String {
    if s.encode_utf16().count() > max {
        String::from_utf16_lossy(&s.encode_utf16().take(max).collect::<Vec<_>>())
    } else {
        s.to_owned()
    }
}

/// The list of workspaces can't be read, so neither can their settings: no
/// chat starts without them.
fn workspaces_unread(why: &str) -> Response {
    let error = format!("The workspaces' settings can't be read, so nothing was started: {why}");
    json(
        StatusCode::INTERNAL_SERVER_ERROR,
        json!({"error": error, "name": "Error"}),
    )
}

async fn create(State(app): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    // try { body = await req.json() } catch { body = {} }; then `body.resume`
    // (no `?.`), so a literal `null` body throws.
    let parsed = JsonBody::lenient(&body, json!({}));
    tri!(js_member(&parsed, "resume"));
    let body = parsed.as_object().cloned().unwrap_or_default();
    let resume = body
        .get("resume")
        .and_then(Value::as_str)
        .map(str::to_owned);
    if body.get("resume").is_some_and(Value::is_string) && !resume.as_deref().is_some_and(is_uuid) {
        return err(StatusCode::BAD_REQUEST, "invalid resume id");
    }
    let mut cwd: Option<String> = None;
    // `if (body.cwd)`: a truthy non-string is resolved too, and resolving
    // anything that isn't a non-blank string yields the first trusted root
    // (`process.cwd()`), never a 400.
    if let Some(c) = body.get("cwd").filter(|c| claudius_agent::js::truthy(c)) {
        match trusted_cwd::trust(c.as_str()).await {
            Some(t) => cwd = Some(t),
            None => return err(StatusCode::BAD_REQUEST, "unknown cwd"),
        }
    }
    // A session still closing on this id, or being deleted or moved, may
    // change what the lookups below read. After a delete there's nothing to
    // resume, and after a move the request's `cwd` is the old folder.
    if let Some(r) = &resume
        && app.mgr.wait_closed(r).await
    {
        // Looked up again below, a fork's worktree first.
        cwd = None;
        if sessions_store::home_cwd(r).is_none() {
            return not_found();
        }
    }
    let asked_workspace = body
        .get("workspaceId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let active_workspace = cookie(&headers, "claudius.workspace");
    let mut origin: Option<workspaces::Workspace> = None;
    let mut source = None;
    if cwd.is_none()
        && let Some(r) = &resume
        && let Some((wt, from)) = match fork_worktrees::fork_home(r) {
            Ok(home) => home,
            Err(why) => {
                let body = json!({"error": why, "name": "Error"});
                return json(StatusCode::INTERNAL_SERVER_ERROR, body);
            }
        }
    {
        cwd = Some(wt);
        source = from;
    }
    if cwd.is_none()
        && let Some(r) = &resume
    {
        cwd = sessions_store::home_cwd(r);
    }
    if cwd.is_none()
        && let Some(ws_id) = asked_workspace
    {
        match workspaces::get(ws_id) {
            Ok(Some(ws)) => {
                cwd = Some(ws.root_path.clone());
                origin = Some(ws);
            }
            Ok(None) => {}
            Err(e) => return workspaces_unread(&e.to_string()),
        }
    }
    if cwd.is_none() {
        let cust = cookie(&headers, "claudius.customization").filter(|id| {
            matches!(
                claudius_core::customizations::get_customization(id),
                Ok(Some(_))
            )
        });
        if let Some(c) = cust {
            cwd = Some(claudius_core::customizations::customization_src_dir(&c));
        } else {
            match workspaces::resolve_active(active_workspace.as_deref()) {
                Ok(Some(ws)) => {
                    cwd = Some(ws.root_path.clone());
                    origin = Some(ws);
                }
                Ok(None) => {}
                Err(e) => return workspaces_unread(&e.to_string()),
            }
        }
    }
    if origin.is_none()
        && let Some(dir) = cwd.clone()
        && !trusted_cwd::is_customization_cwd(&dir)
    {
        // Off the async workers: it may ask git.
        let (source, resume) = (source, resume.clone());
        let asked = [asked_workspace.map(str::to_owned), active_workspace.clone()];
        let find = move || {
            let home = resume.as_deref().and_then(sessions_store::home_cwd);
            let found = workspace_start::workspace_of(&dir, source.as_deref(), home.as_deref())?;
            let chat = resume.as_deref().map(|id| (id, dir.as_str()));
            let asked = asked.each_ref().map(Option::as_deref);
            Ok::<_, String>(found.map(|ws| workspace_start::one_of_folder(ws, chat, &asked)))
        };
        origin = match claudius_core::off_workers(find).await {
            Ok(ws) => ws,
            Err(why) => {
                let body = json!({"error": why, "name": "Error"});
                return json(StatusCode::INTERNAL_SERVER_ERROR, body);
            }
        };
    }
    let defaults: Map<String, Value> = if cwd
        .as_deref()
        .is_some_and(trusted_cwd::is_customization_cwd)
    {
        let mut m = Map::new();
        m.insert("permissionMode".into(), json!("bypassPermissions"));
        m
    } else {
        origin
            .as_ref()
            .and_then(|w| w.defaults.clone())
            .unwrap_or_default()
    };
    // TS hands every field to `new Session` untyped: each option has its own
    // test there, and a wrong type is dropped, printed with `${}` or fails
    // the start — never a 400 (S27d).
    let mut merged = create_options::merge_defaults(&body, &defaults);
    if let (Some(resume), Some(cwd)) = (&resume, &cwd)
        && body.get("model").is_none_or(Value::is_null)
    {
        workspace_start::own_model(&mut merged, resume, cwd);
    }
    let mut opts = create_options::from_create_body(&merged, &body);
    // CC 2.1.292 / 2.1.317 / 2.1.352: a resume keeps plan mode (or a
    // user-picked Manual when the default isn't narrower) unless the request
    // names a mode itself.
    if let (Some(resume), Some(cwd)) = (&resume, &cwd)
        && !body.contains_key("permissionMode")
    {
        // Off the async workers: it reads the transcript.
        let (mgr, id, dir) = (app.mgr.clone(), resume.clone(), cwd.clone());
        let fallback = opts.permission_mode.take();
        let read = move || mgr.resume_permission_mode(&id, &dir, fallback);
        opts.permission_mode = claudius_core::off_workers(read).await;
    }
    // CC 2.1.334: a resumed `/fork` runs as the agent recorded for it unless
    // the request names one; the workspace default applies when neither does.
    if let Some(resume) = &resume
        && !body.contains_key("agent")
    {
        let resolved =
            claudius_core::session_manager::resume_agent(resume, None, opts.agent.as_deref());
        if resolved != opts.agent {
            opts.odd.agent = None;
        }
        opts.agent = resolved;
    }
    // CC 2.1.354 — notice when the conversation is still open in another
    // process (a terminal `claude`, the desktop app, another Claudius). Asked
    // before spawning, and only when this server isn't already hosting it,
    // or our own CLI child would be the registry record found.
    let open_elsewhere = resume
        .as_deref()
        .filter(|r| !app.mgr.hosts(r))
        .and_then(|r| {
            claudius_core::peer_source::find_session_open_elsewhere(
                r,
                &claudius_core::peer_source::default_roots(),
            )
        });
    if let Some(r) = &resume {
        workspace_start::keep_saving(&mut opts, r);
    }
    // Its tabs, drafts and notifications could never be saved again (GF652).
    if let Some(cwd) = cwd.clone() {
        let repair = move || claudius_core::damaged_db::repair(&cwd);
        let _ = tokio::task::spawn_blocking(repair).await;
    }
    opts.cwd = cwd;
    opts.resume = resume.clone();
    let effective_mode = opts.permission_mode.clone();
    // U23a: "Take over" a session another Claudius process owns.
    let takeover = body.get("takeover") == Some(&Value::Bool(true));
    let s = match app.mgr.create_with(opts, takeover).await {
        Ok(s) => s,
        // U23a: another Claudius process owns this session (its lock under
        // ~/.claude/.claudius/session-locks): say who, so the tab can show it
        // read-only and offer "Take over" (the same POST with `takeover`).
        Err(claudius_core::session_manager::CreateError::Owned(e)) => {
            return json(
                StatusCode::CONFLICT,
                json!({"error": e.to_string(), "owner": e.owner.to_json()}),
            );
        }
        // Deleted or moved while it was starting.
        Err(claudius_core::session_manager::CreateError::Removed) => return not_found(),
        Err(e) => {
            tracing::error!(target: log::API, "[api/sessions] sessionManager.create failed: {e}");
            return json(
                StatusCode::INTERNAL_SERVER_ERROR,
                json!({"error": e.to_string(), "name": e.name()}),
            );
        }
    };
    // Outside the create's try in TS: a throw is Next's bare 500.
    if let Some(m) = effective_mode
        && s.permission_mode() != m
        && s.try_set_permission_mode(&m, false).await.is_err()
    {
        return crate::body::thrown();
    }
    if let Some(d) = body
        .get("initialDraftText")
        .and_then(Value::as_str)
        .filter(|d| !d.is_empty())
    {
        let trimmed = js_truncate(d, MAX_INITIAL_DRAFT_TEXT);
        if let Err(e) = sessions_db::set_prompt_draft(&s.cwd, &s.id, &trimmed, &json!([])) {
            tracing::error!(target: log::API, "[api/sessions] initialDraftText write failed: {e}");
        }
    }
    if let Some(info) = &open_elsewhere {
        s.opened_elsewhere(info.clone());
    }
    // A chat from before the record is tied to a workspace once a request
    // names it, not by the one picked for it.
    let named = |ws: &workspaces::Workspace| {
        resume.is_none() || [asked_workspace, active_workspace.as_deref()].contains(&Some(&ws.id))
    };
    if let Some(ws) = origin.filter(named) {
        let (id, cwd) = (s.id.clone(), s.cwd.clone());
        let save = move || workspace_start::remember(&id, &cwd, &ws);
        let _ = tokio::task::spawn_blocking(save).await;
    }
    let mut out = json!({"id": s.id, "cwd": s.cwd});
    // `{ …, model: session.model }`: the body's own value, and no key at all
    // when the session has no model (`undefined`).
    let model = s.model_value();
    if !model.is_null() {
        out["model"] = model;
    }
    // `...(openElsewhere ? { openElsewhere } : {})`: a registry name may hold
    // a lone surrogate, which only the JS printer writes back as its escape.
    if let Some(info) = open_elsewhere {
        out["openElsewhere"] = info.to_value();
        return (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json")],
            claudius_core::js_string::stringify(&out),
        )
            .into_response();
    }
    ok(out)
}

async fn rename(State(app): State<AppState>, body: Bytes) -> Response {
    let b = tri!(JsonBody::strict(&body));
    // CC 2.1.309: the title is trimmed once here, so whitespace alone is the
    // 400 and every write below gets the trimmed name.
    let title = b["title"]
        .as_str()
        .map(claudius_agent::js::trim)
        .unwrap_or("");
    let (Some(id), false) = (
        b["sessionId"].as_str().filter(|s| !s.is_empty()),
        title.is_empty(),
    ) else {
        return err(StatusCode::BAD_REQUEST, "sessionId and title required");
    };
    if let Some(live) = app.mgr.get(id) {
        return match live.rename(title).await {
            // `r.warning ? { ok: true, warning } : { ok: true }` (CC 2.1.319).
            Ok(Some(warning)) => ok(json!({"ok": true, "warning": warning})),
            Ok(None) => ok(json!({"ok": true})),
            Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, &e),
        };
    }
    // CC 2.1.309: a rename must win over a generated name after a reload or
    // resume, and every title reader prefers the sessions-index row over the
    // transcript's `customTitle`. The row goes first (same order as
    // `Session::rename`); the transcript write is then best effort when a row
    // was updated and required when none was.
    let indexed = sessions_db::retitle_indexed_session(id, title).unwrap_or(0);
    match sessions_store::rename(id, title, b["dir"].as_str()) {
        Ok(()) => ok(json!({"ok": true})),
        // CC 2.1.319: the index took the name, but a transcript that exists
        // and couldn't be written keeps the old one for the CLI and
        // `--resume`, so the rename succeeds with the engine's "may not
        // last" warning. With no transcript yet, nothing shows a stale name.
        Err(e) if indexed > 0 => {
            if sessions_store::is_missing_transcript_error(&e.to_string()) {
                ok(json!({"ok": true}))
            } else {
                let warning = sessions_store::RENAME_MAY_NOT_LAST_WARNING;
                ok(json!({"ok": true, "warning": warning}))
            }
        }
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

// ─────────────────────────────────── stream ──────────────────────────────────

/// How often a request follows an id whose session closes under it. Each
/// round takes another close, so this only bounds a pathological loop.
const MAX_FOLLOWS: usize = 8;

async fn open_stream(
    s: &Arc<Session>,
    id: &str,
    tail: Option<usize>,
    tab_id: Option<String>,
) -> Subscription {
    // Off the async workers, which the other requests need.
    let read = s.clone();
    claudius_core::off_workers(move || read.resync()).await;
    // The trailing `ready` lands AFTER the replay, so it carries the resumed
    // transcript path too (CC 2.1.301). The client treats an absent field as
    // "no news", so a `ready` without one must not wipe it.
    let mut ready = json!({"type": "ready", "sessionId": id});
    if let Some(p) = s.resumed_transcript_path() {
        ready["transcriptPath"] = json!(p);
    }
    s.subscribe_with(tail, tab_id, &[ready])
}

async fn stream(
    State(app): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    // `Math.max(0, Math.min(500, Number(tail) || 0))`
    let tail = q.get("tail").map(|t| {
        let n = t
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite())
            .unwrap_or(0.0);
        n.clamp(0.0, 500.0) as usize
    });
    let tab_id = q.get("tabId").filter(|t| !t.is_empty()).cloned();
    let mut tries = 0;
    let sub = loop {
        let Some(s) = app.mgr.get_or_resume(&id).await else {
            return (StatusCode::NOT_FOUND, "session not found").into_response();
        };
        let sub = open_stream(&s, &id, tail, tab_id.clone()).await;
        // Closed or replaced since the lookup: this stream would never see
        // another event, so follow the id to its next session.
        tries += 1;
        if app.mgr.is_bound(&s) || tries == MAX_FOLLOWS {
            break sub;
        }
    };
    let mut ping = tokio::time::interval_at(
        tokio::time::Instant::now() + Duration::from_secs(15),
        Duration::from_secs(15),
    );
    ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let body = futures::stream::unfold((sub, ping), |(mut sub, mut ping)| async move {
        let chunk = tokio::select! {
            ev = sub.recv_shared() => match ev {
                // `JSON.stringify(data)`: JS number text (`1e+21`, `2`).
                Some(ev) => {
                    let data = claudius_agent::js::stringify_lone(&ev);
                    Bytes::from(format!("data: {data}\n\n"))
                }
                None => return None,
            },
            _ = ping.tick() => Bytes::from_static(b": ping\n\n"),
        };
        Some((Ok::<_, std::convert::Infallible>(chunk), (sub, ping)))
    });
    let mut resp = Response::new(Body::from_stream(body.boxed()));
    let h = resp.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream"),
    );
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache, no-transform"),
    );
    h.insert(header::CONNECTION, HeaderValue::from_static("keep-alive"));
    h.insert("x-accel-buffering", HeaderValue::from_static("no"));
    resp
}

// ──────────────────────────────────── input ──────────────────────────────────

async fn input(State(app): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    // `req.json().catch(() => null)`, checked before any restart below, so an
    // empty (or cross-origin) POST can't spawn a CLI just to be told 400.
    // Half an emoji in it goes on to the CLI as it was sent.
    let b = js_string::parse(&JsonBody::text(&body)).unwrap_or(Value::Null);
    let has_text = b["text"].as_str().is_some_and(|t| !t.is_empty());
    // `body.images` goes on as posted; `hasImages` is a non-empty array.
    let images = b.get("images");
    let has_images = images
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty());
    // `if (!body || (!hasText && !hasImages))`: a falsy body is a 400 too.
    if !js_truthy(Some(&b)) || (!has_text && !has_images) {
        return err(StatusCode::BAD_REQUEST, "text or images required");
    }
    if let Some(plugin) = crate::plugin_install::asked(&b)
        && let Some(s) = session(&app, &id)
    {
        return crate::plugin_install::install(&s, plugin).await;
    }
    // `body.uuid ?? randomUUID()` and `body.text ?? ""`: what was posted, of
    // any type, goes everywhere TS hands it (S29a).
    let nullish = |k: &str, or: fn() -> Value| match &b[k] {
        Value::Null => or(),
        v => v.clone(),
    };
    let uuid = nullish("uuid", || json!(uuid::Uuid::new_v4().to_string()));
    let mut tries = 0;
    loop {
        if let Some(answer) = input_once(&app, &id, &b, &uuid, has_images).await {
            return answer;
        }
        // The session ended between the lookup and the send, and took
        // nothing: follow the id to its next one.
        tries += 1;
        if tries == MAX_FOLLOWS {
            return dead_session(&claudius_core::session_manager::DeadReason::Gone);
        }
    }
}

/// [`input`] on the session bound right now. `None`: it was closed, or its
/// CLI died, before it took the message.
async fn input_once(
    app: &AppState,
    id: &str,
    b: &Value,
    uuid: &Value,
    has_images: bool,
) -> Option<Response> {
    let images = b.get("images");
    // CC 2.1.311 — the CLI ended on its own (a crash, a non-zero exit):
    // `send_input` would silently drop this message while we answered `ok`.
    // `for_send` hands back the live session unchanged, rebuilds a dead
    // one from its transcript, or joins a rebuild another send started; if it
    // can't, say so instead of pretending the message went through.
    let s = match app.mgr.for_send(id, false).await {
        Ok(live) => live,
        Err(reason) => return Some(dead_session(&reason)),
    };
    let came_up = !s.is_dead();
    // U23a: another Claudius process took this session over: the message
    // would go nowhere (the session is closing), so say who owns it instead.
    let owned = |owner: claudius_core::session_locks::SessionOwner| {
        json(
            StatusCode::CONFLICT,
            json!({"error": claudius_core::session_locks::SESSION_OWNED_ERROR, "owner": owner.to_json()}),
        )
    };
    if let Some(owner) = s.claim_lost_to() {
        return Some(owned(owner));
    }
    let answer = |done: Submitted| {
        js_ok(&json!({"ok": true, "queued": done == Submitted::Queued, "uuid": uuid}))
    };
    if let Some(done) = s.taken(uuid) {
        return Some(answer(done));
    }
    let text = match &b["text"] {
        Value::Null => json!(""),
        v => v.clone(),
    };
    // `if (body.flag)`: JS truthiness (`0` and `""` are false too).
    let truthy = |k: &str| js_truthy(b.get(k));
    // Best-effort provenance bookkeeping: a failure never fails the send.
    if truthy("fromSuggestion")
        && let Err(e) = sessions_db::record_tagged_message(&s.cwd, false, &s.id, uuid, &text)
    {
        tracing::warn!(target: log::API, "[input] recordSuggestedMessage: {e}");
    }
    if truthy("fromGoal")
        && let Err(e) = sessions_db::record_tagged_message(&s.cwd, true, &s.id, uuid, &text)
    {
        tracing::warn!(target: log::API, "[input] recordGoalMessage: {e}");
    }
    if let Some(Value::Array(imgs)) = images.filter(|_| has_images) {
        // `void recordSendUses(…)`: the images into the Files page's store,
        // off the request; it never fails the send.
        let (cwd, sid, mid, imgs) = (s.cwd.clone(), s.id.clone(), uuid.clone(), imgs.clone());
        let now = claudius_core::now_ms() as f64;
        tokio::task::spawn_blocking(move || {
            claudius_core::asset_ingest::record_send_uses(&cwd, &sid, &mid, now, &imgs)
        });
    }
    let inline_pastes: Vec<String> = b
        .get("inlinePastes")
        .and_then(Value::as_array)
        // The body is untyped JSON: keep only real, non-empty strings.
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().filter(|p| !p.is_empty()).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    // `sendInput` throws (V8's TypeError) on images it can't iterate, or on
    // a `text` that isn't a string.
    let submitted = s.submit(NewMessage {
        text: &text,
        images,
        uuid: uuid.clone(),
        slash: truthy("slash"),
        from_suggestion: truthy("fromSuggestion"),
        from_goal: truthy("fromGoal"),
        force_queue: truthy("forceQueue"),
        inline_pastes,
    });
    match submitted {
        // Its queue is in the folder that isn't there.
        Err(_) if !came_up && s.is_dead() => {
            let why = claudius_core::session_manager::DeadReason::Failed(s.no_query_error());
            Some(dead_session(&why))
        }
        Err(e) => {
            tracing::error!(target: log::API, "[input] {e}");
            Some(crate::body::thrown())
        }
        Ok(Submitted::NotTaken) if !app.mgr.is_bound(&s) => s.lost_claim().map(owned),
        // Its CLI died since the lookup above, which no TS request can see:
        // go through the restart, as a message sent a moment later does.
        Ok(Submitted::NotTaken) if came_up && s.is_dead() => None,
        // The CLI couldn't be started, or the folder isn't there. The TS
        // answers ok and the message is gone (GF673, GF894).
        Ok(Submitted::NotTaken) => {
            let why = claudius_core::session_manager::DeadReason::Failed(s.no_query_error());
            Some(dead_session(&why))
        }
        Ok(done) => Some(answer(done)),
    }
}

async fn interrupt(State(app): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    // CC 2.1.346 — this is the Stop button: a user Stop also ends a self-paced
    // `/loop` (its pending wake-up), so it doesn't re-arm after the Stop.
    let res = s.interrupt_with(true).await;
    ok(json!({
        "ok": true,
        "stillQueued": res.still_queued,
        "cancelledLoopWakeups": res.cancelled_loop_wakeups,
    }))
}

// ─────────────────────────────────── prompts ─────────────────────────────────

async fn permission(State(app): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    let b = tri!(JsonBody::strict(&body));
    let (Some(rid), Some(dec)) = (
        b["requestId"].as_str().filter(|s| !s.is_empty()),
        b.get("decision").filter(|d| d.is_object()),
    ) else {
        return err(StatusCode::BAD_REQUEST, "requestId and decision required");
    };
    let Ok(decision) = serde_json::from_value::<PermissionDecision>(dec.clone()) else {
        return err(StatusCode::BAD_REQUEST, "requestId and decision required");
    };
    if !s.resolve_permission(rid, decision) {
        return err(StatusCode::NOT_FOUND, "no pending permission with that id");
    }
    ok(json!({"ok": true}))
}

async fn ask_answer(State(app): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    let b = tri!(JsonBody::or_bad_request(&body, "invalid json"));
    let (Some(rid), Some(answers)) = (
        b["requestId"].as_str().filter(|s| !s.is_empty()),
        b["answers"].as_array(),
    ) else {
        return err(StatusCode::BAD_REQUEST, "requestId and answers required");
    };
    if !s.submit_ask_answer(rid, answers) {
        return ok(json!({"ok": false, "reason": "stale"}));
    }
    ok(json!({"ok": true}))
}

async fn plan(State(app): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    let b = tri!(JsonBody::or_bad_request(&body, "invalid json"));
    let rid = b["requestId"].as_str().filter(|s| !s.is_empty());
    let decision = b
        .get("decision")
        .and_then(|d| serde_json::from_value::<PlanDecision>(d.clone()).ok());
    let (Some(rid), Some(decision)) = (rid, decision) else {
        return err(StatusCode::BAD_REQUEST, "requestId and decision required");
    };
    if !s.resolve_plan(rid, decision).await {
        return ok(json!({"ok": false, "reason": "stale"}));
    }
    ok(json!({"ok": true}))
}

/// `parseElicitationDecision` limits.
fn parse_elicitation_decision(raw: &Value) -> Option<(String, Option<Value>)> {
    let o = raw.as_object()?;
    match o.get("action").and_then(Value::as_str)? {
        a @ ("decline" | "cancel") => Some((a.to_owned(), None)),
        "accept" => {
            let Some(content) = o.get("content") else {
                return Some(("accept".into(), None));
            };
            let c = content.as_object()?;
            if c.len() > 50 {
                return None;
            }
            for (k, v) in c {
                if ["__proto__", "constructor", "prototype"].contains(&k.as_str()) {
                    return None;
                }
                let okv = match v {
                    Value::String(s) => s.encode_utf16().count() <= 10_000,
                    Value::Bool(_) => true,
                    Value::Number(n) => n.as_f64().is_some_and(f64::is_finite),
                    Value::Array(a) => {
                        a.len() <= 200
                            && a.iter().all(|x| {
                                x.as_str()
                                    .is_some_and(|s| s.encode_utf16().count() <= 10_000)
                            })
                    }
                    _ => false,
                };
                if !okv {
                    return None;
                }
            }
            Some(("accept".into(), Some(content.clone())))
        }
        _ => None,
    }
}

async fn elicitation(State(app): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    let b = JsonBody::lenient(&body, Value::Null);
    let rid = b["requestId"].as_str().unwrap_or("");
    let decision = b.get("decision").and_then(parse_elicitation_decision);
    let (false, Some((action, content))) = (rid.is_empty(), decision) else {
        return err(
            StatusCode::BAD_REQUEST,
            "requestId and a valid decision required",
        );
    };
    if !s.resolve_elicitation(rid, &action, content) {
        return err(StatusCode::NOT_FOUND, "no pending elicitation with that id");
    }
    ok(json!({"ok": true}))
}

async fn pending_prompts(State(app): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    let (asks, permissions, elicitations) = s.pending_prompts();
    ok(json!({
        "asks": asks, "permissions": permissions, "elicitations": elicitations,
        "plans": s.pending_plans(),
    }))
}

// ──────────────────────────────── mode / model ───────────────────────────────

const MODES: [&str; 6] = [
    "default",
    "acceptEdits",
    "auto",
    "dontAsk",
    "bypassPermissions",
    "plan",
];

async fn mode_post(State(app): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    let b = JsonBody::lenient(&body, Value::Null);
    let Some(mode) = b["mode"].as_str().filter(|m| MODES.contains(m)) else {
        return err(StatusCode::BAD_REQUEST, "invalid mode");
    };
    // A permission card's "switch to auto mode" names its request: answered
    // elsewhere meanwhile, the card's pick doesn't count.
    if let Some(id) = b["ifPending"].as_str()
        && !s.permission_is_pending(id)
    {
        return json(
            StatusCode::CONFLICT,
            json!({"ok": false, "mode": s.permission_mode(), "refused": {
                "requested": mode, "reason": "That request was already settled.",
            }}),
        );
    }
    // CC 2.1.314: answer with the mode actually in use (coercions
    // included), and 409 with the engine's reason when it refused the
    // switch. CC 2.1.352: a pick from the mode selector (`user_picked: true`).
    let Ok(result) = s.try_set_permission_mode_opts(mode, false, true).await else {
        return crate::body::thrown();
    };
    if let Some(refused) = result.refused {
        return json(
            StatusCode::CONFLICT,
            json!({"ok": false, "mode": result.mode, "refused": {
                "requested": refused.requested, "reason": refused.reason,
            }}),
        );
    }
    // SDK 0.3.332: the engine took the switch but landed in another mode.
    if let Some(sub) = result.substituted {
        return ok(json!({
            "ok": true,
            "mode": result.mode,
            "substituted": {"requested": sub.requested},
        }));
    }
    ok(json!({"ok": true, "mode": result.mode}))
}

///
/// `?resume=1` (the native app's restored tabs): a session that isn't live
/// answers with the mode a resume would start it in, as `create` picks it.
async fn mode_get(
    State(app): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let Some(s) = session(&app, &id) else {
        let active = cookie(&headers, "claudius.workspace");
        let mode = q.get("resume");
        return match mode.and_then(|_| resume_mode(&app, &id, active.as_deref())) {
            Some(mode) => ok(json!({"mode": mode})),
            None => not_found(),
        };
    };
    ok(json!({"mode": s.permission_mode()}))
}

/// The mode `POST /api/sessions {resume: id}` would start `id` in; `None`
/// without a transcript, or when its workspace can't be read. `active`: the
/// window's workspace.
fn resume_mode(app: &AppState, id: &str, active: Option<&str>) -> Option<String> {
    if !is_uuid(id) {
        return None;
    }
    let home = sessions_store::home_cwd(id);
    let (cwd, source) = match fork_worktrees::fork_home(id).ok()? {
        Some(fork) => fork,
        None => (home.clone()?, None),
    };
    if cwd.is_empty() {
        return None;
    }
    let mut restricted = false;
    let default = if trusted_cwd::is_customization_cwd(&cwd) {
        Some("bypassPermissions".to_owned())
    } else {
        let origin =
            workspace_start::workspace_of(&cwd, source.as_deref(), home.as_deref()).ok()?;
        let chat = Some((id, cwd.as_str()));
        let origin = origin.map(|w| workspace_start::one_of_folder(w, chat, &[active]));
        let origin = origin.as_ref();
        restricted = origin
            .and_then(|w| w.default_value("restrictedMode"))
            .is_some_and(|v| v == &json!(true));
        origin
            .and_then(|w| w.default_str("permissionMode"))
            .map(str::to_owned)
    };
    let mode = app
        .mgr
        .resume_permission_mode(id, &cwd, default)
        .unwrap_or_else(|| "default".into());
    // `Session::new`: a restricted session never starts in bypass.
    Some(if restricted && mode == "bypassPermissions" {
        "default".into()
    } else {
        mode
    })
}

/// `POST /:id/model` `{model?, source?}`. `body?.model ?? undefined` goes to
/// `setModel` as it came (U21c1a): `""` and a non-string (`5`, `true`, `[]`,
/// `{}`) are switches to that value, not a reset, and the reply hands it
/// back (`result.model ?? null`, JS number text). A body that isn't JSON is
/// Next's empty 500; one that isn't an object has no `model` (a reset).
/// CC 2.1.316: a chat-command switch to an id the engine won't recognize
/// answers with the warning too (`unrecognizedModelWarning`,
/// `unrecognizedModelWarningId`, after `ok` and `model`), so the tab that
/// typed `/model <id>` shows it whichever of the reply and the
/// `model_changed` broadcast lands first.
async fn model_post(State(app): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    let b = tri!(JsonBody::strict(&body));
    let model = b.get("model").filter(|m| !m.is_null()).cloned();
    let source = if b["source"] == "chat_command" {
        "chat_command"
    } else {
        "picker"
    };
    match s.set_model_value(model, source).await {
        Ok(switched) => {
            let mut out = json!({"ok": true, "model": switched.model});
            if let Some(w) = switched.warning {
                out["unrecognizedModelWarning"] = json!(w.text);
                out["unrecognizedModelWarningId"] = json!(w.id);
            }
            js_ok(&out)
        }
        Err(SetModelError::Refused { error, model }) => js_json(
            StatusCode::CONFLICT,
            &json!({"ok": false, "error": error, "model": model}),
        ),
        Err(SetModelError::Thrown(e)) => {
            tracing::error!(target: log::API, "[api/sessions/model] POST threw: {e}");
            crate::body::thrown()
        }
    }
}

/// `POST /:id/effort` `{level, ultracode?, sessionOnly?}`. Unlike `mode`,
/// the TS route doesn't guard its `req.json()` (a malformed body throws),
/// but `!body?.level` does let a `null` body through to the 400. Levels
/// outside the route's set are refused; the rest go to the CLI unchecked.
async fn effort_post(State(app): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    let b = tri!(JsonBody::strict(&body));
    let Some(level) = b
        .get("level")
        .and_then(Value::as_str)
        .filter(|l| claudius_core::effort::EFFORT_LEVELS.contains(l))
    else {
        return err(StatusCode::BAD_REQUEST, "invalid effort level");
    };
    // CC 2.1.284: keep ultracode on across the change. CC 2.1.257:
    // `sessionOnly` applies the level live without saving it.
    s.set_effort(level, b["ultracode"] == true, b["sessionOnly"] == true)
        .await;
    ok(json!({"ok": true, "level": level}))
}

/// The `{enabled}` toggle body of `fast` and `ultracode`: strict
/// `req.json()`, then anything but a boolean `body?.enabled` is a 400.
fn toggle_body(body: &[u8]) -> Result<bool, Rejection> {
    let b = JsonBody::strict(body)?;
    b.get("enabled")
        .and_then(Value::as_bool)
        .ok_or(Rejection::BadRequest(
            "invalid 'enabled' (boolean required)",
        ))
}

/// `POST /:id/fast` `{enabled}`.
async fn fast_post(State(app): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    let enabled = tri!(toggle_body(&body));
    s.set_fast(enabled).await;
    ok(json!({"ok": true, "enabled": enabled}))
}

/// `POST /:id/ultracode` `{enabled}`.
async fn ultracode_post(
    State(app): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    let enabled = tri!(toggle_body(&body));
    s.set_ultracode(enabled).await;
    ok(json!({"ok": true, "enabled": enabled}))
}

/// `POST /:id/clear-todos`: the user's Clear. Resumes a reaped session
/// from disk first, so the click doesn't 404 after the idle reap. (The TS
/// route's 503 guards a dev-HMR stale prototype, which has no counterpart.)
async fn clear_todos(State(app): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(s) = app.mgr.get_or_resume(&id).await else {
        return not_found();
    };
    s.clear_todos(TodosClearReason::Manual);
    ok(json!({"ok": true}))
}

/// `POST /:id/todos/:itemId` `{action}`: the user's per-item edit from the
/// banner or the rail (`complete` / `reopen` / `in_progress` / `delete`).
/// The body is checked before the session is looked up; a reaped session
/// is resumed. An empty or missing list, or an id not in it, is a 422 (the
/// list moved under the UI); any other failure a 500.
async fn todo_item(
    State(app): State<AppState>,
    Path((id, item_id)): Path<(String, String)>,
    body: Bytes,
) -> Response {
    if item_id.is_empty() {
        return err(StatusCode::BAD_REQUEST, "missing item id");
    }
    let b = tri!(JsonBody::or_bad_request(&body, "invalid JSON body"));
    let Some(action) = tri!(js_member(&b, "action"))
        .and_then(Value::as_str)
        .and_then(TodoItemAction::parse)
    else {
        return err(
            StatusCode::BAD_REQUEST,
            "action must be one of: complete, reopen, in_progress, delete",
        );
    };
    let Some(s) = app.mgr.get_or_resume(&id).await else {
        return not_found();
    };
    match s.update_todo_item(&item_id, action) {
        Ok(()) => ok(json!({"ok": true})),
        Err(e @ ("no active todo list" | "item not found")) => {
            err(StatusCode::UNPROCESSABLE_ENTITY, e)
        }
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

/// `GET /:id/agent`: the main-thread agent, `null` for the default one.
async fn agent_get(State(app): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    ok(json!({"agent": s.agent()}))
}

/// The `POST /:id/agent` body: `{agent: string | null}`. Unparseable JSON
/// is a 400; `const { agent } = body` throws on a `null` body (a bare 500)
/// but reads `undefined` off any other non-object.
fn agent_body(body: &[u8]) -> Result<Option<String>, Rejection> {
    let b = JsonBody::or_bad_request(body, "invalid JSON body")?;
    match js_member(&b, "agent")? {
        Some(Value::Null) => Ok(None),
        Some(Value::String(a)) => Ok(Some(a.clone())),
        Some(_) => Err(Rejection::BadRequest("agent must be a string or null")),
        None => Err(Rejection::BadRequest(
            "agent field is required (pass null to reset to default)",
        )),
    }
}

/// `POST /:id/agent` `{agent}`: switch (a name) or reset (`null`).
async fn agent_post(State(app): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    let agent = tri!(agent_body(&body));
    s.set_agent(agent.as_deref()).await;
    ok(json!({"ok": true, "agent": agent}))
}

/// `GET /:id/agents`: the agents the CLI loaded, `(await
/// query.supportedAgents())` = the initialize response's `agents`. Read raw
/// (not through `QueryHandle::supported_agents`, which defaults to `[]`) so
/// a response without the key answers `{}` as `{agents: undefined}` does.
/// No live query, a failed initialize or a `null` response is a 503.
async fn agents_get(State(app): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    let Some(h) = s.query_handle() else {
        return err(StatusCode::SERVICE_UNAVAILABLE, &s.no_query_error());
    };
    let message = match h.initialization_result().await {
        Ok(Value::Null) => "Cannot read properties of null (reading 'agents')".to_owned(),
        Ok(data) => {
            let mut out = Map::new();
            if let Some(a) = h.reloaded_agents().or_else(|| data.get("agents").cloned()) {
                out.insert("agents".into(), a);
            }
            return ok(Value::Object(out));
        }
        Err(e) => e.to_string(),
    };
    tracing::error!(target: log::API, "[api/sessions/agents] GET failed {message}");
    err(StatusCode::SERVICE_UNAVAILABLE, &message)
}

/// The list GET falls back to without a live CLI: Claude Code's own styles,
/// where `STATIC_OUTPUT_STYLES` (lib/shared/output-styles.ts) has others.
pub use claudius_core::output_styles::BUILT_IN as STATIC_OUTPUT_STYLES;

/// The GET body from the CLI's `initializationResult()`, or the fallback
/// when there's none (`None`: no CLI, or the call failed). The CLI's
/// `available_output_styles` is used only when it's a non-empty array (its
/// items pass through unchecked), and `output_style ?? "default"` keeps any
/// non-null value.
pub fn output_style_view(init: Option<&Value>) -> Value {
    let Some(data) = init else {
        return json!({"current": "default", "available": STATIC_OUTPUT_STYLES, "source": "fallback"});
    };
    let available = data
        .get("available_output_styles")
        .filter(|a| a.as_array().is_some_and(|a| !a.is_empty()))
        .cloned()
        .unwrap_or_else(|| json!(STATIC_OUTPUT_STYLES));
    let current = data
        .get("output_style")
        .filter(|c| !c.is_null())
        .cloned()
        .unwrap_or_else(|| json!("default"));
    // Saved in another spelling, it is marked in the list all the same.
    let names: Vec<String> = available.as_array().map_or(vec![], |a| {
        a.iter()
            .filter_map(|s| s.as_str().map(str::to_owned))
            .collect()
    });
    let spelled = current
        .as_str()
        .and_then(|c| claudius_core::output_styles::resolve(c, &names));
    let current = spelled.map_or(current, Value::String);
    json!({"current": current, "available": available, "source": "session"})
}

/// `GET /:id/output-style`: `{current, available, source}`.
async fn output_style_get(State(app): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    if let Some(h) = s.query_handle() {
        match h.initialization_result().await {
            // `data.output_style` on `null` throws, like a failed call.
            Ok(data) if !data.is_null() => return ok(output_style_view(Some(&data))),
            Ok(_) => {
                tracing::error!(target: log::API, "[api/sessions/output-style] GET failed TypeError: Cannot read properties of null (reading 'available_output_styles')")
            }
            Err(e) => {
                tracing::error!(target: log::API, "[api/sessions/output-style] GET failed {e}")
            }
        }
    }
    ok(output_style_view(None))
}

/// `PATCH /:id/output-style` `{outputStyle}`: a bad body reads as missing
/// (`.catch(() => null)`), but `body?.outputStyle?.trim()` on a non-string
/// value throws (`trim` isn't a function there), which Next answers with a
/// bare 500.
async fn output_style_patch(
    State(app): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    let b = JsonBody::lenient(&body, Value::Null);
    let name = match b.get("outputStyle") {
        None | Some(Value::Null) => "",
        Some(Value::String(n)) => claudius_agent::js::trim(n),
        Some(_) => return crate::body::thrown(),
    };
    if name.is_empty() {
        return err(StatusCode::BAD_REQUEST, "outputStyle is required");
    }
    let name = match s.find_output_style(name).await {
        Ok(name) => name,
        Err(why) => return json(StatusCode::BAD_REQUEST, json!({"ok": false, "error": why})),
    };
    match s.set_output_style(&name).await {
        Ok(n) => ok(json!({"ok": true, "outputStyle": n})),
        Err(e) => json(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"ok": false, "error": e}),
        ),
    }
}

async fn model_get(State(app): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    let Some(h) = s.query_handle() else {
        return err(StatusCode::SERVICE_UNAVAILABLE, &s.no_query_error());
    };
    // `await query.supportedModels()`: the initialize reply's `models`.
    let sdk = match h.initialization_result().await {
        Ok(init) => init.get("models").cloned(),
        Err(e) => {
            tracing::error!(target: log::API, "[api/sessions/model] GET failed: {e}");
            return err(StatusCode::SERVICE_UNAVAILABLE, &e.to_string());
        }
    };
    let policy = managed_settings::resolve_managed_model_policy(&s.cwd);
    let picker = crate::models::user_model_picker();
    match claudius_core::models::session_model_list(sdk, &policy, picker.as_ref()) {
        Ok(models) => js_ok(&json!({"models": models})),
        Err(e) => {
            tracing::error!(target: log::API, "[api/sessions/model] GET failed: TypeError: {e}");
            err(StatusCode::SERVICE_UNAVAILABLE, &e)
        }
    }
}

async fn commands(State(app): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    let Some(h) = s.query_handle() else {
        return err(StatusCode::SERVICE_UNAVAILABLE, &s.no_query_error());
    };
    match h.supported_commands().await {
        Ok(c) => ok(json!({"commands": c})),
        Err(e) => {
            tracing::error!(target: log::API, "[api/sessions/commands] GET failed: {e}");
            err(StatusCode::SERVICE_UNAVAILABLE, &e.to_string())
        }
    }
}

async fn context(
    State(app): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let Some(s) = app.mgr.get_or_resume(&id).await else {
        return not_found();
    };
    let summary = q.get("detail").map(String::as_str) == Some("summary");
    let data = match s.get_context_usage(summary).await {
        Ok(data) => data,
        Err(e) => return err(StatusCode::INTERNAL_SERVER_ERROR, &e),
    };
    if summary {
        return js_ok(&data);
    }
    // The full `/context` overlay fetch also gets the week's used skills
    // (`null` when unknown): `{ ...data, weeklyUsedSkills }`.
    let weekly = s.get_weekly_used_skills().await;
    js_ok(&claudius_core::usage_behaviors::with_weekly_used_skills(
        &data, weekly,
    ))
}

/// `GET /:id/usage-behaviors`: `{behaviors}` for the Cost overlay, `null`
/// (still a 200) when the CLI has none. Resumes a reaped session.
async fn usage_behaviors(State(app): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(s) = app.mgr.get_or_resume(&id).await else {
        return not_found();
    };
    js_ok(&json!({"behaviors": s.get_usage_behaviors().await}))
}

async fn denials(State(app): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    ok(json!({"denials": s.recent_denials()}))
}

async fn stop_task(State(app): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    let b = JsonBody::lenient(&body, json!({}));
    let Some(task) = b["taskId"].as_str().filter(|t| !t.is_empty()) else {
        return err(StatusCode::BAD_REQUEST, "taskId required");
    };
    match s.stop_task(task).await {
        Ok(()) => ok(json!({"ok": true})),
        Err(e) => err(StatusCode::SERVICE_UNAVAILABLE, &e),
    }
}

/// `POST /:id/background-task` (Ctrl+B): `{toolUseId?}` backgrounds that
/// blocking task, else every foreground one. Live sessions only (404); 503
/// without a query or when the CLI refuses.
async fn background_task(
    State(app): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    // `req.json().catch(() => ({}))`, then `body?.toolUseId` only if a string.
    let b = JsonBody::lenient(&body, json!({}));
    match s.background_tasks(b["toolUseId"].as_str()).await {
        Ok(backgrounded) => ok(json!({"ok": true, "backgrounded": backgrounded})),
        Err(e) => err(StatusCode::SERVICE_UNAVAILABLE, &e),
    }
}

/// `POST /:id/mcp-dynamic`: replace the live session's SDK-added MCP
/// servers with `{servers}`. `{}` removes them all, and file-configured
/// servers are left alone. 404 for an unknown session, 400 without a
/// `servers` object, 503 with the error (no query, or the CLI refused),
/// else 200 `{result}`: the CLI's add/remove/error report.
async fn mcp_dynamic(State(app): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    // `req.json().catch(() => ({}))`; `servers` must be an object, not null
    // or an array (a `null` body fails `!body`).
    let b = JsonBody::lenient(&body, json!({}));
    let Some(servers) = b.get("servers").filter(|v| v.is_object()) else {
        return err(StatusCode::BAD_REQUEST, "servers object required");
    };
    // The request goes out as `JSON.stringify` text (integer-like names
    // first, `1.0` as `1`), like the SDK's.
    let servers = servers.as_object().into_iter().flatten().map(|(k, v)| {
        (
            k.clone(),
            claudius_agent::McpServerConfig::External(v.clone()),
        )
    });
    match s.set_mcp_servers(servers).await {
        // `NextResponse.json` of the reply as `JSON.parse` read it.
        Ok(data) => (
            [(header::CONTENT_TYPE, "application/json")],
            claudius_agent::js::stringify_lone(&json!({"result": data})),
        )
            .into_response(),
        Err(e) => err(StatusCode::SERVICE_UNAVAILABLE, &e),
    }
}

/// `POST /:id/recap`: start a "where were we?" recap of a live session
/// (else 404). The body's `origin` (`"away"` unless it is `"manual"`) is
/// echoed on the `session_recap` event. The answer only accepts the
/// request: the recap, or why there is none, arrives over SSE.
async fn recap(State(app): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    // `try { body = await req.json() } catch {}`: no body or bad JSON is
    // `away`, and so is any `origin` other than the two names.
    let b = JsonBody::lenient(&body, Value::Null);
    let origin = match b["origin"].as_str() {
        Some("manual") => "manual",
        _ => "away",
    };
    tokio::spawn(async move { s.request_recap(origin).await });
    json(StatusCode::ACCEPTED, json!({"ok": true}))
}

/// `POST /:id/rewind`: `{userMessageId, dryRun?}` puts the live session's
/// edited files back as they were at that user message (the CLI's file
/// checkpoints), or with `dryRun: true` only reports what would change.
/// Validate body first (malformed JSON → 503 with V8's message; missing
/// non-empty string `userMessageId` → 400), then restart a dead session
/// (`restartIfDead`, CC 2.1.331: unknown → 404, failed/capped → 503); 503
/// [`Session::no_query_error`] without a query; 504 on timeout (`REWIND_ROUTE_TIMEOUT_MS`,
/// CC 2.1.332); else 200 `{result}`.
async fn rewind(State(app): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let failed = |message: String| {
        tracing::error!(target: log::API, "[api/sessions/rewind] POST failed {message}");
        err(StatusCode::SERVICE_UNAVAILABLE, &message)
    };
    // Validate before any restart below, so a malformed (or cross-origin)
    // POST can't spawn an SDK child just to be told 400.
    let b = match JsonBody::parse_or_message(&body) {
        Ok(b) => b,
        Err(message) => return failed(message),
    };
    let Some(user_message_id) = b["userMessageId"].as_str().filter(|m| !m.is_empty()) else {
        return err(StatusCode::BAD_REQUEST, "userMessageId required");
    };
    // CC 2.1.331 — restart a dead session first (as the input route does).
    let s = match app.mgr.restart_if_dead(&id, false).await {
        Ok(live) => live.session,
        Err(reason) => return dead_session(&reason),
    };
    // The query itself, not `Session::rewind_files`: TS reads `session.query`.
    let Some(h) = s.query_handle() else {
        return err(StatusCode::SERVICE_UNAVAILABLE, &s.no_query_error());
    };
    let dry_run = b["dryRun"] == Value::Bool(true);
    let timeout_ms = app
        .mgr
        .rewind_timeout_ms_override
        .lock()
        .unwrap()
        .unwrap_or(claudius_core::session_manager::REWIND_ROUTE_TIMEOUT_MS);
    match tokio::time::timeout(
        std::time::Duration::from_millis(timeout_ms),
        h.rewind_files(user_message_id, Some(dry_run)),
    )
    .await
    {
        Err(_) => err(
            StatusCode::GATEWAY_TIMEOUT,
            claudius_core::session_manager::rewind_timeout_message(dry_run),
        ),
        Ok(Ok(result)) => js_ok(&json!({"result": result})),
        Ok(Err(e)) => failed(e.to_string()),
    }
}

/// `POST /:id/bash` (`!` mode): `{command, sudoPassword?, uuid?}` runs the
/// command on the session's persistent shell (live sessions only → 404).
/// The model isn't invoked; the result reaches it with the next prompt.
/// `sudoPassword` is never logged.
async fn bash(State(app): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    let b = tri!(JsonBody::or_bad_request(&body, "invalid JSON body"));
    let command = b["command"].as_str().unwrap_or_default();
    if claudius_agent::js::trim(command).is_empty() {
        return err(StatusCode::BAD_REQUEST, "command required");
    }
    // A NUL would end the wrapper before its sentinel and hang the call.
    if command.contains('\0') {
        return err(StatusCode::BAD_REQUEST, "command contains NUL");
    }
    let sudo_password = b["sudoPassword"].as_str().filter(|p| !p.is_empty());
    // `body.uuid ?? randomUUID()`: any other JSON value is kept as is.
    let uuid = match &b["uuid"] {
        Value::Null => json!(uuid::Uuid::new_v4().to_string()),
        v => v.clone(),
    };
    match s.run_bash_command(command, sudo_password, uuid).await {
        Ok(run) => ok(json!({
            "ok": true,
            "uuid": run.uuid,
            "stdout": run.result.stdout,
            "stderr": run.result.stderr,
            "exitCode": run.result.exit_code,
            "truncated": run.result.truncated,
            "timedOut": run.result.timed_out,
        })),
        Err(_) => crate::body::thrown(),
    }
}

// ─────────────────────────────── goal / holder ───────────────────────────────

async fn goal(State(app): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    let b = JsonBody::lenient(&body, json!({}));
    let text = b["goal"].as_str().map(str::trim).unwrap_or("");
    let res = if text.is_empty() {
        s.clear_goal()
    } else {
        s.set_goal(text)
    };
    match res {
        Ok(g) => ok(json!({"ok": true, "goal": g})),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

async fn holder(State(app): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    let b = JsonBody::lenient(&body, Value::Null);
    let Some(tab) = b["tabId"].as_str().filter(|t| !t.is_empty()) else {
        return err(StatusCode::BAD_REQUEST, "tabId required");
    };
    s.claim_holder(tab);
    ok(json!({"ok": true, "holderId": tab}))
}

// ──────────────────────────────────── queue ──────────────────────────────────

async fn queue_delete(
    State(app): State<AppState>,
    Path((id, uuid)): Path<(String, String)>,
) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    // A query that fails throws in the TS too: not "there's no such message".
    let rows = match claudius_core::queue_db::read_queue(&s.cwd, &s.id) {
        Ok(rows) => rows,
        Err(e) => {
            tracing::error!(target: claudius_core::log::API, "[api/sessions/queue] {e:#}");
            return crate::body::thrown();
        }
    };
    let row = rows.into_iter().find(|r| r.uuid == uuid);
    let Some(row) = row else {
        return err(StatusCode::NOT_FOUND, "queued message not found");
    };
    match s.remove_queued(&uuid) {
        Ok(true) => {}
        Ok(false) => return err(StatusCode::NOT_FOUND, "queued message not found"),
        Err(e) => {
            tracing::error!(target: claudius_core::log::API, "[api/sessions/queue] {e:#}");
            return crate::body::thrown();
        }
    }
    let mut out = json!({"ok": true, "uuid": row.uuid, "text": row.text});
    if let Some(imgs) = row.images.filter(|i| !i.is_empty()) {
        out["images"] = json!(imgs);
    }
    if row.slash {
        out["slash"] = json!(true);
    }
    if row.from_suggestion {
        out["fromSuggestion"] = json!(true);
    }
    if row.from_goal {
        out["fromGoal"] = json!(true);
    }
    let kept = Unread(Some((s.cwd.clone(), s.id.clone(), out.clone())));
    let (mut head, body) = ok(out).into_parts();
    let Ok(text) = axum::body::to_bytes(body, usize::MAX).await else {
        return crate::body::thrown();
    };
    head.headers
        .insert(header::CONTENT_LENGTH, text.len().into());
    head.extensions.insert(crate::compress::AsItIs);
    let chunk = futures::stream::once(async move {
        kept.read();
        Ok::<_, std::convert::Infallible>(text)
    });
    Response::from_parts(head, Body::from_stream(chunk))
}

/// A message taken out of the queue whose text is only in the answer: Edit
/// puts it back in the composer. Dropped before the answer is read, as when
/// the connection is gone, it goes to the chat's draft, in front of what is
/// there (GF664; the TS loses it). Not back to the queue: a cancelled message
/// must not be sent.
struct Unread(Option<(String, String, Value)>);

impl Unread {
    fn read(mut self) {
        self.0 = None;
    }
}

impl Drop for Unread {
    fn drop(&mut self) {
        let Some((cwd, id, row)) = self.0.take() else {
            return;
        };
        let save = move || {
            if let Err(e) = sessions_db::put_back_in_draft(&cwd, &id, &row) {
                tracing::warn!(target: log::API, "[api/sessions/queue] a message nobody received: {e:#}");
            }
        };
        match tokio::runtime::Handle::try_current() {
            Ok(rt) => drop(rt.spawn_blocking(save)),
            Err(_) => save(),
        }
    }
}

async fn queue_move(
    State(app): State<AppState>,
    Path((id, uuid)): Path<(String, String)>,
    body: Bytes,
) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    let b = JsonBody::lenient(&body, Value::Null);
    let up = match b["direction"].as_str() {
        Some("up") => true,
        Some("down") => false,
        _ => {
            return err(
                StatusCode::BAD_REQUEST,
                "body.direction must be 'up' or 'down'",
            );
        }
    };
    if s.move_queued(&uuid, up).unwrap_or(false) {
        ok(json!({"ok": true, "moved": true}))
    } else {
        ok(json!({"ok": false, "moved": false}))
    }
}

async fn queue_send_now(
    State(app): State<AppState>,
    Path((id, uuid)): Path<(String, String)>,
) -> Response {
    // CC 2.1.311 — a session whose CLI died between turns would pop the row
    // and drop it while we answered `ok`. Restart it first (or join a rebuild
    // already under way); the rebuilt session drains the persisted queue on
    // start, so a row it already sent reads as "already on its way".
    let s = match app.mgr.for_send(&id, true).await {
        Ok(live) => live,
        Err(reason) => return dead_session(&reason),
    };
    // `sendQueuedNow` throws on a database error or images it can't send.
    let Ok(dispatched) = s.send_queued_now(&json!(uuid), false) else {
        return crate::body::thrown();
    };
    ok(json!({"ok": true, "dispatched": dispatched}))
}

async fn queue_send_all(State(app): State<AppState>, Path(id): Path<String>) -> Response {
    // CC 2.1.311, as `queue_send_now` above.
    let s = match app.mgr.for_send(&id, true).await {
        Ok(live) => live,
        Err(reason) => return dead_session(&reason),
    };
    let Ok(dispatched) = s.send_all_queued() else {
        return crate::body::thrown();
    };
    js_ok(&json!({"ok": true, "dispatched": dispatched}))
}

// ─────────────────────── per-session disk-backed state ───────────────────────

/// `resolveCwd` shared by prompt-draft / goal-messages / suggested-messages /
/// prompt-color / notification-prefs: the live session's cwd, else the
/// on-disk session index — so these still work for a session that was
/// reaped but exists on disk.
pub(crate) fn resolve_cwd(app: &AppState, id: &str) -> Option<String> {
    if let Some(s) = session(app, id) {
        return Some(s.cwd.clone());
    }
    sessions_store::home_cwd(id)
}

async fn prompt_draft_get(State(app): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(cwd) = resolve_cwd(&app, &id) else {
        return not_found();
    };
    // Empty shape (no `updatedAt`) so the client can seed blindly.
    match sessions_db::read_prompt_draft(&cwd, &id) {
        Ok(draft) => ok(draft.unwrap_or_else(|| json!({"text": "", "images": []}))),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

async fn prompt_draft_put(
    State(app): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    const MAX_TEXT: usize = 200_000;
    const MAX_IMAGES: usize = 16;
    let Some(cwd) = resolve_cwd(&app, &id) else {
        return not_found();
    };
    let b = JsonBody::lenient(&body, json!({}));
    let text = tri!(js_member(&b, "text"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let text = js_truncate(text, MAX_TEXT);
    let images: Vec<Value> = b["images"]
        .as_array()
        .map(|a| a.iter().take(MAX_IMAGES).cloned().collect())
        .unwrap_or_default();
    if !sessions_db::may_replace_prompt_draft(&cwd, &id) {
        return err(StatusCode::CONFLICT, claudius_core::unread::REFUSED);
    }
    match sessions_db::set_prompt_draft(&cwd, &id, &text, &Value::Array(images)) {
        Ok(()) => ok(json!({"ok": true})),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

async fn prompt_draft_delete(State(app): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(cwd) = resolve_cwd(&app, &id) else {
        return not_found();
    };
    if sessions_db::may_replace_prompt_draft(&cwd, &id) {
        // A draft still there would be a sent message come back; the TS says
        // it worked (GF969).
        if let Err(e) = sessions_db::try_clear_prompt_draft(&cwd, &id) {
            return err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string());
        }
    }
    ok(json!({"ok": true}))
}

fn tagged_uuids(app: &AppState, id: &str, goal: bool) -> Response {
    let uuids = resolve_cwd(app, id)
        .map(|cwd| sessions_db::list_tagged_message_uuids(&cwd, goal, id))
        .unwrap_or_default();
    ok(json!({"uuids": uuids}))
}

async fn goal_messages(State(app): State<AppState>, Path(id): Path<String>) -> Response {
    tagged_uuids(&app, &id, true)
}

async fn suggested_messages(State(app): State<AppState>, Path(id): Path<String>) -> Response {
    tagged_uuids(&app, &id, false)
}

/// `PROMPT_COLORS` names (`lib/shared/prompt-colors.ts`).
const PROMPT_COLOR_NAMES: [&str; 8] = [
    "red", "orange", "yellow", "green", "cyan", "blue", "purple", "pink",
];

async fn prompt_color_get(State(app): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(cwd) = resolve_cwd(&app, &id) else {
        return not_found();
    };
    let state = sessions_db::get_session_state(&cwd, &id);
    let color = state
        .get("promptColor")
        .and_then(Value::as_str)
        .filter(|c| PROMPT_COLOR_NAMES.contains(c));
    ok(json!({"sessionId": id, "color": color}))
}

async fn prompt_color_post(
    State(app): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let b = JsonBody::lenient(&body, json!({}));
    let Some(cwd) = resolve_cwd(&app, &id) else {
        return not_found();
    };
    // `null` clears; a string must be a palette name; anything else (incl.
    // a missing key) is rejected. `body.color` throws on a `null` body.
    let color = match tri!(js_member(&b, "color")) {
        Some(Value::Null) => Value::Null,
        Some(Value::String(c)) if PROMPT_COLOR_NAMES.contains(&c.as_str()) => {
            Value::String(c.clone())
        }
        _ => return err(StatusCode::BAD_REQUEST, "invalid color"),
    };
    let mut patch = Map::new();
    patch.insert("promptColor".into(), color.clone());
    if let Err(e) = sessions_db::merge_session_state(&cwd, &id, patch) {
        return err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string());
    }
    ok(json!({"sessionId": id, "color": color}))
}

/// `ADVISOR_PICKABLE_VALUES` minus `null` (`lib/shared/advisor.ts`).
const ADVISOR_MODELS: [&str; 4] = [
    "claude-opus-5-5",
    "claude-opus-4-8",
    "claude-sonnet-5",
    "claude-fable-5",
];

async fn advisor_get(State(app): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    // From the date the advisor turns off, the answer also says whether this
    // session still has it (`available`).
    let available = claudius_core::advisor::answer(s.advisor_off_at());
    let answer = |model: Option<String>| {
        let mut body = json!({"model": model});
        if let Some(a) = available {
            body["available"] = json!(a);
        }
        ok(body)
    };
    if available == Some(false) {
        return answer(None);
    }
    if let Some(cached) = s.advisor_model().filter(|m| !m.is_empty()) {
        return answer(Some(cached));
    }
    // Cache miss → the canonical settings.json; parse error / missing → null.
    let on_disk = settings::read_settings(settings::Scope::User, &s.cwd)
        .ok()
        .and_then(|d| {
            d.get("advisorModel")
                .and_then(Value::as_str)
                .map(str::to_owned)
        });
    answer(on_disk)
}

async fn advisor_post(
    State(app): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    let b = tri!(JsonBody::strict(&body));
    // `normalizeAdvisorChoice`: unknown strings (and a missing key) → null.
    let choice = b
        .get("model")
        .and_then(Value::as_str)
        .filter(|m| ADVISOR_MODELS.contains(m))
        .map(str::to_owned);
    settings::persist_advisor_to_user_settings(&s.cwd, choice.as_deref());
    s.set_advisor_model(choice.clone()).await;
    ok(json!({"ok": true, "model": choice}))
}

// ───────────────────────────── dev-only test routes ─────────────────────────────
// Ports of `app/api/sessions/[id]/dev-*`. Each starts with the `crate::dev`
// gate, like the TS `NODE_ENV === "production"` check.

/// `dev-broadcast`: push an arbitrary event through `Session::broadcast` (the
/// same funnel as live events: stamp, buffer, snapshot capture, fan out).
async fn dev_broadcast(
    State(app): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    tri!(dev_only(app.dev_routes, DevRefusal::NotFound));
    // `(await req.json().catch(() => ({}))).event`: no `?.`, so `null` throws.
    let b = JsonBody::lenient(&body, json!({}));
    let event = tri!(js_member(&b, "event"));
    let Some(event) = event.filter(|e| js_truthy(Some(e))) else {
        return err(StatusCode::BAD_REQUEST, "event required");
    };
    let Some(s) = session(&app, &id) else {
        return err(StatusCode::NOT_FOUND, "session not bound");
    };
    s.broadcast(event.clone());
    ok(json!({"ok": true, "sessionCwd": s.cwd, "sessionId": s.id}))
}

/// `dev-reap`: evict the in-memory session the way the idle reaper does, so
/// the next subscriber resumes it from disk.
async fn dev_reap(State(app): State<AppState>, Path(id): Path<String>) -> Response {
    tri!(dev_only(app.dev_routes, DevRefusal::NotFound));
    let existed = app.mgr.get(&id).is_some();
    if existed {
        app.mgr.remove(&id).await;
    }
    ok(json!({"ok": true, "reaped": existed}))
}

/// `dev-inject-denial`: seed the Recent Denials ring.
async fn dev_inject_denial(
    State(app): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    tri!(dev_only(app.dev_routes, DevRefusal::Forbidden));
    let Some(s) = session(&app, &id) else {
        return not_found();
    };
    // `body.toolName` / `body.reasonType` without `?.`: a `null` body throws.
    let b = JsonBody::lenient(&body, json!({}));
    let tool = tri!(js_member(&b, "toolName"))
        .and_then(Value::as_str)
        .unwrap_or("Bash");
    let reason = tri!(js_member(&b, "reasonType"))
        .and_then(Value::as_str)
        .unwrap_or("auto_deny");
    s.inject_denial_for_testing(tool, reason);
    ok(json!({"ok": true}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elicitation_decisions() {
        assert_eq!(
            parse_elicitation_decision(&json!({"action":"cancel"})),
            Some(("cancel".into(), None))
        );
        assert!(
            parse_elicitation_decision(&json!({"action":"accept","content":{"__proto__":"x"}}))
                .is_none()
        );
        assert!(
            parse_elicitation_decision(&json!({"action":"accept","content":{"a":{"nested":1}}}))
                .is_none()
        );
        assert_eq!(
            parse_elicitation_decision(&json!({"action":"accept"})),
            Some(("accept".into(), None))
        );
        assert!(parse_elicitation_decision(&json!({"action":"nope"})).is_none());
    }

    #[test]
    fn merge_prefers_request() {
        let body = json!({"model":"a","maxTurns":null})
            .as_object()
            .unwrap()
            .clone();
        let defs = json!({"model":"b","maxTurns":3,"permissionMode":"auto"})
            .as_object()
            .unwrap()
            .clone();
        let m = create_options::merge_defaults(&body, &defs);
        assert_eq!(m["model"], "a");
        assert_eq!(m["maxTurns"], 3);
        assert_eq!(m["permissionMode"], "auto");
    }

    /// `GET /:id/output-style`'s shape rules, from the TS route.
    #[test]
    fn output_style_view_follows_the_route() {
        let fallback =
            json!({"current": "default", "available": STATIC_OUTPUT_STYLES, "source": "fallback"});
        assert_eq!(output_style_view(None), fallback);
        let session = |current: Value, available: Value| json!({"current": current, "available": available, "source": "session"});
        let statics = json!(STATIC_OUTPUT_STYLES);
        for (init, want) in [
            (
                json!({"output_style": "concise", "available_output_styles": ["default", "mine"]}),
                session(json!("Concise"), json!(["default", "mine"])),
            ),
            // Missing, empty or non-array lists fall back to the static one.
            (json!({}), session(json!("default"), statics.clone())),
            (
                json!({"available_output_styles": []}),
                session(json!("default"), statics.clone()),
            ),
            (
                json!({"available_output_styles": "default"}),
                session(json!("default"), statics.clone()),
            ),
            (
                json!({"available_output_styles": {"0": "x"}}),
                session(json!("default"), statics.clone()),
            ),
            // Items aren't checked.
            (
                json!({"available_output_styles": [1, null]}),
                session(json!("default"), json!([1, null])),
            ),
            // `?? "default"` only replaces null/undefined.
            (
                json!({"output_style": null}),
                session(json!("default"), statics.clone()),
            ),
            (
                json!({"output_style": ""}),
                session(json!(""), statics.clone()),
            ),
            (
                json!({"output_style": 7}),
                session(json!(7), statics.clone()),
            ),
            // A non-object result reads every field as undefined.
            (json!([1]), session(json!("default"), statics.clone())),
            (json!("x"), session(json!("default"), statics.clone())),
        ] {
            assert_eq!(output_style_view(Some(&init)), want, "{init}");
        }
    }
}
