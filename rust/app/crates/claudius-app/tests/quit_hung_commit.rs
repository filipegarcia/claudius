//! A commit and a push whose hooks never end (GF725): the quit gives them
//! their time, then ends them and leaves no process. A test binary of its own, with one test:
//! nothing starts in this process afterwards.

// The fake CLI and its process control are Unix only.
#![cfg(unix)]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use claudius_transport::Request;
use serde_json::json;
use world::{wait_for, world_env};

const LIMIT: Duration = Duration::from_secs(30);

fn git(repo: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_DIR")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn alive(pid: &str) -> bool {
    Command::new("kill")
        .args(["-0", pid])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success()
}

/// A repository whose `hook` starts a program, writes both their pids and
/// never ends.
fn repo_with_hook(repo: &Path, hook: &str) {
    git(repo, &["init", "-q", "-b", "main"]);
    for (k, v) in [
        ("user.name", "T"),
        ("user.email", "t@example.com"),
        ("commit.gpgsign", "false"),
        ("core.hooksPath", ".git/hooks"),
    ] {
        git(repo, &["config", k, v]);
    }
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    git(repo, &["add", "a.txt"]);
    let hook = repo.join(".git/hooks").join(hook);
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(
        &hook,
        "#!/bin/sh\ntrap '' INT\nsleep 600 &\necho $$ $! > .git/pids\nwait\n",
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn a_commit_and_a_push_that_hang_end_with_the_quit() {
    let w = world_env(test_bins::fake_claude(), &["Alpha", "Beta"], false, &[]);
    let projects = w.root.path().join("projects");
    let (commits, pushes) = (projects.join("alpha"), projects.join("beta"));
    repo_with_hook(&commits, "pre-commit");
    repo_with_hook(&pushes, "pre-push");
    git(&pushes, &["commit", "-q", "-m", "one"]);
    let remote = w.root.path().join("remote.git");
    git(
        w.root.path(),
        &["init", "-q", "--bare", remote.to_str().unwrap()],
    );
    git(
        &pushes,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );

    let post = |i: usize, route: &str, body: serde_json::Value| {
        let ws = &w.workspaces[i].id;
        let page = w.data.page(ws);
        let req = Request::post(format!("/api/workspaces/{ws}/git/{route}")).json(body.to_string());
        w.backend
            .handle()
            .spawn(async move { page.fetch(req).await })
    };
    let _commit = post(0, "commit", json!({"message": "never"}));
    let _push = post(1, "remote", json!({"op": "push"}));
    let mut pids: Vec<String> = vec![];
    for repo in [&commits, &pushes] {
        pids.extend(wait_for("the hook", LIMIT, || {
            let text = std::fs::read_to_string(repo.join(".git/pids")).ok()?;
            text.ends_with('\n').then(|| {
                let pids = text.split_whitespace().map(str::to_owned);
                pids.collect::<Vec<_>>()
            })
        }));
    }
    assert!(pids.len() == 4 && pids.iter().all(|p| alive(p)));

    let t0 = Instant::now();
    w.backend.quit();
    let took = t0.elapsed();
    // 6 s for the writes, 1.5 s from Ctrl-C to the kill, and the engine.
    assert!(took < Duration::from_secs(14), "{took:?}");
    for pid in &pids {
        wait_for("the hook's end", Duration::from_secs(2), || {
            (!alive(pid)).then_some(())
        });
    }
    // Not half made: the file is staged as before, and nothing is locked.
    assert_eq!(git(&commits, &["status", "--porcelain"]).trim(), "A  a.txt");
    assert!(!commits.join(".git/index.lock").exists());
    for refs in [commits.join(".git/refs/heads"), remote.join("refs/heads")] {
        assert!(std::fs::read_dir(refs).unwrap().next().is_none());
    }
}
