//! CC 2.1.337: an inherited `GIT_LITERAL_PATHSPECS=1` would make git read
//! the `:(literal)` prefix as part of the file name, so `gitEnv()` drops it
//! (and the glob / noglob / icase switches) for the server's own git runs.
//! Ported from the last case of W's
//! `tests/unit/cc-parity-2.1.337-git-literal-pathspec.test.ts`. Its own
//! binary: it sets the variable for the whole process.
#![cfg(unix)]

use std::path::Path;
use std::process::Command;

use claudius_core::git::{DiffMode, StageOp, get_diff, stage_paths};

/// A setup git, isolated from the developer's config and from `GIT_*`
/// exported by an outer repo's hooks (`GIT_INDEX_FILE`, `GIT_DIR`) or by the
/// test itself (`GIT_LITERAL_PATHSPECS`).
fn git(repo: &Path, args: &[&str]) -> String {
    let mut cmd = Command::new("git");
    cmd.args(args).current_dir(repo);
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(k);
        }
    }
    let out = cmd
        .env("GIT_AUTHOR_NAME", "test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn write(repo: &Path, name: &str, content: &str) {
    let p = repo.join(name);
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(p, content).unwrap();
}

/// The TS `beforeEach`: `a[1].txt` next to `a1.txt`, `b*.txt` next to
/// `bb.txt`, all committed.
fn repo() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().canonicalize().unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    write(&repo, "a[1].txt", "bracket base\n");
    write(&repo, "a1.txt", "plain base\n");
    write(&repo, "b*.txt", "star base\n");
    write(&repo, "bb.txt", "bb base\n");
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "base"]);
    let root = repo.display().to_string();
    (dir, root)
}

#[tokio::test]
async fn an_inherited_literal_pathspecs_switch_doesn_t_break_the_prefix() {
    let (_dir, root) = repo();
    let repo = Path::new(&root);
    // SAFETY: this binary's only test; nothing else reads the environment
    // while it runs.
    unsafe { std::env::set_var("GIT_LITERAL_PATHSPECS", "1") };
    write(repo, "a[1].txt", "bracket base\nbracket edit\n");
    write(repo, "a1.txt", "plain base\nplain edit\n");
    let d = get_diff(&root, "a[1].txt", DiffMode::Worktree)
        .await
        .unwrap();
    assert!(d.diff.contains("bracket edit"), "{}", d.diff);
    assert!(!d.diff.contains("plain edit"), "{}", d.diff);
    stage_paths(&root, &["a[1].txt".to_owned()], StageOp::Stage)
        .await
        .unwrap();
    assert_eq!(git(repo, &["diff", "--cached", "--name-only"]), "a[1].txt");
}
