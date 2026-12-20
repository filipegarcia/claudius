//! HTTP integration tests for R14z15 plugins & hooks parity:
//! - `GET /api/plugins` `managedPlugins`, `installedLive`, and `hasCommandHooks`
//! - `POST /api/plugins` `remove-policy` `expected` validation (400) & stale match (409)
//! - `GET /api/plugins/available` JSON 500 on unreadable marketplaces dir
//! - `POST /api/hooks` `PreSkillShellCommand` + `Interrupt` + `handlerTypeAllowed` 400 refusal
#![cfg(unix)]

mod common;

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use common::{Payload, Server, free_port, read_until};
use serde_json::{Value, json};

struct Env {
    _dir: tempfile::TempDir,
    root: PathBuf,
    server: Server,
}

impl Env {
    fn new(script: Option<&str>) -> Env {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let project = root.join("project");
        let home = root.join("home");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&home).unwrap();

        let port = free_port();
        let mut cmd = Command::new(common::server_bin());
        cmd.args(["--port", &port.to_string(), "--no-next", "--claude-bin"])
            .arg(common::fake_bin())
            .current_dir(&project)
            .env_remove("RUST_LOG")
            .env_remove("CLAUDIUS_DEBUG_SESSIONS")
            .env_remove("NODE_ENV")
            .env_remove("CLAUDIUS_DEV")
            .env_remove("CLAUDIUS_SCHEDULER")
            .env("CLAUDIUS_STATE_HOME", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(s) = script {
            cmd.env("FAKE_CLAUDE_SCRIPT", s);
        }
        let mut child = cmd.spawn().unwrap();
        common::wait_healthy(&mut child, port, Duration::from_secs(20));
        Env {
            _dir: dir,
            root,
            server: Server { child, port },
        }
    }

    fn req(&self, method: &str, url: &str, body: Option<&Value>) -> (u16, Option<String>, Value) {
        let text = body.map(Value::to_string).unwrap_or_default();
        let (st, ct, raw) = common::send(
            self.server.port,
            method,
            url,
            Payload::Bytes(text.as_bytes()),
        )
        .parts();
        let parsed = serde_json::from_str(&raw).unwrap_or(Value::String(raw));
        (st, ct, parsed)
    }
}

#[test]
fn plugins_get_managed_plugins_installed_live_and_has_command_hooks() {
    let dir = tempfile::tempdir().unwrap();
    let p_root = dir.path().canonicalize().unwrap();
    let p_cmd = p_root.join("p-cmd");
    let p_plain = p_root.join("p-plain");
    std::fs::create_dir_all(p_cmd.join(".claude-plugin")).unwrap();
    std::fs::create_dir_all(p_cmd.join("hooks")).unwrap();
    std::fs::write(
        p_cmd.join(".claude-plugin/plugin.json"),
        r#"{"userConfig":{"mode":{"options":["only"],"default":"only"}}}"#,
    )
    .unwrap();
    std::fs::write(
        p_cmd.join("hooks/hooks.json"),
        r#"{"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":"./guard.sh"}]}]}}"#,
    )
    .unwrap();
    std::fs::create_dir_all(p_plain.join(".claude-plugin")).unwrap();
    std::fs::write(
        p_plain.join(".claude-plugin/plugin.json"),
        r#"{"userConfig":{"mode":{"options":["only"],"default":"only"}}}"#,
    )
    .unwrap();

    let script = json!({
        "init": { "plugins": [] },
        "control": {
            "reload_plugins": {
                "plugins": [
                    { "name": "p-cmd", "path": p_cmd.to_str().unwrap() },
                    { "name": "p-plain", "path": p_plain.to_str().unwrap() }
                ],
                "error_count": 0
            }
        }
    })
    .to_string();
    let env = Env::new(Some(&script));

    // Without sessionId: managedPlugins is an object, installedLive is false.
    let (st, _, body) = env.req("GET", "/api/plugins", None);
    assert_eq!(st, 200);
    assert!(body["managedPlugins"].is_object());
    assert_eq!(body["installedLive"], json!(false));

    // With a live session: installedLive is true and hasCommandHooks is populated.
    let (st, _, sess) = env.req(
        "POST",
        "/api/sessions",
        Some(&json!({ "cwd": env.root.join("project") })),
    );
    assert_eq!(st, 200);
    let id = sess["id"].as_str().unwrap();
    let mut sse = env.server.open_stream(id);
    read_until(&mut sse, r#""subtype":"init""#, Duration::from_secs(10));

    let (st, _, body) = env.req("GET", &format!("/api/plugins?sessionId={id}"), None);
    assert_eq!(st, 200);
    assert_eq!(body["installedLive"], json!(true));
    assert!(body["managedPlugins"].is_object());
    let installed = body["installed"].as_array().unwrap();
    assert_eq!(installed.len(), 2);
    assert_eq!(installed[0]["name"], json!("p-cmd"));
    assert_eq!(installed[0]["hasCommandHooks"], json!(true));
    assert_eq!(installed[1]["name"], json!("p-plain"));
    assert!(installed[1].get("hasCommandHooks").is_none());
}

#[test]
fn plugins_remove_policy_requires_expected_and_rejects_stale_with_409() {
    let env = Env::new(None);
    let project = env.root.join("project");
    std::fs::create_dir_all(project.join(".claude")).unwrap();
    let settings_file = project.join(".claude/settings.json");
    let a = json!({"source": "github", "repo": "acme/a"});
    let c = json!({"source": "url", "url": "https://example.com/marketplace.json"});
    std::fs::write(
        &settings_file,
        json!({"strictKnownMarketplaces": [a, c]}).to_string(),
    )
    .unwrap();

    // Missing expected -> 400 and file untouched.
    let (st, _, body) = env.req(
        "POST",
        "/api/plugins",
        Some(&json!({
            "kind": "marketplaces",
            "scope": "project",
            "op": "remove-policy",
            "list": "strict",
            "index": 0
        })),
    );
    assert_eq!(st, 400);
    assert_eq!(
        body["error"],
        json!("expected entry (kind and label) required")
    );
    let stored: Value =
        serde_json::from_str(&std::fs::read_to_string(&settings_file).unwrap()).unwrap();
    assert_eq!(stored["strictKnownMarketplaces"], json!([a, c]));

    // Matching expected -> 200 and removes entry A.
    let exp_a =
        json!({"kind": "github", "label": "acme/a", "headerKeys": [], "hasHeadersHelper": false});
    let (st, _, body) = env.req(
        "POST",
        "/api/plugins",
        Some(&json!({
            "kind": "marketplaces",
            "scope": "project",
            "op": "remove-policy",
            "list": "strict",
            "index": 0,
            "expected": exp_a
        })),
    );
    assert_eq!(st, 200);
    assert_eq!(body["ok"], json!(true));
    let stored: Value =
        serde_json::from_str(&std::fs::read_to_string(&settings_file).unwrap()).unwrap();
    assert_eq!(stored["strictKnownMarketplaces"], json!([c]));

    // Repeat (double click) -> 409, nothing removed.
    let (st, _, body) = env.req(
        "POST",
        "/api/plugins",
        Some(&json!({
            "kind": "marketplaces",
            "scope": "project",
            "op": "remove-policy",
            "list": "strict",
            "index": 0,
            "expected": exp_a
        })),
    );
    assert_eq!(st, 409);
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .contains("nothing was removed")
    );
    let stored: Value =
        serde_json::from_str(&std::fs::read_to_string(&settings_file).unwrap()).unwrap();
    assert_eq!(stored["strictKnownMarketplaces"], json!([c]));
}

