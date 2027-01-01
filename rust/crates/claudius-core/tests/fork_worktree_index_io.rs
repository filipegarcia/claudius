//! CC 2.1.335 (f5c5aa40, 3a1cb9bd): an I/O error never wipes the fork
//! worktree index. The fork half of
//! `tests/unit/cc-parity-2.1.335-store-io-error.test.ts`, on real repos and
//! a real `index.json` under a temp `$HOME`.
//!
//! Where the TS mocks `fs.readFile` to reject with `EIO`, the index here is
//! made write-only (mode 0200: the read fails with `EACCES`, a write in
//! place would still go through, as with the TS's mock), either before the
//! fork or, for a read that fails only when the fork is recorded, by the
//! source repo's `post-checkout` hook, which `git worktree add` runs between
//! the pre-check and the record.
#![cfg(unix)]

use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use claudius_core::fork_worktrees::{self, ForkWorktree, ForkWorktreeInfo};
use claudius_core::paths;
use serde_json::Value;

/// One temp `$HOME` for the binary (the override is first-call-wins); the
/// tests share it, so they run one at a time, each on a fresh
/// `fork-worktrees` root.
async fn fresh_home() -> tokio::sync::MutexGuard<'static, ()> {
    static HOME: OnceLock<tempfile::TempDir> = OnceLock::new();
    // Held across the forks' awaits, so tokio's.
    static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let guard = SERIAL.lock().await;
    HOME.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap().join("home");
        std::fs::create_dir_all(&home).unwrap();
        assert!(paths::set_home_override(home));
        dir
    });
    let root = PathBuf::from(fork_worktrees::fork_worktrees_root());
    // Guard: never touch the developer's real fork index.
    assert!(root.starts_with(std::env::temp_dir().canonicalize().unwrap()));
    if root.exists() {
        std::fs::remove_dir_all(&root).unwrap();
    }
    guard
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

/// `makeRepo()`: one commit; its own hooks folder and no signing, whatever
/// the user's global config says.
fn make_repo() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().canonicalize().unwrap();
    git(&repo, &["init", "-q"]);
    let hooks = repo.join(".git/hooks");
    for (k, v) in [
        ("user.email", "t@t.co"),
        ("user.name", "T"),
        ("commit.gpgsign", "false"),
        ("core.hooksPath", hooks.to_str().unwrap()),
    ] {
        git(&repo, &["config", k, v]);
    }
    std::fs::write(repo.join("README.md"), "hi\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    (dir, repo)
}

async fn fork(repo: &Path, id: &str) -> ForkWorktree {
    fork_worktrees::create_fork_worktree(repo.to_str().unwrap(), id)
        .await
        .unwrap()
}

fn created(res: ForkWorktree) -> ForkWorktreeInfo {
    match res {
        ForkWorktree::Created(info) => info,
        other => panic!("expected a worktree, got {other:?}"),
    }
}

