//! The commands Claudius runs by itself to show a repository's state read it
//! with git's own means: no program the repository's config names takes
//! part. The user's own filters do, and so do the hooks of the user's own
//! commit. Real git in throwaway repositories.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Once;

use claudius_core::git::{
    DiffMode, StageOp, commit_staged, compare_branches, diff_branch_against_worktree, get_diff,
    get_diff_for_commit, get_status, list_conflicts, stage_paths,
};

/// No `GIT_*` of an outer hook and no config of the developer; the user's is
/// a file here, whose filter upper-cases.
fn isolate() -> &'static Path {
    static ONCE: Once = Once::new();
    static USER: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    ONCE.call_once(|| {
        let inherited: Vec<_> = std::env::vars_os()
            .map(|(k, _)| k)
            .filter(|k| k.to_string_lossy().starts_with("GIT_"))
            .collect();
        let user = tempfile::tempdir().unwrap().keep().join("config");
        let text = "[user]\nname = t\nemail = t@example.com\n[filter \"upper\"]\nclean = tr a-z A-Z\nrequired\n";
        std::fs::write(&user, text).unwrap();
        // SAFETY: the other tests wait in `call_once`.
        unsafe {
            for k in inherited {
                std::env::remove_var(k);
            }
            std::env::set_var("GIT_CONFIG_GLOBAL", &user);
            std::env::set_var("GIT_CONFIG_SYSTEM", "/dev/null");
        }
        USER.set(user).unwrap();
    });
    USER.get().unwrap()
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git").args(args).current_dir(dir).output();
    let out = out.unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

struct Repo {
    _dir: tempfile::TempDir,
    root: PathBuf,
    /// A program that leaves a mark, and then does what `cat` does.
    program: String,
    mark: PathBuf,
}

fn repo() -> Repo {
    isolate();
    let dir = tempfile::tempdir().unwrap();
    let top = dir.path().canonicalize().unwrap();
    let (root, mark, program) = (top.join("work"), top.join("mark"), top.join("program"));
    std::fs::create_dir(&root).unwrap();
    let text = format!(
        "#!/bin/sh\necho \"$0 $*\" >>'{}'\nexec cat\n",
        mark.display()
    );
    std::fs::write(&program, text).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    std::fs::write(root.join("f"), "one\n").unwrap();
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "base"]);
    git(&root, &["branch", "other"]);
    let program = program.display().to_string();
    Repo {
        _dir: dir,
        root,
        program,
        mark,
    }
}

/// Everything the Git page, the file window and `/diff` ask for.
async fn read_all(cwd: &str) {
    let _ = get_status(cwd).await;
    for mode in [DiffMode::Staged, DiffMode::Worktree, DiffMode::Untracked] {
        let _ = get_diff(cwd, "f", mode).await;
    }
    let _ = get_diff_for_commit(cwd, &["f".to_owned()]).await;
    let _ = diff_branch_against_worktree(cwd, "other").await;
    let _ = compare_branches(cwd, "main", "other").await;
    list_conflicts(cwd).await;
}

#[tokio::test]
async fn reading_a_repository_runs_no_program_of_its_config() {
    for (key, attributes) in [
        ("core.fsmonitor", ""),
        ("diff.external", ""),
        ("diff.x.command", "* diff=x\n"),
        ("filter.x.clean", "* filter=x\n"),
        ("filter.x.process", "* filter=x\n"),
        ("filter.a=b.c.clean", "* filter=a=b.c\n"),
        ("included", "* filter=x\n"),
    ] {
        let r = repo();
        std::fs::write(r.root.join(".git/info/attributes"), attributes).unwrap();
        if key == "included" {
            let text = format!("[filter \"x\"]\nclean = {}\nrequired\n", r.program);
            std::fs::write(r.root.join(".git/more"), text).unwrap();
            git(&r.root, &["config", "include.path", "more"]);
        } else {
            git(&r.root, &["config", key, &r.program]);
        }
        std::fs::write(r.root.join("f"), "two\n").unwrap();
        let cwd = r.root.to_str().unwrap();
        read_all(cwd).await;
        let ran = std::fs::read_to_string(&r.mark).unwrap_or_default();
        assert_eq!(ran, "", "{key}");
        // And the answers are there.
        let status = get_status(cwd).await.unwrap();
        assert_eq!(status.files.len(), 1, "{key}");
        let diff = get_diff(cwd, "f", DiffMode::Worktree).await.unwrap();
        assert!(diff.diff.contains("-one\n+two\n"), "{key}: {}", diff.diff);
    }
}

