//! CC 2.1.348 parity on real repos, ported from W's
//! `tests/unit/cc-parity-2.1.348-base-divergence.test.ts`: "Improved Remote
//! Control and cloud sessions on desktop and web: they now show how far the
//! branch is behind its base, and when its pull request has new commits to
//! pull".
//!
//! [`get_base_divergence`] against a local bare "origin", a clone standing in
//! for "someone else" and the workspace's own clone; the PR normalizers
//! carrying `baseRefName` / `headRefOid`; and the chip copy. The route's
//! argv and answers are pinned against the TS by
//! `claudius-server/tests/git_sync.rs`'s golden replay.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;

use claudius_core::base_divergence::{BaseDivergence, base_divergence_label};
use claudius_core::git::{BaseDivergenceOpts, get_base_divergence};
use claudius_core::js_string;
use claudius_core::pr_status::{normalize_github_pr, normalize_gitlab_mr};
use serde_json::json;

/// A setup git, isolated from the developer's config and from `GIT_*`
/// exported by an outer repo's hooks (`GIT_INDEX_FILE`, `GIT_DIR`).
fn g(cwd: &Path, args: &[&str]) -> String {
    let mut cmd = Command::new("git");
    cmd.args(args).current_dir(cwd);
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

fn commit(cwd: &Path, file: &str, msg: &str) {
    std::fs::write(cwd.join(file), format!("{msg}\n")).unwrap();
    g(cwd, &["add", "."]);
    g(cwd, &["commit", "-q", "-m", msg]);
}

/// The TS `beforeEach`: a bare `origin.git` with `main`, `upstream` (a
/// working clone for "someone else") and `clone` (the workspace) on a
/// pushed `feature` branch one commit ahead of `main`.
struct World {
    _dir: tempfile::TempDir,
    tmp: PathBuf,
    upstream: PathBuf,
    clone: PathBuf,
}

impl World {
    fn new() -> World {
        let dir = tempfile::tempdir().unwrap();
        let tmp = dir.path().canonicalize().unwrap();
        let bare = tmp.join("origin.git");
        let upstream = tmp.join("upstream");
        let clone = tmp.join("clone");
        let s = |p: &Path| p.display().to_string();
        g(&tmp, &["init", "-q", "--bare", "-b", "main", &s(&bare)]);
        g(&tmp, &["clone", "-q", &s(&bare), &s(&upstream)]);
        g(&upstream, &["checkout", "-q", "-b", "main"]);
        commit(&upstream, "a.txt", "init");
        g(&upstream, &["push", "-q", "origin", "main"]);
        g(&tmp, &["clone", "-q", &s(&bare), &s(&clone)]);
        g(&clone, &["checkout", "-q", "-b", "feature"]);
        commit(&clone, "f.txt", "feature work");
        g(&clone, &["push", "-q", "-u", "origin", "feature"]);
        World {
            _dir: dir,
            tmp,
            upstream,
            clone,
        }
    }

    fn cwd(&self) -> String {
        self.clone.display().to_string()
    }

    async fn div(&self, opts: BaseDivergenceOpts<'_>) -> Option<BaseDivergence> {
        get_base_divergence(&self.cwd(), opts).await
    }

    async fn plain(&self) -> Option<BaseDivergence> {
        self.div(BaseDivergenceOpts::default()).await
    }

    async fn with_base(&self, pr_base: &str) -> Option<BaseDivergence> {
        let opts = BaseDivergenceOpts {
            pr_base: Some(pr_base),
            pr_head_oid: None,
        };
        self.div(opts).await
    }

    async fn with_head(&self, oid: &str) -> Option<BaseDivergence> {
        let opts = BaseDivergenceOpts {
            pr_base: None,
            pr_head_oid: Some(oid),
        };
        self.div(opts).await
    }

    async fn new_commits(&self, oid: &str) -> bool {
        self.with_head(oid).await.unwrap().pr_has_new_commits
    }

    /// Someone else pushes a commit to the PR branch; its sha.
    fn push_to_pr(&self) -> String {
        let up = &self.upstream;
        g(up, &["fetch", "-q", "origin", "feature"]);
        g(up, &["checkout", "-q", "-b", "feature", "origin/feature"]);
        commit(up, "g.txt", "review fix");
        g(up, &["push", "-q", "origin", "feature"]);
        g(up, &["rev-parse", "HEAD"])
    }
}

fn div(base: &str, base_ref: &str, behind: f64, ahead: f64, new: bool) -> BaseDivergence {
    BaseDivergence {
        base: base.into(),
        base_ref: base_ref.into(),
        behind,
        ahead,
        pr_has_new_commits: new,
    }
}

// ------------------------------ getBaseDivergence ------------------------------

#[tokio::test]
async fn counts_commits_on_the_remote_default_the_branch_lacks_after_a_fetch() {
    let w = World::new();
    commit(&w.upstream, "b.txt", "main 1");
    commit(&w.upstream, "c.txt", "main 2");
    g(&w.upstream, &["push", "-q", "origin", "main"]);

    // Never fetches by itself: before a fetch the base looks unchanged.
    let before = w.plain().await.unwrap();
    assert_eq!(before, div("main", "origin/main", 0.0, 1.0, false));

    g(&w.clone, &["fetch", "-q", "origin"]);
    let after = w.plain().await.unwrap();
    assert_eq!(after, div("main", "origin/main", 2.0, 1.0, false));
    assert_eq!(
        js_string::stringify(&after.to_json()),
        r#"{"base":"main","baseRef":"origin/main","behind":2,"ahead":1,"prHasNewCommits":false}"#
    );
}

#[tokio::test]
async fn uses_the_prs_base_branch_when_there_is_one() {
    let w = World::new();
    g(
        &w.upstream,
        &["checkout", "-q", "-b", "release", "origin/main"],
    );
    commit(&w.upstream, "r.txt", "release fix");
    g(&w.upstream, &["push", "-q", "origin", "release"]);
    g(&w.clone, &["fetch", "-q", "origin"]);
    let d = w.with_base("release").await.unwrap();
    assert_eq!(
        (d.base.as_str(), d.base_ref.as_str()),
        ("release", "origin/release")
    );
    assert_eq!(d.behind, 1.0);
}

#[tokio::test]
async fn an_invalid_pr_base_falls_back_to_the_remote_default() {
    let w = World::new();
    let d = w.with_base("--upload-pack=evil").await.unwrap();
    assert_eq!(d.base, "main");
    for bad in ["", "a..b", "a b", "x.lock", "a~1", "a@{0}", "a/"] {
        assert_eq!(w.with_base(bad).await.unwrap().base, "main", "{bad:?}");
    }
}

#[tokio::test]
async fn the_pr_head_at_head_or_already_merged_in_is_nothing_new() {
    let w = World::new();
    let head = g(&w.clone, &["rev-parse", "HEAD"]);
    assert!(!w.new_commits(&head).await);
    let parent = g(&w.clone, &["rev-parse", "HEAD~1"]);
    assert!(!w.new_commits(&parent).await);
    // Lower-cased first, as TS does.
    assert!(!w.new_commits(&head.to_uppercase()).await);
}

#[tokio::test]
async fn the_pr_head_with_commits_this_clone_lacks_is_new_commits_to_pull() {
    let w = World::new();
    let pr_head = w.push_to_pr();

    // Not fetched yet (`merge-base` exits 128 on an unknown commit).
    assert!(w.new_commits(&pr_head).await);
    // Still new after a fetch (fetched, not yet pulled)…
    g(&w.clone, &["fetch", "-q", "origin"]);
    assert!(w.new_commits(&pr_head).await);
    // …and gone once pulled.
    g(&w.clone, &["merge", "-q", "--ff-only", "origin/feature"]);
    assert!(!w.new_commits(&pr_head).await);
}

#[tokio::test]
async fn a_non_sha_pr_head_is_ignored() {
    let w = World::new();
    let pr_head = w.push_to_pr();
    assert!(!w.new_commits("HEAD~1").await);
    // Neither 40 nor 64 hex digits, or not hex at all.
    assert!(!w.new_commits(&pr_head[..39]).await);
    assert!(!w.new_commits(&format!("{pr_head}0")).await);
    assert!(!w.new_commits(&format!("{pr_head}\n")).await);
    assert!(!w.new_commits(&format!("{}g", &pr_head[..39])).await);
    // A 64-digit (SHA-256-sized) unknown oid is a commit this clone lacks.
    assert!(w.new_commits(&"ab".repeat(32)).await);
}

#[tokio::test]
async fn on_the_base_branch_itself_theres_nothing_to_be_behind() {
    let w = World::new();
    g(&w.clone, &["checkout", "-q", "main"]);
    let d = w.plain().await.unwrap();
    assert_eq!(d, div("main", "origin/main", 0.0, 0.0, false));
}

#[tokio::test]
async fn a_detached_head_or_a_non_repo_is_none() {
    let w = World::new();
    g(&w.clone, &["checkout", "-q", "--detach"]);
    assert_eq!(w.plain().await, None);
    let tmp = w.tmp.display().to_string();
    assert_eq!(
        get_base_divergence(&tmp, BaseDivergenceOpts::default()).await,
        None
    );
    assert_eq!(
        get_base_divergence(&format!("{tmp}/missing"), BaseDivergenceOpts::default()).await,
        None
    );
}

#[tokio::test]
async fn a_local_base_counts_when_there_is_no_remote_tracking_ref() {
    let w = World::new();
    g(&w.clone, &["branch", "-q", "develop", "main"]);
    let d = w.with_base("develop").await.unwrap();
    assert_eq!(d, div("develop", "develop", 0.0, 1.0, false));
}

#[tokio::test]
async fn an_unknown_base_is_none_unless_the_pr_has_commits_to_pull() {
    let w = World::new();
    assert_eq!(w.with_base("nowhere").await, None);
    let pr_head = w.push_to_pr();
    let opts = BaseDivergenceOpts {
        pr_base: Some("nowhere"),
        pr_head_oid: Some(&pr_head),
    };
    // No ref to count against: the base's name stands in for it.
    assert_eq!(
        w.div(opts).await,
        Some(div("nowhere", "nowhere", 0.0, 0.0, true))
    );
}

#[tokio::test]
async fn no_origin_head_and_no_pr_base_is_none() {
    let w = World::new();
    g(&w.clone, &["remote", "set-head", "origin", "--delete"]);
    assert_eq!(w.plain().await, None);
    // The PR's base still works without it.
    assert_eq!(w.with_base("main").await.unwrap().base_ref, "origin/main");
}

#[tokio::test]
async fn a_lone_surrogate_in_the_pr_base_reaches_git_as_u_fffd_and_comes_back_as_given() {
    let w = World::new();
    let pr_head = w.push_to_pr();
    let base = format!("x{}", js_string::lone(0xd800));
    let opts = BaseDivergenceOpts {
        pr_base: Some(&base),
        pr_head_oid: Some(&pr_head),
    };
    let d = w.div(opts).await.unwrap();
    assert_eq!(
        js_string::stringify(&d.to_json()),
        r#"{"base":"x\ud800","baseRef":"x\ud800","behind":0,"ahead":0,"prHasNewCommits":true}"#
    );
    // A local `x\u{fffd}` branch is the ref git finds for it.
    g(&w.clone, &["branch", "-q", "x\u{fffd}", "main"]);
    let d = w.div(opts).await.unwrap();
    assert_eq!((d.base_ref.as_str(), d.ahead), (base.as_str(), 1.0));
}

// ----------------------- PR normalizers carry the base and head -----------------------

#[test]
fn github_base_ref_name_and_head_ref_oid() {
    let oid = "a".repeat(40);
    let raw = json!({"number": 7, "state": "OPEN", "baseRefName": "main", "headRefOid": oid});
    let b = normalize_github_pr(&raw).unwrap().unwrap();
    assert_eq!(b["baseRefName"], "main");
    assert_eq!(b["headRefOid"], oid.as_str());
    // After `checks`, as the spread puts them.
    let keys: Vec<&String> = b.as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        [
            "host",
            "number",
            "url",
            "state",
            "checks",
            "baseRefName",
            "headRefOid"
        ]
    );
    let b = normalize_github_pr(&json!({"number": 7, "state": "OPEN"}))
        .unwrap()
        .unwrap();
    assert!(b.get("baseRefName").is_none() && b.get("headRefOid").is_none());
    // Only a non-empty string.
    for v in [json!(""), json!(5), json!(null), json!(["main"]), json!({})] {
        let raw = json!({"number": 7, "baseRefName": v, "headRefOid": v});
        let b = normalize_github_pr(&raw).unwrap().unwrap();
        assert!(b.get("baseRefName").is_none() && b.get("headRefOid").is_none());
    }
}

