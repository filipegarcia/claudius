//! CC 2.1.317 on the real binary (R14n): a switch to plan with no prompt
//! after it survives a server restart, because `POST /api/sessions` with
//! `resume` (and no mode of its own) picks the newer of the session's
//! recorded switch and its transcript's last stamp (`resumePermissionMode`).
#![cfg(unix)]

mod common;

use std::time::Duration;

use common::{Server, World, http};
use serde_json::{Value, json};

fn mode(server: &Server, id: &str) -> String {
    let (st, body) = http(server.port, "GET", &format!("/api/sessions/{id}/mode"), "");
    assert_eq!(st, 200, "{body}");
    serde_json::from_str::<Value>(&body).unwrap()["mode"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// The session's transcript (`projectRoot(cwd)/<id>.jsonl`) with one prompt
/// in `mode`, stamped `offset_ms` from now.
fn transcript(world: &World, id: &str, mode: &str, offset_ms: i64) {
    let cwd = world.project.display().to_string();
    let at = chrono::DateTime::from_timestamp_millis(claudius_core::now_ms() + offset_ms)
        .unwrap()
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let line = json!({"type": "user", "permissionMode": mode, "timestamp": at, "cwd": cwd,
                      "message": {"role": "user", "content": "hi"}});
    // Where the mode is read (the home folder's), and the session's folder
    // (the config dir's).
    for base in [world.home.join(".claude"), world.config.clone()] {
        let dir = base
            .join("projects")
            .join(claudius_core::paths::encode_project_dir(&cwd));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{id}.jsonl")), format!("{line}\n")).unwrap();
    }
}

/// Resumes `id`; the mode it starts in is the one `?resume=1` named before,
/// while the plain route has no session to answer for.
fn resume(server: &Server, world: &World, id: &str) {
    let get = |q: &str| {
        http(
            server.port,
            "GET",
            &format!("/api/sessions/{id}/mode{q}"),
            "",
        )
    };
    assert_eq!(get("").0, 404);
    let (st, text) = get("?resume=1");
    assert_eq!(st, 200, "{text}");
    let expected = serde_json::from_str::<Value>(&text).unwrap()["mode"].clone();
    assert_eq!(get("").0, 404, "asking starts nothing");
    let body = json!({"resume": id, "cwd": world.project.display().to_string()});
    let (st, text) = http(server.port, "POST", "/api/sessions", &body.to_string());
    assert_eq!(st, 200, "{text}");
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap()["id"], id);
    assert_eq!(expected, mode(server, id));
}

#[test]
fn a_restart_keeps_a_switch_made_after_the_last_prompt() {
    let world = World::new();
    let env = [("FAKE_CLAUDE_SCRIPT", "{}")];
    let server = Server::spawn(&world, &env);
    let id = server.create_session(&world);
    let (st, body) = http(
        server.port,
        "POST",
        &format!("/api/sessions/{id}/mode"),
        r#"{"mode":"plan"}"#,
    );
    assert_eq!(st, 200, "{body}");
    server.stop(Duration::from_secs(20));

    // The last prompt ran in default a minute before the switch: the
    // restarted server revives the session in plan.
    transcript(&world, &id, "default", -60_000);
    let server = Server::spawn(&world, &env);
    resume(&server, &world, &id);
    assert_eq!(mode(&server, &id), "plan");
    server.stop(Duration::from_secs(20));

    // A prompt after the switch (in default) wins: the workspace default.
    transcript(&world, &id, "default", 60_000);
    let server = Server::spawn(&world, &env);
    resume(&server, &world, &id);
    assert_eq!(mode(&server, &id), "default");
    server.stop(Duration::from_secs(20));
}

/// GF551: the model picked for the chat, where the request names none.
#[test]
fn a_restart_keeps_the_chats_own_model() {
    let world = World::new();
    let argv = world.root.path().join("argv");
    let env = [
        ("FAKE_CLAUDE_SCRIPT", "{}"),
        ("FAKE_CLAUDE_ARGV", argv.to_str().unwrap()),
    ];
    let server = Server::spawn(&world, &env);
    let id = server.create_session(&world);
    let (st, body) = http(
        server.port,
        "POST",
        &format!("/api/sessions/{id}/model"),
        r#"{"model":"picked-model"}"#,
    );
    assert_eq!(st, 200, "{body}");
    server.stop(Duration::from_secs(20));
    transcript(&world, &id, "default", -60_000);

    let started_with = |extra: Value| {
        let server = Server::spawn(&world, &env);
        let mut body = json!({"resume": id, "cwd": world.project.display().to_string()});
        body.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let (st, text) = http(server.port, "POST", "/api/sessions", &body.to_string());
        assert_eq!(st, 200, "{text}");
        // The CLI answers only once it has written its argv.
        mode(&server, &id);
        common::wait_until("the CLI", Duration::from_secs(20), || {
            std::fs::read_to_string(&argv).is_ok_and(|a| a.contains(&id))
        });
        server.stop(Duration::from_secs(20));
        std::fs::read_to_string(&argv).unwrap()
    };
    let args = started_with(json!({}));
    assert!(args.contains("picked-model"), "{args}");
    let args = started_with(json!({"model": "asked-model"}));
    assert!(!args.contains("picked-model"), "{args}");
}

/// GF94: only a request without the key keeps the chat's mode.
#[test]
fn a_null_mode_is_an_answer() {
    let world = World::new();
    let env = [("FAKE_CLAUDE_SCRIPT", "{}")];
    let server = Server::spawn(&world, &env);
    let id = server.create_session(&world);
    let path = format!("/api/sessions/{id}/mode");
    let (st, body) = http(server.port, "POST", &path, r#"{"mode":"plan"}"#);
    assert_eq!(st, 200, "{body}");
    server.stop(Duration::from_secs(20));
    transcript(&world, &id, "default", -60_000);
    let server = Server::spawn(&world, &env);
    let cwd = world.project.display().to_string();
    let body = json!({"resume": id, "cwd": cwd, "permissionMode": null});
    let (st, text) = http(server.port, "POST", "/api/sessions", &body.to_string());
    assert_eq!(st, 200, "{text}");
    assert_eq!(mode(&server, &id), "default");
    server.stop(Duration::from_secs(20));
}

/// GF67: the header the TS sends with a chat's stream.
#[test]
fn a_stream_asks_to_be_kept_alive() {
    use std::io::{Read, Write};
    let world = World::new();
    let server = Server::spawn(&world, &[("FAKE_CLAUDE_SCRIPT", "{}")]);
    let id = server.create_session(&world);
    let mut sse = std::net::TcpStream::connect(("127.0.0.1", server.port)).unwrap();
    write!(
        sse,
        "GET /api/sessions/{id}/stream HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"
    )
    .unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut byte = [0];
        sse.read_exact(&mut byte).unwrap();
        head.push(byte[0]);
    }
    let head = String::from_utf8(head).unwrap().to_lowercase();
    assert!(head.contains("connection: keep-alive"), "{head}");
    drop(sse);
    server.stop(Duration::from_secs(20));
}
