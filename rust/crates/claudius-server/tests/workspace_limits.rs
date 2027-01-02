//! A chat that goes on runs with its workspace's settings, whichever way it
//! starts: from the page, or for a request that needs its process
//! (`/context`); in the workspace's folder, in a worktree of it or in a
//! fork's, also when the workspace is a folder inside its repository, was
//! moved, or is opened through a link.
#![cfg(unix)]

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use common::{Server, World, http, wait_until};
use serde_json::{Value, json};

fn git(dir: &Path, args: &[&str]) {
    let mut git = Command::new("git");
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            git.env_remove(name);
        }
    }
    let out = git
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

fn call(port: u16, method: &str, path: &str, body: &Value) -> Value {
    let (status, text) = http(port, method, path, &body.to_string());
    assert!(status < 300, "{method} {path}: {status} {text}");
    serde_json::from_str(&text).unwrap()
}

/// A saved chat of `cwd`.
fn chat(world: &World, n: u8, cwd: &Path) -> String {
    chat_with_id(
        world,
        &format!("11111111-1111-4111-8111-1111111111{n:02}"),
        cwd,
    )
}

fn chat_with_id(world: &World, id: &str, cwd: &Path) -> String {
    let cwd = cwd.to_str().unwrap();
    let name: String = cwd
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let dir = world.config.join("projects").join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let line = json!({
        "type": "user", "uuid": "22222222-2222-4222-8222-222222222222",
        "parentUuid": null, "sessionId": id, "cwd": cwd,
        "timestamp": "2026-01-01T00:00:00.000Z",
        "message": {"role": "user", "content": "hi"},
    });
    std::fs::write(dir.join(format!("{id}.jsonl")), format!("{line}\n")).unwrap();
    id.to_owned()
}

struct Fixture {
    world: World,
    server: Server,
    argv: PathBuf,
    env: PathBuf,
}

impl Fixture {
    fn new() -> Fixture {
        Fixture::of(World::new())
    }

    fn of(world: World) -> Fixture {
        let (argv, env) = (
            world.root.path().join("argv"),
            world.root.path().join("env"),
        );
        let server = Server::spawn(
            &world,
            &[
                ("FAKE_CLAUDE_ARGV", argv.to_str().unwrap()),
                ("FAKE_CLAUDE_ENV", env.to_str().unwrap()),
            ],
        );
        Fixture {
            world,
            server,
            argv,
            env,
        }
    }

    fn workspace(&self, root: &Path) -> String {
        let body = json!({"name": "w", "rootPath": root, "defaults": {
            "restrictedMode": true, "sandboxEnabled": true, "maxTurns": 7, "maxBudgetUsd": 3,
        }});
        let made = call(self.server.port, "POST", "/api/workspaces", &body);
        let ws = made.get("workspace").unwrap_or(&made);
        ws["id"].as_str().unwrap().to_owned()
    }

