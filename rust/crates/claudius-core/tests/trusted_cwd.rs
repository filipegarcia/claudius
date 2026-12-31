//! Which folders `resolveTrustedCwd` and `projectConfigRootFor` accept
//! (`lib/server/trusted-cwd.ts`): registered folders in either spelling and
//! their worktrees, nothing else. One test, as the store and the lists are
//! the process's.
#![cfg(unix)]

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use claudius_core::trusted_cwd::{project_config_root_for, resolve_trusted_cwd};
use claudius_core::{paths, workspaces};
use serde_json::{Map, json};

/// Past the 5 s a registered list may be old.
const EXPIRED: Duration = Duration::from_millis(5_200);

fn git(dir: &Path, args: &[&str]) {
    let mut cmd = Command::new("git");
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(k);
        }
    }
    let out = cmd
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

/// A repository at `dir` with a worktree at `wt`.
fn repo(dir: &Path, wt: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q"]);
    git(dir, &["commit", "-q", "--allow-empty", "-m", "one"]);
    git(dir, &["worktree", "add", "-q", &text(wt)]);
}

fn text(p: &Path) -> String {
    p.to_str().unwrap().to_owned()
}

fn register(root: &Path, dirs: &[&Path]) -> String {
    let mut defaults = Map::new();
    if !dirs.is_empty() {
        let dirs: Vec<String> = dirs.iter().map(|d| text(d)).collect();
        defaults.insert("additionalDirectories".into(), json!(dirs));
    }
    workspaces::create(workspaces::NewWorkspace {
        name: "w".into(),
        root_path: text(root),
        icon: None,
        defaults: Some(defaults),
    })
    .unwrap()
    .id
}

#[track_caller]
fn accepts(p: &Path) {
    let p = text(p);
    assert_eq!(resolve_trusted_cwd(Some(&p)), Some(p));
}

#[track_caller]
fn refuses(p: impl AsRef<Path>) {
    let p = text(p.as_ref());
    assert_eq!(resolve_trusted_cwd(Some(&p)), None, "{p}");
}

fn config_root(cwd: &Path) -> Option<PathBuf> {
    project_config_root_for(&text(cwd)).map(PathBuf::from)
}

#[test]
fn only_registered_folders_their_realpaths_and_worktrees() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    assert!(paths::set_home_override(base.join("home")));
    let at = |p: &str| base.join(p);
    repo(&at("repo"), &at("repo-wt"));
    repo(&at("real/linked"), &at("linked-wt"));
    symlink(at("real/linked"), at("link")).unwrap();
    repo(&at("other"), &at("other-wt"));
    for d in [
        "outer/inner/deep",
        "added",
        "extra",
        "stranger/sub",
        "moved-1",
        "moved-2",
    ] {
        std::fs::create_dir_all(at(d)).unwrap();
    }
    // To a registered folder and to one that isn't.
    symlink(at("repo"), at("to-repo")).unwrap();
    symlink(at("stranger"), at("repo/out")).unwrap();
    symlink(at("moved-1"), at("moving")).unwrap();

    register(&at("repo"), &[&at("extra")]);
    register(&at("link"), &[]);
    register(&at("outer"), &[]);
    let inner = register(&at("outer/inner"), &[]);
    register(&at("moving"), &[]);

    // No folder: the server's own.
    let own = std::env::current_dir().unwrap();
    for none in [None, Some(""), Some("  ")] {
        assert_eq!(resolve_trusted_cwd(none), Some(text(&own)));
    }
    // As stored, and in other ways to write the same path. `..` is taken off
    // the text, not through a link, and the answer is the registered folder.
    accepts(&at("repo"));
    accepts(&at("extra"));
    for same in [
        "repo/",
        "repo/.",
        "repo//",
        "repo/sub/..",
        "stranger/../repo",
        "missing/../repo",
        "repo/out/..",
    ] {
        let asked = format!("{}/{same}", text(&base));
        assert_eq!(
            resolve_trusted_cwd(Some(&asked)),
            Some(text(&at("repo"))),
            "{same}"
        );
    }
    // A root that is a link: both spellings, and its worktree.
    accepts(&at("link"));
    accepts(&at("real/linked"));
    accepts(&at("linked-wt"));
    accepts(&at("repo-wt"));
    // Not registered: around, inside and beside a root, another case, links
    // in either direction, `..` out of a root, and other repositories.
    refuses(&base);
    refuses(at("repo/sub"));
    refuses(at("repo/.git"));
    refuses(at("repo2"));
    refuses(at("REPO"));
    refuses(at("Link"));
    refuses(at("real"));
    refuses(at("to-repo"));
    refuses(at("repo/out"));
    refuses(at("repo/.."));
    refuses(at("repo/../stranger"));
    refuses(at("repo-wt/.."));
    refuses(at("other"));
    refuses(at("other-wt"));
    refuses(at("missing"));
    refuses("/");
    // Nested roots: each for itself only.
    accepts(&at("outer"));
    accepts(&at("outer/inner"));
    refuses(at("outer/inner/deep"));

    // Settings come from the registered root of a worktree, nothing else has
    // one.
    assert_eq!(config_root(&at("repo-wt")), Some(at("repo")));
    assert_eq!(config_root(&at("linked-wt")), Some(at("link")));
    for own in [
        "repo",
        "link",
        "real/linked",
        "extra",
        "stranger",
        "other-wt",
    ] {
        assert_eq!(config_root(&at(own)), None, "{own}");
    }

    // A root added just now counts at once, with its worktree.
    refuses(at("added"));
    register(&at("added"), &[]);
    accepts(&at("added"));
    let other = register(&at("other"), &[]);
    accepts(&at("other-wt"));

    // Removed or pointed elsewhere: gone after 5 s at most, in every
    // spelling, and only that one.
    accepts(&at("moved-1"));
    workspaces::delete(&other).unwrap();
    workspaces::delete(&inner).unwrap();
    std::fs::remove_file(at("moving")).unwrap();
    symlink(at("moved-2"), at("moving")).unwrap();
    std::thread::sleep(EXPIRED);
    refuses(at("other"));
    refuses(at("other-wt"));
    refuses(at("outer/inner"));
    accepts(&at("outer"));
    refuses(at("moved-1"));
    accepts(&at("moved-2"));
    accepts(&at("moving"));
    assert_eq!(config_root(&at("other-wt")), None);

    // A root that is gone from the disk is still registered, but its
    // realpath is not known any more.
    std::fs::remove_file(at("link")).unwrap();
    accepts(&at("link"));
    std::thread::sleep(EXPIRED);
    refuses(at("real/linked"));

    // A store that can't be read has no roots but the server's folder.
    std::fs::write(at("home/.claude/.claudius/workspaces.json"), "[").unwrap();
    std::thread::sleep(EXPIRED);
    refuses(at("repo"));
    assert_eq!(resolve_trusted_cwd(None), Some(text(&own)));
}
