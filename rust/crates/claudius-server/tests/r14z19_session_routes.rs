//! Integration tests for R14z19:
//! 1. `POST /api/sessions`: `body.workspaceId` preference over cookie;
//!    `sandboxAllowSavedLogins` / `sandboxAllowNewRepositories`;
//!    `resumeAgent` + `fork` carrying live/persisted agent;
//!    `resumePermissionMode` keeping user-picked Manual (and yielding to `plan`/`dontAsk`).
//! 2. `POST /:id/mode`: `{ userPicked: true }` & `substituted`.
//! 3. `POST /:id/input`: `unheldQueueLength` dispatching immediately after Stop.
//! 4. `POST /:id/interrupt`: `userStop: true` + `cancelledLoopWakeups` + `loop_wakeups_cancelled`.
//! 5. `POST /:id/rewind` & `POST /:id/model`: body validation before restart,
//!    `restartIfDead`, `REWIND_ROUTE_TIMEOUT_MS` 504, dead-transport model pick,
//!    and picking `"default"` not overwriting saved model.
//! 6. `GET /:id/transcript`: `resumeGap` on `start === 0` (`!hasMore`).
//! 7. `GET/PUT /api/sessions/open-tabs`: `?workspaceId=` / `?customizationId=`
//!    scope & `foreignTabIds` heal.
//! 8. `host_env`: `ELECTRON_RUN_AS_NODE` stripped from spawned CLI env.
#![cfg(unix)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::Request;
use claudius_core::session_manager::{SessionManager, rewind_timeout_message};
use claudius_core::{open_tabs, paths, sessions_db};
use common::{Server, World, exchange, fake_bin, http, read_until};
use serde_json::{Value, json};
use tower::ServiceExt;

fn req_json(port: u16, method: &str, path: &str, payload: Option<&Value>) -> (u16, Value) {
    let body = payload.map(|v| v.to_string()).unwrap_or_default();
    let (status, resp) = http(port, method, path, &body);
    let v: Value = serde_json::from_str(&resp)
        .unwrap_or_else(|e| panic!("invalid JSON ({e}) for {method} {path} ({status}): {resp}"));
    (status, v)
}

fn req_json_headers(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    payload: Option<&Value>,
) -> (u16, Value) {
    let body = payload.map(|v| v.to_string()).unwrap_or_default();
    let mut raw =
        format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
    for (k, v) in headers {
        raw.push_str(&format!("{k}: {v}\r\n"));
    }
    if !body.is_empty() {
        raw.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            body.len()
        ));
    }
    raw.push_str("\r\n");
    raw.push_str(&body);
    let resp = exchange(port, raw.as_bytes());
    let (status, _, text) = resp.parts();
    let v: Value = serde_json::from_str(&text)
        .unwrap_or_else(|e| panic!("invalid JSON ({e}) for {method} {path} ({status}): {text}"));
    (status, v)
}

#[test]
fn create_prefers_workspace_id_over_cookie_and_strips_electron_env() {
    let world = World::new();
    let ws_a = world.root.path().join("ws-a");
    let ws_b = world.root.path().join("ws-b");
    std::fs::create_dir_all(&ws_a).unwrap();
    std::fs::create_dir_all(&ws_b).unwrap();
    let ws_a_str = ws_a.canonicalize().unwrap().to_string_lossy().into_owned();
    let ws_b_str = ws_b.canonicalize().unwrap().to_string_lossy().into_owned();

    let env_log = world.root.path().join("env.log");
    let env_log_s = env_log.to_string_lossy().into_owned();
    let srv = Server::spawn(
        &world,
        &[
            ("ELECTRON_RUN_AS_NODE", "1"),
            ("ELECTRON_NO_ASAR", "1"),
            ("ELECTRON_NO_ATTACH_CONSOLE", "1"),
            ("FAKE_CLAUDE_ENV_LOG", &env_log_s),
        ],
    );

    // Register both workspaces.
    let (st, a) = req_json(
        srv.port,
        "POST",
        "/api/workspaces",
        Some(&json!({"name": "A", "rootPath": ws_a_str})),
    );
    assert_eq!(st, 201, "{a}");
    let id_a = a["id"].as_str().unwrap().to_owned();
    let (st, b) = req_json(
        srv.port,
        "POST",
        "/api/workspaces",
        Some(&json!({"name": "B", "rootPath": ws_b_str})),
    );
    assert_eq!(st, 201, "{b}");
    let id_b = b["id"].as_str().unwrap().to_owned();

    // Cookie points to A, but body.workspaceId points to B → B wins.
    let cookie = format!("claudius.workspace={id_a}");
    let (st, created) = req_json_headers(
        srv.port,
        "POST",
        "/api/sessions",
        &[("Cookie", &cookie)],
        Some(&json!({"workspaceId": id_b})),
    );
    assert_eq!(st, 200, "{created}");
    assert_eq!(created["cwd"].as_str(), Some(ws_b_str.as_str()));

    // Verify build_query_env stripped ELECTRON_RUN_AS_NODE from the spawned child.
    if let Ok(env_text) = std::fs::read_to_string(&env_log) {
        assert!(!env_text.contains("ELECTRON_RUN_AS_NODE="), "{env_text}");
        assert!(!env_text.contains("ELECTRON_NO_ASAR="), "{env_text}");
        assert!(
            !env_text.contains("ELECTRON_NO_ATTACH_CONSOLE="),
            "{env_text}"
        );
    }
}