#[test]
fn plugins_available_returns_json_500_when_marketplaces_dir_unreadable() {
    let env = Env::new(None);
    // Missing folder -> 200 empty list.
    let (st, ct, body) = env.req("GET", "/api/plugins/available", None);
    assert_eq!(st, 200);
    assert_eq!(ct.as_deref(), Some("application/json"));
    assert_eq!(body, json!({"plugins": []}));

    // File where directory should be -> ENOTDIR as JSON 500.
    let plugins_dir = env.root.join("home/.claude/plugins");
    std::fs::create_dir_all(&plugins_dir).unwrap();
    std::fs::write(plugins_dir.join("marketplaces"), "").unwrap();

    let (st, ct, body) = env.req("GET", "/api/plugins/available", None);
    assert_eq!(st, 500);
    assert_eq!(ct.as_deref(), Some("application/json"));
    assert!(body["error"].as_str().unwrap().contains("ENOTDIR"));
}

#[test]
fn hooks_post_pre_skill_shell_command_and_handler_type_refusal() {
    let env = Env::new(None);

    // Prompt hook on PreSkillShellCommand -> 400 before cwd check.
    let (st, _, body) = env.req(
        "POST",
        "/api/hooks",
        Some(&json!({
            "scope": "project",
            "cwd": "/nonexistent-untrusted",
            "event": "PreSkillShellCommand",
            "group": { "matcher": "Bash", "hooks": [{ "type": "prompt", "prompt": "safe?" }] }
        })),
    );
    assert_eq!(st, 400);
    assert_eq!(
        body["error"],
        json!("prompt hooks don't run on PreSkillShellCommand — use command or http")
    );

    // Agent hook on PreSkillShellCommand -> 400.
    let (st, _, body) = env.req(
        "POST",
        "/api/hooks",
        Some(&json!({
            "scope": "project",
            "event": "PreSkillShellCommand",
            "group": { "hooks": [{ "type": "agent", "prompt": "check" }] }
        })),
    );
    assert_eq!(st, 400);
    assert_eq!(
        body["error"],
        json!("agent hooks don't run on PreSkillShellCommand — use command or http")
    );

    // Agent hook on PermissionRequest -> 400.
    let (st, _, body) = env.req(
        "POST",
        "/api/hooks",
        Some(&json!({
            "scope": "project",
            "event": "PermissionRequest",
            "group": { "hooks": [{ "type": "agent", "prompt": "check" }] }
        })),
    );
    assert_eq!(st, 400);
    assert_eq!(
        body["error"],
        json!("agent hooks don't run on PermissionRequest — use command or http")
    );

    // Prompt hook on PermissionRequest -> 200.
    let (st, _, body) = env.req(
        "POST",
        "/api/hooks",
        Some(&json!({
            "scope": "project",
            "event": "PermissionRequest",
            "group": { "hooks": [{ "type": "prompt", "prompt": "allow?" }] }
        })),
    );
    assert_eq!(st, 200);
    assert_eq!(body["ok"], json!(true));

    // Command hook on PreSkillShellCommand -> 200.
    let (st, _, body) = env.req(
        "POST",
        "/api/hooks",
        Some(&json!({
            "scope": "project",
            "event": "PreSkillShellCommand",
            "group": { "matcher": "Bash", "hooks": [{ "type": "command", "command": "./guard.sh" }] }
        })),
    );
    assert_eq!(st, 200);
    assert_eq!(body["ok"], json!(true));

    // Interrupt event -> 200.
    let (st, _, body) = env.req(
        "POST",
        "/api/hooks",
        Some(&json!({
            "scope": "project",
            "event": "Interrupt",
            "group": { "hooks": [{ "type": "command", "command": "./on-int.sh" }] }
        })),
    );
    assert_eq!(st, 200);
    assert_eq!(body["ok"], json!(true));
}
