//! Where the Git page's commands do better than `lib/server/git.ts` on
//! purpose, against real git in throwaway repositories: a merge that works,
//! commit messages with `#` lines, pushes and fetches that touch only what
//! the question named, and a Rollback, commit and branch switch that lose
//! nothing (GF252, GF729 to GF731, GF958 to GF960, GF993 to GF997).
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Once;

use claudius_core::git::{
    GitError, MergeOutcome, Operation, RemoteOp, StageOp, checkout_and_rebase_onto,
    checkout_branch, commit_paths, commit_staged, get_status, git_remote, git_remote_for,
    merge_branch_into_current, pull_with_merge, rebase_current_onto, signing, stage_paths,
};

/// The library's git inherits this process' environment: no `GIT_*` of an
/// outer hook, no config of the developer. Every test starts here, before
/// anything reads the environment.
fn isolate() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let inherited: Vec<_> = std::env::vars_os()
            .map(|(k, _)| k)
            .filter(|k| k.to_string_lossy().starts_with("GIT_"))
            .collect();
        // SAFETY: the other tests wait in `call_once`.
        unsafe {
            for k in inherited {
                std::env::remove_var(k);
            }
            for (k, v) in [
                ("GIT_AUTHOR_NAME", "test"),
                ("GIT_AUTHOR_EMAIL", "test@example.com"),
                ("GIT_COMMITTER_NAME", "test"),
                ("GIT_COMMITTER_EMAIL", "test@example.com"),
                ("GIT_CONFIG_GLOBAL", "/dev/null"),
                ("GIT_CONFIG_SYSTEM", "/dev/null"),
                ("GIT_EDITOR", "true"),
                ("GIT_TERMINAL_PROMPT", "0"),
                // Submodules are cloned from local folders here.
                ("GIT_ALLOW_PROTOCOL", "file"),
            ] {
                std::env::set_var(k, v);
            }
        }
    });
}

struct Repo {
    _dir: tempfile::TempDir,
    top: PathBuf,
    root: PathBuf,
}

/// `main` with `f`, `g` and `dir/h` committed.
fn repo() -> Repo {
    isolate();
    let dir = tempfile::tempdir().unwrap();
    let top = dir.path().canonicalize().unwrap();
    let root = top.join("work");
    std::fs::create_dir(&root).unwrap();
    let r = Repo {
        _dir: dir,
        top,
        root,
    };
    r.git(&["init", "-q", "-b", "main"]);
    r.write("f", "base f\n");
    r.write("g", "one\ntwo\nthree\nfour\nfive\n");
    r.write("dir/h", "base h\n");
    r.commit("base");
    r
}

impl Repo {
    fn cwd(&self) -> &str {
        self.root.to_str().unwrap()
    }
    fn try_git(&self, args: &[&str]) -> std::process::Output {
        Command::new("git")
            .args(args)
            .current_dir(&self.root)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap()
    }
    fn git(&self, args: &[&str]) -> String {
        let out = self.try_git(args);
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim_end().to_owned()
    }
    fn write(&self, name: &str, text: &str) {
        let p = self.root.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.root.join(name)).unwrap()
    }
    fn rm(&self, name: &str) {
        std::fs::remove_file(self.root.join(name)).unwrap();
    }
    fn commit(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", message]);
    }
    fn status(&self) -> String {
        self.git(&["status", "--porcelain", "-uall"])
    }
    /// `other` with `text` in `name`; back on `main`.
    fn branch_with(&self, other: &str, name: &str, text: &str) {
        self.git(&["switch", "-qc", other]);
        self.write(name, text);
        self.commit(other);
        self.git(&["switch", "-q", "main"]);
    }
    fn hook(&self, name: &str, script: &str) {
        let p = self.root.join(".git/hooks").join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    /// A bare remote with `main` pushed and tracked.
    fn remote(&self, name: &str) -> PathBuf {
        let bare = self.top.join(format!("{name}.git"));
        let path = bare.to_str().unwrap();
        self.git(&["init", "-q", "--bare", path]);
        self.git(&["remote", "add", name, path]);
        self.git(&["push", "-q", "-u", name, "main"]);
        bare
    }
    /// The remote's refs, `<name> <sha>` a line.
    fn refs(&self, bare: &Path) -> Vec<String> {
        let dir = format!("--git-dir={}", bare.display());
        let out = self.git(&[&dir, "for-each-ref", "--format=%(refname) %(objectname)"]);
        out.lines().map(str::to_owned).collect()
    }
    async fn stage(&self, paths: &[&str], op: StageOp) -> Result<(), GitError> {
        stage_paths(self.cwd(), &strings(paths), op).await
    }
    async fn rollback(&self, paths: &[&str]) -> Result<(), GitError> {
        self.stage(paths, StageOp::Discard).await
    }
}

fn strings(p: &[&str]) -> Vec<String> {
    p.iter().map(|s| (*s).to_owned()).collect()
}

fn names(refs: &[String]) -> Vec<&str> {
    refs.iter().map(|r| r.split(' ').next().unwrap()).collect()
}

