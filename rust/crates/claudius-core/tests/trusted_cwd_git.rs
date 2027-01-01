//! GF79: how often a request from a worktree runs git, and that a git that
//! doesn't answer holds nobody for long. One test, as the lists and `PATH`
//! are the process's.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

use claudius_core::trusted_cwd::{project_config_root_for, resolve_trusted_cwd};
use claudius_core::{paths, workspaces};

#[test]
fn worktree_lists_are_kept_and_shared_and_bounded() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let at = |p: &str| base.join(p).display().to_string();
    assert!(paths::set_home_override(base.join("home")));
    for d in ["bin", "a", "b", "wt", "late"] {
        std::fs::create_dir_all(at(d)).unwrap();
    }
    std::env::set_current_dir(at("bin")).unwrap();
    // Prints the folder's `list`, or never answers.
    let git = at("bin/git");
    let script = "#!/bin/sh\n/bin/pwd >> \"$CALLS\"\n[ -f hang ] && exec /bin/sleep 30\n[ -f list ] && exec /bin/cat list\nexit 128\n";
    std::fs::write(&git, script).unwrap();
    std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).unwrap();
    // SAFETY: the only test of this process, before it starts a thread.
    unsafe {
        std::env::set_var("PATH", format!("{}:/usr/bin:/bin", at("bin")));
        std::env::set_var("CALLS", at("calls"));
    }
    std::fs::write(at("calls"), "").unwrap();
    std::fs::write(at("b/list"), format!("worktree {}\n", at("wt"))).unwrap();
    for root in ["a", "b"] {
        workspaces::create(workspaces::NewWorkspace {
            name: root.into(),
            root_path: at(root),
            icon: None,
            defaults: None,
        })
        .unwrap();
    }
    let calls = |root: &str| {
        let text = std::fs::read_to_string(at("calls")).unwrap();
        text.lines().filter(|l| *l == at(root)).count()
    };
    let wt = at("wt");

    std::thread::scope(|s| {
        for _ in 0..20 {
            s.spawn(|| assert_eq!(resolve_trusted_cwd(Some(&wt)).as_ref(), Some(&wt)));
        }
    });
    for _ in 0..20 {
        assert!(resolve_trusted_cwd(Some(&wt)).is_some());
        assert_eq!(project_config_root_for(&wt), Ok(Some(at("b"))));
    }
    assert!(
        calls("a") <= 1 && calls("b") == 1,
        "{} {}",
        calls("a"),
        calls("b")
    );

    // By a linked path too, which git's list doesn't have.
    std::os::unix::fs::symlink(&base, at("linked")).unwrap();
    assert_eq!(project_config_root_for(&at("linked/wt")), Ok(Some(at("b"))));

    // A refusal isn't kept, nor is a list that doesn't have it yet.
    let late = at("late");
    assert_eq!(resolve_trusted_cwd(Some(&late)), None);
    std::fs::write(at("a/list"), format!("worktree {late}\n")).unwrap();
    assert_eq!(resolve_trusted_cwd(Some(&late)).as_ref(), Some(&late));

    // No answer is neither a yes nor a no.
    std::fs::write(at("a/hang"), "").unwrap();
    let since = Instant::now();
    assert_eq!(resolve_trusted_cwd(Some(&at("bin/x"))), None);
    assert_eq!(project_config_root_for(&at("bin/y")), Err(at("a")));
    assert!(since.elapsed() < Duration::from_secs(20));
}