fn chmod(p: &str, mode: u32) {
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// The recorded fork ids, in the index's order.
fn fork_ids(text: &str) -> Vec<String> {
    let v: Value = serde_json::from_str(text).unwrap();
    v["forks"].as_object().unwrap().keys().cloned().collect()
}

/// Mode 0200 blocks the read only for a non-root user.
fn read_blocked(index: &str) -> bool {
    let blocked = std::fs::read(index).is_err();
    if !blocked {
        eprintln!("skipped: running as root, a mode-0200 file still reads");
    }
    blocked
}

#[tokio::test]
async fn an_unreadable_index_refuses_the_fork_and_is_left_alone() {
    let _home = fresh_home().await;
    let (_dir, repo) = make_repo();
    let first = created(fork(&repo, "aaaa0000-first").await);
    let index = fork_worktrees::index_file();
    let before = std::fs::read_to_string(&index).unwrap();
    assert_eq!(fork_ids(&before), ["aaaa0000-first"]);

    chmod(&index, 0o200);
    if !read_blocked(&index) {
        return chmod(&index, 0o644);
    }
    let second = fork(&repo, "bbbb1111-second").await;
    // The read-only lookup fails too (its callers take that for no
    // worktree), and writes nothing.
    let lookup = fork_worktrees::fork_worktree_cwd("aaaa0000-first");
    chmod(&index, 0o644);
    assert_eq!(
        second,
        ForkWorktree::Failed(Some(
            "couldn't read the fork worktree index (EACCES)".into()
        ))
    );
    assert_eq!(lookup.unwrap_err().code.as_deref(), Some("EACCES"));

    assert_eq!(std::fs::read_to_string(&index).unwrap(), before);
    // No orphan worktree or branch for the refused fork.
    assert_eq!(
        git(&repo, &["branch", "--list", "claudius/fork-bbbb1111"]).trim(),
        ""
    );
    let root = PathBuf::from(fork_worktrees::fork_worktrees_root());
    assert!(!root.join("fork-bbbb1111").exists());
    let found = fork_worktrees::fork_worktree_cwd("aaaa0000-first").unwrap();
    assert_eq!(
        found,
        Some((first.path, Some(repo.to_str().unwrap().to_owned())))
    );
}

#[tokio::test]
async fn an_index_unreadable_only_at_record_time_keeps_the_other_records() {
    let _home = fresh_home().await;
    let (_dir, repo) = make_repo();
    created(fork(&repo, "cccc2222-first").await);
    let index = fork_worktrees::index_file();
    let before = std::fs::read_to_string(&index).unwrap();

    // The pre-check reads the index; `worktree add` then runs this hook, so
    // the read right before the record fails.
    let hook = repo.join(".git/hooks/post-checkout");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, format!("#!/bin/sh\nchmod 200 '{index}'\n")).unwrap();
    chmod(hook.to_str().unwrap(), 0o755);
    let res = fork(&repo, "dddd3333-second").await;
    std::fs::remove_file(&hook).unwrap();
    let blocked = read_blocked(&index);
    chmod(&index, 0o644);
    if !blocked {
        return;
    }

    // The fork runs in its worktree; it just isn't remembered.
    let info = created(res);
    assert!(info.path.ends_with("/fork-dddd3333"), "{}", info.path);
    assert!(Path::new(&info.path).is_dir());
    assert_eq!(std::fs::read_to_string(&index).unwrap(), before);
    assert_eq!(
        fork_worktrees::fork_worktree_cwd("dddd3333-second"),
        Ok(None)
    );
}

#[tokio::test]
async fn a_corrupt_index_is_moved_aside_and_forks_keep_working() {
    let _home = fresh_home().await;
    let (_dir, repo) = make_repo();
    let root = PathBuf::from(fork_worktrees::fork_worktrees_root());
    std::fs::create_dir_all(&root).unwrap();
    let index = fork_worktrees::index_file();
    let torn = r#"{"version":1,"forks":{"x":"#;
    std::fs::write(&index, torn).unwrap();
    created(fork(&repo, "eeee4444-corrupt").await);

    let aside: Vec<String> = std::fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.starts_with("index.json.corrupt-"))
        .collect();
    assert_eq!(aside.len(), 1, "{aside:?}");
    let stamp = &aside[0]["index.json.corrupt-".len()..];
    assert!(!stamp.is_empty() && stamp.bytes().all(|b| b.is_ascii_digit()));
    assert_eq!(std::fs::read_to_string(root.join(&aside[0])).unwrap(), torn);
    assert_eq!(
        fork_ids(&std::fs::read_to_string(&index).unwrap()),
        ["eeee4444-corrupt"]
    );

    // The lookup's read moves one aside too; a `forks` that isn't an object
    // or array is no index either.
    for text in ["{", r#"{"version":1,"forks":"str"}"#, "[1]"] {
        for e in std::fs::read_dir(&root).unwrap() {
            let name = e.unwrap().file_name().into_string().unwrap();
            if name.starts_with("index.json.corrupt-") {
                std::fs::remove_file(root.join(name)).unwrap();
            }
        }
        std::fs::write(&index, text).unwrap();
        assert_eq!(fork_worktrees::fork_worktree_cwd("x"), Ok(None), "{text}");
        assert!(!Path::new(&index).exists(), "{text}");
        let moved = std::fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.to_str().unwrap().contains("index.json.corrupt-"))
            .unwrap();
        assert_eq!(std::fs::read_to_string(moved).unwrap(), text);
    }
}

