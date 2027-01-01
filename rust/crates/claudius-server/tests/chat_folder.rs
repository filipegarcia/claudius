//! GF513: a chat in a worktree of its own names its folder for the files and
//! the changes of a workspace.
#![cfg(unix)]

mod common;

use std::process::Command;

use common::{Server, World, http};
use serde_json::{Value, json};

const CHAT: &str = "33333333-3333-4333-8333-333333333333";

fn git(dir: &str, args: &[&str]) {
    let mut cmd = Command::new("git");
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(k);
        }
    }
    let out = cmd
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .args(["-c", "user.name=a", "-c", "user.email=a@b", "-C", dir])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
}

#[test]
fn a_forks_files_and_changes_are_its_worktrees() {
    let world = World::new();
    let main = world.project.canonicalize().unwrap().display().to_string();
    git(&main, &["init", "-q"]);
    std::fs::write(format!("{main}/a.txt"), "main").unwrap();
    git(&main, &["add", "a.txt"]);
    git(&main, &["commit", "-q", "-m", "x"]);
    let forks = world.home.join(".claude/.claudius/fork-worktrees");
    std::fs::create_dir_all(&forks).unwrap();
    let forks = forks.canonicalize().unwrap();
    let fork = forks.join("fork-7").display().to_string();
    git(&main, &["worktree", "add", "-q", &fork, "-b", "fork"]);
    let index = json!({"version": 1, "forks": {(CHAT): {
        "cwd": fork, "branch": "fork", "sourceCwd": main}}});
    std::fs::write(forks.join("index.json"), index.to_string()).unwrap();
    std::fs::write(format!("{fork}/a.txt"), "fork").unwrap();
    std::fs::write(format!("{fork}/b.html"), "<p>fork</p>").unwrap();

    let server = Server::spawn(&world, &[]);
    let call = |method: &str, path: &str, body: &str| http(server.port, method, path, body);
    let body = json!({"name": "w", "rootPath": main}).to_string();
    let (status, text) = call("POST", "/api/workspaces", &body);
    assert!(status < 300, "{status} {text}");
    let made: Value = serde_json::from_str(&text).unwrap();
    let ws = made["workspace"]["id"].as_str().or(made["id"].as_str());
    let ws = ws.unwrap().to_owned();
    let get = |path: String| {
        let (status, text) = call("GET", &format!("/api/workspaces/{path}"), "");
        (status, text)
    };

    let chat = format!("chat_{CHAT}");
    let (status, text) = get(format!("{ws}/files?path=a.txt&root={chat}"));
    assert!(status == 200 && text.contains("\"fork\""), "{text}");
    // As the cards' links and pictures name it.
    let (status, text) = get(format!("{chat}/files?path=a.txt"));
    assert_eq!(status, 200, "{text}");
    let (status, text) = get(format!("{chat}/files/preview/b.html"));
    assert!(status == 200 && text.contains("<p>fork</p>"), "{text}");
    let (_, text) = get(format!("{ws}/git/status?repo={chat}"));
    assert!(text.contains("a.txt") && text.contains("b.html"), "{text}");
    let (_, text) = get(format!(
        "{ws}/git/diff?path=a.txt&mode=worktree&repo={chat}"
    ));
    assert!(text.contains("+fork"), "{text}");
    // The workspace's own are as before.
    let (_, text) = get(format!("{ws}/git/status"));
    assert!(!text.contains("a.txt"), "{text}");

    for path in [
        format!("{chat}/files?path=../../../index.json"),
        format!("{ws}/files?path=../index.json&root={chat}"),
        format!("{ws}/files?path=a.txt&root=chat_{}", CHAT.replace('3', "4")),
        format!("{ws}/files?path=a.txt&root=chat_../fork-7"),
    ] {
        let (status, text) = get(path.clone());
        assert!(
            status == 400 || status == 403 || status == 404,
            "{path}: {status} {text}"
        );
    }
}
