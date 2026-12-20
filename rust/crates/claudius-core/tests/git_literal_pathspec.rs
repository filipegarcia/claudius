//! CC 2.1.337 parity on real repos, ported from W's
//! `tests/unit/cc-parity-2.1.337-git-literal-pathspec.test.ts`: "Fixed the
//! diff of an edit … showing another file's changes when the file name holds
//! brackets or a star".
//!
//! git reads a plain pathspec as a glob, so `a[1].txt` also matched `a1.txt`
//! and `b*.txt` also matched `bb.txt`: the diff showed another file's hunks,
//! and stage / unstage / discard / delete acted on the other file too
//! (discard's `clean -fd` deleted an untracked neighbour). Every path-scoped
//! call passes `:(literal)<path>` now. The argv itself is pinned against the
//! TS by `claudius-server/tests/git_commit.rs`'s logging git wrapper; an
//! inherited `GIT_LITERAL_PATHSPECS` is `git_literal_pathspec_env.rs`'s.
#![cfg(unix)]

use std::path::Path;
use std::process::Command;

use claudius_core::git::{
    DiffMode, StageOp, get_diff, get_diff_for_commit, literal_pathspec, stage_paths,
};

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

fn read(repo: &Path, name: &str) -> String {
    std::fs::read_to_string(repo.join(name)).unwrap()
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

fn paths(p: &[&str]) -> Vec<String> {
    p.iter().map(|s| s.to_string()).collect()
}

#[test]
fn the_literal_magic_is_a_prefix() {
    assert_eq!(literal_pathspec("a[1].txt"), ":(literal)a[1].txt");
}

#[tokio::test]
async fn the_worktree_diff_of_a_bracket_name_leaves_its_glob_match_out() {
    let (_dir, root) = repo();
    let repo = Path::new(&root);
    write(repo, "a[1].txt", "bracket base\nbracket edit\n");
    write(repo, "a1.txt", "plain base\nplain edit\n");
    let d = get_diff(&root, "a[1].txt", DiffMode::Worktree)
        .await
        .unwrap();
    assert!(d.diff.contains("bracket edit"), "{}", d.diff);
    assert!(!d.diff.contains("plain edit"), "{}", d.diff);
    assert!(!d.diff.contains("a1.txt"), "{}", d.diff);
}

#[tokio::test]
async fn the_staged_diff_of_a_star_name_leaves_its_glob_match_out() {
    let (_dir, root) = repo();
    let repo = Path::new(&root);
    write(repo, "b*.txt", "star base\nstar edit\n");
    write(repo, "bb.txt", "bb base\nbb edit\n");
    git(repo, &["add", "."]);
    let d = get_diff(&root, "b*.txt", DiffMode::Staged).await.unwrap();
    assert!(d.diff.contains("star edit"), "{}", d.diff);
    assert!(!d.diff.contains("bb edit"), "{}", d.diff);
}

#[tokio::test]
async fn the_commit_message_diff_covers_only_the_selected_files() {
    let (_dir, root) = repo();
    let repo = Path::new(&root);
    write(repo, "a[1].txt", "bracket base\nbracket edit\n");
    write(repo, "a1.txt", "plain base\nplain edit\n");
    let d = get_diff_for_commit(&root, &paths(&["a[1].txt"]))
        .await
        .unwrap();
    assert!(d.contains("bracket edit"), "{d}");
    assert!(!d.contains("plain edit"), "{d}");
}

#[tokio::test]
async fn stage_and_unstage_touch_only_the_named_file() {
    let (_dir, root) = repo();
    let repo = Path::new(&root);
    write(repo, "a[1].txt", "bracket edit\n");
    write(repo, "a1.txt", "plain edit\n");
    stage_paths(&root, &paths(&["a[1].txt"]), StageOp::Stage)
        .await
        .unwrap();
    assert_eq!(git(repo, &["diff", "--cached", "--name-only"]), "a[1].txt");
    git(repo, &["add", "a1.txt"]);
    stage_paths(&root, &paths(&["a[1].txt"]), StageOp::Unstage)
        .await
        .unwrap();
    assert_eq!(git(repo, &["diff", "--cached", "--name-only"]), "a1.txt");
}

#[tokio::test]
async fn discard_reverts_only_the_named_file_and_keeps_an_untracked_match() {
    let (_dir, root) = repo();
    let repo = Path::new(&root);
    write(repo, "a[1].txt", "bracket edit\n");
    write(repo, "a1.txt", "plain edit\n");
    write(repo, "a2.txt", "untracked neighbour\n");
    stage_paths(&root, &paths(&["a[1].txt"]), StageOp::Discard)
        .await
        .unwrap();
    assert_eq!(read(repo, "a[1].txt"), "bracket base\n");
    assert_eq!(read(repo, "a1.txt"), "plain edit\n");
    assert!(repo.join("a2.txt").exists());
}

#[tokio::test]
async fn discarding_an_untracked_bracket_name_keeps_its_glob_match() {
    let (_dir, root) = repo();
    let repo = Path::new(&root);
    write(repo, "c[1].txt", "new bracket\n");
    write(repo, "c1.txt", "new plain\n");
    stage_paths(&root, &paths(&["c[1].txt"]), StageOp::Discard)
        .await
        .unwrap();
    assert!(!repo.join("c[1].txt").exists());
    assert!(repo.join("c1.txt").exists());
}

#[tokio::test]
async fn remove_deletes_the_star_name_and_keeps_its_glob_match() {
    let (_dir, root) = repo();
    let repo = Path::new(&root);
    // stage_paths only acts on paths status lists, so both are modified.
    write(repo, "b*.txt", "star edit\n");
    write(repo, "bb.txt", "bb edit\n");
    stage_paths(&root, &paths(&["b*.txt"]), StageOp::Remove)
        .await
        .unwrap();
    assert!(!repo.join("b*.txt").exists());
    assert_eq!(read(repo, "bb.txt"), "bb edit\n");
}

#[tokio::test]
async fn plain_names_and_nested_paths_still_stage() {
    let (_dir, root) = repo();
    let repo = Path::new(&root);
    write(repo, "dir/x.txt", "x\n");
    write(repo, "a1.txt", "plain edit\n");
    stage_paths(&root, &paths(&["dir/x.txt", "a1.txt"]), StageOp::Stage)
        .await
        .unwrap();
    let staged = git(repo, &["diff", "--cached", "--name-only"]);
    let mut staged: Vec<&str> = staged.lines().collect();
    staged.sort();
    assert_eq!(staged, ["a1.txt", "dir/x.txt"]);
}