    /// `id` is started each way, and what its CLI got is checked.
    fn has_its_limits(&self, id: &str, what: &str) {
        for way in ["create", "context"] {
            for file in [&self.argv, &self.env] {
                let _ = std::fs::remove_file(file);
            }
            if way == "create" {
                let made = json!({ "resume": id });
                call(self.server.port, "POST", "/api/sessions", &made);
            } else {
                let path = format!("/api/sessions/{id}/context");
                http(self.server.port, "GET", &path, "");
            }
            let read = |file: &PathBuf| std::fs::read_to_string(file).unwrap_or_default();
            wait_until("the CLI", Duration::from_secs(20), || {
                read(&self.argv).contains(id) && !read(&self.env).is_empty()
            });
            let (argv, env) = (read(&self.argv), read(&self.env));
            // (Not shown: it is the developer's environment too.)
            let restricted = env.contains(r#""CLAUDE_CODE_RESTRICTED":"1""#);
            assert!(restricted, "{what}, {way}: not restricted");
            for want in ["--max-turns", "--max-budget-usd", "sandbox"] {
                assert!(argv.contains(want), "{what}, {way}: no {want} in {argv}");
            }
            let path = format!("/api/sessions/{id}/dev-reap");
            http(self.server.port, "POST", &path, "{}");
        }
    }

    fn fork(&self, of: &str, cwd: &Path) -> String {
        let body = json!({"sessionId": of, "worktree": true, "cwd": cwd});
        let fork = call(self.server.port, "POST", "/api/sessions/fork", &body);
        assert!(fork["worktree"]["path"].is_string(), "{fork}");
        fork["sessionId"].as_str().unwrap().to_owned()
    }
}

fn repository(dir: &Path) {
    std::fs::create_dir_all(dir.join("app")).unwrap();
    std::fs::write(dir.join("app/f"), "x").unwrap();
    git(dir, &["init", "-q"]);
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-qm", "base"]);
}

#[test]
fn a_chat_in_the_folder_a_link_or_a_worktree_has_its_limits() {
    let f = Fixture::new();
    let root = f.world.project.clone();
    repository(&root);
    let link = f.world.root.path().canonicalize().unwrap().join("link");
    std::os::unix::fs::symlink(&root, &link).unwrap();
    f.workspace(&link);
    f.has_its_limits(&chat(&f.world, 1, &root), "link");
    // On a disk that takes them as one folder.
    for (n, name) in [(3, "Caf\u{e9}"), (4, "Cafe\u{301}")] {
        let dir = f.world.root.path().canonicalize().unwrap().join(name);
        let _ = std::fs::create_dir(&dir);
        let other = dir
            .parent()
            .unwrap()
            .join(if n == 3 { "cAF\u{e9}" } else { "caf\u{e9}" });
        if !other.exists() {
            continue;
        }
        if n == 3 {
            f.workspace(&other);
        }
        let real = other.canonicalize().unwrap();
        f.has_its_limits(&chat(&f.world, n, &real), name);
    }
    let linked = root.join("linked");
    git(&root, &["worktree", "add", "-q", linked.to_str().unwrap()]);
    f.has_its_limits(&chat(&f.world, 2, &linked), "worktree");
    f.server.stop(Duration::from_secs(20));
}

#[test]
fn a_fork_has_the_limits_of_a_workspace_inside_its_repository_and_of_a_moved_one() {
    fork_and_move(Fixture::new());
}

/// As a `~/.claude` kept with the dotfiles is: git lists the forks' worktrees
/// by their real path once they were repaired.
#[test]
fn a_fork_has_them_also_when_the_folder_of_the_forks_is_a_link() {
    let world = World::new();
    for dir in [&world.home, &world.config] {
        let real = dir.with_extension("real");
        std::fs::rename(dir, &real).unwrap();
        std::os::unix::fs::symlink(&real, dir).unwrap();
    }
    fork_and_move(Fixture::of(world));
}

fn fork_and_move(f: Fixture) {
    repository(&f.world.project);
    let app = f.world.project.join("app");
    let ws = f.workspace(&app);
    let fork = f.fork(&chat(&f.world, 1, &app), &app);
    f.has_its_limits(&fork, "fork");
    let body = json!({ "sessionId": fork });
    let second = call(f.server.port, "POST", "/api/sessions/fork", &body);
    f.has_its_limits(second["sessionId"].as_str().unwrap(), "fork of a fork");

    let moved = f.world.root.path().canonicalize().unwrap().join("moved");
    std::fs::rename(&f.world.project, &moved).unwrap();
    git(&moved, &["worktree", "repair"]);
    let body = json!({"rootPath": moved.join("app")});
    call(
        f.server.port,
        "PATCH",
        &format!("/api/workspaces/{ws}"),
        &body,
    );
    // What was accepted or listed for the old folder is kept for 5 s.
    std::thread::sleep(Duration::from_secs(6));
    f.has_its_limits(&fork, "moved");
    f.server.stop(Duration::from_secs(20));
}

/// Two workspaces have the folder, the second through a link.
#[test]
fn a_chat_has_the_limits_of_its_own_workspace_on_a_shared_folder() {
    let f = Fixture::new();
    let root = f.world.project.clone();
    let link = f.world.root.path().canonicalize().unwrap().join("link");
    std::os::unix::fs::symlink(&root, &link).unwrap();
    let port = f.server.port;
    let body = json!({"name": "open", "rootPath": root});
    let open = call(port, "POST", "/api/workspaces", &body);
    let open = open["id"].as_str().unwrap().to_owned();
    let limited = f.workspace(&link);
    let body = json!({"defaults": {
        "restrictedMode": true, "sandboxEnabled": true, "maxTurns": 7, "maxBudgetUsd": 3,
        "permissionMode": "plan",
    }});
    call(port, "PATCH", &format!("/api/workspaces/{limited}"), &body);
    // Started in the second, it goes on with its limits.
    let made = json!({ "workspaceId": limited });
    let made = call(port, "POST", "/api/sessions", &made);
    let id = made["id"].as_str().unwrap();
    http(port, "POST", &format!("/api/sessions/{id}/dev-reap"), "{}");
    let kept = chat_with_id(&f.world, id, &root);
    let (_, shown) = http(
        port,
        "GET",
        &format!("/api/sessions/{kept}/mode?resume=1"),
        "",
    );
    assert!(shown.contains(r#""mode":"plan""#), "{shown}");
    f.has_its_limits(&kept, "started in it");
    // One without a record: the request says which, else the limits hold.
    let old = chat(&f.world, 1, &root);
    f.has_its_limits(&old, "unknown");
    let _ = std::fs::remove_file(&f.env);
    let body = json!({ "resume": old, "workspaceId": open });
    call(port, "POST", "/api/sessions", &body);
    let env = || std::fs::read_to_string(&f.env).unwrap_or_default();
    wait_until("the CLI", Duration::from_secs(20), || !env().is_empty());
    let restricted = env().contains(r#""CLAUDE_CODE_RESTRICTED":"1""#);
    assert!(!restricted, "the request names the other workspace");
    f.server.stop(Duration::from_secs(20));
}

#[test]
fn unreadable_workspace_settings_start_nothing() {
    let f = Fixture::new();
    let root = f.world.project.clone();
    f.workspace(&root);
    let id = chat(&f.world, 1, &root);
    let file = f.world.home.join(".claude/.claudius/workspaces.json");
    assert!(file.exists());
    std::fs::write(&file, "{").unwrap();
    let body = json!({ "resume": id }).to_string();
    let (status, text) = http(f.server.port, "POST", "/api/sessions", &body);
    assert_eq!(status, 500, "{text}");
    assert!(text.contains("can't be read"), "{text}");
    // A new chat, for the workspace the window names or the last one.
    for body in ["{}", r#"{"workspaceId":"wks_1"}"#] {
        let (status, text) = http(f.server.port, "POST", "/api/sessions", body);
        assert_eq!(status, 500, "{text}");
        assert!(text.contains("can't be read"), "{text}");
    }
    http(
        f.server.port,
        "GET",
        &format!("/api/sessions/{id}/context"),
        "",
    );
    assert!(!f.argv.exists());
    f.server.stop(Duration::from_secs(20));
}
