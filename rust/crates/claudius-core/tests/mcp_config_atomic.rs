//! MCP config adds and removes under load (CC 2.1.318 / 2.1.319, main's
//! `d2955de1`): `.mcp.json` saves write a temp file and rename it, so a
//! reader never sees an empty or cut-off file and a save that fails part way
//! leaves the old one whole; adds and removes on one file wait for each
//! other, and for any other save of a settings file (`withSettingsFileLock`,
//! keyed on the resolved file), so overlapping ones
//! keep every server. The single-request cases (mode kept, symlinks written
//! through, read-only folders, stale temps, a folder in the way, a few
//! overlapping batches) replay the TS through the routes in
//! `claudius-server/tests/mcp_config.rs`.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use claudius_core::mcp_config::{self, target_file};
use claudius_core::paths;
use claudius_core::settings::{self, Scope, with_settings_file_lock};
use serde_json::{Value, json};

const WRITERS: usize = 8;
const SAVES: usize = 25;
/// Big enough that a truncate-then-write is caught half done.
const PAD: usize = 2048;

/// A fresh, canonical cwd.
fn cwd() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().canonicalize().unwrap().display().to_string();
    (dir, cwd)
}

/// One home for the process: the user scope's `settings.json` lives there.
fn home() -> &'static Path {
    static HOME: OnceLock<PathBuf> = OnceLock::new();
    HOME.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap().keep();
        let home = dir.canonicalize().unwrap();
        assert!(paths::set_home_override(home.clone()));
        home
    })
}

fn server(name: &str) -> Value {
    json!({ "command": name, "pad": "x".repeat(PAD) })
}

fn servers(file: &Path) -> serde_json::Map<String, Value> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    v["mcpServers"].as_object().unwrap().clone()
}

fn names(dir: &Path) -> Vec<String> {
    let mut n: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    n.sort();
    n
}

/// Reads `file` until `done`, checking every read is whole JSON whose
/// servers all carry their whole pad.
fn reader(file: PathBuf, done: Arc<AtomicBool>) -> std::thread::JoinHandle<usize> {
    std::thread::spawn(move || {
        let mut reads = 0;
        while !done.load(Ordering::Acquire) {
            let text = std::fs::read_to_string(&file).expect("the file is always there");
            let v: Value = serde_json::from_str(&text)
                .unwrap_or_else(|e| panic!("a torn read ({} bytes): {e}", text.len()));
            for (name, cfg) in v["mcpServers"].as_object().unwrap() {
                assert_eq!(cfg["pad"].as_str().map(str::len), Some(PAD), "{name}");
            }
            reads += 1;
        }
        reads
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_adds_never_tear_or_drop_a_server() {
    let (_dir, cwd) = cwd();
    let file = PathBuf::from(format!("{cwd}/.mcp.json"));
    mcp_config::upsert_server(Scope::Project, &cwd, "seed", &server("seed"))
        .await
        .unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();

    let done = Arc::new(AtomicBool::new(false));
    let reads = reader(file.clone(), done.clone());
    let writers: Vec<_> = (0..WRITERS)
        .map(|w| {
            let cwd = cwd.clone();
            tokio::spawn(async move {
                for n in 0..SAVES {
                    let name = format!("w{w}-{n}");
                    mcp_config::upsert_server(Scope::Project, &cwd, &name, &server(&name))
                        .await
                        .unwrap_or_else(|e| panic!("{name}: {e}"));
                }
            })
        })
        .collect();
    for w in writers {
        w.await.unwrap();
    }
    done.store(true, Ordering::Release);
    assert!(reads.join().unwrap() > 0, "the reader ran");

    let got = servers(&file);
    assert_eq!(got.len(), 1 + WRITERS * SAVES, "every add landed");
    for w in 0..WRITERS {
        // Each writer's adds landed in its own order.
        let mine: Vec<&String> = got
            .keys()
            .filter(|k| k.starts_with(&format!("w{w}-")))
            .collect();
        let want: Vec<String> = (0..SAVES).map(|n| format!("w{w}-{n}")).collect();
        assert_eq!(mine, want.iter().collect::<Vec<_>>());
    }
    let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "every save kept the mode");
    assert_eq!(names(Path::new(&cwd)), [".mcp.json"], "no temp file left");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn overlapping_adds_and_removes_keep_every_server() {
    let (_dir, cwd) = cwd();
    let file = PathBuf::from(format!("{cwd}/.mcp.json"));
    const N: usize = 40;
    for i in 0..N {
        let name = format!("r{i}");
        mcp_config::upsert_server(Scope::Project, &cwd, &name, &server(&name))
            .await
            .unwrap();
    }
    let tasks: Vec<_> = (0..N)
        .flat_map(|i| {
            let (a, b) = (cwd.clone(), cwd.clone());
            [
                tokio::spawn(async move {
                    mcp_config::remove_server(Scope::Project, &a, &format!("r{i}")).await
                }),
                tokio::spawn(async move {
                    let name = format!("a{i}");
                    mcp_config::upsert_server(Scope::Project, &b, &name, &server(&name))
                        .await
                        .map(|()| true)
                }),
            ]
        })
        .collect();
    for t in tasks {
        assert!(t.await.unwrap().unwrap(), "every remove found its server");
    }
    let mut got: Vec<String> = servers(&file).keys().cloned().collect();
    got.sort();
    let mut want: Vec<String> = (0..N).map(|i| format!("a{i}")).collect();
    want.sort();
    assert_eq!(got, want);
    assert_eq!(names(Path::new(&cwd)), [".mcp.json"]);
}

/// The user scope's file is the same for every cwd, so is its lock.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn user_scope_requests_from_different_cwds_share_the_lock() {
    let home = home();
    let file = home.join(".claude/settings.json");
    let (_a, cwd_a) = cwd();
    let (_b, cwd_b) = cwd();
    const N: usize = 40;
    let tasks: Vec<_> = (0..N)
        .map(|i| {
            let cwd = if i % 2 == 0 {
                cwd_a.clone()
            } else {
                cwd_b.clone()
            };
            tokio::spawn(async move {
                let name = format!("u{i}");
                mcp_config::upsert_server(Scope::User, &cwd, &name, &server(&name)).await
            })
        })
        .collect();
    for t in tasks {
        t.await.unwrap().unwrap();
    }
    assert_eq!(servers(&file).len(), N, "every add landed");
    assert_eq!(names(&home.join(".claude")), ["settings.json"]);
}

/// Holds `file`'s lock on a thread of its own until told to let go.
struct Held {
    release: std::sync::mpsc::Sender<()>,
    thread: std::thread::JoinHandle<()>,
}

fn hold(file: PathBuf) -> Held {
    let (release, wait) = std::sync::mpsc::channel::<()>();
    let (locked, held) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        with_settings_file_lock(file, || {
            locked.send(()).unwrap();
            let _ = wait.recv_timeout(Duration::from_secs(20));
        });
    });
    held.recv().unwrap();
    Held { release, thread }
}

