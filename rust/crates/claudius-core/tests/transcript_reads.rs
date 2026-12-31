//! How much of its transcript a live chat reads (GF879), and what it makes
//! of it. Debug builds only: a release build doesn't count its reads.
#![cfg(all(unix, debug_assertions))]

#[allow(dead_code)]
mod common_transcript;

use std::collections::HashSet;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use claudius_core::session::{Session, SessionOptions};
use claudius_core::session_manager::SessionManager;
use claudius_core::{js_date, paths, read_meter, transcript};
use common_transcript as synth;
use serde_json::{Value, json};

static ROOT: LazyLock<(tempfile::TempDir, PathBuf)> = LazyLock::new(|| {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    // The config folder is `~/.claude`, so every reader names one path.
    assert!(paths::set_home_override(root.clone()));
    assert!(paths::set_config_dir_override(root.join(".claude")));
    (tmp, root)
});

struct Chat {
    id: String,
    cwd: String,
    file: PathBuf,
}

impl Chat {
    fn new(name: &str, bytes: &[u8]) -> Chat {
        let dir = ROOT.1.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let cwd = dir.display().to_string();
        let projects = ROOT.1.join(".claude/projects");
        let projects = projects.join(paths::sdk_project_dir_name(&cwd));
        std::fs::create_dir_all(&projects).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let file = projects.join(format!("{id}.jsonl"));
        std::fs::write(&file, bytes).unwrap();
        read_meter::watch(&file);
        Chat { id, cwd, file }
    }

    fn options(&self) -> SessionOptions {
        SessionOptions {
            id: Some(self.id.clone()),
            cwd: Some(self.cwd.clone()),
            ..Default::default()
        }
    }

    fn session(&self) -> Arc<Session> {
        Session::new(self.options()).unwrap()
    }

    fn append(&self, bytes: &[u8]) {
        let mut opts = std::fs::OpenOptions::new();
        let mut f = opts.append(true).open(&self.file).unwrap();
        f.write_all(bytes).unwrap();
    }
}

fn row(uuid: &str, parent: Option<&str>, text: &str) -> String {
    let line = json!({"type": "user", "uuid": uuid, "parentUuid": parent,
        "timestamp": "2036-01-01T00:00:00.000Z", "message": {"role": "user", "content": text}});
    format!("{line}\n")
}

/// A chain of `n` rows of about `size` bytes.
fn chain(n: usize, size: usize) -> String {
    let id = |i: usize| format!("r{i}");
    (0..n)
        .map(|i| {
            let parent = i.checked_sub(1).map(id);
            row(&id(i), parent.as_deref(), &"x".repeat(size))
        })
        .collect()
}

#[test]
fn a_reconnect_without_a_change_reads_almost_nothing() {
    let c = Chat::new("reconnect", chain(500, 4000).as_bytes());
    let s = c.session();
    assert_eq!(s.resync_from_disk(), 500);
    read_meter::take(&c.file);
    assert_eq!(s.resync_from_disk(), 0);
    let reads = read_meter::take(&c.file);
    assert_eq!((reads.whole, reads.built), (0, 0), "{reads:?}");
    assert!(reads.bytes < 64 * 1024, "{reads:?}");
}

#[test]
fn a_write_the_chat_already_has_builds_no_message() {
    let c = Chat::new("known", chain(20, 100).as_bytes());
    let s = c.session();
    assert_eq!(s.resync_from_disk(), 20);
    // The CLI said it on its own stream first, as it does.
    s.broadcast(json!({"type": "sdk", "message": {"type": "user", "uuid": "live"}}));
    c.append(row("live", Some("r19"), "hi").as_bytes());
    read_meter::take(&c.file);
    assert_eq!(s.resync_from_disk(), 0);
    let reads = read_meter::take(&c.file);
    assert_eq!((reads.whole, reads.built), (1, 0), "{reads:?}");
}