// ---- merge, commit messages -------------------------------------------------

#[tokio::test]
async fn merge_fast_forwards_merges_and_conflicts() {
    let r = repo();
    r.branch_with("ff", "new", "x\n");
    let got = merge_branch_into_current(r.cwd(), "ff").await;
    assert!(matches!(got, MergeOutcome::Ok(_)), "{got:?}");
    assert_eq!(r.git(&["rev-parse", "main"]), r.git(&["rev-parse", "ff"]));

    r.branch_with("side", "side", "s\n");
    r.write("mine", "m\n");
    r.commit("mine");
    let got = merge_branch_into_current(r.cwd(), "side").await;
    assert!(matches!(got, MergeOutcome::Ok(_)), "{got:?}");
    assert_eq!(r.git(&["log", "-1", "--format=%p"]).split(' ').count(), 2);

    r.branch_with("clash", "f", "theirs\n");
    r.write("f", "ours\n");
    r.commit("ours");
    let got = merge_branch_into_current(r.cwd(), "clash").await;
    let MergeOutcome::Conflicts { conflicts, .. } = got else {
        panic!("{got:?}");
    };
    assert_eq!(conflicts, ["f"]);
}

#[tokio::test]
async fn a_commit_message_keeps_its_hash_lines() {
    let r = repo();
    let message = "#12 fix the thing\n\n## A\n- b";
    for comment_char in ["#", "-"] {
        r.git(&["config", "core.commentChar", comment_char]);
        r.write("f", comment_char);
        r.git(&["add", "f"]);
        let c = commit_staged(r.cwd(), &format!("{message}\n\n\n"))
            .await
            .unwrap();
        assert_eq!(c.subject, "#12 fix the thing");
        assert_eq!(r.git(&["log", "-1", "--format=%B"]), message);
    }
}

// ---- fetch, push --------------------------------------------------------------

#[tokio::test]
async fn fetch_keeps_tags_that_are_only_here() {
    let r = repo();
    // Two, so that `--all` hands its options to a git of its own for each.
    let bare = r.remote("origin");
    r.remote("second");
    r.git(&["push", "-q", "origin", "main:gone"]);
    r.git(&["fetch", "-q", "origin"]);
    let dir = format!("--git-dir={}", bare.display());
    r.git(&[&dir, "branch", "-D", "gone"]);
    r.git(&["tag", "only-here"]);
    for key in ["fetch.pruneTags", "remote.origin.pruneTags"] {
        r.git(&["config", key, "true"]);
        git_remote(r.cwd(), RemoteOp::Fetch).await.unwrap();
        assert_eq!(r.git(&["tag"]), "only-here", "{key}");
        r.git(&["config", "--unset", key]);
    }
    // It still prunes branches.
    let remote_branches = r.git(&["branch", "-r"]);
    assert!(
        !remote_branches.contains("origin/gone"),
        "{remote_branches}"
    );
}

#[tokio::test]
async fn push_sends_only_the_current_branch() {
    for (key, value) in [
        ("push.default", "matching"),
        ("push.default", "current"),
        ("push.followTags", "true"),
        ("remote.origin.push", "refs/heads/*:refs/heads/*"),
        ("remote.origin.push", ":"),
    ] {
        let r = repo();
        let bare = r.remote("origin");
        r.git(&["branch", "other"]);
        r.git(&["push", "-q", "origin", "other"]);
        r.git(&["switch", "-q", "other"]);
        r.write("o", "o\n");
        r.commit("not asked about");
        r.git(&["switch", "-q", "main"]);
        r.write("n", "n\n");
        r.commit("asked about");
        r.git(&["tag", "-a", "v1", "-m", "v1"]);
        let before = r.refs(&bare);
        r.git(&["config", key, value]);
        git_remote(r.cwd(), RemoteOp::Push).await.unwrap();
        let after = r.refs(&bare);
        assert_eq!(names(&after), names(&before), "{key}={value}");
        assert_eq!(after[1], before[1], "{key}={value}: other moved");
        assert!(after[0].ends_with(&r.git(&["rev-parse", "main"])));
    }
}

#[tokio::test]
async fn push_refuses_settings_that_send_something_else() {
    let r = repo();
    let bare = r.remote("origin");
    r.git(&["push", "-q", "origin", "main:theirs"]);
    r.git(&["switch", "-qc", "feat", "origin/main"]);
    r.write("n", "n\n");
    r.commit("n");
    let before = r.refs(&bare);
    for (key, value, says) in [
        ("remote.origin.mirror", "true", "mirror"),
        ("push.default", "upstream", "'feat' to 'main'"),
        (
            "remote.origin.push",
            "+refs/heads/*:refs/for/*",
            "'feat' to 'refs/for/feat'",
        ),
        ("remote.origin.push", "HEAD:theirs", "'feat' to 'theirs'"),
    ] {
        r.git(&["config", key, value]);
        let e = git_remote(r.cwd(), RemoteOp::Push).await.unwrap_err();
        assert!(e.message.contains(says), "{key}: {}", e.message);
        assert_eq!(r.refs(&bare), before, "{key}");
        r.git(&["config", "--unset", key]);
    }
    r.git(&["switch", "-q", "--detach"]);
    assert!(git_remote(r.cwd(), RemoteOp::Push).await.is_err());
    assert_eq!(r.refs(&bare), before);
}