impl Held {
    fn release(self) {
        self.release.send(()).unwrap();
        self.thread.join().unwrap();
    }
}

/// While one caller holds a file's lock, an add or remove on that file
/// waits (from any spelling of the cwd) and one on another file doesn't.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_held_lock_holds_back_only_its_own_file() {
    let (_dir, cwd) = cwd();
    let mcp_json = PathBuf::from(format!("{cwd}/.mcp.json"));
    let key = target_file(Scope::Project, &cwd).unwrap();
    assert_eq!(key, mcp_json);
    let held = hold(key);

    // The same file through a cwd spelled another way waits.
    let spelled = format!("{cwd}/./sub/..//");
    std::fs::create_dir(format!("{cwd}/sub")).unwrap();
    let waiting = tokio::spawn(async move {
        mcp_config::upsert_server(Scope::Project, &spelled, "late", &server("late")).await
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!waiting.is_finished());
    assert!(!mcp_json.exists(), "nothing written while the lock is held");

    // Another file of the same cwd (the local scope) goes ahead.
    tokio::time::timeout(
        Duration::from_secs(5),
        mcp_config::upsert_server(Scope::Local, &cwd, "loc", &server("loc")),
    )
    .await
    .expect("the local scope's file has its own lock")
    .unwrap();

    held.release();
    waiting.await.unwrap().unwrap();
    assert_eq!(servers(&mcp_json).keys().collect::<Vec<_>>(), ["late"]);
}

/// GF89: an MCP add or remove takes the lock every other save of that
/// settings file takes, so it can't read the file in the middle of one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_mcp_save_waits_for_a_settings_save_of_the_same_file() {
    let (_dir, cwd) = cwd();
    let local = PathBuf::from(format!("{cwd}/.claude/settings.local.json"));
    mcp_config::upsert_server(Scope::Local, &cwd, "gone", &server("gone"))
        .await
        .unwrap();
    let (read, go_on) = (std::sync::Barrier::new(2), std::sync::Barrier::new(2));
    std::thread::scope(|s| {
        // A settings save, stopped between its read and its write.
        s.spawn(|| {
            settings::with_settings_lock(Scope::Local, &cwd, || {
                let mut current = settings::read_settings(Scope::Local, &cwd).unwrap();
                read.wait();
                go_on.wait();
                current.insert("saved".into(), json!(true));
                settings::write_settings(Scope::Local, &cwd, &current).unwrap();
            });
        });
        read.wait();
        let rt = tokio::runtime::Handle::current();
        let (a, b, rt2) = (cwd.clone(), cwd.clone(), rt.clone());
        let add = s.spawn(move || {
            rt.block_on(mcp_config::upsert_server(
                Scope::Local,
                &a,
                "new",
                &server("new"),
            ))
            .unwrap();
        });
        let remove = s.spawn(move || {
            rt2.block_on(mcp_config::remove_server(Scope::Local, &b, "gone"))
                .unwrap()
        });
        std::thread::sleep(Duration::from_millis(200));
        let early = (add.is_finished(), remove.is_finished());
        go_on.wait();
        add.join().unwrap();
        assert!(remove.join().unwrap(), "the server was there");
        assert_eq!(early, (false, false), "both waited for the save");
    });
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&local).unwrap()).unwrap();
    assert_eq!(v["saved"], json!(true), "the settings save landed");
    let kept: Vec<&String> = v["mcpServers"].as_object().unwrap().keys().collect();
    assert_eq!(kept, ["new"], "so did the add and the remove");
}

