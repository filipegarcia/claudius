//! GF850: a helper run of Claude (a commit message) ends with the quit, also
//! one that doesn't notice its closed pipes. A test binary of its own, with
//! one test: nothing starts in this process afterwards.

#![cfg(unix)]

#[path = "support/world.rs"]
mod world;

use std::os::unix::fs::PermissionsExt as _;
use std::process::Command;
use std::time::{Duration, Instant};

use claudius_transport::Request;
use serde_json::json;
use world::{wait_for, world_env};

fn alive(pid: &str) -> bool {
    let out = Command::new("kill").args(["-0", pid]).output().unwrap();
    out.status.success()
}

#[test]
fn a_helper_run_ends_with_the_quit() {
    let dir = tempfile::tempdir().unwrap();
    let (claude, pid) = (dir.path().join("claude"), dir.path().join("pid"));
    let script = format!(
        "#!/bin/sh\ntrap '' HUP PIPE INT\necho $$ > '{}'\nwhile :; do sleep 1; done\n",
        pid.display()
    );
    std::fs::write(&claude, script).unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    let w = world_env(claude, &["Alpha"], false, &[]);
    let repo = w.root.path().join("projects/alpha");
    let init = Command::new("git")
        .args(["init", "-q"])
        .arg(&repo)
        .env_remove("GIT_DIR")
        .env_remove("GIT_INDEX_FILE")
        .status();
    assert!(init.unwrap().success());
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();

    let ws = &w.workspaces[0].id;
    let page = w.data.page(ws);
    let req = Request::post(format!("/api/workspaces/{ws}/git/commit-message"))
        .json(json!({"paths": ["a.txt"]}).to_string());
    let asked = w
        .backend
        .handle()
        .spawn(async move { page.fetch(req).await });
    let pid = wait_for("the helper run", Duration::from_secs(30), || {
        assert!(!asked.is_finished(), "answered without a run");
        let text = std::fs::read_to_string(&pid).ok()?;
        text.ends_with('\n').then(|| text.trim().to_owned())
    });
    assert!(alive(&pid));

    let t0 = Instant::now();
    w.backend.quit();
    let took = t0.elapsed();
    assert!(!alive(&pid), "it outlived the quit");
    assert!(
        took < Duration::from_secs(5),
        "no message is worth a wait: {took:?}"
    );
}