#[tokio::test]
async fn a_branch_made_from_a_remote_branch_can_be_pushed() {
    let r = repo();
    let bare = r.remote("origin");
    checkout_branch(r.cwd(), "feat", true, Some("origin/main"))
        .await
        .unwrap();
    assert_eq!(r.git(&["rev-parse", "--abbrev-ref", "@{u}"]), "origin/main");
    r.write("n", "n\n");
    r.commit("n");
    git_remote(r.cwd(), RemoteOp::Push).await.unwrap();
    assert_eq!(
        names(&r.refs(&bare)),
        ["refs/heads/feat", "refs/heads/main"]
    );
    assert_eq!(r.git(&["rev-parse", "--abbrev-ref", "@{u}"]), "origin/feat");
    // Pushed to a fork and pulled from the original on purpose: that stays.
    let fork = r.remote("fork");
    r.git(&["branch", "-q", "-u", "origin/main"]);
    r.git(&["config", "remote.pushDefault", "fork"]);
    git_remote(r.cwd(), RemoteOp::Push).await.unwrap();
    assert_eq!(
        names(&r.refs(&fork)),
        ["refs/heads/feat", "refs/heads/main"]
    );
    assert_eq!(r.git(&["rev-parse", "--abbrev-ref", "@{u}"]), "origin/main");
}

// ---- a merge or rebase in progress -------------------------------------------

#[tokio::test]
async fn an_open_merge_is_known_and_kept() {
    let r = repo();
    assert_eq!(get_status(r.cwd()).await.unwrap().operation, None);
    r.git(&["switch", "-qc", "side"]);
    r.write("f", "theirs\n");
    r.write("extra", "theirs\n");
    r.commit("side");
    r.git(&["switch", "-q", "main"]);
    r.write("f", "ours\n");
    r.commit("ours");
    merge_branch_into_current(r.cwd(), "side").await;
    let status = get_status(r.cwd()).await.unwrap();
    assert_eq!(status.operation, Some(Operation::Merge));
    assert_eq!(status.to_json()["operation"], "merge");

    // Rollback would drop the other side's file from the merge.
    let before = r.status();
    let e = r.rollback(&["extra"]).await.unwrap_err();
    assert!(e.message.contains("git merge --abort"), "{}", e.message);
    // Conflict markers are neither staged nor committed.
    assert!(r.stage(&["f"], StageOp::Stage).await.is_err());
    let e = commit_paths(r.cwd(), "m", &strings(&["f"]))
        .await
        .unwrap_err();
    assert!(e.message.contains("Conflict markers"), "{}", e.message);
    assert_eq!(r.status(), before);

    // Resolved, the commit is the merge, `extra` in it though not ticked.
    r.write("f", "both\n");
    commit_paths(r.cwd(), "merged", &strings(&["f"]))
        .await
        .unwrap();
    assert_eq!(r.git(&["show", "HEAD:extra"]), "theirs");
    assert_eq!(get_status(r.cwd()).await.unwrap().operation, None);
}

#[tokio::test]
async fn an_open_rebase_is_known_and_kept() {
    let r = repo();
    r.branch_with("side", "f", "theirs\n");
    r.write("f", "ours\n");
    r.commit("ours");
    r.git(&["switch", "-q", "side"]);
    let got = rebase_current_onto(r.cwd(), "main").await;
    assert!(matches!(got, MergeOutcome::Conflicts { .. }), "{got:?}");
    let status = get_status(r.cwd()).await.unwrap();
    assert_eq!(status.operation, Some(Operation::Rebase));
    let e = r.rollback(&["f"]).await.unwrap_err();
    assert!(e.message.contains("git rebase --abort"), "{}", e.message);
    // The same in a linked worktree, whose `.git` is a file.
    r.git(&["rebase", "--abort"]);
    let linked = r.top.join("linked");
    let linked = linked.to_str().unwrap();
    r.git(&["worktree", "add", "-q", "-b", "wt", linked, "side"]);
    rebase_current_onto(linked, "main").await;
    let status = get_status(linked).await.unwrap();
    assert_eq!(status.operation, Some(Operation::Rebase));
}

#[tokio::test]
async fn a_pull_a_hook_stopped_says_the_merge_is_open() {
    let r = repo();
    r.remote("origin");
    r.branch_with("side", "s", "s\n");
    r.git(&["push", "-q", "origin", "side:main"]);
    r.write("m", "m\n");
    r.commit("m");
    r.hook("pre-merge-commit", "echo no; exit 1");
    let got = pull_with_merge(r.cwd()).await;
    let MergeOutcome::Error(message) = got else {
        panic!("{got:?}");
    };
    assert!(message.contains("git merge --abort"), "{message}");
}

