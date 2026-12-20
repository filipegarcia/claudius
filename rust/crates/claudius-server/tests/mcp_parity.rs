//! HTTP integration tests for R14z14 MCP config & loader parity:
//! - `GET /api/mcp`: `configFileErrors`, `[REDACTED]` headers/env in `configured`
//!   and live `status`, `pendingApproval` / `rejected`, `configErrors`,
//!   `source: "claude-json"`, JSON 500 on broken settings.
//! - `POST /api/mcp`: 400 on invalid JSON body, 409 on flat `.mcp.json`,
//!   JSON 500 on unparseable `.mcp.json`.
//! - `DELETE /api/mcp/:name`: 422 on `SettingsParseError`, JSON 500 on
//!   non-settings parse error, descriptive 404 copy.
//! - Session start: bridged MCP servers delivered via `initialize` (`mcpServers`)
//!   rather than `--mcp-config` on argv.
#![cfg(unix)]

mod common;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use common::{Server, free_port, wait_until};
use serde_json::{Value, json};

fn spawn_server(root: &Path, log: &Path, script: Option<&str>) -> Server {
    let port = free_port();
    let mut cmd = Command::new(common::server_bin());
    cmd.args(["--port", &port.to_string(), "--no-next", "--claude-bin"])
        .arg(common::fake_bin())
        .current_dir(root.join("project"))
        .env_remove("RUST_LOG")
        .env_remove("CLAUDIUS_DEBUG_SESSIONS")
        .env_remove("NODE_ENV")
        .env_remove("CLAUDIUS_DEV")
        .env("CLAUDIUS_STATE_HOME", root.join("home"))
        .env("CLAUDE_CONFIG_DIR", root.join("config"))
        .env(
            "CLAUDIUS_CLAUDE_CONFIG_PATH",
            root.join("home/.claude.json"),
        )
        .env("FAKE_CLAUDE_LOG", log)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(s) = script {
        cmd.env("FAKE_CLAUDE_SCRIPT", s);
    }
    let mut child = cmd.spawn().unwrap();
    wait_until("health", Duration::from_secs(20), || {
        if let Ok(Some(st)) = child.try_wait() {
            panic!("claudius exited ({st})");
        }
        TcpStream::connect(("127.0.0.1", port)).is_ok()
            && request(port, "GET", "/api/rust/health", None).0 == 200
    });
    Server { child, port }
}

fn request(port: u16, method: &str, url: &str, body: Option<&str>) -> (u16, Value) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let body = body.unwrap_or("");
    write!(
        s,
        "{method} {url} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).unwrap();
    let text = String::from_utf8(raw).unwrap();
    let (head, resp_body) = text.split_once("\r\n\r\n").unwrap();
    let status: u16 = head
        .lines()
        .next()
        .unwrap()
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let json = serde_json::from_str(resp_body).unwrap_or(Value::String(resp_body.to_owned()));
    (status, json)
}