#[test]
fn gitlab_target_branch_and_sha() {
    let sha = "b".repeat(40);
    let raw = json!({"iid": 3, "state": "opened", "target_branch": "develop", "sha": sha});
    let b = normalize_gitlab_mr(&raw).unwrap();
    assert_eq!(b["baseRefName"], "develop");
    assert_eq!(b["headRefOid"], sha.as_str());
    // GitHub's names mean nothing to glab's JSON.
    let raw = json!({"iid": 3, "baseRefName": "main", "headRefOid": sha, "target_branch": ""});
    let b = normalize_gitlab_mr(&raw).unwrap();
    assert!(b.get("baseRefName").is_none() && b.get("headRefOid").is_none());
}

// ------------------------------ baseDivergenceLabel ------------------------------

#[test]
fn chip_text_and_tooltip() {
    let (text, title) = base_divergence_label(&div("main", "origin/main", 3.0, 1.0, false));
    assert_eq!(text, "\u{2193}3 behind main");
    assert_eq!(
        title,
        "This branch is 3 commits behind origin/main, as of the last fetch. It has 1 commit the base doesn't. Merge or rebase onto main to catch up."
    );
    let (text, title) = base_divergence_label(&div("dev", "dev", 1.0, 0.0, true));
    assert_eq!(text, "\u{2193}1 behind dev");
    assert_eq!(
        title,
        "This branch is 1 commit behind dev, as of the last fetch. Merge or rebase onto dev to catch up."
    );
    let (text, title) = base_divergence_label(&div("main", "origin/main", 0.0, 2.0, false));
    assert_eq!(text, "\u{2193}0 behind main");
    assert!(
        title.starts_with("This branch is 0 commits behind"),
        "{title}"
    );
    assert!(
        title.contains(" It has 2 commits the base doesn't."),
        "{title}"
    );
}
