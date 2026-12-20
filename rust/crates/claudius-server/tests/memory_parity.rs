//! End-to-end HTTP integration tests for R14z13 memory parity:
//! - `GET/PUT /api/claudemd` (`CLAUDE_CONFIG_DIR`, `strandedDefaults`, `~`
//!   read-only + 409, active-profile gating, encoding preservation & 409
//!   `{error, encoding: "unsupported"}`, `@file.md.` / `@file.md,` imports)
//! - `GET/PATCH /api/memory/rules` (`CLAUDE_CONFIG_DIR`, symlink/non-file
//!   filtering, `editable` / `readOnlyReason`, encoding-preserving PATCH & 409)
//! - `GET/POST/PATCH/DELETE /api/memory/auto` (`modifiedMs`, `expectedModifiedMs`
//!   stale 409 with `code: "stale"`, non-UTF-8 `MEMORY.md` & file 409 refusal)
#![cfg(unix)]

mod common;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use claudius_core::auto_memory::STALE_MEMORY_ERROR;
use claudius_core::claudemd::TILDE_READ_ONLY_REASON;
use common::{Server, free_port, wait_until};
use serde_json::{Value, json};

fn spawn_server(cwd: &Path, home: &Path, accounts_dir: &Path, config_dir: Option<&str>) -> Server {
    let port = free_port();
    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c")
        .arg("umask 022 && exec \"$0\" \"$@\"")
        .arg(common::server_bin())
        .args(["--port", &port.to_string(), "--no-next", "--claude-bin"])
        .arg(common::fake_bin())
        .current_dir(cwd)
        .env_remove("RUST_LOG")
        .env_remove("CLAUDIUS_DEBUG_SESSIONS")
        .env_remove("NODE_ENV")
        .env_remove("CLAUDIUS_DEV")
        .env_remove("CLAUDIUS_SCHEDULER")
        .env("CLAUDIUS_STATE_HOME", home)
        .env("CLAUDIUS_ACCOUNTS_DIR", accounts_dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    match config_dir {
        Some(v) => {
            cmd.env("CLAUDE_CONFIG_DIR", v);
        }
        None => {
            cmd.env_remove("CLAUDE_CONFIG_DIR");
        }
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
    s.set_read_timeout(Some(Duration::from_secs(15))).unwrap();
    let b = body.unwrap_or("");
    let mut head = format!("{method} {url} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n");
    if body.is_some() {
        head.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            b.len()
        ));
    }
    head.push_str("\r\n");
    s.write_all(head.as_bytes()).unwrap();
    if body.is_some() {
        s.write_all(b.as_bytes()).unwrap();
    }
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).unwrap();
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let header_str = String::from_utf8_lossy(&raw[..split]);
    let status = header_str
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse::<u16>()
        .unwrap();
    let body_bytes = &raw[split + 4..];
    let v = serde_json::from_slice(body_bytes).unwrap_or(Value::Null);
    (status, v)
}

fn write_active_profile(accounts_dir: &Path) {
    std::fs::create_dir_all(accounts_dir).unwrap();
    let state = json!({
        "profiles": [{
            "id": "prof_1",
            "label": "Work",
            "kind": "api-key",
            "secret": "sk-ant-api03-test",
            "createdAt": "2026-01-01T00:00:00.000Z",
        }],
        "activeProfileId": "prof_1",
        "autoRotateOnRateLimit": false,
    });
    std::fs::write(
        accounts_dir.join("accounts.json"),
        serde_json::to_string_pretty(&state).unwrap(),
    )
    .unwrap();
}

fn setup_dirs() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let project = root.join("project");
    let home = root.join("home");
    let accounts = root.join("accounts");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    (dir, project, home, accounts)
}

