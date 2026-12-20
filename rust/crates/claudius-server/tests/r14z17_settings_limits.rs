//! HTTP integration tests for R14z17:
//! 1. Per-file settings lock across concurrent route saves.
//! 2. BOM-prefixed and empty/whitespace-only settings files read as valid.
//! 3. `settingsSaveFailure` on `PUT /api/settings/full`,
//!    `POST`/`DELETE /api/settings/auto-mode`, and `POST /api/settings/skill-overrides`.
//! 4. `POST /api/settings/permissions` `invalid patch` 400 + `permission-rule-lint`
//!    400 (including CC 2.1.352 MCP parameter rules).
//! 5. `PUT /api/limits` JSON 500 `Couldn't save limits: …`.
#![cfg(unix)]

mod common;

use common::{Server, World, http};
use serde_json::{Value, json};

fn req_json(port: u16, method: &str, path: &str, payload: Option<&Value>) -> (u16, Value) {
    let body = payload.map(|v| v.to_string()).unwrap_or_default();
    let (status, resp) = http(port, method, path, &body);
    let v: Value = serde_json::from_str(&resp)
        .unwrap_or_else(|e| panic!("invalid JSON ({e}) for {method} {path} ({status}): {resp}"));
    (status, v)
}

#[test]
fn settings_save_failure_on_full_auto_mode_and_skill_overrides() {
    let world = World::new();
    let srv = Server::spawn(&world, &[]);
    let user_file = world.home.join(".claude/settings.json");
    let project_file = world.project.join(".claude/settings.json");
    std::fs::create_dir_all(user_file.parent().unwrap()).unwrap();
    std::fs::create_dir_all(project_file.parent().unwrap()).unwrap();

    const BROKEN: &str = r#"{ "model": "opus", "#;
    std::fs::write(&user_file, BROKEN).unwrap();
    std::fs::write(&project_file, BROKEN).unwrap();

    // PUT /api/settings/full (patch) → 422 naming the user file, untouched.
    let (st, body) = req_json(
        srv.port,
        "PUT",
        "/api/settings/full",
        Some(&json!({
            "scope": "user",
            "patch": { "set": { "theme": "light" }, "unset": [] }
        })),
    );
    assert_eq!(st, 422);
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .contains(&format!("Not saved: {} doesn't load", user_file.display())),
        "unexpected error: {body}"
    );
    assert_eq!(std::fs::read_to_string(&user_file).unwrap(), BROKEN);

    // POST /api/settings/auto-mode → 422 naming the user file, untouched.
    let (st, body) = req_json(
        srv.port,
        "POST",
        "/api/settings/auto-mode",
        Some(&json!({ "patch": { "allow": ["safe"] } })),
    );
    assert_eq!(st, 422);
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .contains(&format!("Not saved: {} doesn't load", user_file.display())),
        "unexpected error: {body}"
    );
    assert_eq!(std::fs::read_to_string(&user_file).unwrap(), BROKEN);

    // DELETE /api/settings/auto-mode → 422 naming the user file, untouched.
    let (st, body) = req_json(srv.port, "DELETE", "/api/settings/auto-mode", None);
    assert_eq!(st, 422);
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .contains(&format!("Not saved: {} doesn't load", user_file.display())),
        "unexpected error: {body}"
    );
    assert_eq!(std::fs::read_to_string(&user_file).unwrap(), BROKEN);

    // POST /api/settings/skill-overrides → 422 naming the project file, untouched.
    let (st, body) = req_json(
        srv.port,
        "POST",
        "/api/settings/skill-overrides",
        Some(&json!({ "name": "pdf", "value": "off" })),
    );
    assert_eq!(st, 422);
    assert!(
        body["error"].as_str().unwrap().contains(&format!(
            "Not saved: {} doesn't load",
            project_file.display()
        )),
        "unexpected error: {body}"
    );
    assert_eq!(std::fs::read_to_string(&project_file).unwrap(), BROKEN);
}

#[test]
fn bom_and_empty_settings_files_load_and_save_cleanly() {
    let world = World::new();
    let srv = Server::spawn(&world, &[]);
    let user_file = world.home.join(".claude/settings.json");
    let project_file = world.project.join(".claude/settings.json");
    std::fs::create_dir_all(user_file.parent().unwrap()).unwrap();
    std::fs::create_dir_all(project_file.parent().unwrap()).unwrap();

    // Empty user settings + BOM-prefixed project settings.
    std::fs::write(&user_file, "   \n").unwrap();
    std::fs::write(&project_file, "\u{feff}{\"theme\":\"dark\"}\n").unwrap();

    let (st, body) = req_json(srv.port, "GET", "/api/settings/full", None);
    assert_eq!(st, 200);
    let scopes = body["scopes"].as_array().unwrap();
    assert_eq!(scopes[0]["settings"], json!({}));
    assert_eq!(scopes[1]["settings"], json!({ "theme": "dark" }));

    // Saving a patch to the empty user file succeeds instead of 422.
    let (st, body) = req_json(
        srv.port,
        "PUT",
        "/api/settings/full",
        Some(&json!({
            "scope": "user",
            "patch": { "set": { "model": "opus" }, "unset": [] }
        })),
    );
    assert_eq!(st, 200, "body={body}");
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&user_file).unwrap()).unwrap();
    assert_eq!(saved, json!({ "model": "opus" }));
}