// ---- Rollback -------------------------------------------------------------------

#[tokio::test]
async fn rollback_keeps_new_files() {
    let r = repo();
    r.write("staged", "s1\n");
    r.git(&["add", "staged"]);
    r.write("staged", "s2\n");
    r.write("intent", "i\n");
    r.git(&["add", "-N", "intent"]);
    r.write("gone", "only in the index\n");
    r.git(&["add", "gone"]);
    r.rm("gone");
    r.write("f", "edited\n");
    r.rollback(&["staged", "intent", "gone", "f"])
        .await
        .unwrap();
    assert_eq!(r.status(), "?? gone\n?? intent\n?? staged");
    assert_eq!(r.read("staged"), "s2\n");
    assert_eq!(r.read("intent"), "i\n");
    assert_eq!(r.read("gone"), "only in the index\n");
    assert_eq!(r.read("f"), "base f\n");
    // An untracked file goes, as before.
    r.rollback(&["staged"]).await.unwrap();
    assert_eq!(r.status(), "?? gone\n?? intent");
}

#[tokio::test]
async fn rollback_before_the_first_commit_keeps_the_file() {
    isolate();
    let dir = tempfile::tempdir().unwrap();
    let top = dir.path().canonicalize().unwrap();
    let r = Repo {
        root: top.clone(),
        top,
        _dir: dir,
    };
    r.git(&["init", "-q", "-b", "main"]);
    r.write("x", "x\n");
    r.git(&["add", "x"]);
    r.rollback(&["x"]).await.unwrap();
    assert_eq!(r.status(), "?? x");
}

#[tokio::test]
async fn rollback_of_a_rename_brings_the_old_file_back() {
    let r = repo();
    r.git(&["mv", "f", "f2"]);
    r.git(&["mv", "g", "g2"]);
    r.write("g2", "one\ntwo\nthree\nfour\nfive\nedited\n");
    r.write("dir/h", "edited\n");
    r.rollback(&["f2", "g2", "dir/h"]).await.unwrap();
    assert_eq!(r.read("f"), "base f\n");
    assert_eq!(r.read("g"), "one\ntwo\nthree\nfour\nfive\n");
    assert_eq!(r.read("dir/h"), "base h\n");
    // The plain rename is undone; the edited one's text is still there.
    assert_eq!(r.status(), "?? g2");
    assert!(r.read("g2").ends_with("edited\n"));
}

#[tokio::test]
async fn rollback_of_a_copy_keeps_both_files() {
    let r = repo();
    r.git(&["config", "status.renames", "copies"]);
    r.write("g", "one\ntwo\nthree\nfour\nfive\nsix\n");
    r.write("copy", "one\ntwo\nthree\nfour\nfive\n");
    r.git(&["add", "."]);
    assert!(r.status().contains("C  g -> copy"), "{}", r.status());
    r.rollback(&["copy"]).await.unwrap();
    assert_eq!(r.status(), "M  g\n?? copy");
}

#[tokio::test]
async fn rollback_keeps_what_took_a_deleted_files_place() {
    let r = repo();
    r.write(".gitignore", "ignored\n");
    r.commit("ignore");
    // A folder of ignored files where `f` was; a file where `dir` was.
    r.rm("f");
    r.write("f/ignored", "keep\n");
    std::fs::remove_dir_all(r.root.join("dir")).unwrap();
    r.write("dir", "keep\n");
    r.write("g", "edited\n");
    for paths in [&["f", "g"], &["dir/h", "g"]] {
        let e = r.rollback(paths).await.unwrap_err();
        assert!(e.message.contains(paths[0]), "{}", e.message);
    }
    assert_eq!(r.read("f/ignored"), "keep\n");
    assert_eq!(r.read("dir"), "keep\n");
    // One refusal leaves the other files of the request alone too.
    assert_eq!(r.read("g"), "edited\n");
    // Moved away, it works; an empty folder isn't in the way.
    r.rm("f/ignored");
    r.rollback(&["f"]).await.unwrap();
    assert_eq!(r.read("f"), "base f\n");
}

#[tokio::test]
async fn rollback_of_an_unstaged_deletion_keeps_the_file() {
    let r = repo();
    r.write("f", "mine\n");
    r.git(&["rm", "-q", "--cached", "f"]);
    r.rollback(&["f"]).await.unwrap();
    assert_eq!(r.read("f"), "mine\n");
    assert_eq!(r.status(), " M f");
}

// ---- commit ---------------------------------------------------------------------

#[tokio::test]
async fn commit_names_the_staged_files_that_are_not_ticked() {
    let r = repo();
    r.write("f", "a\n");
    r.write("g", "b\n");
    r.git(&["add", "g"]);
    let before = (r.status(), r.git(&["rev-parse", "HEAD"]));
    let e = commit_paths(r.cwd(), "m", &strings(&["f"]))
        .await
        .unwrap_err();
    assert!(e.message.contains(": g."), "{}", e.message);
    assert_eq!((r.status(), r.git(&["rev-parse", "HEAD"])), before);
    // Ticked, both.
    commit_paths(r.cwd(), "m", &strings(&["f", "g"]))
        .await
        .unwrap();
    assert_eq!(r.status(), "");
}

