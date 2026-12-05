//! CC 2.1.314 and 2.1.319 parity on real repos, ported from W's
//! `tests/unit/git-optional-locks.test.ts` and
//! `tests/unit/cc-parity-2.1.319-git-ambiguous-revision.test.ts`.
//!
//! 2.1.314: "Fixed background diff refreshes briefly taking the repository's
//! index lock". The git page polls `get_status` and the chat's diff overlay
//! re-reads the worktree diff after every edit, exactly when the agent runs
//! its own `git add` / `git commit`. None of the reads may rewrite
//! `.git/index`: a stat-dirty file (touched, content unchanged) is what
//! makes porcelain `git status` / `git diff` refresh it under `index.lock`.
//! The index file's inode and mtime change whenever git rewrites it (a lock
//! file renamed over it), so they are the check.
//!
//! 2.1.319: a revision with no `--` after it is "ambiguous" when a top-level
//! file or folder has its name.
//!
//! Which calls carry `GIT_OPTIONAL_LOCKS=0` (and which don't) is pinned
//! against the TS by the logging git wrappers of the D07 / D08 / D09
//! goldens (`claudius-server/tests/git_{branches,commit,sync}.rs`).
#![cfg(unix)]

use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, SystemTime};

use claudius_core::git::{
    DiffMode, diff_branch_against_worktree, get_diff, get_diff_for_commit, get_status,
};

/// A setup git, isolated from the developer's config and from `GIT_*`
/// exported by an outer repo's hooks (`GIT_INDEX_FILE`, `GIT_DIR`).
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
    String::from_utf8(out.stdout).unwrap()
}

fn write(repo: &Path, name: &str, content: &[u8]) {
    let p = repo.join(name);
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(p, content).unwrap();
}

/// Moves a file's mtime a minute ahead: past the index's own timestamp, so
/// git can't take it as racily clean.
fn touch_ahead(repo: &Path, name: &str) {
    let f = std::fs::File::options()
        .write(true)
        .open(repo.join(name))
        .unwrap();
    f.set_modified(SystemTime::now() + Duration::from_secs(60))
        .unwrap();
}

/// `.git/index`'s inode and mtime: both move when git rewrites it.
fn index_stamp(repo: &Path) -> (u64, i64, i64) {
    let m = std::fs::metadata(repo.join(".git/index")).unwrap();
    (m.ino(), m.mtime(), m.mtime_nsec())
}

/// The TS `beforeEach`: `touched.txt` stat-dirty with its content unchanged,
/// `edited.txt` really changed.
fn stat_dirty_repo() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().canonicalize().unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    write(&repo, "touched.txt", b"same content\n");
    write(&repo, "edited.txt", b"line one\n");
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "base"]);
    touch_ahead(&repo, "touched.txt");
    write(&repo, "edited.txt", b"line one\nline two\n");
    touch_ahead(&repo, "edited.txt");
    let root = repo.display().to_string();
    (dir, root)
}

#[tokio::test]
async fn get_status_leaves_the_index_alone() {
    let (_dir, root) = stat_dirty_repo();
    let repo = Path::new(&root);
    let before = index_stamp(repo);
    let status = get_status(&root).await.unwrap();
    let paths: Vec<&str> = status.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["edited.txt"]);
    assert_eq!(index_stamp(repo), before);
}

#[tokio::test]
async fn the_worktree_diff_shows_the_change_and_leaves_the_index_alone() {
    let (_dir, root) = stat_dirty_repo();
    let repo = Path::new(&root);
    let before = index_stamp(repo);
    let d = get_diff(&root, "edited.txt", DiffMode::Worktree)
        .await
        .unwrap();
    assert!(
        d.diff.contains("diff --git a/edited.txt b/edited.txt"),
        "{}",
        d.diff
    );
    assert!(d.diff.contains("+line two"), "{}", d.diff);
    assert!(!d.binary);
    assert_eq!(index_stamp(repo), before);
}

#[tokio::test]
async fn a_stat_only_dirty_file_has_an_empty_worktree_diff() {
    let (_dir, root) = stat_dirty_repo();
    let repo = Path::new(&root);
    let before = index_stamp(repo);
    let d = get_diff(&root, "touched.txt", DiffMode::Worktree)
        .await
        .unwrap();
    assert_eq!(d.diff, "");
    assert_eq!(index_stamp(repo), before);
}

/// The premise: porcelain `git diff` rewrites the index here, even with
/// `GIT_OPTIONAL_LOCKS=0` (the write the plumbing avoids).
#[test]
fn control_porcelain_diff_does_rewrite_the_index() {
    let (_dir, root) = stat_dirty_repo();
    let repo = Path::new(&root);
    let before = index_stamp(repo);
    let out = Command::new("git")
        .args(["diff", "--no-color"])
        .current_dir(repo)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_ne!(index_stamp(repo), before);
}

