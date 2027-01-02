//! `GET`/`POST /api/workspaces/:id/move-sessions`: port of
//! `app/api/workspaces/[id]/move-sessions/route.ts` (G09), over
//! [`claudius_core::workspace_relocate`] and the workspace store.
//!
//! * `GET` previews the "move sessions to the new root?" prompt:
//!   `{rootPath, count, busy, sharedWith}`: the sessions recorded under the
//!   root that history shows (any failure counts 0), how many live sessions
//!   there are not idle,
//!   and the names of the other workspaces with the same root (`===` on the
//!   stored values; a `null` store entry after the match throws).
//! * `POST {to}` re-roots the workspace and carries its sessions along. In
//!   order: 404 for an unknown id; 400 `invalid body` (malformed, or a
//!   `null` body), `missing target root` (`to` not a string), the
//!   `assertAbsoluteUserPath` message, `rootPath does not exist` (`stat`
//!   fails, through symlinks), `rootPath not a directory`; the unchanged
//!   workspace with nothing moved when `to` (resolved) is the root already;
//!   409 while a live session in the root isn't idle; otherwise every live
//!   session there is ended, the sessions move (a throw is 500 `Moving
//!   sessions failed: …`) and the root is updated:
//!   `{workspace, moved, skipped, failed, dataError?}`.
//!
//! Bodies are read as `JSON.parse` reads them ([`js_string::parse`], lone
//! surrogates kept) and answers written as `JSON.stringify` writes them.
//! What the TS lets throw (an unreadable store, a store write) is Next's
//! empty 500.

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use claudius_agent::folder;
use claudius_core::safe_path::assert_absolute_user_path;
use claudius_core::session_manager::Hold;
use claudius_core::workspace_relocate as reloc;
use claudius_core::workspaces as store;
use claudius_core::{db, fork_worktrees, in_use, js_string, log, workspace_carry};
use serde_json::{Map, Value, json};

use crate::AppState;
use crate::body::{JsonBody, thrown};

pub fn router() -> Router<AppState> {
    Router::new().route(
        "/api/workspaces/{id}/move-sessions",
        get(preview).post(move_sessions),
    )
}

fn json_text(status: StatusCode, body: &Value) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/json")],
        js_string::stringify(body),
    )
        .into_response()
}

fn error(status: StatusCode, msg: &str) -> Response {
    json_text(status, &json!({ "error": msg }))
}

/// What the TS let throw: Next's empty 500.
fn failed(e: impl std::fmt::Display) -> Response {
    tracing::error!(target: log::API, "[api/workspaces/[id]/move-sessions] {e:#}");
    thrown()
}

/// JS `a === b` on store values (`None` is `undefined`): two parsed
/// objects or arrays are never the same one.
fn strict_eq(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (None, None) | (Some(Value::Null), Some(Value::Null)) => true,
        (Some(Value::Bool(x)), Some(Value::Bool(y))) => x == y,
        (Some(Value::Number(x)), Some(Value::Number(y))) => x.as_f64() == y.as_f64(),
        (Some(Value::String(x)), Some(Value::String(y))) => x == y,
        _ => false,
    }
}

/// `w.key` on a store entry: `undefined` for a primitive or an array, a
/// `TypeError` for `null`.
fn member<'a>(w: &'a Value, key: &str) -> Result<Option<&'a Value>, String> {
    match w {
        Value::Null => Err(format!(
            "TypeError: Cannot read properties of null (reading '{key}')"
        )),
        Value::Object(m) => Ok(m.get(key)),
        _ => Ok(None),
    }
}

/// `getWorkspace(id)`, or the response that ends the request.
fn workspace(id: &str) -> Result<Value, Box<Response>> {
    match store::get_raw(id) {
        Ok(Some(ws)) => Ok(ws),
        Ok(None) => Err(Box::new(error(StatusCode::NOT_FOUND, "not found"))),
        Err(e) => Err(Box::new(failed(e))),
    }
}

