//! A commit whose hook never ends (GF725): the quit gives it its time, then
//! ends it and leaves no process. A test binary of its own, with one test:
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

#[test]
fn a_commit_that_hangs_ends_with_the_quit() {
    let w = world_env(test_bins::fake_claude(), &["Alpha"], false, &[]);
    let ws = w.workspaces[0].id.clone();
    let repo = w.root.path().join("projects/alpha");
    git(&repo, &["init", "-q", "-b", "main"]);
    for (k, v) in [
        ("user.name", "T"),
        ("user.email", "t@example.com"),
        ("commit.gpgsign", "false"),
        ("core.hooksPath", ".git/hooks"),
    ] {
        git(&repo, &["config", k, v]);
    }
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    git(&repo, &["add", "a.txt"]);
    let (hook, pids) = (repo.join(".git/hooks/pre-commit"), repo.join(".git/pids"));
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(
        &hook,
        "#!/bin/sh\ntrap '' INT\nsleep 600 &\necho $$ $! > .git/pids\nwait\n",
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();

    let page = w.data.page(&ws);
    let req = Request::post(format!("/api/workspaces/{ws}/git/commit"))
        .json(json!({"message": "never"}).to_string());
    let _commit = w
        .backend
        .handle()
        .spawn(async move { page.fetch(req).await });
    let pids: Vec<String> = wait_for("the hook", LIMIT, || {
        let text = std::fs::read_to_string(&pids).ok()?;
        text.ends_with('\n')
            .then(|| text.split_whitespace().map(str::to_owned).collect())
    });
    assert!(pids.len() == 2 && pids.iter().all(|p| alive(p)));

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
    assert_eq!(git(&repo, &["status", "--porcelain"]).trim(), "A  a.txt");
    assert!(!repo.join(".git/index.lock").exists());
    assert!(
        std::fs::read_dir(repo.join(".git/refs/heads"))
            .unwrap()
            .next()
            .is_none()
    );
}
