//! Integration tests for the R14z3 routes against the real `claudius` binary:
//! - `GET /api/doctor/connectivity`
//! - `GET /api/doctor/files`
//! - `GET /api/workspaces/[id]/git/repos`
#![cfg(unix)]

mod common;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;

use common::{Server, World, fake_bin, free_port, http};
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

fn git_init(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    let st = Command::new("git")
        .args(["init", "-q"])
        .current_dir(dir)
        .status()
        .expect("git init");
    assert!(st.success());
}

#[test]
fn doctor_connectivity_skipped_success_and_failure() {
    let world = World::new();
    let claude_dir = world.home.join(".claude");
    std::fs::create_dir_all(&claude_dir).unwrap();

    // Start a tiny local HTTP stub answering 204 on GET /api/hello.
    let stub = TcpListener::bind("127.0.0.1:0").unwrap();
    let stub_addr = stub.local_addr().unwrap();
    let stub_thread = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = stub.accept() {
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            let _ = stream.write_all(
                b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
    });

    // Clear proxy/bedrock/base env vars in the spawned server so settings.json drives it.
    let srv = Server::spawn_with(
        &world,
        &fake_bin(),
        &[
            ("ANTHROPIC_BASE_URL", ""),
            ("HTTPS_PROXY", ""),
            ("https_proxy", ""),
            ("HTTP_PROXY", ""),
            ("http_proxy", ""),
            ("CLAUDE_CODE_USE_BEDROCK", ""),
            ("CLAUDE_CODE_USE_VERTEX", ""),
            ("CLAUDE_CODE_USE_FOUNDRY", ""),
            ("ANTHROPIC_UNIX_SOCKET", ""),
            ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", ""),
        ],
    );

    // 1. Skipped when CLAUDE_CODE_USE_BEDROCK=1 in user settings.json
    std::fs::write(
        claude_dir.join("settings.json"),
        json!({ "env": { "CLAUDE_CODE_USE_BEDROCK": "1" } }).to_string(),
    )
    .unwrap();
    let (status, body) = get_json(srv.port, "/api/doctor/connectivity");
    assert_eq!(status, 200);
    assert_eq!(body["tested"], false);
    assert_eq!(body["passed"], true);
    assert!(body.get("hint").is_none());
    assert!(
        body["lines"][0]
            .as_str()
            .unwrap()
            .contains("cloud provider or a gateway")
    );

    // 2. Reachable custom host via ANTHROPIC_BASE_URL in user settings.json
    std::fs::write(
        claude_dir.join("settings.json"),
        json!({ "env": { "ANTHROPIC_BASE_URL": format!("http://{stub_addr}") } }).to_string(),
    )
    .unwrap();
    let (status, body) = get_json(srv.port, "/api/doctor/connectivity");
    assert_eq!(status, 200);
    assert_eq!(body["tested"], true);
    assert_eq!(body["passed"], true);
    assert!(body.get("hint").is_none());
    assert!(
        body["lines"][0]
            .as_str()
            .unwrap()
            .contains("API (custom host): answered HTTP 204 in ")
    );
    assert!(
        body["lines"][1]
            .as_str()
            .unwrap()
            .starts_with("ANTHROPIC_BASE_URL: set to a custom host")
    );
    let _ = stub_thread.join();

    // 3. Unreachable custom host (closed local port) -> passed=false + hint
    let closed_port = free_port();
    std::fs::write(
        claude_dir.join("settings.json"),
        json!({ "env": { "ANTHROPIC_BASE_URL": format!("http://127.0.0.1:{closed_port}") } })
            .to_string(),
    )
    .unwrap();
    let (status, body) = get_json(srv.port, "/api/doctor/connectivity");
    assert_eq!(status, 200);
    assert_eq!(body["tested"], true);
    assert_eq!(body["passed"], false);
    assert!(
        body["lines"][0]
            .as_str()
            .unwrap()
            .starts_with("API (custom host): failed after ")
    );
    assert!(
        body["hint"]
            .as_str()
            .unwrap()
            .contains("https://code.claude.com/docs/en/network-config")
    );
}