/// What `resyncFromDisk` sends for a buffer holding `seen`, by the messages
/// themselves: the loop as the TS has it.
fn reference(bytes: &[u8], seen: &HashSet<String>) -> Vec<Value> {
    let mut carried: Option<i64> = None;
    let mut out = Vec::new();
    for m in transcript::reference_session_messages(&String::from_utf8_lossy(bytes), true) {
        let parsed = m["timestamp"].as_str().and_then(js_date::date_parse);
        carried = parsed.or(carried.map(|c| c + 1));
        let Some(uuid) = m["uuid"].as_str() else {
            continue;
        };
        if seen.contains(uuid) {
            continue;
        }
        let mut ev = json!({"type": "sdk", "message": m});
        if let Some(at) = carried {
            ev["at"] = json!(at);
        }
        out.push(ev);
    }
    out
}

#[test]
fn a_resync_sends_what_the_buffer_lacks_in_order() {
    let mut rng = synth::Rng::new(5);
    let (mut sent, mut undated) = (0, 0);
    let c = Chat::new("random", b"");
    let started = claudius_core::now_ms();
    for seed in 0..400u64 {
        let bytes = if seed % 2 == 0 {
            synth::chaos(seed)
        } else {
            synth::chain_ends(seed)
        };
        std::fs::write(&c.file, &bytes).unwrap();
        let s = c.session();
        let mut seen = HashSet::new();
        for ev in reference(&bytes, &seen) {
            if rng.chance(0.5) {
                let uuid = ev["message"]["uuid"].as_str().unwrap().to_owned();
                s.broadcast(json!({"type": "sdk", "message": {"uuid": uuid}}));
                seen.insert(uuid);
            }
        }
        let want = reference(&bytes, &seen);
        let before = s.buffer_snapshot().len();
        assert_eq!(s.resync_from_disk(), want.len(), "seed {seed}");
        let mut got = s.buffer_snapshot().split_off(before);
        for (ev, want) in got.iter_mut().zip(&want) {
            // One without a time gets that of its sending.
            if want.get("at").is_none() {
                let at = ev.as_object_mut().unwrap().remove("at");
                assert!(at.unwrap().as_i64().unwrap() >= started, "seed {seed}");
            }
        }
        assert_eq!(got, want, "seed {seed}");
        sent += want.len();
        undated += want.iter().filter(|e| e.get("at").is_none()).count();
    }
    assert!(
        sent > 500 && undated > 0 && undated < sent,
        "{sent} {undated}"
    );
}

/// Lets go of `file` after `secs` whatever happens, so a test that finds the
/// only worker blocked fails instead of hanging.
fn held(file: &Path, secs: u64) -> std::sync::mpsc::Sender<()> {
    let hold = read_meter::hold(file);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = rx.recv_timeout(Duration::from_secs(secs));
        drop(hold);
    });
    tx
}

#[tokio::test]
async fn a_start_ended_while_it_reads_launches_nothing() {
    let c = Chat::new("ended", chain(3, 10).as_bytes());
    let cli = Path::new(&c.cwd).join("claude.sh");
    let ran = Path::new(&c.cwd).join("ran");
    std::fs::write(&cli, format!("#!/bin/sh\ntouch '{}'\n", ran.display())).unwrap();
    std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mgr = Arc::new(SessionManager::default());
    mgr.runtime.lock().unwrap().claude_bin = Some(cli);
    let mut opts = c.options();
    opts.resume = opts.id.take();

    let release = held(&c.file, 20);
    let start = tokio::spawn({
        let (mgr, opts) = (mgr.clone(), opts.clone());
        async move { mgr.create(opts).await.map(|_| ()) }
    });
    // This runtime has one worker: the reading leaves it free.
    let t = Instant::now();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
    assert!(!start.is_finished());
    let closing = tokio::spawn({
        let mgr = mgr.clone();
        async move { mgr.close_all().await }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    release.send(()).unwrap();
    assert!(start.await.unwrap().is_err());
    closing.await.unwrap();
    assert!(!ran.exists(), "launched");

    // The same chat starts when nothing ends it.
    mgr.create(opts).await.unwrap();
    let end = Instant::now() + Duration::from_secs(30);
    while !ran.exists() {
        assert!(Instant::now() < end, "never launched");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