#[tokio::test]
async fn a_refused_commit_leaves_the_index_as_it_was() {
    let r = repo();
    r.write("f", "staged\n");
    r.git(&["add", "f"]);
    r.write("f", "not staged\n");
    r.write("new", "n\n");
    let before = r.status();
    assert_eq!(before, "MM f\n?? new");
    r.hook("pre-commit", "exit 1");
    let files = strings(&["f", "new"]);
    assert!(commit_paths(r.cwd(), "m", &files).await.is_err());
    assert_eq!(r.status(), before);
    assert_eq!(r.git(&["show", ":f"]), "staged");
    assert!(!r.root.join(".git/index.lock").exists());
    r.hook("pre-commit", "exit 0");
    commit_paths(r.cwd(), "m", &files).await.unwrap();
    assert_eq!(r.status(), "");
}

// ---- a detached HEAD ------------------------------------------------------------

#[tokio::test]
async fn leaving_commits_that_are_on_no_branch_is_refused() {
    let r = repo();
    r.git(&["switch", "-q", "--detach"]);
    // Nothing to lose yet.
    checkout_branch(r.cwd(), "main", false, None).await.unwrap();
    r.git(&["switch", "-q", "--detach"]);
    r.write("f", "lost\n");
    r.commit("lost");
    let sha = r.git(&["rev-parse", "HEAD"]);
    for (name, create, start) in [("main", false, None), ("new", true, Some("main"))] {
        let e = checkout_branch(r.cwd(), name, create, start)
            .await
            .unwrap_err();
        assert!(e.message.contains(&sha[..10]), "{}", e.message);
        assert_eq!(r.git(&["rev-parse", "HEAD"]), sha);
    }
    // A branch made here keeps them.
    checkout_branch(r.cwd(), "kept", true, None).await.unwrap();
    checkout_branch(r.cwd(), "main", false, None).await.unwrap();
    assert_eq!(r.git(&["rev-parse", "kept"]), sha);
}

#[tokio::test]
async fn checkout_and_rebase_checks_the_target_before_the_switch() {
    let r = repo();
    r.git(&["branch", "side"]);
    for onto in ["1234abc (detached)", "nope"] {
        let got = checkout_and_rebase_onto(r.cwd(), "side", onto).await;
        assert!(matches!(got, MergeOutcome::Error(_)), "{got:?}");
        assert_eq!(r.git(&["branch", "--show-current"]), "main");
    }
    // `HEAD` is the commit of before the switch.
    r.write("f", "ahead\n");
    r.commit("ahead");
    let got = checkout_and_rebase_onto(r.cwd(), "side", "HEAD").await;
    assert!(matches!(got, MergeOutcome::Ok(_)), "{got:?}");
    assert_eq!(r.git(&["rev-parse", "side"]), r.git(&["rev-parse", "main"]));
}

fn failed(r: Result<(), GitError>) -> String {
    r.unwrap_err().message
}

impl Repo {
    /// `sub`, a submodule at the second of its three commits, committed.
    /// Returns those commits.
    fn submodule(&self) -> Vec<String> {
        let lib = self.top.join("lib");
        std::fs::create_dir(&lib).unwrap();
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .args(args)
                .current_dir(&lib)
                .stdin(std::process::Stdio::null())
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}: {out:?}");
            String::from_utf8(out.stdout).unwrap().trim_end().to_owned()
        };
        git(&["init", "-q", "-b", "main"]);
        let shas = ["one", "two", "three"].map(|t| {
            std::fs::write(lib.join("l"), format!("{t}\n")).unwrap();
            git(&["add", "-A"]);
            git(&["commit", "-qm", t]);
            git(&["rev-parse", "HEAD"])
        });
        self.git(&["submodule", "--quiet", "add", lib.to_str().unwrap(), "sub"]);
        self.git(&["-C", "sub", "checkout", "-q", "--detach", &shas[1]]);
        self.commit("sub");
        shas.to_vec()
    }
    fn sub_head(&self) -> String {
        self.git(&["-C", "sub", "rev-parse", "HEAD"])
    }
}