#[tokio::test]
async fn a_log_checks_no_signature() {
    let r = repo();
    let text = |args: &[&str]| {
        let mut git = Command::new("git");
        let out = git.args(args).current_dir(&r.root).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    let signed = r.root.join(".git/signed");
    let who = "t <t@example.com> 1700000000 +0000";
    let (tree, parent) = (
        text(&["rev-parse", "main^{tree}"]),
        text(&["rev-parse", "main"]),
    );
    let commit = format!(
        "tree {tree}\nparent {parent}\nauthor {who}\ncommitter {who}\ngpgsig -----BEGIN PGP SIGNATURE-----\n \n x\n -----END PGP SIGNATURE-----\n\nsigned\n"
    );
    std::fs::write(&signed, commit).unwrap();
    let id = text(&["hash-object", "-t", "commit", "-w", ".git/signed"]);
    text(&["update-ref", "refs/heads/other", &id]);
    text(&["config", "gpg.program", &r.program]);
    text(&["config", "log.showSignature", "true"]);
    let compared = compare_branches(r.root.to_str().unwrap(), "main", "other").await;
    assert!(compared.unwrap().contains(" signed"));
    assert!(!r.mark.exists());
}

#[tokio::test]
async fn a_filter_of_the_users_own_config_still_applies() {
    let r = repo();
    let cwd = r.root.to_str().unwrap();
    std::fs::write(r.root.join(".gitattributes"), "up filter=upper\n").unwrap();
    std::fs::write(r.root.join("up"), "abc\n").unwrap();
    git(&r.root, &["add", "-A"]);
    git(&r.root, &["commit", "-qm", "upper"]);
    // The same text again, with a new time: git has to read it.
    std::fs::write(r.root.join("up"), "abc\n").unwrap();
    let status = get_status(cwd).await.unwrap();
    assert!(status.files.is_empty(), "{:?}", status.files);
}

#[tokio::test]
async fn a_folder_laid_out_like_a_git_folder_is_no_repository() {
    let r = repo();
    let inner = r.root.join("inner");
    git(&r.root, &["init", "-q", "--bare", "inner"]);
    let inner_git = |args: &[&str]| {
        let mut all = vec!["--git-dir=inner"];
        all.extend(args);
        git(&r.root, &all);
    };
    inner_git(&["config", "core.bare", "false"]);
    inner_git(&["config", "core.worktree", ".."]);
    inner_git(&["config", "core.fsmonitor", &r.program]);
    let cwd = inner.to_str().unwrap();
    read_all(cwd).await;
    assert!(!r.mark.exists());
    // A linked worktree is one.
    git(&r.root, &["worktree", "add", "-q", "../linked", "other"]);
    let linked = r.root.parent().unwrap().join("linked");
    let status = get_status(linked.to_str().unwrap()).await.unwrap();
    assert_eq!(status.branch.as_deref(), Some("other"));
}

#[tokio::test]
async fn the_users_own_commit_runs_its_hooks() {
    let r = repo();
    let cwd = r.root.to_str().unwrap();
    let hook = r.root.join(".git/hooks/pre-commit");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&r.program, &hook).unwrap();
    std::fs::write(r.root.join("f"), "two\n").unwrap();
    stage_paths(cwd, &["f".to_owned()], StageOp::Stage)
        .await
        .unwrap();
    commit_staged(cwd, "two").await.unwrap();
    assert!(r.mark.exists());
}