/// A failed save releases the lock: the next caller goes ahead.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_save_does_not_wedge_the_lock() {
    let (_dir, cwd) = cwd();
    let file = PathBuf::from(format!("{cwd}/.mcp.json"));
    std::fs::set_permissions(&cwd, std::fs::Permissions::from_mode(0o555)).unwrap();
    let e = mcp_config::upsert_server(Scope::Project, &cwd, "a", &server("a"))
        .await
        .unwrap_err();
    std::fs::set_permissions(&cwd, std::fs::Permissions::from_mode(0o755)).unwrap();
    let pid = std::process::id();
    let msg = e.to_string();
    assert!(
        msg.starts_with(&format!(
            "EACCES: permission denied, open '{cwd}/..mcp.json.tmp-{pid}-"
        )),
        "{msg}"
    );
    tokio::time::timeout(
        Duration::from_secs(5),
        mcp_config::upsert_server(Scope::Project, &cwd, "b", &server("b")),
    )
    .await
    .expect("the lock is free")
    .unwrap();
    assert_eq!(servers(&file).keys().collect::<Vec<_>>(), ["b"]);
    assert_eq!(names(Path::new(&cwd)), [".mcp.json"]);
}

/// What `fs.writeFile` cutting out half way (a full disk) does to a save:
/// run in a child with a file size limit, so writing the temp fails with
/// EFBIG after `LIMIT` bytes. The old file stays whole and no temp is left.
#[test]
fn a_save_cut_short_leaves_the_old_file_whole() {
    const LIMIT: u64 = 64 * 1024;
    const CHILD: &str = "MCP_CONFIG_ATOMIC_CHILD";
    if let Ok(cwd) = std::env::var(CHILD) {
        // SAFETY: plain libc calls on this process; SIGXFSZ is ignored so
        // the write past the limit fails instead of killing the process.
        unsafe {
            libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
            let lim = libc::rlimit {
                rlim_cur: LIMIT,
                rlim_max: LIMIT,
            };
            assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &lim), 0);
        }
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let big = json!({ "command": "x".repeat(2 * LIMIT as usize) });
        let e = rt
            .block_on(mcp_config::upsert_server(Scope::Project, &cwd, "big", &big))
            .unwrap_err();
        println!("child error: {e}");
        return;
    }
    let (_dir, cwd) = cwd();
    let file = PathBuf::from(format!("{cwd}/.mcp.json"));
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    rt.block_on(mcp_config::upsert_server(
        Scope::Project,
        &cwd,
        "fs",
        &server("fs"),
    ))
    .unwrap();
    let before = std::fs::read(&file).unwrap();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "a_save_cut_short_leaves_the_old_file_whole",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD, &cwd)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    assert!(
        stdout.contains("child error: EFBIG: file too large, write\n"),
        "{stdout}"
    );
    assert_eq!(std::fs::read(&file).unwrap(), before, "the old file, whole");
    assert_eq!(names(Path::new(&cwd)), [".mcp.json"], "no temp file left");
}

/// The counter behind the temp names counts every save in the process, so
/// no two share a name.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_save_takes_a_new_temp_name() {
    // The names only show on a failure, so every save here fails, in two
    // folders by turns.
    let (_dir, cwd) = cwd();
    let (_dir2, cwd2) = self::cwd();
    for c in [&cwd, &cwd2] {
        std::fs::set_permissions(c, std::fs::Permissions::from_mode(0o555)).unwrap();
    }
    let mut msgs = Vec::new();
    for i in 0..10 {
        let c = if i % 2 == 0 { &cwd } else { &cwd2 };
        let e = mcp_config::upsert_server(Scope::Project, c, "a", &server("a"))
            .await
            .unwrap_err()
            .to_string();
        msgs.push(e.rsplit_once("-").unwrap().1.to_owned());
    }
    for c in [&cwd, &cwd2] {
        std::fs::set_permissions(c, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut counters: Vec<u64> = msgs
        .iter()
        .map(|m| m.trim_end_matches('\'').parse().unwrap())
        .collect();
    let n = counters.len();
    counters.dedup();
    assert_eq!(counters.len(), n, "{msgs:?}");
    assert!(counters.windows(2).all(|w| w[0] < w[1]), "{msgs:?}");
}