#[test]
fn claudemd_config_dir_stranded_and_active_profile_gate() {
    let (dir, project, home, accounts) = setup_dirs();
    let alt = dir.path().canonicalize().unwrap().join("alt-claude");
    std::fs::create_dir_all(&alt).unwrap();
    std::fs::write(alt.join("CLAUDE.md"), "# alt\n").unwrap();

    // Stranded default files in ~/.claude
    std::fs::create_dir_all(home.join(".claude/rules")).unwrap();
    std::fs::write(home.join(".claude/CLAUDE.md"), "# default\n").unwrap();
    std::fs::write(home.join(".claude/rules/style.md"), "# rule\n").unwrap();

    let alt_s = alt.to_string_lossy().to_string();
    let server = spawn_server(&project, &home, &accounts, Some(&alt_s));

    let (st, body) = request(server.port, "GET", "/api/claudemd", None);
    assert_eq!(st, 200);
    let user = &body["scopes"][0];
    assert_eq!(user["scope"], "user");
    assert_eq!(user["path"], format!("{alt_s}/CLAUDE.md"));
    assert_eq!(user["content"], "# alt\n");
    assert_eq!(
        user["strandedDefaults"],
        json!(["~/.claude/CLAUDE.md", "~/.claude/rules/"])
    );
    assert_eq!(user["configDirDisplay"], alt_s);

    // Activating an account profile suppresses the notice.
    write_active_profile(&accounts);
    let (st, body) = request(server.port, "GET", "/api/claudemd", None);
    assert_eq!(st, 200);
    let user = &body["scopes"][0];
    assert!(user.get("strandedDefaults").is_none());
    assert!(user.get("configDirDisplay").is_none());
}

#[test]
fn claudemd_tilde_config_dir_read_only_and_409_gated_by_profile() {
    let (_dir, project, home, accounts) = setup_dirs();
    let server = spawn_server(&project, &home, &accounts, Some("~/my-claude"));

    let (st, body) = request(server.port, "GET", "/api/claudemd", None);
    assert_eq!(st, 200);
    let user = &body["scopes"][0];
    assert_eq!(user["editable"], false);
    assert_eq!(user["readOnlyReason"], TILDE_READ_ONLY_REASON);
    assert_eq!(
        user["configDirTilde"],
        json!({
            "value": "~/my-claude",
            "suggested": format!("{}/my-claude", home.display()),
        })
    );
    // Non-user scopes remain editable.
    assert_eq!(body["scopes"][1]["editable"], true);

    // PUT user scope is refused with 409 and does not create a literal `~` dir.
    let (st, err_body) = request(
        server.port,
        "PUT",
        "/api/claudemd",
        Some(&json!({ "scope": "user", "content": "nope" }).to_string()),
    );
    assert_eq!(st, 409);
    assert_eq!(err_body["error"], TILDE_READ_ONLY_REASON);
    assert!(!project.join("~").exists());

    // PUT project scope still succeeds.
    let (st, ok_body) = request(
        server.port,
        "PUT",
        "/api/claudemd",
        Some(&json!({ "scope": "project", "content": "# ok\n" }).to_string()),
    );
    assert_eq!(st, 200);
    assert_eq!(ok_body["ok"], true);

    // Active account profile lifts the tilde warning.
    write_active_profile(&accounts);
    let (st, body) = request(server.port, "GET", "/api/claudemd", None);
    assert_eq!(st, 200);
    assert!(body["scopes"][0].get("configDirTilde").is_none());
    assert_eq!(body["scopes"][0]["editable"], true);
}

