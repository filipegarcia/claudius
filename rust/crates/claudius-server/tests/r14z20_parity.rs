//! HTTP integration tests for R14z20 parity against the real `claudius` binary:
//! - `GET /api/doctor`: `configFilesChecks()`, `config-dir-tilde` (and suppression
//!   when an account profile is active), skipping unreadable rule files, and
//!   `macosDoctorChecks()` on macOS.
//! - `GET /api/fs/list`: `truncated` flag + NFC/NFD matching.
//! - `GET/POST /api/schedule`: `JobsFileShapeError` JSON 500 + preservation +
//!   boot retry once fixed.
//! - `GET /api/models`: SDK `modelPicker` `{options, replaceBuiltInOptions}` shape.
#![cfg(unix)]

mod common;

use std::os::unix::fs::PermissionsExt;

use common::{Server, World, http};
use serde_json::{Value, json};

fn get_json(port: u16, path: &str) -> (u16, Value) {
    let (status, body) = http(port, "GET", path, "");
    let v: Value = serde_json::from_str(&body)
        .unwrap_or_else(|e| panic!("invalid JSON ({e}) for {path} (status {status}): {body}"));
    (status, v)
}

fn post_json(port: u16, path: &str, payload: &Value) -> (u16, Value) {
    let (status, body) = http(port, "POST", path, &payload.to_string());
    let v: Value = serde_json::from_str(&body)
        .unwrap_or_else(|e| panic!("invalid JSON ({e}) for {path} (status {status}): {body}"));
    (status, v)
}

#[test]
fn doctor_wires_config_files_tilde_and_skips_unreadable_rules() {
    let world = World::new();
    let claude_dir = world.home.join(".claude");
    std::fs::create_dir_all(&claude_dir).unwrap();
    // Invalid keybindings.json -> config-files warn row.
    std::fs::write(claude_dir.join("keybindings.json"), "{broken").unwrap();

    // Workspace with a large readable rule and an unreadable (chmod 000) rule.
    let ws_root = world.root.path().join("proj");
    let rules_dir = ws_root.join(".claude/rules");
    std::fs::create_dir_all(&rules_dir).unwrap();
    let big = (0..310)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(rules_dir.join("big.md"), &big).unwrap();
    let bad_rule = rules_dir.join("unreadable.md");
    std::fs::write(&bad_rule, "secret\n").unwrap();
    std::fs::set_permissions(&bad_rule, std::fs::Permissions::from_mode(0o000)).unwrap();

    let claudius_dir = claude_dir.join(".claudius");
    std::fs::create_dir_all(&claudius_dir).unwrap();
    std::fs::write(
        claudius_dir.join("workspaces.json"),
        json!({
            "version": 1,
            "workspaces": [{
                "id": "wks_r14z20",
                "name": "Proj",
                "rootPath": ws_root.to_str().unwrap()
            }]
        })
        .to_string(),
    )
    .unwrap();

    let server = Server::spawn(
        &world,
        &[
            ("CLAUDE_CONFIG_DIR", "~/.claude-work"),
            ("CLAUDIUS_SKIP_MACOS_DOCTOR", "1"),
        ],
    );

    let (status, body) = get_json(server.port, "/api/doctor");
    // Restore permissions before asserting so TempDir cleanup always succeeds.
    let _ = std::fs::set_permissions(&bad_rule, std::fs::Permissions::from_mode(0o644));
    assert_eq!(status, 200, "{body}");

    let checks = body["checks"].as_array().unwrap();
    let find = |id: &str| checks.iter().find(|c| c["id"].as_str() == Some(id));

    // 1. config-dir-tilde warning present with suggested expanded path.
    let tilde = find("config-dir-tilde").expect("config-dir-tilde check missing");
    assert_eq!(tilde["status"], "warn");
    assert!(
        tilde["detail"]
            .as_str()
            .unwrap()
            .contains(&format!("{}/.claude-work", world.home.display())),
        "{tilde}"
    );

    // 2. configFilesChecks wired: keybindings.json error reported under category "config-files".
    let kb = find("config-file:keybindings:user:keybindings.json")
        .expect("config-file:keybindings:user:keybindings.json check missing");
    assert_eq!(kb["status"], "warn");
    assert_eq!(kb["category"], "config-files");

    // 3. Unreadable rule skipped without 500, while readable 310-line rule still triggers size warn.
    let size = find("claude-md-size:wks_r14z20").expect("claude-md-size check missing");
    assert_eq!(size["status"], "warn");
}