#[tokio::test]
async fn the_worktree_diff_still_reports_binary_changes() {
    let (_dir, root) = stat_dirty_repo();
    let repo = Path::new(&root);
    write(repo, "blob.bin", &[0, 1, 2]);
    git(repo, &["add", "blob.bin"]);
    git(repo, &["commit", "-qm", "bin"]);
    write(repo, "blob.bin", &[0, 9, 9]);
    let d = get_diff(&root, "blob.bin", DiffMode::Worktree)
        .await
        .unwrap();
    assert!(d.binary, "{}", d.diff);
    assert!(d.diff.contains("Binary files "), "{}", d.diff);
}

#[tokio::test]
async fn the_commit_and_branch_diffs_leave_the_index_alone() {
    let (_dir, root) = stat_dirty_repo();
    let repo = Path::new(&root);
    let before = index_stamp(repo);
    let paths = ["edited.txt".to_owned(), "touched.txt".to_owned()];
    let for_commit = get_diff_for_commit(&root, &paths).await.unwrap();
    assert!(for_commit.contains("+line two"), "{for_commit}");
    assert!(!for_commit.contains("touched.txt"), "{for_commit}");
    let vs_branch = diff_branch_against_worktree(&root, "main").await.unwrap();
    assert!(vs_branch.contains("+line two"), "{vs_branch}");
    assert!(!vs_branch.contains("touched.txt"), "{vs_branch}");
    assert_eq!(index_stamp(repo), before);
}

/// HEAD to the working tree, staged and unstaged folded together.
#[tokio::test]
async fn the_commit_diff_runs_from_head_to_the_working_tree() {
    let (_dir, root) = stat_dirty_repo();
    let repo = Path::new(&root);
    write(repo, "edited.txt", b"line one\nline two\nline three\n");
    git(repo, &["add", "edited.txt"]);
    write(
        repo,
        "edited.txt",
        b"line one\nline two\nline three\nline four\n",
    );
    let d = get_diff_for_commit(&root, &["edited.txt".to_owned()])
        .await
        .unwrap();
    for line in ["+line two", "+line three", "+line four"] {
        assert!(d.contains(line), "{line}: {d}");
    }
}

/// No HEAD yet: the plumbing needs a revision, so the commit diff fails
/// with git's own words (TS: the same message off the same argv).
#[tokio::test]
async fn the_commit_diff_without_a_head() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().canonicalize().unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    write(&repo, "z.txt", b"z\n");
    git(&repo, &["add", "z.txt"]);
    let root = repo.display().to_string();
    let e = get_diff_for_commit(&root, &["z.txt".to_owned()])
        .await
        .unwrap_err();
    assert_eq!(
        e.message,
        "git diff-index exited 128: fatal: bad revision 'HEAD'"
    );
}

fn committed_repo() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().canonicalize().unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    write(&repo, "a.txt", b"one\n");
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    let root = repo.display().to_string();
    (dir, root)
}

#[tokio::test]
async fn a_branch_named_like_a_top_level_folder() {
    let (_dir, root) = committed_repo();
    let repo = Path::new(&root);
    git(repo, &["branch", "docs"]);
    write(repo, "docs/readme.md", b"hi\n");
    git(repo, &["add", "."]);
    git(repo, &["commit", "-q", "-m", "docs folder"]);
    write(repo, "a.txt", b"two\n");
    let out = diff_branch_against_worktree(&root, "docs").await.unwrap();
    assert!(out.contains("+two"), "{out}");
    assert!(out.contains("docs/readme.md"), "{out}");
}

#[tokio::test]
async fn a_top_level_file_named_head() {
    let (_dir, root) = committed_repo();
    let repo = Path::new(&root);
    write(repo, "HEAD", b"not a ref\n");
    git(repo, &["add", "."]);
    git(repo, &["commit", "-q", "-m", "HEAD file"]);
    write(repo, "a.txt", b"two\n");
    let out = diff_branch_against_worktree(&root, "HEAD").await.unwrap();
    assert!(out.contains("+two"), "{out}");
}

/// A name that is only a path is no revision (the `--` ends the list).
#[tokio::test]
async fn a_path_that_is_no_branch() {
    let (_dir, root) = committed_repo();
    let e = diff_branch_against_worktree(&root, "a.txt")
        .await
        .unwrap_err();
    assert_eq!(e.message, "fatal: bad revision 'a.txt'");
}

/// The updater's half of 9a4590df (N12a's port): `diff --check HEAD --`.
#[tokio::test]
async fn conflict_markers_are_found_with_a_top_level_head_file() {
    let (_dir, root) = committed_repo();
    let repo = Path::new(&root);
    write(repo, "HEAD", b"not a ref\n");
    git(repo, &["add", "."]);
    git(repo, &["commit", "-q", "-m", "HEAD file"]);
    write(
        repo,
        "a.txt",
        b"<<<<<<< ours\none\n=======\ntwo\n>>>>>>> theirs\n",
    );
    assert_eq!(
        claudius_core::updater::git::conflicted_files(&root).await,
        ["a.txt"]
    );
}