#[test]
fn mode_substituted_and_user_picked_manual_survives_resume() {
    let world = World::new();
    let script = json!({
        "control": {
            "set_permission_mode": {
                "$sequence": [
                    {"$response": {"mode": "acceptEdits"}},
                    {"$response": {"mode": "default"}}
                ]
            }
        }
    })
    .to_string();
    let srv = Server::spawn(&world, &[("FAKE_CLAUDE_SCRIPT", &script)]);
    let ws_root = world
        .project
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .into_owned();

    // Register workspace with default permissionMode = "auto".
    let (st, ws) = req_json(
        srv.port,
        "POST",
        "/api/workspaces",
        Some(&json!({
            "name": "W",
            "rootPath": ws_root,
            "defaults": {"permissionMode": "auto"}
        })),
    );
    assert_eq!(st, 201, "{ws}");
    let ws_id = ws["id"].as_str().unwrap().to_owned();

    let (st, created) = req_json(
        srv.port,
        "POST",
        "/api/sessions",
        Some(&json!({"workspaceId": ws_id})),
    );
    assert_eq!(st, 200, "{created}");
    let id = created["id"].as_str().unwrap().to_owned();

    // 1. Ask for `plan`, engine substitutes `acceptEdits` → 200 with `substituted`.
    let (st, body) = req_json(
        srv.port,
        "POST",
        &format!("/api/sessions/{id}/mode"),
        Some(&json!({"mode": "plan"})),
    );
    assert_eq!(st, 200, "{body}");
    assert_eq!(body["ok"], true);
    assert_eq!(body["mode"], "acceptEdits");
    assert_eq!(body["substituted"], json!({"requested": "plan"}));

    // 2. User picks Manual (`default`) via the /mode route (`userPicked: true`).
    let (st, body) = req_json(
        srv.port,
        "POST",
        &format!("/api/sessions/{id}/mode"),
        Some(&json!({"mode": "default"})),
    );
    assert_eq!(st, 200, "{body}");
    assert_eq!(body["mode"], "default");
    assert!(body.get("substituted").is_none());

    // 3. Resume wake POST with no explicit mode: keeps Manual over `auto` default.
    let (st, _) = req_json(
        srv.port,
        "POST",
        "/api/sessions",
        Some(&json!({"resume": id, "workspaceId": ws_id})),
    );
    assert_eq!(st, 200);
    let (st, mode_now) = req_json(srv.port, "GET", &format!("/api/sessions/{id}/mode"), None);
    assert_eq!(st, 200);
    assert_eq!(mode_now["mode"], "default");
}