/// The live sessions bound to the root (`sessionsByCwd`; a non-string root
/// matches none), and those of `forks`, which the TS leaves running while
/// their transcripts move (GF511).
fn live_in(
    app: &AppState,
    root: Option<&Value>,
    forks: &[String],
) -> Vec<std::sync::Arc<claudius_core::session::Session>> {
    let Some(Value::String(r)) = root else {
        return vec![];
    };
    let mut live = app.mgr.sessions_by_cwd(r);
    for s in forks.iter().filter_map(|id| app.mgr.get(id)) {
        if !live.iter().any(|l| l.id == s.id) {
            live.push(s);
        }
    }
    live
}

/// The worktree forks made from the root.
async fn forks_of(root: Option<&Value>) -> Result<Vec<String>, String> {
    let Some(Value::String(root)) = root.cloned() else {
        return Ok(vec![]);
    };
    match tokio::task::spawn_blocking(move || fork_worktrees::forks_of(&root)).await {
        Ok(Ok(ids)) => Ok(ids),
        Ok(Err(e)) => Err(e.message),
        Err(e) => Err(e.to_string()),
    }
}

/// Holds every chat in `root` and its `forks`; `None` when one is working.
async fn hold_all(app: &AppState, root: &str, forks: &[String]) -> Option<Vec<Hold>> {
    let mut holds = Vec::new();
    for id in forks {
        holds.push(app.mgr.hold(id).await.ok()?);
    }
    // Again until none is left: another chat may open during the waits.
    loop {
        let ids = app.mgr.ids_in_cwd(root);
        if ids.is_empty() {
            return Some(holds);
        }
        for id in ids {
            holds.push(app.mgr.hold(&id).await.ok()?);
        }
    }
}

async fn preview(State(app): State<AppState>, Path(id): Path<String>) -> Response {
    let ws = match workspace(&id) {
        Ok(ws) => ws,
        Err(res) => return *res,
    };
    let root = ws.get("rootPath");
    // `listWorkspaceSessionIds(ws.rootPath).catch(() => [])`: a non-string
    // root throws in `encodeProjectDir`.
    //
    // `null` is "can't tell": both pages ask then, where a 0 would leave the
    // chats behind without a word (GF1023).
    let count: Option<usize> = match root {
        Some(Value::String(r)) => {
            let r = r.clone();
            // CC 2.1.309: count what history shows, so the prompt matches
            // `/api/sessions/all` (an untitled DB-only row only while its
            // session is live).
            let mgr = app.mgr.clone();
            let live = move |id: &str| mgr.get(id).is_some();
            tokio::task::spawn_blocking(move || {
                match reloc::list_workspace_session_ids(&r, Some(&live)) {
                    Ok(ids) if !ids.is_empty() => Some(ids.len()),
                    // What a move that was stopped left here (GF741).
                    Ok(_) if db::readable(&r) => Some(reloc::half_moved(&r).len()),
                    // An empty root.
                    Err(reloc::Thrown::PathInjection(_)) => Some(0),
                    Ok(_) | Err(_) => None,
                }
            })
            .await
            .ok()
            .flatten()
        }
        _ => Some(0),
    };
    let forks = forks_of(root).await.unwrap_or_default();
    let busy = live_in(&app, root, &forks)
        .iter()
        .filter(|s| in_use::is_working(s))
        .count();
    let all = match store::list_raw() {
        Ok(all) => all,
        Err(e) => return failed(e),
    };
    let ws_id = json!(id);
    let mut shared_with = Vec::new();
    for w in &all {
        let other_id = match member(w, "id") {
            Ok(v) => v,
            Err(e) => return failed(e),
        };
        if strict_eq(other_id, Some(&ws_id)) {
            continue;
        }
        if strict_eq(w.get("rootPath"), root) {
            // `undefined` in an array prints as `null`.
            shared_with.push(w.get("name").cloned().unwrap_or(Value::Null));
        }
    }
    let mut out = Map::new();
    if let Some(r) = root {
        out.insert("rootPath".into(), r.clone());
    }
    out.insert("count".into(), json!(count));
    out.insert("busy".into(), json!(busy));
    out.insert("sharedWith".into(), Value::Array(shared_with));
    json_text(StatusCode::OK, &Value::Object(out))
}

