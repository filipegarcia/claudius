//! GA121: the server killed (SIGKILL) in the middle of a turn or a fork, and
//! what the next start finds. `workspace_move_cut_off.rs` does the same for a
//! workspace move. Each kill waits for a sign that the step was reached,
//! never for a time.
#![cfg(unix)]

mod common;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use claudius_core::{paths, queue_db};
use common::{Server, World, http, process_alive, read_pid, read_until, wait_until};
use serde_json::{Value, json};

const LONG: Duration = Duration::from_secs(60);
const CHAT: &str = "5e3c2a1b-0d9f-4e8a-b7c6-d5e4f3a2b1d0";

fn post(server: &Server, path: &str, body: &Value) -> Value {
    let (status, text) = http(server.port, "POST", path, &body.to_string());
    assert!(status < 300, "{path}: {status} {text}");
    serde_json::from_str(&text).unwrap()
}

/// The chat's transcript, with one message in it.
fn transcript(world: &World) -> PathBuf {
    let cwd = world.project.to_str().unwrap();
    let line = json!({"type": "user", "uuid": "11111111-2222-4333-8444-555555555555",
        "parentUuid": null, "sessionId": CHAT, "cwd": cwd,
        "timestamp": "2027-01-01T00:00:00.000Z",
        "message": {"role": "user", "content": "before"}});
    let dir = world.config.join("projects");
    let dir = dir.join(paths::encode_project_dir(cwd));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("{CHAT}.jsonl"));
    std::fs::write(&file, format!("{line}\n")).unwrap();
    file
}

fn kill(mut server: Server) {
    server.child.kill().unwrap();
    server.child.wait().unwrap();
}

/// What the CLI read, of `type`.
fn read_by_cli(log: &Path, kind: &str) -> Vec<Value> {
    let text = std::fs::read_to_string(log).unwrap_or_default();
    text.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["type"] == kind)
        .collect()
}

