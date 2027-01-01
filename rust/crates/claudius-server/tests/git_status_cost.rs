//! GP41: how many git processes one poll of the status takes.
#![cfg(unix)]

mod common;

use std::os::unix::fs::PermissionsExt;
use std::process::Command;

use common::{Server, World, http};

#[test]
fn a_status_poll_runs_three_git_processes() {
    let world = World::new();
    let project = world.project.display().to_string();
    let path = std::env::var("PATH").unwrap();
    let git = Command::new("/bin/sh")
        .args(["-c", "command -v git"])
        .output()
        .unwrap();
    let git = String::from_utf8(git.stdout).unwrap();
    // Notes each run's arguments, then runs git.
    let bin = world.root.path().join("bin");
    let runs = world.root.path().join("runs");
    std::fs::create_dir_all(&bin).unwrap();
    let script = format!(
        "#!/bin/sh\necho \"$*\" >> '{}'\nexec '{}' \"$@\"\n",
        runs.display(),
        git.trim()
    );
    std::fs::write(bin.join("git"), script).unwrap();
    std::fs::set_permissions(bin.join("git"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let server = Server::spawn(&world, &[("PATH", &format!("{}:{path}", bin.display()))]);

    let init = Command::new(git.trim())
        .args(["init", "-q", "-b", "main"])
        .arg(&world.project)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("GIT_DIR")
        .env_remove("GIT_INDEX_FILE")
        .status()
        .unwrap();
    assert!(init.success());
    let body = serde_json::json!({"name": "w", "rootPath": project}).to_string();
    let (status, body) = http(server.port, "POST", "/api/workspaces", &body);
    assert_eq!(status, 201, "{body}");
    let workspace: serde_json::Value = serde_json::from_str(&body).unwrap();
    let workspace = workspace.get("workspace").unwrap_or(&workspace);
    let id = workspace["id"].as_str().unwrap();
    let _ = std::fs::remove_file(&runs);
    let path = format!("/api/workspaces/{id}/git/status");
    let (status, body) = http(server.port, "GET", &path, "");
    assert_eq!(status, 200, "{body}");
    assert!(body.contains(r#""branch":"main""#), "{body}");
    let ran = std::fs::read_to_string(&runs).unwrap();
    // The folder, the filters (GF474) and the status: no `git --version`.
    assert_eq!(ran.lines().count(), 3, "{ran}");
    assert!(!ran.contains("--version"), "{ran}");
}
