//! Where a chat's transcript is looked for when it is read, renamed or
//! forked (GF802, GF154, GF888). The expected folders are what the SDK
//! 0.3.358 answered for the same ones, run under node 22 on macOS.
//! A process of its own: it puts a stand-in `git` first in `PATH`.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use claudius_core::session::{Session, SessionOptions};
use claudius_core::{paths, sessions_store};
use serde_json::json;

struct World {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    projects: PathBuf,
    log: PathBuf,
}

/// The `git` in `PATH` notes the folder it is run in, then is the real one.
/// In a folder holding `.hang` it waits for a child of its own instead.
static WORLD: LazyLock<World> = LazyLock::new(|| {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let (bin, log) = (root.join("bin"), root.join("git.log"));
    std::fs::create_dir_all(&bin).unwrap();
    let path = std::env::var("PATH").unwrap();
    let real = path
        .split(':')
        .map(|d| Path::new(d).join("git"))
        .find(|p| p.exists())
        .unwrap();
    let script = format!(
        "#!/bin/sh\n[ \"$1\" = -C ] && cd \"$2\"\npwd -P >> '{}'\nif [ -e .hang ]; then sleep 60; exit 0; fi\nexec '{}' \"$@\"\n",
        log.display(),
        real.display()
    );
    std::fs::write(bin.join("git"), script).unwrap();
    std::fs::set_permissions(bin.join("git"), std::fs::Permissions::from_mode(0o755)).unwrap();
    // SAFETY: every test comes through here before it does anything else.
    unsafe { std::env::set_var("PATH", format!("{}:{path}", bin.display())) };
    assert!(paths::set_home_override(root.join("home")));
    assert!(paths::set_config_dir_override(root.join("config")));
    World {
        projects: root.join("config/projects"),
        _tmp: tmp,
        root,
        log,
    }
});