#[test]
fn get_mcp_redacts_secrets_and_reports_errors_approval_and_cli_servers() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let proj = root.join("project");
    let home = root.join("home");
    std::fs::create_dir_all(proj.join(".claude")).unwrap();
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::create_dir_all(root.join("config")).unwrap();

    // User settings with secret env + whitespace warning on real value.
    std::fs::write(
        home.join(".claude/settings.json"),
        json!({
            "mcpServers": {
                "userSrv": {
                    "command": "npx",
                    "env": { "API_KEY": " sk-secret-token" }
                }
            }
        })
        .to_string(),
    )
    .unwrap();

    // Project .mcp.json with secret header, pending server, rejected server, and malformed entry.
    std::fs::write(
        proj.join(".mcp.json"),
        json!({
            "mcpServers": {
                "approvedSrv": {
                    "type": "http",
                    "url": "https://api.example/mcp",
                    "headers": { "Authorization": "Bearer top-secret" }
                },
                "rejectedSrv": { "command": "echo" },
                "pendingSrv": { "url": "https://no-type.example/mcp" }
            }
        })
        .to_string(),
    )
    .unwrap();

    std::fs::write(
        proj.join(".claude/settings.local.json"),
        json!({
            "enabledMcpjsonServers": "approvedSrv",
            "disabledMcpjsonServers": ["rejectedSrv"]
        })
        .to_string(),
    )
    .unwrap();

    // CLI ~/.claude.json server.
    std::fs::write(
        home.join(".claude.json"),
        json!({
            "mcpServers": {
                "cliSrv": { "type": "http", "url": "https://cli.example/mcp" }
            }
        })
        .to_string(),
    )
    .unwrap();

    // Fake CLI returns live status with a secret header that must also be redacted.
    let script = json!({
        "control": {
            "mcp_status": {
                "mcpServers": [
                    {
                        "name": "approvedSrv",
                        "status": "connected",
                        "config": {
                            "type": "http",
                            "url": "https://api.example/mcp",
                            "headers": { "Authorization": "Bearer live-secret" }
                        }
                    }
                ]
            }
        }
    })
    .to_string();

    let log = root.join("stdin.log");
    let srv = spawn_server(&root, &log, Some(&script));

    // Create a live session so we can test status redaction + bridged MCP delivery.
    let (st, created) = request(
        srv.port,
        "POST",
        "/api/sessions",
        Some(&json!({"cwd": proj}).to_string()),
    );
    assert_eq!(st, 200, "{created}");
    let session_id = created["id"].as_str().unwrap();

    // Wait for initialize to be written to stdin.log and verify bridged MCP servers
    // were delivered via `initialize` (`mcpServers`), not argv.
    wait_until("initialize logged", Duration::from_secs(10), || {
        std::fs::read_to_string(&log)
            .unwrap_or_default()
            .contains(r#""subtype":"initialize""#)
    });
    let init_line = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .find(|l| l.contains(r#""subtype":"initialize""#))
        .unwrap()
        .to_owned();
    let init_msg: Value = serde_json::from_str(&init_line).unwrap();
    let bridged = &init_msg["request"]["mcpServers"];
    assert!(
        bridged.get("userSrv").is_some(),
        "user settings MCP server must be bridged over initialize: {init_msg}"
    );
    assert!(
        bridged.get("cliSrv").is_some(),
        "~/.claude.json MCP server must be bridged under non-home CLAUDE_CONFIG_DIR: {init_msg}"
    );
    assert!(
        bridged.get("approvedSrv").is_none(),
        "project .mcp.json server is loaded by engine and must not be bridged: {init_msg}"
    );

    let (st, body) = request(
        srv.port,
        "GET",
        &format!("/api/mcp?sessionId={session_id}"),
        None,
    );
    assert_eq!(st, 200, "{body}");
    assert_eq!(body["configFileErrors"], json!([]));

    let configured = body["configured"].as_array().unwrap();
    let by_name = |n: &str| {
        configured
            .iter()
            .find(|s| s["name"] == n)
            .unwrap_or_else(|| panic!("missing {n} in {configured:?}"))
    };

    // Redaction + whitespace warnings computed from real value before redaction.
    let user_srv = by_name("userSrv");
    assert_eq!(user_srv["config"]["env"]["API_KEY"], "[REDACTED]");
    assert_eq!(
        user_srv["warnings"],
        json!([r#"env value for "API_KEY" has leading/trailing whitespace"#])
    );

    let approved_srv = by_name("approvedSrv");
    assert_eq!(
        approved_srv["config"]["headers"]["Authorization"],
        "[REDACTED]"
    );
    assert!(approved_srv.get("pendingApproval").is_none());
    assert!(approved_srv.get("rejected").is_none());

    let rejected_srv = by_name("rejectedSrv");
    assert_eq!(rejected_srv["rejected"], json!(true));
    assert!(rejected_srv.get("pendingApproval").is_none());

    let pending_srv = by_name("pendingSrv");
    assert_eq!(pending_srv["pendingApproval"], json!(true));
    assert!(
        pending_srv["configErrors"][0]
            .as_str()
            .unwrap()
            .contains(r#"missing "type""#)
    );

    let cli_srv = by_name("cliSrv");
    assert_eq!(cli_srv["source"], "claude-json");

    // Live status is redacted too.
    assert_eq!(
        body["status"][0]["config"]["headers"]["Authorization"],
        "[REDACTED]"
    );

    // Broken .mcp.json reports configFileErrors without failing GET /api/mcp.
    std::fs::write(proj.join(".mcp.json"), r#"{"mcpServers": { "x": } }"#).unwrap();
    let (st, body) = request(srv.port, "GET", "/api/mcp", None);
    assert_eq!(st, 200, "{body}");
    assert_eq!(body["configFileErrors"].as_array().unwrap().len(), 1);
    assert_eq!(body["configFileErrors"][0]["displayPath"], ".mcp.json");
    assert!(
        body["configFileErrors"][0]["reason"]
            .as_str()
            .unwrap()
            .starts_with("invalid JSON")
    );
    // Valid userSrv still listed.
    assert!(
        body["configured"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["name"] == "userSrv")
    );
}

#[test]
fn post_and_delete_mcp_error_codes_and_copy() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let proj = root.join("project");
    let home = root.join("home");
    std::fs::create_dir_all(proj.join(".claude")).unwrap();
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::create_dir_all(root.join("config")).unwrap();

    let log = root.join("stdin.log");
    let srv = spawn_server(&root, &log, None);

    // POST malformed JSON -> 400 invalid JSON body.
    let (st, body) = request(srv.port, "POST", "/api/mcp", Some("{ nope"));
    assert_eq!(st, 400, "{body}");
    assert_eq!(body, json!({"error": "invalid JSON body"}));

    // POST onto flat .mcp.json -> 409 and file untouched.
    let flat = r#"{"foo":{"command":"node"}}"#;
    std::fs::write(proj.join(".mcp.json"), flat).unwrap();
    let (st, body) = request(
        srv.port,
        "POST",
        "/api/mcp",
        Some(
            &json!({
                "scope": "project",
                "name": "fs",
                "config": {"command": "npx"}
            })
            .to_string(),
        ),
    );
    assert_eq!(st, 409, "{body}");
    assert_eq!(
        body,
        json!({
            "error": r#".mcp.json lists its servers at the top level. Move them under "mcpServers" first, then add this server."#
        })
    );
    assert_eq!(
        std::fs::read_to_string(proj.join(".mcp.json")).unwrap(),
        flat
    );

    // POST onto invalid JSON .mcp.json -> JSON 500.
    std::fs::write(proj.join(".mcp.json"), "{ nope").unwrap();
    let (st, body) = request(
        srv.port,
        "POST",
        "/api/mcp",
        Some(
            &json!({
                "scope": "project",
                "name": "fs",
                "config": {"command": "npx"}
            })
            .to_string(),
        ),
    );
    assert_eq!(st, 500, "{body}");
    assert!(body["error"].is_string(), "{body}");

    // DELETE missing server -> 404 with descriptive copy.
    std::fs::remove_file(proj.join(".mcp.json")).unwrap();
    let (st, body) = request(srv.port, "DELETE", "/api/mcp/ghost?scope=project", None);
    assert_eq!(st, 404, "{body}");
    assert_eq!(
        body,
        json!({
            "error": r#""ghost" isn't in the project config any more. Refresh to see the current list."#
        })
    );

    // DELETE on unparseable settings file -> 422 JSON.
    std::fs::write(proj.join(".claude/settings.local.json"), "{ broken").unwrap();
    let (st, body) = request(srv.port, "DELETE", "/api/mcp/ghost?scope=local", None);
    assert_eq!(st, 422, "{body}");
    assert!(
        body["error"].as_str().unwrap().contains("doesn't load:"),
        "{body}"
    );

    // DELETE on unparseable .mcp.json -> 500 JSON.
    std::fs::write(proj.join(".mcp.json"), "{ broken").unwrap();
    let (st, body) = request(srv.port, "DELETE", "/api/mcp/ghost?scope=project", None);
    assert_eq!(st, 500, "{body}");
    assert!(body["error"].is_string(), "{body}");

    // GET when settings.local.json doesn't parse -> 500 JSON.
    let (st, body) = request(srv.port, "GET", "/api/mcp", None);
    assert_eq!(st, 500, "{body}");
    assert!(
        body["error"].as_str().unwrap().contains("doesn't load:"),
        "{body}"
    );
}