/// GF712: a delete or rollback never touches another repository's files.
#[tokio::test]
async fn repositories_of_their_own_are_not_deleted_or_rolled_back() {
    let r = repo();
    r.submodule();
    r.git(&["config", "submodule.recurse", "true"]);
    r.write("sub/l", "edited\n");
    r.write("sub/new", "never committed\n");
    r.write("nested/x", "x\n");
    r.git(&["init", "-q", "nested"]);
    r.git(&["-C", "nested", "add", "x"]);
    r.git(&["-C", "nested", "commit", "-qm", "x"]);
    r.write("f", "edited f\n");
    let st = get_status(r.cwd()).await.unwrap();
    assert_eq!(st.submodules, ["sub"]);
    assert_eq!(st.to_json()["submodules"], serde_json::json!(["sub"]));
    for op in [StageOp::Remove, StageOp::Discard] {
        for p in ["sub", "nested/"] {
            let m = failed(stage_paths(r.cwd(), &strings(&["f", p]), op).await);
            assert!(m.contains(p) && m.contains("nothing was changed"), "{m}");
        }
    }
    let m = failed(stage_paths(r.cwd(), &strings(&["nested/"]), StageOp::Stage).await);
    assert!(m.contains("only a pointer"), "{m}");
    let m = commit_paths(r.cwd(), "c", &strings(&["nested/"])).await;
    assert!(m.unwrap_err().message.contains("only a pointer"));
    assert_eq!(r.read("sub/l"), "edited\n");
    assert_eq!(r.read("sub/new"), "never committed\n");
    assert_eq!(r.read("nested/x"), "x\n");
    assert_eq!(r.read("f"), "edited f\n");
}

/// GF696: the status says where the asked folder is under the top.
#[tokio::test]
async fn the_status_names_the_folder_it_was_asked_for() {
    let r = repo();
    let st = get_status(r.cwd()).await.unwrap();
    assert_eq!(st.prefix, "");
    assert!(st.to_json().get("prefix").is_none());
    std::os::unix::fs::symlink(r.root.join("dir"), r.top.join("link")).unwrap();
    for cwd in [r.root.join("dir"), r.top.join("link")] {
        let st = get_status(cwd.to_str().unwrap()).await.unwrap();
        assert_eq!(st.prefix, "dir/");
        assert_eq!(st.repo_root, r.cwd());
    }
}

/// GF697: a remote branch's local twin isn't used in its place when it has
/// other commits, and isn't rewritten by "Checkout and Rebase".
#[tokio::test]
async fn a_remote_branch_is_not_mistaken_for_the_local_one() {
    let r = repo();
    r.remote("origin");
    r.git(&["switch", "-qc", "x"]);
    r.write("x", "theirs\n");
    r.commit("theirs");
    r.git(&["push", "-q", "origin", "x"]);
    // At the same commit: the local one, as git does.
    r.git(&["switch", "-q", "main"]);
    checkout_branch(r.cwd(), "origin/x", false, None)
        .await
        .unwrap();
    assert_eq!(r.git(&["branch", "--show-current"]), "x");
    r.write("x", "mine\n");
    r.commit("mine");
    let mine = r.git(&["rev-parse", "x"]);
    r.git(&["switch", "-q", "main"]);
    let m = checkout_branch(r.cwd(), "origin/x", false, None).await;
    let m = m.unwrap_err().message;
    assert!(m.contains("has other commits than 'origin/x'"), "{m}");
    r.write("m", "m\n");
    r.commit("m");
    // Also when it tracks it: a rebase would rewrite it.
    r.git(&["branch", "-q", "--set-upstream-to=origin/x", "x"]);
    match checkout_and_rebase_onto(r.cwd(), "origin/x", "main").await {
        MergeOutcome::Error(m) => assert!(m.contains("has other commits"), "{m}"),
        o => panic!("{o:?}"),
    }
    assert_eq!(r.git(&["branch", "--show-current"]), "main");
    assert_eq!(r.git(&["rev-parse", "x"]), mine);
    checkout_branch(r.cwd(), "origin/x", false, None)
        .await
        .unwrap();
    assert_eq!(r.git(&["rev-parse", "HEAD"]), mine);
}

/// GF697: a push is of the branch its question named.
#[tokio::test]
async fn a_push_of_another_branch_than_the_named_one_is_refused() {
    let r = repo();
    let bare = r.remote("origin");
    assert_eq!(get_status(r.cwd()).await.unwrap().push_remote, None);
    r.remote("backup");
    r.git(&["config", "branch.main.remote", "origin"]);
    let st = get_status(r.cwd()).await.unwrap();
    assert_eq!(st.push_remote.as_deref(), Some("origin"));
    r.git(&["switch", "-qc", "private"]);
    let m = git_remote_for(r.cwd(), RemoteOp::Push, Some("main")).await;
    let m = m.unwrap_err().message;
    assert!(m.contains("now 'private', not 'main'"), "{m}");
    let refs = r.git(&[
        "-C",
        bare.to_str().unwrap(),
        "for-each-ref",
        "--format=%(refname)",
    ]);
    assert_eq!(refs, "refs/heads/main");
    git_remote_for(r.cwd(), RemoteOp::Push, Some("private"))
        .await
        .unwrap();
}