#[tokio::test]
async fn a_missing_index_is_an_empty_one_and_writes_replace_it_whole() {
    let _home = fresh_home().await;
    assert_eq!(fork_worktrees::fork_worktree_cwd("nope"), Ok(None));
    let (_dir, repo) = make_repo();
    created(fork(&repo, "ffff5555-new").await);
    let index = fork_worktrees::index_file();
    let ino = std::fs::metadata(&index).unwrap().ino();
    created(fork(&repo, "ffff6666-next").await);
    assert_eq!(
        fork_ids(&std::fs::read_to_string(&index).unwrap()),
        ["ffff5555-new", "ffff6666-next"]
    );
    // A temp file renamed over the index, never a write in place.
    assert_ne!(std::fs::metadata(&index).unwrap().ino(), ino);
    let root = PathBuf::from(fork_worktrees::fork_worktrees_root());
    let tmp: Vec<String> = std::fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.ends_with(".tmp"))
        .collect();
    assert_eq!(tmp, Vec::<String>::new());
}

#[tokio::test]
async fn inherit_fork_worktree_copies_source_association_and_keeps_source() {
    let _home = fresh_home().await;
    let (_dir, repo) = make_repo();
    let source = "abcdabcd-0000-0000-0000-000000000001";
    let rewound = "abcdabcd-0000-0000-0000-000000000002";
    let other = "12345678-0000-0000-0000-000000000003";
    let wt = created(fork(&repo, source).await).path;
    let repo_str = repo.to_str().unwrap().to_owned();

    assert_eq!(fork_worktrees::fork_worktree_cwd(rewound), Ok(None));
    assert_eq!(
        fork_worktrees::inherit_fork_worktree(source, rewound),
        Some(wt.clone())
    );
    assert_eq!(
        fork_worktrees::fork_worktree_cwd(rewound),
        Ok(Some((wt.clone(), Some(repo_str.clone()))))
    );
    // The source keeps its own record.
    assert_eq!(
        fork_worktrees::fork_worktree_cwd(source),
        Ok(Some((wt.clone(), Some(repo_str.clone()))))
    );

    // An existing record on `fork_id` is not overwritten.
    let other_wt = created(fork(&repo, other).await).path;
    assert_eq!(fork_worktrees::inherit_fork_worktree(source, other), None);
    assert_eq!(
        fork_worktrees::fork_worktree_cwd(other),
        Ok(Some((other_wt, Some(repo_str))))
    );
}

#[tokio::test]
async fn inherit_fork_worktree_noops_for_missing_source_and_unreadable_index() {
    let _home = fresh_home().await;
    let index = fork_worktrees::index_file();

    // Missing source with no index file: returns None and does not create one.
    assert_eq!(
        fork_worktrees::inherit_fork_worktree("no-such-source", "new-fork"),
        None
    );
    assert!(!Path::new(&index).exists());
    assert_eq!(fork_worktrees::fork_worktree_cwd("new-fork"), Ok(None));

    // Unreadable index: returns None and leaves the file untouched.
    let (_dir, repo) = make_repo();
    created(fork(&repo, "aaaa0000-src").await);
    let before = std::fs::read_to_string(&index).unwrap();
    chmod(&index, 0o200);
    if !read_blocked(&index) {
        return chmod(&index, 0o644);
    }
    let inherited = fork_worktrees::inherit_fork_worktree("aaaa0000-src", "bbbb1111-dst");
    chmod(&index, 0o644);
    assert_eq!(inherited, None);
    assert_eq!(std::fs::read_to_string(&index).unwrap(), before);
    assert_eq!(fork_worktrees::fork_worktree_cwd("bbbb1111-dst"), Ok(None));
}

