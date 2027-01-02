//! GF763: half an emoji (a lone surrogate) in the jobs, the accounts or a
//! stored agent is still there after another field is saved, as in the TS.
//! GF762: and in a message and its chat's events.

mod common;

use std::time::Duration;

use common::{Server, World, http, read_until};
use serde_json::json;

#[test]
fn a_save_of_another_field_keeps_half_an_emoji() {
    let world = World::new();
    let state = world.home.join(".claude");
    let jobs = state.join("claudius/schedule/jobs.json");
    let accounts = world.root.path().join("accounts");
    std::fs::create_dir_all(jobs.parent().unwrap()).unwrap();
    std::fs::create_dir_all(&accounts).unwrap();
    let cwd = world.project.display().to_string();
    let job = json!({"id": "j1", "name": "NAME", "cron": "0 5 * * *", "prompt": "p",
        "cwd": cwd, "enabled": false, "createdAt": 1, "updatedAt": 1});
    let half = |v: serde_json::Value| v.to_string().replace("NAME", r"a\ud83d");
    std::fs::write(&jobs, half(json!({"jobs": [job]}))).unwrap();
    let profile = json!({"id": "acc_1", "label": "NAME", "kind": "api-key", "secret": "sk-none",
        "createdAt": "2026-01-01T00:00:00.000Z"});
    let file = json!({"profiles": [profile], "activeProfileId": "acc_1"});
    std::fs::write(accounts.join("accounts.json"), half(file)).unwrap();

    let dir = accounts.display().to_string();
    let server = Server::spawn_with_scheduler(&world, &[("CLAUDIUS_ACCOUNTS_DIR", &dir)]);
    let call = |method: &str, path: &str, body: &str| {
        let (status, body) = http(server.port, method, path, body);
        assert_eq!(status, 200, "{method} {path}: {body}");
        body
    };
    let kept = |text: &str, what: &str| assert!(text.contains(r"a\ud83d"), "{what}: {text}");
    let read = |p: &std::path::Path| std::fs::read_to_string(p).unwrap();

    kept(
        &call("PATCH", "/api/schedule/j1", r#"{"prompt":"q"}"#),
        "the changed job",
    );
    kept(&read(&jobs), "jobs.json");
    kept(&call("GET", "/api/schedule", ""), "the jobs");

    let body = r#"{"autoRotateOnRateLimit":true}"#;
    kept(&call("PATCH", "/api/accounts", body), "the accounts");
    kept(&read(&accounts.join("accounts.json")), "accounts.json");

    let agent = json!({"cwd": cwd, "name": "helper",
        "definition": {"description": "d", "prompt": "NAME"}});
    kept(
        &call("PUT", "/api/agents/db", &half(agent)),
        "the saved agent",
    );
    let path = format!("/api/agents/db?cwd={cwd}");
    kept(&call("GET", &path, ""), "the stored agents");
}

#[test]
fn a_chat_sends_half_an_emoji_as_its_escape() {
    let world = World::new();
    let server = Server::spawn(&world, &[]);
    let id = server.create_session(&world);
    let mut events = server.open_stream(&id);
    let input = format!("/api/sessions/{id}/input");
    let (status, body) = http(server.port, "POST", &input, r#"{"text":"half \ud83d"}"#);
    assert_eq!(status, 200, "{body}");
    let got = read_until(&mut events, r"half \ud83d", Duration::from_secs(20));
    assert!(got.contains(r"half \ud83d"), "{got}");
}