/// GF996: stopped by a signing program or `rerere`, without a conflict to
/// list: the error and the status say that it is open, and Abort undoes it.
#[tokio::test]
async fn a_merge_or_rebase_that_stops_without_conflicts_is_open() {
    let r = repo();
    r.branch_with("other", "o", "o\n");
    r.write("m", "m\n");
    r.commit("m");
    let head = r.git(&["rev-parse", "HEAD"]);
    r.hook("fail", "echo no key >&2; exit 1");
    let program = r.root.join(".git/hooks/fail");
    r.git(&["config", "gpg.program", program.to_str().unwrap()]);
    r.git(&["config", "commit.gpgSign", "true"]);
    for (rebase, op) in [(false, Operation::Merge), (true, Operation::Rebase)] {
        let o = if rebase {
            rebase_current_onto(r.cwd(), "other").await
        } else {
            merge_branch_into_current(r.cwd(), "other").await
        };
        let MergeOutcome::Error(m) = o else {
            panic!("{o:?}");
        };
        assert!(
            m.contains("stopped without conflicts and is still open"),
            "{m}"
        );
        assert_eq!(get_status(r.cwd()).await.unwrap().operation, Some(op));
        r.git(&[op.as_str(), "--abort"]);
        assert_eq!(r.git(&["rev-parse", "main"]), head);
        assert_eq!(r.git(&["branch", "--show-current"]), "main");
    }
    // `rerere` resolves and stages a conflict it knows, and git still stops.
    r.git(&["config", "commit.gpgSign", "false"]);
    r.git(&["config", "rerere.enabled", "true"]);
    r.git(&["config", "rerere.autoUpdate", "true"]);
    r.branch_with("clash", "m", "theirs\n");
    r.write("m", "ours\n");
    r.commit("ours");
    let o = merge_branch_into_current(r.cwd(), "clash").await;
    assert!(matches!(o, MergeOutcome::Conflicts { .. }), "{o:?}");
    r.write("m", "both\n");
    r.git(&["add", "m"]);
    r.git(&["commit", "-qm", "merged"]);
    r.git(&["reset", "-q", "--hard", "HEAD~1"]);
    let MergeOutcome::Error(m) = merge_branch_into_current(r.cwd(), "clash").await else {
        panic!("no error");
    };
    assert!(m.contains("The merge stopped without conflicts"), "{m}");
}

/// GF735: conflicts that were there before aren't the new command's.
#[tokio::test]
async fn conflicts_of_an_open_operation_are_named_as_such() {
    let r = repo();
    r.branch_with("other", "f", "theirs\n");
    r.branch_with("third", "g", "third\n");
    r.write("f", "ours\n");
    r.commit("ours");
    let o = rebase_current_onto(r.cwd(), "other").await;
    assert!(matches!(o, MergeOutcome::Conflicts { .. }), "{o:?}");
    match merge_branch_into_current(r.cwd(), "third").await {
        MergeOutcome::Error(m) => assert!(
            m.contains("A rebase is already open") && m.contains("f"),
            "{m}"
        ),
        o => panic!("{o:?}"),
    }
}

/// GF807: names that are one file on this disk (skipped where they are two).
#[tokio::test]
async fn a_file_git_has_under_two_names_is_not_deleted_or_rolled_back() {
    let r = repo();
    if !r.root.join(".GIT").exists() {
        return;
    }
    let blob = r.git(&["rev-parse", "HEAD:f"]);
    let two = r.git(&["rev-parse", "HEAD:g"]);
    r.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        &format!("100644,{blob},A.txt"),
        "--cacheinfo",
        &format!("100644,{two},a.txt"),
    ]);
    r.git(&["commit", "-qm", "two names"]);
    r.git(&["checkout", "-q", "--", "."]);
    r.write("a.txt", "my edit\n");
    for op in [StageOp::Discard, StageOp::Remove] {
        for p in ["A.txt", "a.txt"] {
            let m = failed(stage_paths(r.cwd(), &strings(&[p]), op).await);
            assert!(m.contains("is the same file as"), "{m}");
        }
    }
    assert_eq!(r.read("a.txt"), "my edit\n");
}

/// GF807: a name committed with a decomposed accent is listed twice.
#[tokio::test]
async fn a_decomposed_name_keeps_its_file() {
    let r = repo();
    if !cfg!(target_os = "macos") {
        return;
    }
    let (nfd, nfc) = ("cafe\u{301}.txt", "caf\u{e9}.txt");
    let blob = r.git(&["rev-parse", "HEAD:f"]);
    let raw = "core.precomposeunicode=false";
    let info = format!("100644,{blob},{nfd}");
    r.git(&["-c", raw, "update-index", "--add", "--cacheinfo", &info]);
    r.git(&["commit", "-qm", "nfd"]);
    r.git(&["-c", raw, "checkout", "-q", "--", "."]);
    r.write(nfd, "my edit\n");
    // The unversioned row is the tracked file.
    for op in [StageOp::Discard, StageOp::Remove] {
        let m = failed(stage_paths(r.cwd(), &strings(&[nfc]), op).await);
        assert!(m.contains("is the same file as"), "{m}");
        assert_eq!(r.read(nfd), "my edit\n");
    }
    // The changed row's Rollback brings the committed text back.
    stage_paths(r.cwd(), &strings(&[nfd]), StageOp::Discard)
        .await
        .unwrap();
    assert_eq!(r.read(nfd), "base f\n");
}

