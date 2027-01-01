//! Integration tests for R14z8:
//! - `inheritForkWorktree` (CC 2.1.341): a fork made without `worktree: true`
//!   (such as a rewind) copies its source session's fork-worktree association
//!   into `index.json` so resuming it stays in that worktree instead of the
//!   main checkout its transcript starts in.
//! - `fork_worktree_cwd` with a non-string `sourceCwd`: still resumes in the
//!   worktree `cwd` and matches no workspace (matching TS).
#![cfg(unix)]

mod common;

use std::path::Path;
use std::process::Command;

use common::{Server, World, http};
use serde_json::{Value, json};

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

fn init_repo(dir: &Path) {
    git(dir, &["init", "-q"]);
    for (k, v) in [
        ("user.email", "t@t.co"),
        ("user.name", "T"),
        ("commit.gpgsign", "false"),
    ] {
        git(dir, &["config", k, v]);
    }
    std::fs::write(dir.join("README.md"), "hello\n").unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "init"]);
}

fn encode_project_dir(p: &str) -> String {
    p.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

fn post_json(port: u16, path: &str, payload: &Value) -> (u16, Value) {
    let (status, body) = http(port, "POST", path, &payload.to_string());
    let v: Value = serde_json::from_str(&body)
        .unwrap_or_else(|e| panic!("invalid JSON ({e}) for {path} (status {status}): {body}"));
    (status, v)
}

#[test]
fn rewound_fork_inherits_worktree_and_resumes_in_it() {
    let world = World::new();
    init_repo(&world.project);
    let repo_str = world.project.to_str().unwrap();

    // Seed a transcript for the source session on the main checkout.
    let source_id = "11111111-1111-4111-8111-111111111111";
    let msg_id = "22222222-2222-4222-8222-222222222222";
    let pdir = world
        .config
        .join("projects")
        .join(encode_project_dir(repo_str));
    std::fs::create_dir_all(&pdir).unwrap();
    let transcript = format!(
        "{}\n",
        json!({
            "type": "user",
            "uuid": msg_id,
            "parentUuid": null,
            "sessionId": source_id,
            "cwd": repo_str,
            "timestamp": "2026-01-01T00:00:00.000Z",
            "message": { "role": "user", "content": "hi" }
        })
    );
    std::fs::write(pdir.join(format!("{source_id}.jsonl")), transcript).unwrap();

    let srv = Server::spawn(&world, &[]);

    // Register the repo as a workspace so `resolveTrustedCwd` trusts it.
    let (st, _) = post_json(
        srv.port,
        "/api/workspaces",
        &json!({ "name": "repo", "rootPath": repo_str }),
    );
    assert!(st == 200 || st == 201, "create workspace status {st}");

    // 1. `/fork` with `worktree: true` creates a fork worktree.
    let (st, wt_fork) = post_json(
        srv.port,
        "/api/sessions/fork",
        &json!({ "sessionId": source_id, "worktree": true, "cwd": repo_str }),
    );
    assert_eq!(st, 200, "wt fork: {wt_fork}");
    let wt_fork_id = wt_fork["sessionId"].as_str().unwrap().to_owned();
    let wt_path = wt_fork["worktree"]["path"].as_str().unwrap().to_owned();
    assert!(Path::new(&wt_path).is_dir());

    // 2. Rewind-style fork (`worktree` omitted) inherits the worktree.
    let (st, rewound) = post_json(
        srv.port,
        "/api/sessions/fork",
        &json!({ "sessionId": wt_fork_id }),
    );
    assert_eq!(st, 200, "rewound fork: {rewound}");
    assert!(rewound["worktree"].is_null());
    let rewound_id = rewound["sessionId"].as_str().unwrap().to_owned();

    // 3. Fork with `worktree: true` but no `cwd` does NOT inherit the worktree
    // (matches TS `if (body.worktree && typeof body.cwd === "string") ... else if (!body.worktree)`).
    let (st, no_cwd) = post_json(
        srv.port,
        "/api/sessions/fork",
        &json!({ "sessionId": wt_fork_id, "worktree": true }),
    );
    assert_eq!(st, 200, "no_cwd fork: {no_cwd}");
    let no_cwd_id = no_cwd["sessionId"].as_str().unwrap().to_owned();

    let index_path = world
        .home
        .join(".claude/.claudius/fork-worktrees/index.json");
    let index: Value =
        serde_json::from_str(&std::fs::read_to_string(&index_path).unwrap()).unwrap();
    assert_eq!(index["forks"][&wt_fork_id]["cwd"], wt_path);
    assert_eq!(index["forks"][&rewound_id]["cwd"], wt_path);
    assert_eq!(index["forks"][&rewound_id]["sourceCwd"], repo_str);
    assert!(index["forks"].get(&no_cwd_id).is_none());

    // 4. Resuming the rewound fork opens in the inherited worktree, not `repo_str`.
    let (st, resumed) = post_json(srv.port, "/api/sessions", &json!({ "resume": rewound_id }));
    assert_eq!(st, 200, "resume rewound: {resumed}");
    assert_eq!(resumed["cwd"], wt_path);

    // 5. Nor does it once the worktree is gone (GF498): the start says so.
    srv.stop(std::time::Duration::from_secs(20));
    std::fs::remove_dir_all(&wt_path).unwrap();
    let srv = Server::spawn(&world, &[]);
    let (st, resumed) = post_json(srv.port, "/api/sessions", &json!({ "resume": rewound_id }));
    assert_eq!(st, 200, "{resumed}");
    assert_eq!(resumed["cwd"], wt_path);
    assert!(!Path::new(&wt_path).exists());
}

#[test]
fn resume_with_non_string_source_cwd_uses_worktree_and_matches_no_workspace() {
    let world = World::new();
    let repo_str = world.project.to_str().unwrap();

    let wt_dir = world
        .home
        .join(".claude/.claudius/fork-worktrees/fork-deadbeef");
    std::fs::create_dir_all(&wt_dir).unwrap();
    let wt_str = wt_dir.to_str().unwrap();

    let resume_id = "33333333-3333-4333-8333-333333333333";
    let index_path = world
        .home
        .join(".claude/.claudius/fork-worktrees/index.json");
    std::fs::write(
        &index_path,
        json!({
            "version": 1,
            "forks": {
                resume_id: {
                    "cwd": wt_str,
                    "branch": "claudius/fork-33333333",
                    "sourceCwd": 123
                }
            }
        })
        .to_string(),
    )
    .unwrap();

    let srv = Server::spawn(&world, &[]);

    // Register a workspace with a distinctive default model; non-string sourceCwd must not match it.
    let (st, _) = post_json(
        srv.port,
        "/api/workspaces",
        &json!({
            "name": "repo",
            "rootPath": repo_str,
            "defaults": { "model": "claude-custom-workspace-default" }
        }),
    );
    assert!(st == 200 || st == 201, "create workspace status {st}");

    let (st, created) = post_json(srv.port, "/api/sessions", &json!({ "resume": resume_id }));
    assert_eq!(st, 200, "resume with non-string sourceCwd: {created}");
    assert_eq!(created["cwd"], wt_str);
    assert_ne!(created["model"], "claude-custom-workspace-default");
}