impl World {
    fn dir(&self, name: &str) -> PathBuf {
        let d = self.root.join(name);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    /// Runs of `git` in `dir`.
    fn runs(&self, dir: &Path) -> usize {
        let log = std::fs::read_to_string(&self.log).unwrap_or_default();
        log.lines().filter(|l| Path::new(l) == dir).count()
    }
    /// The transcript of `id` in the project folder `name`.
    fn put(&self, name: &str, id: &str, text: &str) -> PathBuf {
        let d = self.projects.join(name);
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join(format!("{id}.jsonl"));
        std::fs::write(&f, text).unwrap();
        f
    }
}

fn text(p: &Path) -> String {
    p.to_str().unwrap().to_owned()
}

fn id(n: u32) -> String {
    format!("{n:08x}-0000-4000-8000-000000000000")
}

/// One prompt and its answer, recorded in `cwd`.
fn chat(id: &str, cwd: &str) -> String {
    let row = |ty: &str, uuid: &str, parent: Option<&str>| {
        json!({"type": ty, "uuid": uuid, "parentUuid": parent, "sessionId": id, "cwd": cwd,
               "timestamp": "2026-03-04T05:06:07.000Z", "message": {"role": ty, "content": uuid}})
    };
    format!(
        "{}\n{}\n",
        row("user", "u1", None),
        row("assistant", "a1", Some("u1"))
    )
}

/// What reading, renaming, forking and a live chat find for `dir`.
#[derive(Debug, PartialEq)]
struct Found {
    read: usize,
    live: usize,
    renamed: Option<PathBuf>,
    forked: Option<PathBuf>,
}

fn ask(id: &str, dir: Option<&str>, files: &[&Path]) -> Found {
    let size = |f: &Path| std::fs::metadata(f).map_or(0, |m| m.len());
    let sizes: Vec<u64> = files.iter().map(|f| size(f)).collect();
    let renamed = sessions_store::rename(id, "Named", dir).is_ok();
    let changed = files.iter().zip(sizes).find(|(f, was)| size(f) != *was);
    assert_eq!(renamed, changed.is_some());
    Found {
        read: sessions_store::messages(id, dir, true).len(),
        live: dir.filter(|d| !d.is_empty()).map_or(0, |cwd| {
            let s = session(id, cwd);
            s.resync_from_disk()
        }),
        renamed: changed.map(|(f, _)| f.to_path_buf()),
        forked: sessions_store::fork_source(id, dir).ok().map(|(f, bytes)| {
            assert_eq!(bytes, std::fs::read(&f).unwrap());
            f
        }),
    }
}

fn session(id: &str, cwd: &str) -> Arc<Session> {
    Session::new(SessionOptions {
        id: Some(id.into()),
        cwd: Some(cwd.into()),
        ..Default::default()
    })
    .unwrap()
}

fn all_in(file: &Path, live: usize) -> Found {
    Found {
        read: 2,
        live,
        renamed: Some(file.to_path_buf()),
        forked: Some(file.to_path_buf()),
    }
}

const NOTHING: Found = Found {
    read: 0,
    live: 0,
    renamed: None,
    forked: None,
};

#[test]
fn an_accent_stored_in_two_parts_is_looked_up_composed() {
    let w = &*WORLD;
    let (split, whole) = ("cafe\u{301}", "caf\u{e9}");
    let real = w.dir(split);
    let composed = w.root.join(whole);
    let id = id(1);
    let name = paths::sdk_project_dir_name(&text(&composed));
    let file = w.put(&name, &id, &chat(&id, &text(&composed)));
    if cfg!(target_os = "macos") {
        for dir in [&real, &composed] {
            assert_eq!(ask(&id, Some(&text(dir)), &[&file]), all_in(&file, 2));
        }
    } else {
        // Two names are two folders there.
        assert_eq!(ask(&id, Some(&text(&real)), &[&file]), NOTHING);
    }
    // Under the name as stored, the SDK doesn't find it either.
    let raw = paths::sdk_project_dir_name(&text(&real));
    let other = self::id(2);
    let file = w.put(&raw, &other, &chat(&other, &text(&real)));
    if cfg!(target_os = "macos") {
        assert_eq!(ask(&other, Some(&text(&real)), &[&file]), NOTHING);
    }
}

#[test]
fn a_long_name_is_found_under_another_hash_of_the_same_folder() {
    let w = &*WORLD;
    let dir = w.dir(&format!("{}/{}", "l".repeat(120), "m".repeat(120)));
    let name = paths::sdk_project_dir_name(&text(&dir));
    assert!(name.len() > 201);
    let (same, other) = (id(10), id(11));
    let file = w.put(
        &format!("{}-zzzz", &name[..200]),
        &same,
        &chat(&same, &text(&dir)),
    );
    let strange = w.put(
        &format!("{}-yyyy", &name[..200]),
        &other,
        &chat(&other, "/somewhere/else"),
    );
    assert_eq!(ask(&same, Some(&text(&dir)), &[&file]), all_in(&file, 2));
    assert_eq!(ask(&other, Some(&text(&dir)), &[&strange]), NOTHING);
}

/// A resume in a folder whose transcripts aren't where its path as written
/// encodes to: plan mode, the cost checkpoint and the usage come back with
/// the history.
#[test]
fn a_resume_reads_its_mode_and_costs_where_its_history_is() {
    let w = &*WORLD;
    let real = w.dir("resumed/real");
    let link = w.root.join("resumed-link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let long = w.dir(&format!("{}/{}", "n".repeat(120), "o".repeat(120)));
    let mut cases = vec![(link, real), (long.clone(), long)];
    if cfg!(target_os = "macos") {
        cases.push((w.dir("the\u{301}"), w.root.join("th\u{e9}")));
    }
    for (n, (cwd, stored)) in cases.iter().enumerate() {
        let (cwd, id) = (text(cwd), id(70 + n as u32));
        let row = |ty: &str, more: serde_json::Value| {
            let mut e = json!({"type": ty, "sessionId": id, "cwd": text(stored),
                "timestamp": "2026-03-04T05:06:07.000Z"});
            e.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            format!("{e}\n")
        };
        let usage = json!({"input_tokens": 5, "output_tokens": 7});
        let lines = [
            row(
                "user",
                json!({"uuid": "u1", "permissionMode": "plan", "message": {"role": "user", "content": "x"}}),
            ),
            row(
                "assistant",
                json!({"uuid": "a1", "parentUuid": "u1", "requestId": "r1",
                "message": {"id": "m1", "role": "assistant", "model": "claude-opus-5-6", "content": [], "usage": usage}}),
            ),
            row(
                "cost-state",
                json!({"totalCostUSD": 3, "totalAPIDuration": 1, "modelUsage": {}}),
            ),
        ];
        w.put(
            &paths::sdk_project_dir_name(&text(stored)),
            &id,
            &lines.concat(),
        );
        assert_eq!(sessions_store::messages(&id, Some(&cwd), false).len(), 2);
        let mode = claudius_core::session_manager::last_recorded_permission_mode(&id, &cwd);
        assert_eq!(mode.as_deref(), Some("plan"), "{cwd}");
        let cost = claudius_core::sdk_cost_state::last_recorded_cost_state(&id, &cwd);
        assert_eq!(cost.map(|c| c.total_cost_usd), Some(3.0), "{cwd}");
        let used = claudius_core::usage_seed::estimate_usage_from_transcripts(&cwd, &id);
        assert_eq!(used.map(|u| u.output_tokens as i64), Some(7), "{cwd}");
    }
}

/// A repository `name` and a worktree of it, with each one's project folder.
fn repo(w: &World, name: &str) -> (PathBuf, String, String) {
    let main = w.dir(name);
    let tree = w.root.join(format!("{name}-tree"));
    for args in [
        &["init", "-q"][..],
        &["commit", "-q", "--allow-empty", "-m", "one"],
        &["worktree", "add", "-q", &text(&tree)],
    ] {
        let mut git = Command::new("git");
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("GIT_") {
                git.env_remove(k);
            }
        }
        let out = git
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(&main)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    let names = [&main, &tree].map(|d| paths::sdk_project_dir_name(&text(d)));
    let [own, trees] = names;
    (main, own, trees)
}

#[test]
fn an_empty_copy_doesnt_hide_the_real_one() {
    let w = &*WORLD;
    let (main, own, tree) = repo(w, "empty");
    let id = id(20);
    let empty = w.put(&own, &id, "");
    let real = w.put(&tree, &id, &chat(&id, &text(&main)));
    let files = [&*empty, &*real];
    assert_eq!(ask(&id, Some(&text(&main)), &files), all_in(&real, 2));
    // No folder, or an empty one, is every project.
    for dir in [None, Some("")] {
        assert_eq!(ask(&id, dir, &files), all_in(&real, 0));
    }
    assert_eq!(std::fs::metadata(&empty).unwrap().len(), 0);
}

#[test]
fn a_copy_that_cant_be_opened_ends_a_rename_but_not_a_fork() {
    let w = &*WORLD;
    let (main, own, tree) = repo(w, "odd");
    let cwd = text(&main);
    let id = id(30);
    let folder = w.projects.join(&own).join(format!("{id}.jsonl"));
    std::fs::create_dir_all(&folder).unwrap();
    let real = w.put(&tree, &id, &chat(&id, &cwd));
    let err = sessions_store::rename(&id, "Named", Some(&cwd)).unwrap_err();
    assert!(err.to_string().starts_with("EISDIR"), "{err}");
    assert_eq!(
        sessions_store::fork_source(&id, Some(&cwd)).unwrap().0,
        real
    );

    let id = self::id(31);
    let locked = w.put(&own, &id, "{}\n");
    let real = w.put(&tree, &id, &chat(&id, &cwd));
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&locked).is_ok() {
        return; // root
    }
    let err = sessions_store::rename(&id, "Named", Some(&cwd)).unwrap_err();
    assert!(err.to_string().starts_with("EACCES"), "{err}");
    assert_eq!(
        sessions_store::fork_source(&id, Some(&cwd)).unwrap().0,
        real
    );
}

#[test]
fn nothing_found_says_where_it_looked() {
    let w = &*WORLD;
    let dir = text(&w.dir("nowhere"));
    w.dir("config/projects");
    let id = id(40);
    let errors = |dir| {
        let fork = sessions_store::fork_source(&id, dir).unwrap_err();
        let rename = sessions_store::rename(&id, "Named", dir).unwrap_err();
        [fork.to_string(), rename.to_string()]
    };
    let there = format!("Session {id} not found in project directory for {dir}");
    assert_eq!(errors(Some(&dir)), [there.clone(), there]);
    let anywhere = [
        format!("Session {id} not found"),
        format!("Session {id} not found in any project directory"),
    ];
    assert_eq!(errors(None), anywhere);
    assert_eq!(errors(Some("")), anywhere);
}

#[tokio::test]
async fn a_chat_in_its_own_folder_never_runs_git() {
    let w = &*WORLD;
    let dir = w.dir("own");
    let cwd = text(&dir);
    let id = id(50);
    let file = w.put(&paths::sdk_project_dir_name(&cwd), &id, &chat(&id, &cwd));
    let mut opts = SessionOptions {
        id: Some(id.clone()),
        resume: Some(id.clone()),
        cwd: Some(cwd.clone()),
        ..Default::default()
    };
    opts.runtime.claude_bin = Some("/usr/bin/true".into());
    let s = Session::new(opts).unwrap();
    s.start().await;
    let replayed = s.buffer_snapshot();
    assert!(replayed.iter().any(|e| e["message"]["uuid"] == "a1"));
    let started = w.runs(&dir);
    assert_eq!(ask(&id, Some(&cwd), &[&file]), all_in(&file, 2));
    s.resync_from_disk();
    assert_eq!(w.runs(&dir), started, "reading, renaming, forking");
    // The folder check at a start may ask the registered folders; this isn't one.
    assert_eq!(started, 0);
}

#[test]
fn a_git_that_hangs_costs_five_seconds_at_most() {
    let w = &*WORLD;
    let dir = w.dir("hangs");
    std::fs::write(dir.join(".hang"), "").unwrap();
    let cwd = text(&dir);
    let id = id(60);
    let s = session(&id, &cwd);
    let t = Instant::now();
    assert_eq!(s.resync_from_disk(), 0);
    let took = t.elapsed();
    assert!(took < Duration::from_secs(20), "{took:?}");
    assert_eq!(w.runs(&dir), 1);
    // What is written later still arrives, without git.
    w.put(&paths::sdk_project_dir_name(&cwd), &id, &chat(&id, &cwd));
    assert_eq!(s.resync_from_disk(), 2);
    assert_eq!(w.runs(&dir), 1);
}