async fn move_sessions(
    State(app): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let ws = match workspace(&id) {
        Ok(ws) => ws,
        Err(res) => return *res,
    };
    // `try { body = await req.json(); … } catch → 400 "invalid body"`: a
    // malformed body, and `body.to` on a `null` one.
    let to = match js_string::parse(&JsonBody::text(&body)) {
        Err(_) | Ok(Value::Null) => return error(StatusCode::BAD_REQUEST, "invalid body"),
        Ok(Value::Object(b)) => match b.get("to") {
            Some(Value::String(to)) => to.clone(),
            _ => return error(StatusCode::BAD_REQUEST, "missing target root"),
        },
        Ok(_) => return error(StatusCode::BAD_REQUEST, "missing target root"),
    };
    let to = match assert_absolute_user_path(&to) {
        Ok(to) => to,
        Err(msg) => return error(StatusCode::BAD_REQUEST, msg),
    };
    let folder = js_string::lossy(&to).into_owned().into();
    match folder::ask_async(folder, folder::ANSWER).await {
        Ok(m) if m.is_dir() => {}
        Ok(_) => return error(StatusCode::BAD_REQUEST, "rootPath not a directory"),
        Err(_) => return error(StatusCode::BAD_REQUEST, "rootPath does not exist"),
    }
    let root = ws.get("rootPath");
    let to_value = Value::String(to.clone());
    if strict_eq(Some(&to_value), root) {
        return json_text(
            StatusCode::OK,
            &json!({"workspace": ws, "moved": 0, "skipped": 0, "failed": []}),
        );
    }

    let _job = crate::finish::job();
    // A live CLI appends to its transcript by path: a chat that's working
    // (or waiting on a prompt) blocks the move; idle ones are ended.
    let forks = match forks_of(root).await {
        Ok(forks) => forks,
        Err(e) => {
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("Moving sessions failed: {e}"),
            );
        }
    };
    let live = live_in(&app, root, &forks);
    let working = |n: usize| {
        let (verb, them) = if n == 1 {
            ("chat is", "it")
        } else {
            ("chats are", "them")
        };
        error(
            StatusCode::CONFLICT,
            &format!(
                "{n} {verb} still working in this workspace. Wait for {them} to finish (or stop {them}), then save again."
            ),
        )
    };
    let n = live.iter().filter(|s| in_use::is_working(s)).count();
    if n > 0 {
        return working(n);
    }
    // Another Claudius's chats are its own to end (GF422).
    if let Some(Value::String(r)) = root {
        let (r, me, forks) = (r.clone(), app.mgr.lock_identity(), forks.clone());
        let other = move || {
            let fork = || forks.iter().find_map(|id| in_use::chat(id, &me));
            in_use::folder(&r, &me).or_else(fork)
        };
        match tokio::task::spawn_blocking(other).await {
            Ok(None) => {}
            Ok(Some(other)) => {
                return error(
                    StatusCode::CONFLICT,
                    &other.refusal("this workspace can't move"),
                );
            }
            Err(e) => return failed(e),
        }
    }
    // Ended together, then held until the workspace points at the new
    // folder: a tab that reconnects meanwhile resumes its chat there.
    let n = live.iter().filter(|s| !app.mgr.close_if_idle(s)).count();
    if n > 0 {
        return working(n);
    }
    let holds = match root {
        Some(Value::String(r)) => hold_all(&app, r, &forks).await,
        _ => Some(vec![]),
    };
    // Their tabs connect again, and wait for the holds' end.
    live.iter().for_each(|s| s.close_streams());
    let Some(_holds) = holds else {
        return working(1);
    };

    // `encodeProjectDir(fromRoot)` on a non-string root throws.
    let moved = match root {
        Some(Value::String(from)) => {
            let (from, old, new) = (from.clone(), from.clone(), to.clone());
            // The new folder is saved in the same blocking call: nothing the
            // server does to this request comes between the two (GF1112).
            tokio::task::spawn_blocking(move || {
                let note = cut_off::note(&id, &from, &to);
                let mut result = reloc::relocate_workspace_sessions(&from, &to)?;
                workspace_carry::carry(&id, &from, &to, &mut result);
                let updated = store::update_raw(&id, &json!({ "rootPath": to }));
                if let Some(note) = note {
                    let _ = std::fs::remove_file(note);
                }
                Ok((result, updated))
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r.map_err(|e: reloc::Thrown| e.message().to_owned()))
            .map(|r| (r, old, new))
        }
        Some(Value::Null) => Err("Cannot read properties of null (reading 'replace')".into()),
        None => Err("Cannot read properties of undefined (reading 'replace')".into()),
        Some(_) => Err("absPath.replace is not a function".into()),
    };
    let (result, updated) = match moved {
        Ok(((mut result, updated), old, new)) => {
            if let Err(why) = fork_worktrees::repair(&old, &new).await {
                result.note(format!("git worktrees: {why}"));
            }
            (result, updated)
        }
        Err(msg) => {
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("Moving sessions failed: {msg}"),
            );
        }
    };
    let updated = match updated {
        Ok(Some(w)) => w,
        Ok(None) => return error(StatusCode::NOT_FOUND, "not found"),
        Err(e) => return failed(e),
    };
    let mut out = Map::new();
    out.insert("workspace".into(), updated);
    out.extend(result.to_json());
    json_text(StatusCode::OK, &Value::Object(out))
}

