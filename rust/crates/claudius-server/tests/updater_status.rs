//! GP39: how many processes `GET /api/updater/status` starts, and that the
//! answer is the same for every kind of folder.
#![cfg(unix)]

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::time::Instant;

use common::{Server, World};
use serde_json::{Value, json};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CEILING_DIRECTORIES", dir.parent().unwrap())
        .env_remove("GIT_DIR")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_WORK_TREE")
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

#[test]
fn a_status_starts_git_once() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let real = String::from_utf8(
        Command::new("/bin/sh")
            .args(["-c", "command -v git"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let (bin, log) = (root.join("bin"), root.join("calls"));
    let path = format!("{}:/usr/bin:/bin", bin.display());
    std::fs::create_dir(&bin).unwrap();
    // The updater looks in `~/.bun/bin` first, whatever PATH says.
    let shim = format!(
        "#!/bin/sh\necho \"$*\" >> '{}'\nexec '{}' \"$@\"\n",
        log.display(),
        real.trim()
    );
    let put = |dir: &Path| {
        std::fs::create_dir_all(dir).unwrap();
        let file = dir.join("git");
        std::fs::write(&file, &shim).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    put(&bin);

    let mut counts = Vec::new();
    for kind in ["branch", "detached", "unborn", "bare", "plain"] {
        let dir = root.join(kind);
        std::fs::create_dir(&dir).unwrap();
        match kind {
            "plain" => {}
            "bare" => drop(git(&dir, &["init", "-q", "--bare"])),
            _ => drop(git(&dir, &["init", "-q", "-b", "trunk"])),
        }
        if matches!(kind, "branch" | "detached") {
            git(&dir, &["commit", "-q", "--allow-empty", "-m", "x"]);
        }
        if kind == "detached" {
            git(&dir, &["checkout", "-q", "--detach"]);
        }
        let sha = match kind {
            "branch" | "detached" => json!(git(&dir, &["rev-parse", "HEAD"])),
            // What git prints there, and the TS passes on.
            "bare" => json!("HEAD"),
            _ => Value::Null,
        };
        let branch = match kind {
            "branch" => json!("trunk"),
            // (Detached: no branch.)
            _ => Value::Null,
        };
        let world = World::new();
        put(&world.home.join(".bun/bin"));
        let server = Server::spawn(
            &world,
            &[
                ("CLAUDIUS_INSTALL_ROOT", dir.to_str().unwrap()),
                ("PATH", &path),
                ("GIT_CEILING_DIRECTORIES", root.to_str().unwrap()),
            ],
        );
        common::http(server.port, "GET", "/api/updater/status", "");
        let _ = std::fs::remove_file(&log);
        let at = Instant::now();
        let (status, body) = common::http(server.port, "GET", "/api/updater/status", "");
        let took = at.elapsed();
        assert_eq!(status, 200, "{body}");
        let calls = std::fs::read_to_string(&log).unwrap_or_default();
        let n = calls.lines().count();
        eprintln!("{kind}: {n} processes, {took:?}");
        let install = &serde_json::from_str::<Value>(&body).unwrap()["install"];
        assert_eq!(install["isGitCheckout"], kind != "plain", "{kind}: {body}");
        let field = |k: &str| install.get(k).cloned().unwrap_or(Value::Null);
        assert_eq!(field("currentSha"), sha, "{kind}: {body}");
        assert_eq!(field("currentBranch"), branch, "{kind}: {body}");
        counts.push((kind, n));
    }
    let want = [
        ("branch", 1),
        ("detached", 1),
        ("unborn", 3),
        ("bare", 3),
        ("plain", 1),
    ];
    assert_eq!(counts, want);
}

#[test]
fn the_remote_and_branch_are_names() {
    let world = World::new();
    let server = Server::spawn(&world, &[]);
    let put = |body: Value| {
        common::http(
            server.port,
            "PUT",
            "/api/updater/settings",
            &body.to_string(),
        )
    };
    assert_eq!(put(json!({"remote": "fork", "branch": "dev"})).0, 200);
    for key in ["remote", "branch"] {
        let (status, body) = put(json!({"intervalHours": 9, key: "-x"}));
        assert_eq!(status, 400, "{body}");
        assert!(body.contains(key), "{body}");
    }
    let (_, now) = common::http(server.port, "GET", "/api/updater/settings", "");
    let now: Value = serde_json::from_str(&now).unwrap();
    assert_eq!(
        (&now["remote"], &now["branch"]),
        (&json!("fork"), &json!("dev"))
    );
    assert_ne!(now["intervalHours"], json!(9));
}