#[test]
fn fs_list_reports_truncated_and_matches_nfc_to_nfd() {
    let world = World::new();
    let ws = world.root.path().join("ws");
    std::fs::create_dir_all(ws.join("a/b/c/d/e/f/g")).unwrap();
    // NFD filename on disk; query with NFC "caf\u{00e9}".
    std::fs::write(ws.join("cafe\u{0301}.md"), "hello").unwrap();

    let claudius_dir = world.home.join(".claude/.claudius");
    std::fs::create_dir_all(&claudius_dir).unwrap();
    std::fs::write(
        claudius_dir.join("workspaces.json"),
        json!({
            "version": 1,
            "workspaces": [{
                "id": "wks_fs",
                "name": "WS",
                "rootPath": ws.to_str().unwrap()
            }]
        })
        .to_string(),
    )
    .unwrap();

    let server = Server::spawn(&world, &[]);
    let cwd_param = ws.to_str().unwrap();
    let (status, body) = get_json(
        server.port,
        &format!("/api/fs/list?cwd={cwd_param}&q=caf%C3%A9"),
    );
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["truncated"], true, "{body}");
    let entries = body["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1, "{body}");
    assert!(
        entries[0]["relPath"].as_str().unwrap().ends_with(".md"),
        "{body}"
    );
}

#[test]
fn schedule_preserves_unreadable_jobs_json_and_retries_boot_once_fixed() {
    let world = World::new();
    let sched_dir = world.home.join(".claude/claudius/schedule");
    std::fs::create_dir_all(&sched_dir).unwrap();
    let jobs_file = sched_dir.join("jobs.json");
    std::fs::write(&jobs_file, r#"{"not_jobs": 123}"#).unwrap();

    let server = Server::spawn_with_scheduler(&world, &[]);

    // GET /api/schedule -> 500 JSON with JobsFileShapeError message.
    let (status, body) = get_json(server.port, "/api/schedule");
    assert_eq!(status, 500, "{body}");
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .contains("Nothing was saved; fix or move the file."),
        "{body}"
    );

    // POST /api/schedule -> 500 JSON and leaves jobs.json untouched.
    let (status, post_body) = post_json(
        server.port,
        "/api/schedule",
        &json!({
            "name": "Should Not Overwrite",
            "cron": "0 * * * *",
            "prompt": "hi"
        }),
    );
    assert_eq!(status, 500, "{post_body}");
    assert_eq!(
        std::fs::read_to_string(&jobs_file).unwrap(),
        r#"{"not_jobs": 123}"#
    );

    // Fix jobs.json -> GET /api/schedule succeeds without server restart.
    std::fs::write(&jobs_file, r#"{"jobs":[]}"#).unwrap();
    let (status, ok_body) = get_json(server.port, "/api/schedule");
    assert_eq!(status, 200, "{ok_body}");
    assert_eq!(ok_body["jobs"], json!([]));
}

#[test]
fn models_endpoint_honors_sdk_model_picker_shape() {
    let world = World::new();
    let claude_dir = world.home.join(".claude");
    std::fs::create_dir_all(&claude_dir).unwrap();
    std::fs::write(
        claude_dir.join("settings.json"),
        json!({
            "modelPicker": {
                "options": [
                    { "model": "opusplan", "label": "Opus Plan", "description": "Plan with Opus" }
                ],
                "replaceBuiltInOptions": true
            }
        })
        .to_string(),
    )
    .unwrap();

    let server = Server::spawn(&world, &[]);
    let (status, body) = get_json(server.port, "/api/models");
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["source"], "fallback");
    let models = body["models"].as_array().unwrap();
    assert_eq!(models.len(), 2, "{body}");
    assert_eq!(models[0]["value"], "default");
    assert_eq!(models[1]["value"], "opusplan");
    assert_eq!(models[1]["displayName"], "Opus Plan");
    assert_eq!(models[1]["description"], "Plan with Opus");
}
