//! An internal error while one chat's messages are read ends that chat and
//! nothing else (GF871). On the real binary: the tests' CLI sends a message
//! that makes the server panic, which only debug builds do.
#![cfg(all(unix, debug_assertions))]

mod common;

use std::path::PathBuf;
use std::time::Duration;

use claudius_core::paths::encode_project_dir;
use common::{Server, World, http, process_alive, read_pid, read_until, wait_until};

const LONG: Duration = Duration::from_secs(30);

fn chat(server: &Server, world: &World, pid_file: &PathBuf) -> (String, u32) {
    let _ = std::fs::remove_file(pid_file);
    let id = server.create_session(world);
    wait_until("the CLI", LONG, || read_pid(pid_file).is_some());
    (id, read_pid(pid_file).unwrap())
}

fn input(server: &Server, id: &str, text: &str) {
    let (st, body) = http(
        server.port,
        "POST",
        &format!("/api/sessions/{id}/input"),
        &format!(r#"{{"text":"{text}"}}"#),
    );
    assert_eq!(st, 200, "{body}");
}

fn say(server: &Server, id: &str, text: &str) {
    let mut sse = server.open_stream(id);
    input(server, id, text);
    read_until(&mut sse, &format!("echo:{text}"), LONG);
}

/// `at`: `lock` (inside the chat's lock) or `reader` (outside it).
fn one_chat_breaks(at: &str) {
    let world = World::new();
    let pid_file = world.root.path().join("cli.pid");
    let script = format!(
        r#"{{"turns": [{{"match": "break", "steps": [
            {{"type": "claudius_test_panic", "where": "{at}"}}, {{"$delay_ms": 60000}}]}}]}}"#
    );
    let env = [
        ("FAKE_CLAUDE_PID", pid_file.to_str().unwrap()),
        ("FAKE_CLAUDE_SCRIPT", &script),
    ];
    let server = Server::spawn(&world, &env);
    let (other, other_cli) = chat(&server, &world, &pid_file);
    let (broken, broken_cli) = chat(&server, &world, &pid_file);
    say(&server, &broken, "one");

    let mut sse = server.open_stream(&broken);
    input(&server, &broken, "break");
    let seen = read_until(&mut sse, r#""sessionEnded":true"#, LONG);
    assert!(seen.contains("internal error in this chat"), "{seen}");
    wait_until("its CLI's exit", LONG, || !process_alive(broken_cli));

    // Everyone else goes on.
    say(&server, &other, "two");
    assert!(process_alive(other_cli));
    let (st, list) = http(server.port, "GET", "/api/sessions", "");
    assert_eq!(st, 200, "{list}");

    // Its next message brings it back, with a new CLI.
    let _ = std::fs::remove_file(&pid_file);
    say(&server, &broken, "three");
    let new_cli = read_pid(&pid_file).expect("a new CLI");
    assert_ne!(new_cli, broken_cli);

    // Broken again, it can be deleted, and the exit is clean.
    let mut sse = server.open_stream(&broken);
    input(&server, &broken, "break");
    read_until(&mut sse, r#""sessionEnded":true"#, LONG);
    drop(sse);
    let project = encode_project_dir(world.project.to_str().unwrap());
    let file = world.config.join("projects").join(project);
    let file = file.join(format!("{broken}.jsonl"));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "{}\n").unwrap();
    let url = format!("/api/sessions/file/{broken}");
    let (st, body) = http(server.port, "DELETE", &url, "");
    assert_eq!(st, 200, "{body}");
    assert!(!file.exists());
    let locks = world.home.join(".claude/.claudius/session-locks");
    let held = || std::fs::read_dir(&locks).unwrap().flatten().count();
    assert_eq!(held(), 1, "the other chat's lock");
    let (status, log, _) = server.stop(LONG);
    assert!(status.success(), "{status}: {log}");
    for cli in [other_cli, new_cli] {
        assert!(!process_alive(cli), "CLI {cli} orphaned");
    }
    assert_eq!(held(), 0, "a lock is left");
}

#[test]
fn a_panic_in_the_reader_ends_that_chat_only() {
    one_chat_breaks("reader");
}

#[test]
fn a_panic_under_the_chats_lock_ends_that_chat_only() {
    one_chat_breaks("lock");
}