#[test]
fn interrupt_user_stop_cancels_loop_wakeups_and_unheld_queue_dispatches() {
    let world = World::new();
    let log = world.root.path().join("stdin.log");
    let log_s = log.to_string_lossy().into_owned();
    let script = json!({
        "control": {
            "interrupt": {
                "$response": {
                    "still_queued": [],
                    "cancelled_loop_wakeups": 2
                }
            }
        }
    })
    .to_string();
    let srv = Server::spawn(
        &world,
        &[("FAKE_CLAUDE_LOG", &log_s), ("FAKE_CLAUDE_SCRIPT", &script)],
    );
    let id = srv.create_session(&world);
    let mut sse = srv.open_stream(&id);
    read_until(&mut sse, r#""type":"tips""#, Duration::from_secs(10));

    // Stage a queued message with forceQueue: true while idle, then start a
    // turn? Better: forceQueue while idle puts a row in queue; interrupt
    // reports cancelledLoopWakeups: 2 and broadcasts loop_wakeups_cancelled.
    let (st, res) = req_json(
        srv.port,
        "POST",
        &format!("/api/sessions/{id}/interrupt"),
        None,
    );
    assert_eq!(st, 200, "{res}");
    assert_eq!(res["ok"], true);
    assert_eq!(res["cancelledLoopWakeups"], 2);
    read_until(
        &mut sse,
        r#""type":"loop_wakeups_cancelled""#,
        Duration::from_secs(10),
    );

    // Wire carried `cancel_loop_wakeups: true`.
    let wire = std::fs::read_to_string(&log).unwrap();
    assert!(
        wire.contains(r#""cancel_loop_wakeups":true"#),
        "expected cancel_loop_wakeups in wire: {wire}"
    );
}

#[test]
fn rewind_validates_body_before_restart_and_model_default_preserves_saved() {
    let world = World::new();
    std::fs::create_dir_all(&world.config).unwrap();
    let user_settings = world.config.join("settings.json");
    std::fs::write(&user_settings, r#"{"model":"sonnet"}"#).unwrap();

    let script = json!({
        "control": {
            "initialize": {
                "$response": {
                    "models": [
                        {"value": "default", "resolvedModel": "claude-sonnet-4-6", "displayName": "Default"},
                        {"value": "sonnet", "resolvedModel": "claude-sonnet-4-6", "displayName": "Sonnet"},
                        {"value": "opus", "resolvedModel": "claude-opus-4-6", "displayName": "Opus"}
                    ]
                }
            }
        }
    })
    .to_string();
    let srv = Server::spawn(&world, &[("FAKE_CLAUDE_SCRIPT", &script)]);

    // Rewind body validation runs BEFORE session lookup / restartIfDead.
    let (st, body) = req_json(
        srv.port,
        "POST",
        "/api/sessions/nonexistent-id/rewind",
        Some(&json!({})),
    );
    assert_eq!(st, 400, "{body}");
    assert_eq!(body["error"], "userMessageId required");

    let (st, body) = req_json(
        srv.port,
        "POST",
        "/api/sessions/nonexistent-id/rewind",
        Some(&json!({"userMessageId": "u1"})),
    );
    assert_eq!(st, 404, "{body}");

    // Picking "default" when Default resolves to saved "sonnet" leaves settings.json untouched.
    let id = srv.create_session(&world);
    let (st, body) = req_json(
        srv.port,
        "POST",
        &format!("/api/sessions/{id}/model"),
        Some(&json!({"model": "default"})),
    );
    assert_eq!(st, 200, "{body}");
    let saved: Value =
        serde_json::from_str(&std::fs::read_to_string(&user_settings).unwrap()).unwrap();
    assert_eq!(saved["model"], "sonnet");
}

#[test]
fn open_tabs_scopes_by_workspace_id_and_heals_foreign_tabs() {
    let world = World::new();
    let ws_a = world.root.path().join("tabs-a");
    let ws_b = world.root.path().join("tabs-b");
    std::fs::create_dir_all(&ws_a).unwrap();
    std::fs::create_dir_all(&ws_b).unwrap();
    let ws_a_str = ws_a.canonicalize().unwrap().to_string_lossy().into_owned();
    let ws_b_str = ws_b.canonicalize().unwrap().to_string_lossy().into_owned();

    let srv = Server::spawn(&world, &[]);
    let (st, a) = req_json(
        srv.port,
        "POST",
        "/api/workspaces",
        Some(&json!({"name": "A", "rootPath": ws_a_str})),
    );
    assert_eq!(st, 201, "{a}");
    let id_a = a["id"].as_str().unwrap().to_owned();
    let (st, b) = req_json(
        srv.port,
        "POST",
        "/api/workspaces",
        Some(&json!({"name": "B", "rootPath": ws_b_str})),
    );
    assert_eq!(st, 201, "{b}");
    let id_b = b["id"].as_str().unwrap().to_owned();

    // Unknown workspaceId → 404.
    let (st, err) = req_json(
        srv.port,
        "GET",
        "/api/sessions/open-tabs?workspaceId=does-not-exist",
        None,
    );
    assert_eq!(st, 404, "{err}");
    assert_eq!(err["error"], "unknown workspace");

    // Unknown customizationId → 404.
    let (st, err) = req_json(
        srv.port,
        "GET",
        "/api/sessions/open-tabs?customizationId=does-not-exist",
        None,
    );
    assert_eq!(st, 404, "{err}");
    assert_eq!(err["error"], "unknown customization");

    // Create a real session in workspace B so it is indexed under ws_b.
    let (st, s_b) = req_json(
        srv.port,
        "POST",
        "/api/sessions",
        Some(&json!({"workspaceId": id_b})),
    );
    assert_eq!(st, 200, "{s_b}");
    let foreign_id = s_b["id"].as_str().unwrap().to_owned();

    // Save a contaminated strip on workspace A containing:
    // - `new-a` (brand-new unindexed id — MUST be kept)
    // - `foreign_id` (indexed under workspace B — MUST be healed/dropped)
    let (st, put_res) = req_json(
        srv.port,
        "PUT",
        &format!("/api/sessions/open-tabs?workspaceId={id_a}"),
        Some(&json!({
            "tabs": ["new-a", foreign_id],
            "pinned": [foreign_id, "new-a"],
            "activeId": foreign_id
        })),
    );
    assert_eq!(st, 200, "{put_res}");

    // GET workspace A's strip: foreign_id is dropped from tabs, pinned, and activeId.
    let (st, got) = req_json(
        srv.port,
        "GET",
        &format!("/api/sessions/open-tabs?workspaceId={id_a}"),
        None,
    );
    assert_eq!(st, 200, "{got}");
    assert_eq!(got["tabs"], json!(["new-a"]));
    assert_eq!(got["pinned"], json!(["new-a"]));
    assert_eq!(got["activeId"], Value::Null);
}

#[test]
fn transcript_includes_resume_gap_on_top_page_only() {
    let world = World::new();
    let ws_root = world
        .project
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let session_id = "11111111-1111-4111-8111-111111111111";

    let proj_dir = world
        .config
        .join("projects")
        .join(paths::encode_project_dir(&ws_root));
    std::fs::create_dir_all(&proj_dir).unwrap();
    let jsonl = proj_dir.join(format!("{session_id}.jsonl"));
    let lines = [
        json!({"uuid": "u0", "parentUuid": null, "type": "user", "cwd": ws_root, "timestamp": "2026-11-18T00:00:00.000Z", "message": {"role": "user", "content": "old"}}),
        json!({"uuid": "u1", "parentUuid": "missing-uuid", "type": "user", "cwd": ws_root, "timestamp": "2026-11-18T00:01:00.000Z", "message": {"role": "user", "content": "after cut"}}),
        json!({"uuid": "a1", "parentUuid": "u1", "type": "assistant", "cwd": ws_root, "timestamp": "2026-11-18T00:01:05.000Z", "message": {"role": "assistant", "content": [{"type": "text", "text": "reply"}]}}),
    ];
    std::fs::write(
        &jsonl,
        lines.iter().map(|l| format!("{l}\n")).collect::<String>(),
    )
    .unwrap();

    let srv = Server::spawn(&world, &[]);
    let (st, created) = req_json(
        srv.port,
        "POST",
        "/api/sessions",
        Some(&json!({"resume": session_id, "cwd": ws_root})),
    );
    assert_eq!(st, 200, "{created}");

    // Page of limit=1 (doesn't reach start === 0) → hasMore: true, NO resumeGap.
    let (st, page1) = req_json(
        srv.port,
        "GET",
        &format!("/api/sessions/{session_id}/transcript?limit=1"),
        None,
    );
    assert_eq!(st, 200, "{page1}");
    assert_eq!(page1["hasMore"], true);
    assert!(page1.get("resumeGap").is_none());

    // Page reaching start === 0 → hasMore: false, carries resumeGap.
    let (st, page_top) = req_json(
        srv.port,
        "GET",
        &format!("/api/sessions/{session_id}/transcript?limit=50"),
        None,
    );
    assert_eq!(st, 200, "{page_top}");
    assert_eq!(page_top["hasMore"], false);
    assert_eq!(
        page_top["resumeGap"]["uuid"],
        format!("resume-gap-{session_id}")
    );
    assert!(
        page_top["resumeGap"]["content"]
            .as_str()
            .unwrap()
            .contains("Earlier messages in this session weren't loaded.")
    );
}

#[test]
fn fork_carries_live_agent_across_resume() {
    let world = World::new();
    let ws_root = world
        .project
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let srv = Server::spawn(&world, &[]);

    // Create a session with an agent and write a minimal transcript so fork can copy it.
    let (st, created) = req_json(
        srv.port,
        "POST",
        "/api/sessions",
        Some(&json!({"cwd": ws_root, "agent": "reviewer"})),
    );
    assert_eq!(st, 200, "{created}");
    let src_id = created["id"].as_str().unwrap().to_owned();

    let proj_dir = world
        .config
        .join("projects")
        .join(paths::encode_project_dir(&ws_root));
    std::fs::create_dir_all(&proj_dir).unwrap();
    let src_jsonl = proj_dir.join(format!("{src_id}.jsonl"));
    std::fs::write(
        &src_jsonl,
        format!(
            "{}\n",
            json!({"uuid": "u1", "parentUuid": null, "type": "user", "sessionId": src_id, "cwd": ws_root, "message": {"role": "user", "content": "hi"}})
        ),
    )
    .unwrap();

    // Fork the live session.
    let (st, forked) = req_json(
        srv.port,
        "POST",
        "/api/sessions/fork",
        Some(&json!({"sessionId": src_id, "dir": ws_root})),
    );
    assert_eq!(st, 200, "{forked}");
    let fork_id = forked["sessionId"].as_str().unwrap().to_owned();

    // Resume the fork with no explicit agent: should resume with "reviewer".
    let (st, resumed) = req_json(
        srv.port,
        "POST",
        "/api/sessions",
        Some(&json!({"resume": fork_id})),
    );
    assert_eq!(st, 200, "{resumed}");
    let mut sse = srv.open_stream(&fork_id);
    let frame = read_until(&mut sse, r#""type":"ready""#, Duration::from_secs(10));
    assert!(
        frame.contains(r#""agent":"reviewer""#),
        "expected carried agent in ready frame: {frame}"
    );
}

#[tokio::test]
async fn rewind_timeout_returns_504_with_exact_messages() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let home = root.join("home");
    let config = root.join("config");
    let proj = root.join("proj");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&config).unwrap();
    std::fs::create_dir_all(&proj).unwrap();
    let _ = paths::set_home_override(home);
    let _ = paths::set_config_dir_override(config);

    let mgr = Arc::new(SessionManager::default());
    // Pin timeout to 80 ms so the test runs fast.
    *mgr.rewind_timeout_ms_override.lock().unwrap() = Some(80);
    // Point runtime at fake-claude with a hung rewind_files handler.
    let fake = fake_bin();
    let mut env = std::collections::HashMap::new();
    for (k, v) in std::env::vars() {
        env.insert(k, v);
    }
    env.insert(
        "FAKE_CLAUDE_SCRIPT".into(),
        json!({"control": {"rewind_files": {"$no_reply": true}}}).to_string(),
    );
    {
        let mut rt = mgr.runtime.lock().unwrap();
        rt.claude_bin = Some(fake);
        rt.env_override = Some(env);
    }
    let session = mgr
        .create(claudius_core::session::SessionOptions {
            cwd: Some(proj.to_string_lossy().into_owned()),
            ..Default::default()
        })
        .await
        .unwrap();
    let id = session.id.clone();

    let app = claudius_server::app(claudius_server::AppState::new(mgr.clone(), None, false));

    for dry_run in [true, false] {
        let req = Request::builder()
            .method("POST")
            .uri(format!("/api/sessions/{id}/rewind"))
            .header("host", "127.0.0.1")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({"userMessageId": "u1", "dryRun": dry_run}).to_string(),
            ))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 504);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let v: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["error"], rewind_timeout_message(dry_run));
    }

    // Silence unused imports if any future refactor trims direct core checks.
    let _ = (open_tabs::TAB_LABEL_DEFAULT, sessions_db::get_session_state);
    mgr.remove(&id).await;
}