/// Completes the moves a quit, a crash or a power cut stopped half way, in
/// the background: the same request again, which brings over what is left.
/// One that can't run now (a chat is working, the folder isn't there) is
/// tried at the next start.
pub fn finish_cut_off(app: AppState) {
    tokio::spawn(async move {
        let found = tokio::task::spawn_blocking(cut_off::found).await;
        for (note, id, to) in found.unwrap_or_default() {
            let body = Bytes::from(json!({ "to": to }).to_string());
            let res = move_sessions(State(app.clone()), Path(id.clone()), body).await;
            let status = res.status();
            tracing::info!("the move of workspace {id} to {to}, cut off before, again: {status}");
            if matches!(status, StatusCode::OK | StatusCode::NOT_FOUND) {
                let _ = tokio::fs::remove_file(note).await;
            }
        }
    });
}

/// The moves under way, one file each. Native to the Rust server: the TS
/// neither writes nor reads them.
mod cut_off {
    use std::path::PathBuf;

    use claudius_core::{paths, scheduler, workspaces};
    use serde_json::{Value, json};

    fn dir() -> PathBuf {
        paths::claudius_root().join("workspace-moves")
    }

    /// Writes the move down; removed once it is through.
    pub fn note(id: &str, from: &str, to: &str) -> Option<PathBuf> {
        let file = dir().join(format!("{}.json", uuid::Uuid::new_v4()));
        let text = json!({"id": id, "from": from, "to": to, "pid": std::process::id()});
        let written =
            std::fs::create_dir_all(dir()).and_then(|()| std::fs::write(&file, text.to_string()));
        match written {
            Ok(()) => Some(file),
            Err(e) => {
                tracing::warn!("a workspace move isn't written down: {e}");
                None
            }
        }
    }

    /// The moves whose process is gone and whose workspace still has its old
    /// folder: the file, the workspace and the new folder. Other files of
    /// processes that are gone are removed.
    pub fn found() -> Vec<(PathBuf, String, String)> {
        let Ok(files) = std::fs::read_dir(dir()) else {
            return vec![];
        };
        let mut found = Vec::new();
        for file in files.flatten().map(|f| f.path()) {
            let Ok(text) = std::fs::read(&file) else {
                continue;
            };
            let v: Value = serde_json::from_slice(&text).unwrap_or_default();
            if v["pid"].as_f64().is_some_and(scheduler::pid_alive) {
                continue;
            }
            let (Some(id), Some(to)) = (v["id"].as_str(), v["to"].as_str()) else {
                let _ = std::fs::remove_file(&file);
                continue;
            };
            match workspaces::get_raw(id) {
                Ok(Some(ws)) if ws["rootPath"] == v["from"] => {
                    found.push((file, id.to_owned(), to.to_owned()));
                }
                Ok(_) => {
                    let _ = std::fs::remove_file(&file);
                }
                Err(_) => {}
            }
        }
        found
    }
}