#[test]
fn doctor_files_reports_user_and_workspace_scoped_problems() {
    let world = World::new();
    let claude_dir = world.home.join(".claude");
    std::fs::create_dir_all(&claude_dir).unwrap();

    let srv = Server::spawn_with(&world, &fake_bin(), &[("CLAUDE_CODE_ENABLE_TELEMETRY", "")]);

    // 1. Clean state -> no problems, 2 ok checks
    let (status, body) = get_json(srv.port, "/api/doctor/files");
    assert_eq!(status, 200);
    assert_eq!(body["problems"].as_array().unwrap().len(), 0);
    assert_eq!(body["checks"].as_array().unwrap().len(), 2);
    assert_eq!(body["checks"][0]["status"], "ok");
    assert_eq!(body["checks"][1]["status"], "ok");

    // 2. Add two workspaces: one with a broken project skill, one clean.
    let ws_bad_dir = world.root.path().join("ws-bad");
    let ws_good_dir = world.root.path().join("ws-good");
    std::fs::create_dir_all(ws_bad_dir.join(".claude/skills/broken-skill")).unwrap();
    std::fs::create_dir_all(&ws_good_dir).unwrap();
    std::fs::write(
        ws_bad_dir.join(".claude/skills/broken-skill/SKILL.md"),
        "---\n- not-a-map\n---\nbody\n",
    )
    .unwrap();

    let (st1, ws_bad) = post_json(
        srv.port,
        "/api/workspaces",
        &json!({ "name": "BadWS", "rootPath": ws_bad_dir.to_str().unwrap() }),
    );
    assert_eq!(st1, 201, "{ws_bad}");
    let ws_bad_id = ws_bad["id"].as_str().unwrap();

    let (st2, ws_good) = post_json(
        srv.port,
        "/api/workspaces",
        &json!({ "name": "GoodWS", "rootPath": ws_good_dir.to_str().unwrap() }),
    );
    assert_eq!(st2, 201, "{ws_good}");
    let ws_good_id = ws_good["id"].as_str().unwrap();

    // Add broken user agent + invalid keybindings.json + OTEL notice in user settings.json
    std::fs::create_dir_all(claude_dir.join("agents")).unwrap();
    std::fs::write(
        claude_dir.join("agents/unclosed.md"),
        "---\nname: unclosed\nno closing fence",
    )
    .unwrap();
    std::fs::write(claude_dir.join("keybindings.json"), "[]").unwrap();
    std::fs::write(
        claude_dir.join("settings.json"),
        json!({
            "env": {
                "CLAUDE_CODE_ENABLE_TELEMETRY": "1",
                "OTEL_METRICS_EXPORTER": "otlp"
            }
        })
        .to_string(),
    )
    .unwrap();

    // All workspaces: telemetry + user agent + keybindings + ws-bad skill = 4 problems
    let (status, body) = get_json(srv.port, "/api/doctor/files");
    assert_eq!(status, 200);
    let problems = body["problems"].as_array().unwrap();
    assert_eq!(problems.len(), 4, "{body}");
    assert_eq!(problems[0]["kind"], "telemetry");
    assert_eq!(problems[1]["kind"], "agent");
    assert_eq!(problems[2]["kind"], "keybindings");
    assert_eq!(problems[3]["kind"], "skill");
    assert_eq!(problems[3]["workspace"]["id"], ws_bad_id);

    // Scoped to clean workspace -> excludes ws-bad skill (3 problems)
    let (status, body) = get_json(
        srv.port,
        &format!("/api/doctor/files?workspaceId={ws_good_id}"),
    );
    assert_eq!(status, 200);
    assert_eq!(body["problems"].as_array().unwrap().len(), 3, "{body}");

    // Scoped to broken workspace -> includes ws-bad skill (4 problems)
    let (status, body) = get_json(
        srv.port,
        &format!("/api/doctor/files?workspaceId={ws_bad_id}"),
    );
    assert_eq!(status, 200);
    assert_eq!(body["problems"].as_array().unwrap().len(), 4, "{body}");

    // Unknown workspaceId -> best-effort user problems only (3 problems, 200)
    let (status, body) = get_json(srv.port, "/api/doctor/files?workspaceId=does-not-exist");
    assert_eq!(status, 200);
    assert_eq!(body["problems"].as_array().unwrap().len(), 3, "{body}");
}

#[test]
fn workspace_git_repos_primary_additional_nested_cust_and_404() {
    let world = World::new();
    let srv = Server::spawn_with(&world, &fake_bin(), &[]);

    // 1. cust_* returns empty repos array
    let (status, body) = get_json(srv.port, "/api/workspaces/cust_demo/git/repos");
    assert_eq!(status, 200);
    assert_eq!(body, json!({ "repos": [] }));

    // 2. Missing workspace -> 404
    let (status, body) = get_json(srv.port, "/api/workspaces/missing-id/git/repos");
    assert_eq!(status, 404);
    assert_eq!(body, json!({ "error": "workspace not found" }));

    // 3. Primary repo + colliding additional repo via project settings.json
    let root = world.root.path().canonicalize().unwrap();
    let repo_a = root.join("a/app");
    let repo_b = root.join("b/app");
    git_init(&repo_a);
    git_init(&repo_b);
    std::fs::create_dir_all(repo_a.join(".claude")).unwrap();
    std::fs::write(
        repo_a.join(".claude/settings.json"),
        json!({ "permissions": { "additionalDirectories": ["../../b/app"] } }).to_string(),
    )
    .unwrap();

    let (st, created) = post_json(
        srv.port,
        "/api/workspaces",
        &json!({ "name": "Multi", "rootPath": repo_a.to_str().unwrap() }),
    );
    assert_eq!(st, 201, "{created}");
    let ws_id = created["id"].as_str().unwrap();

    let (status, body) = get_json(srv.port, &format!("/api/workspaces/{ws_id}/git/repos"));
    assert_eq!(status, 200);
    let repos = body["repos"].as_array().unwrap();
    assert_eq!(repos.len(), 2, "{body}");
    assert_eq!(repos[0]["id"], "primary");
    assert_eq!(repos[0]["label"], "a/app");
    assert_eq!(repos[0]["source"], "primary");
    assert!(repos[0].get("absPath").is_none());
    assert_eq!(repos[1]["id"], "root:0");
    assert_eq!(repos[1]["label"], "b/app");
    assert_eq!(repos[1]["source"], "settings");
    assert!(repos[1].get("absPath").is_none());

    // 4. Non-repo workspace folder with nested repos
    let parent = root.join("multi-parent");
    git_init(&parent.join("z-repo"));
    git_init(&parent.join("a-repo"));
    git_init(&parent.join(".hidden-repo"));
    std::fs::create_dir_all(parent.join("plain-dir")).unwrap();

    let (st, created_nested) = post_json(
        srv.port,
        "/api/workspaces",
        &json!({ "name": "Nested", "rootPath": parent.to_str().unwrap() }),
    );
    assert_eq!(st, 201, "{created_nested}");
    let nested_id = created_nested["id"].as_str().unwrap();

    let (status, body) = get_json(srv.port, &format!("/api/workspaces/{nested_id}/git/repos"));
    assert_eq!(status, 200);
    assert_eq!(
        body,
        json!({
            "repos": [
                { "id": "nested:0", "label": "a-repo", "source": "nested" },
                { "id": "nested:1", "label": "z-repo", "source": "nested" }
            ]
        })
    );
}