#[tokio::test]
async fn fork_worktree_cwd_handles_non_string_source_cwd() {
    let _home = fresh_home().await;
    let root = PathBuf::from(fork_worktrees::fork_worktrees_root());
    std::fs::create_dir_all(&root).unwrap();
    let wt_dir = root.join("existing-wt");
    std::fs::create_dir_all(&wt_dir).unwrap();
    let wt_str = wt_dir.to_str().unwrap();

    let index = fork_worktrees::index_file();
    let payload = serde_json::json!({
        "version": 1,
        "forks": {
            "missing-src": { "cwd": wt_str, "branch": "b" },
            "null-src": { "cwd": wt_str, "branch": "b", "sourceCwd": null },
            "num-src": { "cwd": wt_str, "branch": "b", "sourceCwd": 42 },
            "bool-src": { "cwd": wt_str, "branch": "b", "sourceCwd": true },
            "obj-src": { "cwd": wt_str, "branch": "b", "sourceCwd": {} },
            "arr-src": { "cwd": wt_str, "branch": "b", "sourceCwd": [] },
            "bad-cwd": { "cwd": 123, "branch": "b", "sourceCwd": wt_str },
            "missing-dir": { "cwd": root.join("nope").to_str().unwrap(), "branch": "b" }
        }
    });
    std::fs::write(&index, payload.to_string()).unwrap();

    for id in [
        "missing-src",
        "null-src",
        "num-src",
        "bool-src",
        "obj-src",
        "arr-src",
    ] {
        assert_eq!(
            fork_worktrees::fork_worktree_cwd(id),
            Ok(Some((wt_str.to_owned(), None))),
            "{id}"
        );
    }
    assert_eq!(fork_worktrees::fork_worktree_cwd("bad-cwd"), Ok(None));
    assert_eq!(fork_worktrees::fork_worktree_cwd("missing-dir"), Ok(None));
}

/// GF216: none of several forks at once loses its record.
#[tokio::test(flavor = "multi_thread")]
async fn forks_at_the_same_time_are_all_recorded() {
    let _home = fresh_home().await;
    let (_dir, repo) = make_repo();
    created(fork(&repo, "aaaa0000-source").await);
    let threads: Vec<_> = (0..24)
        .map(|i| {
            std::thread::spawn(move || {
                fork_worktrees::inherit_fork_worktree("aaaa0000-source", &format!("copy-{i}"))
            })
        })
        .collect();
    for t in threads {
        assert!(t.join().unwrap().is_some());
    }
    let index = std::fs::read_to_string(fork_worktrees::index_file()).unwrap();
    assert_eq!(fork_ids(&index).len(), 25);
}

/// GF498: a fork's folder is its worktree, also when that is gone or its
/// record was lost.
#[tokio::test]
async fn a_fork_never_falls_back_to_the_main_checkout() {
    let _home = fresh_home().await;
    let (_dir, repo) = make_repo();
    let info = created(fork(&repo, "abcd0000-fork").await);
    let home = Ok(Some((
        info.path.clone(),
        Some(repo.to_str().unwrap().to_owned()),
    )));
    let index = fork_worktrees::index_file();
    std::fs::rename(&index, format!("{index}.aside")).unwrap();
    assert_eq!(fork_worktrees::fork_home("abcd0000-fork"), home);
    assert_eq!(fork_worktrees::fork_home("other000-chat"), Ok(None));
    std::fs::rename(format!("{index}.aside"), &index).unwrap();
    std::fs::remove_dir_all(&info.path).unwrap();
    assert_eq!(fork_worktrees::fork_home("abcd0000-fork"), home);
}

/// GF498: nothing is started while it can't be known where.
#[tokio::test]
async fn an_unreadable_index_says_so_for_a_chat_that_names_a_worktree() {
    let _home = fresh_home().await;
    let (_dir, repo) = make_repo();
    let info = created(fork(&repo, "abcd1111-fork").await);
    let id = "0c9d4f52-7a55-4b0f-9b7c-3f0a5f1c2e11";
    static CONFIG: OnceLock<tempfile::TempDir> = OnceLock::new();
    let config = CONFIG.get_or_init(|| tempfile::tempdir().unwrap()).path();
    assert!(paths::set_config_dir_override(config.to_path_buf()));
    let dir = config.join("projects/-p");
    std::fs::create_dir_all(&dir).unwrap();
    let write = |text: &str| {
        let line = serde_json::json!({"type": "user", "cwd": repo, "sessionId": id,
            "message": {"role": "user", "content": text}});
        std::fs::write(dir.join(format!("{id}.jsonl")), format!("{line}\n")).unwrap();
    };
    let index = fork_worktrees::index_file();
    chmod(&index, 0o200);
    if !read_blocked(&index) {
        return chmod(&index, 0o644);
    }
    write(&format!("edit {}/README.md", info.path));
    let refused = fork_worktrees::fork_home(id);
    write("hi");
    let plain = fork_worktrees::fork_home(id);
    chmod(&index, 0o644);
    assert!(refused.unwrap_err().contains("EACCES"));
    assert_eq!(plain, Ok(None));
}