/// Killed while Claude works, while it asks for permission, and after the
/// turn. The chat, its name and what waited in the queue are there at the
/// next start, the CLI the kill left is ended, nothing was allowed, and the
/// queue goes on in its order, each message once.
#[test]
fn a_turn_cut_off_at_any_step_loses_no_waiting_message() {
    let mut home = None;
    for step in ["working", "asking", "done"] {
        // One home for all: this process reads the chats' databases.
        let world = World::new();
        let home = home.get_or_insert_with(|| {
            assert!(paths::set_home_override(world.home.clone()));
            world.home.clone()
        });
        let at = |name: &str| world.root.path().join(name);
        let file = transcript(&world);
        let before = std::fs::read(&file).unwrap();
        let (events, pid) = (at("events"), at("pid"));
        let script = json!({"turns": [{"match": "first", "steps": match step {
            "working" => json!([{"$mark": "here"}, {"$wait_file": "never"}]),
            "asking" => json!([{"$control": {"subtype": "can_use_tool", "tool_name": "Bash",
                "input": {"command": "touch made"}, "tool_use_id": "t1"}}]),
            _ => json!([{"$text": "an answer"}]),
        }}]});
        let spawn = |script: &Value, log: &str| {
            let env = [
                ("CLAUDIUS_STATE_HOME", home.to_str().unwrap().to_owned()),
                ("FAKE_CLAUDE_SCRIPT", script.to_string()),
                ("FAKE_CLAUDE_EVENTS", events.display().to_string()),
                ("FAKE_CLAUDE_PID", pid.display().to_string()),
                ("FAKE_CLAUDE_LOG", at(log).display().to_string()),
            ];
            let env: Vec<_> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
            Server::spawn(&world, &env)
        };
        let resume = json!({"resume": CHAT, "cwd": world.project});
        let input = format!("/api/sessions/{CHAT}/input");

        let server = spawn(&script, "first.log");
        post(&server, "/api/sessions", &resume);
        let mut sse = server.open_stream(CHAT);
        post(&server, &input, &json!({"text": "first"}));
        match step {
            "working" => wait_until("the turn", LONG, || {
                std::fs::read_to_string(&events).is_ok_and(|t| t.contains("here"))
            }),
            "asking" => drop(read_until(&mut sse, "\"permission_request\"", LONG)),
            _ => drop(read_until(&mut sse, "an answer", LONG)),
        }
        let waiting: &[&str] = if step == "done" {
            &[]
        } else {
            &["second", "third"]
        };
        for text in waiting {
            let sent = post(&server, &input, &json!({"text": text}));
            assert_eq!(sent["queued"], true, "{step}: {sent}");
        }
        let name = json!({"sessionId": CHAT, "title": "its name", "dir": world.project});
        post(&server, "/api/sessions/rename", &name);
        let named = std::fs::read(&file).unwrap();
        assert!(named.starts_with(&before));
        let left = read_pid(&pid).expect("the CLI's pid");
        kill(server);

        let cwd = world.project.to_str().unwrap();
        let queue = || -> Vec<String> {
            let rows = queue_db::read_queue(cwd, CHAT).unwrap();
            rows.iter()
                .map(|r| r.text.as_str().unwrap().into())
                .collect()
        };
        assert_eq!(queue(), waiting, "{step}");

        let server = spawn(&json!({}), "second.log");
        let (status, chats) = http(server.port, "GET", "/api/sessions/all", "");
        assert_eq!(status, 200, "{chats}");
        assert!(
            chats.contains(CHAT) && chats.contains("its name"),
            "{step}: {chats}"
        );
        post(&server, "/api/sessions", &resume);
        assert!(!process_alive(left), "{step}: two CLIs for one chat");
        assert!(read_by_cli(&at("first.log"), "control_response").is_empty());
        post(&server, &input, &json!({"text": "fourth"}));
        let log = at("second.log");
        let prompts = || -> Vec<String> {
            let users = read_by_cli(&log, "user");
            users
                .iter()
                .map(|v| v["message"]["content"].as_str().unwrap().into())
                .collect()
        };
        wait_until("the rest of the queue", LONG, || {
            prompts().len() > waiting.len() && queue().is_empty()
        });
        assert_eq!(prompts(), [waiting, &["fourth"]].concat(), "{step}");
        let now = std::fs::read(&file).unwrap();
        assert!(now.starts_with(&named), "{step}: the transcript changed");
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

/// Killed while git makes the new worktree, which a `post-checkout` hook
/// holds. The chat and its checkout are as they were, the earlier fork still
/// opens in its own worktree, the new one has the whole chat, and forking
/// again works.
#[test]
fn a_fork_cut_off_while_its_worktree_is_made_harms_no_chat() {
    let world = World::new();
    let repo = &world.project;
    git(repo, &["init", "-q"]);
    for (key, value) in [
        ("user.email", "t@example.com"),
        ("user.name", "T"),
        ("commit.gpgsign", "false"),
    ] {
        git(repo, &["config", key, value]);
    }
    let hooks = world.root.path().join("hooks");
    std::fs::create_dir(&hooks).unwrap();
    git(repo, &["config", "core.hooksPath", hooks.to_str().unwrap()]);
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    git(repo, &["add", "a.txt"]);
    git(repo, &["commit", "-q", "-m", "first"]);
    let file = transcript(&world);
    let (chat, head) = (
        std::fs::read(&file).unwrap(),
        git(repo, &["log", "--all", "--oneline"]),
    );
    let chats = || -> Vec<PathBuf> {
        let dir = std::fs::read_dir(file.parent().unwrap()).unwrap();
        let mut files: Vec<PathBuf> = dir.map(|e| e.unwrap().path()).collect();
        files.retain(|p| p.extension().is_some_and(|e| e == "jsonl"));
        files
    };
    let body = json!({"sessionId": CHAT, "worktree": true, "cwd": repo});

    let server = Server::spawn(&world, &[]);
    post(
        &server,
        "/api/workspaces",
        &json!({"name": "repo", "rootPath": repo}),
    );
    let earlier = post(&server, "/api/sessions/fork", &body);
    assert!(earlier["worktree"]["path"].is_string(), "{earlier}");
    let known = chats();

    let (held, go) = (world.root.path().join("held"), world.root.path().join("go"));
    let hook = format!(
        "#!/bin/sh\n: > '{}'\nn=0\nwhile [ ! -e '{}' ] && [ $n -lt 600 ]; do sleep 0.1; n=$((n+1)); done\n",
        held.display(),
        go.display()
    );
    std::fs::write(hooks.join("post-checkout"), hook).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(
        hooks.join("post-checkout"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let mut asked = std::net::TcpStream::connect(("127.0.0.1", server.port)).unwrap();
    let request = common::request_bytes(
        "POST",
        "/api/sessions/fork",
        common::Payload::Json(body.to_string().as_bytes()),
    );
    std::io::Write::write_all(&mut asked, &request).unwrap();
    wait_until("git's hook", LONG, || held.exists());
    kill(server);
    // Its answer is lost with the server.
    let _ = asked.read_to_end(&mut Vec::new());
    std::fs::write(&go, "").unwrap();

    assert_eq!(std::fs::read(&file).unwrap(), chat);
    assert_eq!(git(repo, &["log", "--all", "--oneline"]), head);
    assert_eq!(git(repo, &["status", "--porcelain", "-uno"]), "");
    let new: Vec<PathBuf> = chats().into_iter().filter(|p| !known.contains(p)).collect();
    assert_eq!(new.len(), 1, "{new:?}");
    let text = std::fs::read_to_string(&new[0]).unwrap();
    assert!(text.ends_with('\n') && text.contains("before"), "{text}");
    for line in text.lines() {
        serde_json::from_str::<Value>(line).unwrap_or_else(|e| panic!("{e}: {line}"));
    }

    let server = Server::spawn(&world, &[]);
    let opened = post(
        &server,
        "/api/sessions",
        &json!({"resume": earlier["sessionId"]}),
    );
    assert_eq!(opened["cwd"], earlier["worktree"]["path"]);
    let cut = new[0].file_stem().unwrap().to_str().unwrap();
    post(&server, "/api/sessions", &json!({"resume": cut}));
    let again = post(&server, "/api/sessions/fork", &body);
    assert!(again["worktree"]["path"].is_string(), "{again}");
}