#[test]
fn permissions_validates_patch_types_and_refuses_invalid_rules() {
    let world = World::new();
    let srv = Server::spawn(&world, &[]);
    let project_file = world.project.join(".claude/settings.json");

    // Non-string-list patches → 400 invalid patch.
    for bad_patch in [
        json!({ "allow": null }),
        json!({ "ask": "Bash" }),
        json!({ "deny": ["Bash", 42] }),
    ] {
        let (st, body) = req_json(
            srv.port,
            "POST",
            "/api/settings/permissions",
            Some(&json!({ "scope": "project", "patch": bad_patch })),
        );
        assert_eq!(st, 400, "patch={bad_patch} body={body}");
        assert_eq!(body["error"], "invalid patch");
    }

    // Refused ruleDelta.add → 400 naming rule & reason, nothing written.
    let (st, body) = req_json(
        srv.port,
        "POST",
        "/api/settings/permissions",
        Some(&json!({
            "scope": "project",
            "ruleDelta": { "kind": "deny", "add": ["rm -rf"] }
        })),
    );
    assert_eq!(st, 400);
    assert_eq!(
        body["error"],
        r#""rm -rf" would be skipped at the next start: Tool names must start with uppercase. Use "Rm -rf""#
    );
    assert!(!project_file.exists());

    // Refused patch rule → 400.
    let (st, body) = req_json(
        srv.port,
        "POST",
        "/api/settings/permissions",
        Some(&json!({
            "scope": "project",
            "patch": { "allow": ["Bash(ls)", "*"] }
        })),
    );
    assert_eq!(st, 400);
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .starts_with(r#""*" would be skipped at the next start: Wildcard tool name"#),
        "body={body}"
    );

    // CC 2.1.352: MCP parameter rule allowed in deny and ask, refused in allow.
    let (st, body) = req_json(
        srv.port,
        "POST",
        "/api/settings/permissions",
        Some(&json!({
            "scope": "project",
            "ruleDelta": { "kind": "allow", "add": ["mcp__github__create_pull_request(repo:acme*)"] }
        })),
    );
    assert_eq!(st, 400, "body={body}");
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .contains("Parentheses in an MCP rule work only in deny and ask rules on one tool"),
        "body={body}"
    );

    for kind in ["deny", "ask"] {
        let (st, body) = req_json(
            srv.port,
            "POST",
            "/api/settings/permissions",
            Some(&json!({
                "scope": "project",
                "ruleDelta": { "kind": kind, "add": ["mcp__github__create_pull_request(repo:acme*)"] }
            })),
        );
        assert_eq!(st, 200, "kind={kind} body={body}");
    }

    // Removing a bad rule already in the file stays allowed.
    std::fs::write(
        &project_file,
        json!({ "permissions": { "deny": ["rm -rf", "Bash(curl *)"] } }).to_string(),
    )
    .unwrap();
    let (st, body) = req_json(
        srv.port,
        "POST",
        "/api/settings/permissions",
        Some(&json!({
            "scope": "project",
            "ruleDelta": { "kind": "deny", "remove": ["rm -rf"] }
        })),
    );
    assert_eq!(st, 200, "body={body}");
    assert_eq!(
        body["settings"]["permissions"]["deny"],
        json!(["Bash(curl *)"])
    );
}

#[test]
fn concurrent_permission_saves_keep_every_rule() {
    let world = World::new();
    let srv = Server::spawn(&world, &[]);
    let port = srv.port;

    const N: usize = 8;
    std::thread::scope(|s| {
        for i in 0..N {
            s.spawn(move || {
                let (st, body) = req_json(
                    port,
                    "POST",
                    "/api/settings/permissions",
                    Some(&json!({
                        "scope": "project",
                        "ruleDelta": { "kind": "allow", "add": [format!("Bash(echo {i})")] }
                    })),
                );
                assert_eq!(st, 200, "rule {i} failed: {body}");
            });
        }
    });

    let project_file = world.project.join(".claude/settings.json");
    let saved: Value =
        serde_json::from_str(&std::fs::read_to_string(project_file).unwrap()).unwrap();
    let allow = saved["permissions"]["allow"].as_array().unwrap();
    assert_eq!(allow.len(), N, "allow={allow:?}");
    for i in 0..N {
        assert!(allow.contains(&json!(format!("Bash(echo {i})"))));
    }
}

#[test]
fn put_limits_returns_json_500_on_write_failure() {
    let world = World::new();
    let srv = Server::spawn(&world, &[]);

    // Put a regular file at `~/.claude/.claudius/limits` so mkdir fails with EEXIST.
    let claudius_dir = world.home.join(".claude/.claudius");
    std::fs::create_dir_all(&claudius_dir).unwrap();
    std::fs::write(claudius_dir.join("limits"), "blocking-file").unwrap();

    let (st, body) = req_json(
        srv.port,
        "PUT",
        "/api/limits",
        Some(&json!({ "sessionUsd": 5 })),
    );
    assert_eq!(st, 500, "body={body}");
    let err = body["error"].as_str().unwrap();
    assert!(
        err.starts_with("Couldn't save limits: EEXIST:"),
        "unexpected error: {err}"
    );
}