#[test]
fn claudemd_encoding_preservation_409_and_md_import_punctuation() {
    let (_dir, project, home, accounts) = setup_dirs();
    // UTF-8 BOM in project CLAUDE.md
    std::fs::write(project.join("CLAUDE.md"), [0xef, 0xbb, 0xbf, b'a']).unwrap();
    // Windows-1252 in CLAUDE.local.md
    let legacy = b"caf\xe9".to_vec();
    std::fs::write(project.join("CLAUDE.local.md"), &legacy).unwrap();
    // Imported markdown files referenced with trailing `.` and `,`
    std::fs::write(project.join("extra.md"), "extra body").unwrap();
    std::fs::write(project.join("other.md"), "other body").unwrap();

    let server = spawn_server(&project, &home, &accounts, None);

    // UTF-8 BOM preserved on PUT
    let (st, proj) = request(server.port, "GET", "/api/claudemd?scope=project", None);
    assert_eq!(st, 200);
    assert_eq!(proj["encoding"], "utf-8-bom");
    assert_eq!(proj["editable"], true);

    let (st, _) = request(
        server.port,
        "PUT",
        "/api/claudemd",
        Some(&json!({ "scope": "project", "content": "@extra.md.\n@other.md," }).to_string()),
    );
    assert_eq!(st, 200);
    assert!(
        std::fs::read(project.join("CLAUDE.md"))
            .unwrap()
            .starts_with(&[0xef, 0xbb, 0xbf])
    );

    // Resolved hierarchy loads @extra.md. and @other.md,
    let (st, resolved) = request(server.port, "GET", "/api/claudemd?resolved=1", None);
    assert_eq!(st, 200);
    let proj_segs = resolved["scopes"][1]["segments"].as_array().unwrap();
    assert_eq!(proj_segs.len(), 2);
    assert_eq!(proj_segs[0]["content"], "extra body");
    assert_eq!(proj_segs[1]["content"], "other body");

    // Unsupported encoding -> read-only GET + 409 {error, encoding: "unsupported"} PUT
    let (st, local) = request(server.port, "GET", "/api/claudemd?scope=local", None);
    assert_eq!(st, 200);
    assert_eq!(local["encoding"], "unsupported");
    assert_eq!(local["editable"], false);
    assert!(local["readOnlyReason"].as_str().is_some());

    let (st, err_body) = request(
        server.port,
        "PUT",
        "/api/claudemd",
        Some(&json!({ "scope": "local", "content": "clobber" }).to_string()),
    );
    assert_eq!(st, 409);
    assert_eq!(err_body["encoding"], "unsupported");
    assert!(err_body["error"].as_str().is_some());
    assert_eq!(
        std::fs::read(project.join("CLAUDE.local.md")).unwrap(),
        legacy
    );
}