/// GF1119: no prune for a remote that is fetched into local branches or tags.
#[tokio::test]
async fn fetch_keeps_local_branches_a_fetch_setting_maps_to() {
    for spec in [
        "+refs/heads/*:refs/heads/*",
        "+refs/tags/*:refs/tags/*",
        "+refs/*:refs/*",
    ] {
        let r = repo();
        r.remote("origin");
        r.git(&["switch", "-q", "--detach"]);
        r.git(&["config", "remote.origin.fetch", spec]);
        r.git(&["config", "fetch.prune", "true"]);
        r.git(&["branch", "mine"]);
        r.git(&["tag", "my-tag"]);
        git_remote(r.cwd(), RemoteOp::Fetch).await.unwrap();
        r.git(&["rev-parse", "--verify", "refs/heads/mine"]);
        r.git(&["rev-parse", "--verify", "refs/tags/my-tag"]);
    }
}

/// GF732: a submodule's folder follows a pull or a switch when it has nothing
/// of its own, and an old one can't be committed by accident.
#[tokio::test]
async fn submodules_follow_a_switch_and_are_not_set_back() {
    let r = repo();
    let shas = r.submodule();
    r.git(&["switch", "-qc", "newer"]);
    r.git(&["-C", "sub", "checkout", "-q", &shas[2]]);
    r.commit("move sub");
    let out = checkout_branch(r.cwd(), "main", false, None).await.unwrap();
    assert!(out.contains("Submodule 'sub' was updated"), "{out}");
    assert_eq!((r.sub_head(), r.status()), (shas[1].clone(), String::new()));
    // With an edit in it, it stays, and the answer says so.
    r.write("sub/new", "mine\n");
    let MergeOutcome::Ok(out) = merge_branch_into_current(r.cwd(), "newer").await else {
        panic!("no merge");
    };
    assert!(out.contains("still at its old commit"), "{out}");
    assert_eq!(
        (r.sub_head(), r.read("sub/new")),
        (shas[1].clone(), "mine\n".into())
    );
    r.write("f", "work\n");
    let head = r.git(&["rev-parse", "HEAD"]);
    let m = commit_paths(r.cwd(), "c", &strings(&["f", "sub"])).await;
    let m = m.unwrap_err().message;
    assert!(m.contains("older commit"), "{m}");
    assert_eq!(r.git(&["rev-parse", "HEAD"]), head);
    commit_paths(r.cwd(), "c", &strings(&["f"])).await.unwrap();
    // Forward is fine.
    r.git(&["reset", "-q", "--hard", "HEAD~1"]);
    r.git(&["switch", "-q", "--detach", "HEAD~1"]);
    r.git(&["-C", "sub", "checkout", "-q", &shas[2]]);
    commit_paths(r.cwd(), "c", &strings(&["sub"]))
        .await
        .unwrap();
}

/// GF998: a commit that waits for its signing program says so, and can be
/// stopped; nothing is committed, and nothing unsigned.
#[tokio::test]
async fn a_commit_that_waits_for_a_signature_can_be_stopped() {
    let r = repo();
    r.hook("gpg", "sleep 60; exit 1");
    let program = r.root.join(".git/hooks/gpg");
    r.git(&["config", "gpg.program", program.to_str().unwrap()]);
    r.git(&["config", "commit.gpgSign", "true"]);
    r.write("f", "mine\n");
    r.git(&["add", "f"]);
    let head = r.git(&["rev-parse", "HEAD"]);
    let start = std::time::Instant::now();
    assert!(!signing::cancel(r.cwd()).await);
    let cwd = r.cwd().to_owned();
    let run = tokio::spawn(async move { commit_paths(&cwd, "c", &strings(&["f"])).await });
    loop {
        assert!(start.elapsed().as_secs() < 30, "never shown");
        let st = get_status(r.cwd()).await.unwrap();
        if let Some(p) = st.signing {
            assert_eq!(p, "gpg");
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(signing::cancel(r.cwd()).await);
    let m = run.await.unwrap().unwrap_err().message;
    assert!(m.contains("waiting for the signing program (gpg)"), "{m}");
    assert!(start.elapsed().as_secs() < 30);
    assert_eq!(r.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(r.status(), "M  f");
    assert_eq!(get_status(r.cwd()).await.unwrap().signing, None);
    r.git(&["add", "f"]);
}

/// GF998: a hook that takes long isn't a signing program, and can't be
/// stopped half way.
#[tokio::test]
async fn a_slow_hook_is_not_a_signature() {
    let r = repo();
    r.hook("pre-commit", "sleep 3");
    r.write("f", "mine\n");
    let cwd = r.cwd().to_owned();
    let run = tokio::spawn(async move { commit_paths(&cwd, "c", &strings(&["f"])).await });
    tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
    assert_eq!(get_status(r.cwd()).await.unwrap().signing, None);
    assert!(!signing::cancel(r.cwd()).await);
    run.await.unwrap().unwrap();
}
