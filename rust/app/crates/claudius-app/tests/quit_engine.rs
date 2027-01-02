//! What the quit does to the engine (GF725, GF185): a commit whose hook
//! still runs is through, a CLI that ignores SIGTERM and a `!` command are
//! gone, and the quit returns in time. A test binary of its own, with one
//! test: nothing starts in this process afterwards.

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

use claudius_app::data::ShellData;
use claudius_transport::Request;
use futures::executor::block_on;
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
fn the_quit_finishes_a_commit_and_leaves_no_process() {
    let pid_dir = tempfile::tempdir().unwrap();
    let cli = pid_dir.path().join("cli.pid");
    let deaf = r#"{"on_eof": [{"$delay_ms": 60000}], "on_sigterm": "ignore"}"#;
    let w = world_env(
        test_bins::fake_claude(),
        &["Alpha"],
        false,
        &[
            ("FAKE_CLAUDE_PID", cli.to_str().unwrap()),
            ("FAKE_CLAUDE_SCRIPT", deaf),
        ],
    );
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
    let (hook, began) = (repo.join(".git/hooks/pre-commit"), repo.join(".git/began"));
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, "#!/bin/sh\ntouch .git/began\nsleep 2\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();

    let sid = block_on(w.data.create_session(&ws)).unwrap();
    let pid = |file: &Path| {
        wait_for("a pid", LIMIT, || {
            let text = std::fs::read_to_string(file).ok()?;
            Some(text.trim().to_owned()).filter(|t| !t.is_empty())
        })
    };
    let post = |url: String, body: serde_json::Value| {
        let page = w.data.page(&ws);
        let req = Request::post(url).json(body.to_string());
        w.backend
            .handle()
            .spawn(async move { page.fetch(req).await })
    };
    let shell = pid_dir.path().join("shell.pid");
    let command = format!("echo $$ > '{}'; exec sleep 60", shell.display());
    let _bash = post(
        format!("/api/sessions/{sid}/bash"),
        json!({"command": command}),
    );
    let (cli, shell) = (pid(&cli), pid(&shell));
    assert!(alive(&cli) && alive(&shell));
    let _commit = post(
        format!("/api/workspaces/{ws}/git/commit"),
        json!({"message": "kept"}),
    );
    wait_for("the hook", LIMIT, || began.exists().then_some(()));

    let t0 = Instant::now();
    w.backend.quit();
    let took = t0.elapsed();
    assert_eq!(git(&repo, &["log", "--format=%s"]).trim(), "kept");
    assert!(!alive(&cli), "the CLI is still there");
    assert!(!alive(&shell), "the command is still there");
    // The commit's 2 s and the CLI's 5 s; the command didn't add to them.
    assert!(took < Duration::from_secs(12), "{took:?}");
}