#[test]
fn rules_config_dir_symlinks_and_encoding_preservation() {
    let (dir, project, home, accounts) = setup_dirs();
    let alt = dir.path().canonicalize().unwrap().join("alt-claude");
    let rules_dir = alt.join("rules");
    std::fs::create_dir_all(&rules_dir).unwrap();

    // UTF-8 BOM rule, Windows-1252 rule, dangling link, directory symlink
    std::fs::write(rules_dir.join("bom.md"), [0xef, 0xbb, 0xbf, b'o', b'k']).unwrap();
    let legacy = b"caf\xe9".to_vec();
    std::fs::write(rules_dir.join("legacy.md"), &legacy).unwrap();
    std::os::unix::fs::symlink(alt.join("missing.md"), rules_dir.join("dangling.md")).unwrap();
    let sub_dir = alt.join("sub");
    std::fs::create_dir(&sub_dir).unwrap();
    std::os::unix::fs::symlink(&sub_dir, rules_dir.join("dirlink.md")).unwrap();

    let alt_s = alt.to_string_lossy().to_string();
    let server = spawn_server(&project, &home, &accounts, Some(&alt_s));

    // List follows CLAUDE_CONFIG_DIR and skips dangling / non-file symlinks
    let (st, list) = request(server.port, "GET", "/api/memory/rules?scope=user", None);
    assert_eq!(st, 200);
    assert_eq!(list["dir"], format!("{alt_s}/rules"));
    let mut names: Vec<&str> = list["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["name"].as_str().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, vec!["bom.md", "legacy.md"]);

    // GET bom.md -> editable: true; PATCH preserves BOM
    let (st, bom) = request(
        server.port,
        "GET",
        "/api/memory/rules?scope=user&file=bom.md",
        None,
    );
    assert_eq!(st, 200);
    assert_eq!(bom["content"], "ok");
    assert_eq!(bom["editable"], true);
    assert!(bom.get("readOnlyReason").is_none());

    let (st, _) = request(
        server.port,
        "PATCH",
        "/api/memory/rules?scope=user&filename=bom.md",
        Some(&json!({ "body": "saved" }).to_string()),
    );
    assert_eq!(st, 200);
    assert_eq!(
        std::fs::read(rules_dir.join("bom.md")).unwrap(),
        [0xef, 0xbb, 0xbf, b's', b'a', b'v', b'e', b'd']
    );

    // GET legacy.md -> editable: false + readOnlyReason; PATCH -> 409
    let (st, leg) = request(
        server.port,
        "GET",
        "/api/memory/rules?scope=user&file=legacy.md",
        None,
    );
    assert_eq!(st, 200);
    assert_eq!(leg["editable"], false);
    assert!(leg["readOnlyReason"].as_str().is_some());

    let (st, _) = request(
        server.port,
        "PATCH",
        "/api/memory/rules?scope=user&filename=legacy.md",
        Some(&json!({ "body": "clobber" }).to_string()),
    );
    assert_eq!(st, 409);
    assert_eq!(std::fs::read(rules_dir.join("legacy.md")).unwrap(), legacy);
}

#[test]
fn auto_memory_mtime_concurrency_and_encoding_refusal() {
    let (_dir, project, home, accounts) = setup_dirs();
    let server = spawn_server(&project, &home, &accounts, None);

    // Create memory
    let (st, created) = request(
        server.port,
        "POST",
        "/api/memory/auto",
        Some(
            &json!({
                "filename": "note.md",
                "type": "user",
                "name": "Note",
                "description": "first",
                "body": "hello",
            })
            .to_string(),
        ),
    );
    assert_eq!(st, 201);
    let path = created["path"].as_str().unwrap().to_owned();

    // GET returns modifiedMs
    let (st, got) = request(server.port, "GET", "/api/memory/auto?file=note.md", None);
    assert_eq!(st, 200);
    let mtime = got["modifiedMs"].as_f64().unwrap();
    assert!(mtime > 0.0);

    // PATCH with stale expectedModifiedMs -> 409 with code: "stale"
    let (st, stale) = request(
        server.port,
        "PATCH",
        "/api/memory/auto?filename=note.md",
        Some(
            &json!({
                "body": "clobber",
                "expectedModifiedMs": mtime - 5000.0,
            })
            .to_string(),
        ),
    );
    assert_eq!(st, 409);
    assert_eq!(stale["code"], "stale");
    assert_eq!(stale["error"], STALE_MEMORY_ERROR);

    // PATCH with matching expectedModifiedMs -> 200
    let (st, ok_patch) = request(
        server.port,
        "PATCH",
        "/api/memory/auto?filename=note.md",
        Some(
            &json!({
                "body": "updated",
                "expectedModifiedMs": mtime,
            })
            .to_string(),
        ),
    );
    assert_eq!(st, 200);
    assert_eq!(ok_patch["parsed"]["body"], "updated");

    // Non-UTF-8 MEMORY.md blocks POST, PATCH (description change), and DELETE with 409
    let mem_dir = Path::new(&path).parent().unwrap();
    let index_path = mem_dir.join("MEMORY.md");
    std::fs::write(&index_path, b"- [Note](note.md) \xe9\n").unwrap();

    let (st, _) = request(
        server.port,
        "POST",
        "/api/memory/auto",
        Some(
            &json!({
                "filename": "other.md",
                "type": "user",
                "name": "Other",
                "description": "d",
                "body": "b",
            })
            .to_string(),
        ),
    );
    assert_eq!(st, 409);
    assert!(!mem_dir.join("other.md").exists());

    let (st, _) = request(
        server.port,
        "PATCH",
        "/api/memory/auto?filename=note.md",
        Some(&json!({ "description": "new desc" }).to_string()),
    );
    assert_eq!(st, 409);

    let (st, _) = request(
        server.port,
        "DELETE",
        "/api/memory/auto?filename=note.md",
        None,
    );
    assert_eq!(st, 409);
    assert!(Path::new(&path).exists());
}
