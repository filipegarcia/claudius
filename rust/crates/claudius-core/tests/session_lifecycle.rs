//! One session per id, whatever arrives at once (GF77), and nothing lost to a
//! session whose CLI is still closing (GF78).
//!
//! Each CLI is the fake behind a small shell wrapper that records its pid and
//! notes any earlier CLI still running at that moment, so a test sees every
//! spawn and any two CLIs on one transcript. The TS needs none of this: its
//! `create` and `remove` run on one thread and `end()` never waits.
#![cfg(unix)]

#[path = "../../claudius-agent/tests/support/test_bins.rs"]
mod test_bins;

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use claudius_core::paths;
use claudius_core::session::{RuntimeOptions, SendOptions, Session, SessionOptions};
use claudius_core::session_locks::LockIdentity;
use claudius_core::session_manager::{CreateError, DeadReason, SessionManager};
use serde_json::{Value, json};
use tokio::sync::Barrier;

/// Only bounds a hang (see `session_fake.rs`'s `EVENT_DEADLINE`).
const DEADLINE: Duration = Duration::from_secs(60);
const CALLERS: usize = 16;

fn config() -> &'static PathBuf {
    static E: OnceLock<(tempfile::TempDir, PathBuf)> = OnceLock::new();
    &E.get_or_init(|| {
        let root = tempfile::tempdir().unwrap();
        let (home, config) = (root.path().join("home"), root.path().join("config"));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&config).unwrap();
        assert!(paths::set_home_override(home));
        assert!(paths::set_config_dir_override(config.clone()));
        // SAFETY: before this process starts a session or another thread
        // reads the environment through `config()`.
        unsafe { std::env::set_var("CLAUDIUS_TEST_HANG", root.path().join("hang")) };
        (root, config)
    })
    .1
}

struct World {
    mgr: Arc<SessionManager>,
    dir: tempfile::TempDir,
}

/// A CLI that takes `ms` to exit once its stdin closes.
fn slow_exit(ms: u64) -> Value {
    json!({"on_eof": [{"$delay_ms": ms}]})
}

/// A CLI that ignores both its stdin closing and SIGTERM: only the SIGKILL
/// 7 s into the close ends it.
fn stubborn() -> Value {
    json!({"on_eof": [{"$delay_ms": 60_000}], "on_sigterm": "ignore"})
}

impl World {
    fn new(script: Value) -> World {
        config();
        let dir = tempfile::tempdir().unwrap();
        let w = World {
            mgr: Arc::new(SessionManager::default()),
            dir,
        };
        *w.mgr.runtime.lock().unwrap() = w.runtime(script);
        w
    }

    fn runtime(&self, script: Value) -> RuntimeOptions {
        let at = |name: &str| self.dir.path().join(name).display().to_string();
        let wrapper = self.dir.path().join("claude.sh");
        std::fs::write(
            &wrapper,
            format!(
                "#!/bin/sh\necho $$ >> '{pids}'\nwhile read -r p; do\n  if [ \"$p\" != $$ ] && kill -0 \"$p\" 2>/dev/null; then echo \"$p $$\" >> '{overlap}'; fi\ndone < '{pids}'\nexec '{fake}' \"$@\"\n",
                pids = at("pids"),
                overlap = at("overlap"),
                fake = test_bins::fake_claude().display(),
            ),
        )
        .unwrap();
        std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
        RuntimeOptions {
            claude_bin: Some(wrapper),
            env_override: Some(HashMap::from([
                ("PATH".into(), std::env::var("PATH").unwrap_or_default()),
                ("FAKE_CLAUDE_LOG".into(), at("stdin.log")),
                ("FAKE_CLAUDE_SCRIPT".into(), script.to_string()),
            ])),
        }
    }

    fn cwd(&self) -> String {
        let p = self.dir.path().canonicalize().unwrap();
        p.display().to_string()
    }

    /// Write a one-turn transcript for `id`, so it can be resumed.
    fn transcript(&self, id: &str) {
        let cwd = self.cwd();
        let dir = config()
            .join("projects")
            .join(paths::encode_project_dir(&cwd));
        std::fs::create_dir_all(&dir).unwrap();
        let line = |v: Value| format!("{v}\n");
        let text = line(
            json!({"type": "user", "uuid": "u0", "parentUuid": null, "sessionId": id, "cwd": cwd,
            "timestamp": "2026-12-30T10:00:00.000Z", "message": {"role": "user", "content": "before"}}),
        ) + &line(
            json!({"type": "assistant", "uuid": "a0", "parentUuid": "u0", "sessionId": id, "cwd": cwd,
            "timestamp": "2026-12-30T10:00:01.000Z",
            "message": {"role": "assistant", "content": [{"type": "text", "text": "ok"}]}}),
        );
        std::fs::write(dir.join(format!("{id}.jsonl")), text).unwrap();
    }

    fn resume(&self, id: &str) -> SessionOptions {
        SessionOptions {
            resume: Some(id.into()),
            cwd: Some(self.cwd()),
            ..Default::default()
        }
    }

    fn lines(&self, name: &str) -> Vec<String> {
        std::fs::read_to_string(self.dir.path().join(name))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn spawns(&self) -> usize {
        self.lines("pids").len()
    }

    #[track_caller]
    fn assert_no_overlap(&self) {
        let o = self.lines("overlap");
        assert!(o.is_empty(), "two CLIs at once (old new): {o:?}");
    }

    /// The prompts the CLIs read, in order.
    fn prompts(&self) -> Vec<String> {
        self.lines("stdin.log")
            .iter()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|m| m["type"] == "user")
            .map(|m| m["message"]["content"].to_string())
            .collect()
    }
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

async fn eventually(what: &str, f: impl Fn() -> bool) {
    let end = tokio::time::Instant::now() + DEADLINE;
    while !f() {
        assert!(tokio::time::Instant::now() < end, "timed out: {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Send `text` and wait for the fake's answer to it.
async fn answered(s: &Arc<Session>, text: &str) {
    let mut sub = s.subscribe(None, None);
    s.send_input(text, &[], SendOptions::default());
    replied(&mut sub, text).await;
}

async fn replied(sub: &mut claudius_core::session::Subscription, text: &str) {
    tokio::time::timeout(DEADLINE, async {
        let mut asked = false;
        loop {
            let ev = sub.recv().await.expect("stream open");
            let m = &ev["message"];
            asked |= m["type"] == "user" && m["message"]["content"] == text;
            if asked && m["type"] == "assistant" {
                return;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no answer to {text:?}"));
}

/// Run `f` from [`CALLERS`] tasks released together.
async fn at_once<T: Send + 'static, F>(f: impl Fn(usize) -> F) -> Vec<T>
where
    F: Future<Output = T> + Send + 'static,
{
    let gate = Arc::new(Barrier::new(CALLERS));
    let tasks: Vec<_> = (0..CALLERS)
        .map(|n| {
            let (gate, call) = (gate.clone(), f(n));
            tokio::spawn(async move {
                gate.wait().await;
                call.await
            })
        })
        .collect();
    let mut out = vec![];
    for t in tasks {
        out.push(
            tokio::time::timeout(DEADLINE, t)
                .await
                .expect("a caller hung")
                .expect("a caller panicked"),
        );
    }
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_resumes_share_one_session_and_one_cli() {
    for round in 0..15 {
        let w = World::new(json!({}));
        let id = new_id();
        w.transcript(&id);
        let got = at_once(|n| {
            let (mgr, opts, id) = (w.mgr.clone(), w.resume(&id), id.clone());
            async move {
                if n % 4 == 3 {
                    mgr.get_or_resume(&id).await.expect("resumed")
                } else {
                    mgr.create(opts).await.expect("created")
                }
            }
        })
        .await;
        let bound = w.mgr.get(&id).expect("bound");
        assert!(
            got.iter().all(|s| Arc::ptr_eq(s, &bound)),
            "round {round}: more than one session"
        );
        answered(&bound, "hello").await;
        assert_eq!(w.spawns(), 1, "round {round}");
        w.mgr.remove(&id).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_dead_restarts_share_one_rebuild() {
    for round in 0..15 {
        let w = World::new(json!({}));
        let id = new_id();
        w.transcript(&id);
        let s = w.mgr.create(w.resume(&id)).await.unwrap();
        s.send_input("exit:1", &[], SendOptions::default());
        eventually("the crash", || s.is_dead()).await;
        // Creates and polls land in the middle of it too.
        let got = at_once(|n| {
            let (mgr, id) = (w.mgr.clone(), id.clone());
            async move {
                match n % 4 {
                    3 => mgr.get_or_resume(&id).await.expect("resumed"),
                    _ => mgr.restart_if_dead(&id, false).await.expect("live").session,
                }
            }
        })
        .await;
        let bound = w.mgr.get(&id).expect("bound");
        assert!(!Arc::ptr_eq(&bound, &s));
        assert!(
            got.iter().all(|x| Arc::ptr_eq(x, &bound)),
            "round {round}: more than one rebuilt session"
        );
        answered(&bound, "hello").await;
        assert_eq!(w.spawns(), 2, "round {round}");
        w.assert_no_overlap();
        w.mgr.remove(&id).await;
    }
}

/// Resumes, restarts and removals of one id in any order: never two CLIs,
/// and the id still works afterwards.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn creates_racing_restarts_and_removals_never_overlap() {
    for round in 0..8 {
        let w = World::new(slow_exit(80));
        let id = new_id();
        w.transcript(&id);
        w.mgr.create(w.resume(&id)).await.unwrap();
        at_once(|n| {
            let (mgr, opts, id) = (w.mgr.clone(), w.resume(&id), id.clone());
            async move {
                tokio::time::sleep(Duration::from_millis((n as u64 * 7 + round) % 40)).await;
                match n % 4 {
                    0 => drop(mgr.create(opts).await.expect("created")),
                    1 => drop(mgr.restart_in_place(&id).await),
                    2 => mgr.remove(&id).await,
                    _ => drop(mgr.restart_if_dead(&id, false).await),
                }
            }
        })
        .await;
        let s = w.mgr.create(w.resume(&id)).await.unwrap();
        assert!(Arc::ptr_eq(&s, &w.mgr.get(&id).unwrap()));
        answered(&s, "still here").await;
        w.assert_no_overlap();
        w.mgr.remove(&id).await;
        w.assert_no_overlap();
    }
}

/// Coming back while the idle cleanup closes the session: a new one, started
/// once the old CLI is gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_resume_during_the_idle_close_gets_a_fresh_session() {
    for script in [slow_exit(1_200), stubborn()] {
        let w = World::new(script);
        let id = new_id();
        w.transcript(&id);
        let old = w.mgr.create(w.resume(&id)).await.unwrap();
        answered(&old, "one").await;
        *w.mgr.reap_ms_override.lock().unwrap() = Some(50);
        drop(old.subscribe(None, None));
        eventually("the idle close", || old.is_done()).await;
        *w.mgr.reap_ms_override.lock().unwrap() = None;
        let new = w.mgr.get_or_resume(&id).await.expect("resumed");
        assert!(!Arc::ptr_eq(&old, &new), "handed the closing session");
        answered(&new, "two").await;
        assert_eq!(w.spawns(), 2);
        w.assert_no_overlap();
        w.mgr.remove(&id).await;
    }
}

/// A send during an account switch waits for the new session.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_send_during_an_account_switch_reaches_the_new_session() {
    let w = World::new(slow_exit(800));
    let id = new_id();
    w.transcript(&id);
    let old = w.mgr.create(w.resume(&id)).await.unwrap();
    answered(&old, "one").await;
    let switch = {
        let (mgr, id) = (w.mgr.clone(), id.clone());
        tokio::spawn(async move { mgr.restart_in_place(&id).await })
    };
    eventually("the close", || old.is_done()).await;
    let live = w.mgr.restart_if_dead(&id, false).await.expect("live");
    assert!(!Arc::ptr_eq(&live.session, &old), "the closing session");
    assert!(!live.restarted);
    answered(&live.session, "two").await;
    switch.await.unwrap().unwrap();
    assert!(Arc::ptr_eq(&live.session, &w.mgr.get(&id).unwrap()));
    assert_eq!(w.spawns(), 2);
    w.assert_no_overlap();
    w.mgr.remove(&id).await;
}

/// The same during a thinking-block recovery, and behind its re-sent prompt.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_send_during_a_recovery_follows_the_re_sent_prompt() {
    let w = World::new(slow_exit(800));
    let id = new_id();
    w.transcript(&id);
    let old = w.mgr.create(w.resume(&id)).await.unwrap();
    answered(&old, "one").await;
    let recovery = {
        let (mgr, id) = (w.mgr.clone(), id.clone());
        tokio::spawn(async move { mgr.recover_in_place(&id, "a0", "again", &[]).await })
    };
    eventually("the close", || old.is_done()).await;
    let live = w.mgr.restart_if_dead(&id, false).await.expect("live");
    assert!(!Arc::ptr_eq(&live.session, &old));
    answered(&live.session, "two").await;
    recovery.await.unwrap().unwrap();
    // The answer above may be the one to "again".
    eventually("the second prompt", || {
        w.prompts().iter().any(|p| p.contains("two"))
    })
    .await;
    let prompts = w.prompts();
    let at = |t: &str| prompts.iter().position(|p| p.contains(t));
    assert!(
        at("again").is_some() && at("again") < at("two"),
        "{prompts:?}"
    );
    w.assert_no_overlap();
    w.mgr.remove(&id).await;
}

/// A caller that goes away mid-start (a closed tab) leaves a usable id.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_start_whose_caller_left_still_finishes() {
    let w = World::new(slow_exit(400));
    let id = new_id();
    w.transcript(&id);
    let old = w.mgr.create(w.resume(&id)).await.unwrap();
    {
        let (mgr, id) = (w.mgr.clone(), id.clone());
        tokio::spawn(async move { mgr.remove(&id).await });
    }
    eventually("the close", || old.is_done()).await;
    let cut = tokio::time::timeout(Duration::from_millis(30), w.mgr.create(w.resume(&id))).await;
    assert!(cut.is_err(), "the start waits for the old CLI");
    let s = tokio::time::timeout(DEADLINE, w.mgr.create(w.resume(&id)))
        .await
        .expect("the id is stuck")
        .unwrap();
    answered(&s, "hello").await;
    assert_eq!(w.spawns(), 2);
    w.assert_no_overlap();
    // Nor does a dropped removal leave the ended session bound.
    let cut = tokio::time::timeout(Duration::from_millis(30), w.mgr.remove(&id)).await;
    assert!(cut.is_err());
    assert!(w.mgr.get(&id).is_none(), "an ended session is still bound");
    w.mgr.remove(&id).await;
}

/// A session another process owns refuses every caller with its owner, and
/// the id isn't left taken: a takeover goes through, also one that arrives
/// with the refused ones.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_resumes_of_an_owned_session_are_all_refused() {
    for _ in 0..5 {
        let w = World::new(json!({}));
        // Two identities of this process: alive, so not stale.
        let me = claudius_core::session_locks::self_identity();
        *w.mgr.lock_identity.lock().unwrap() = Some(LockIdentity {
            pid: 1,
            pid_started_at: None,
            ..me.clone()
        });
        let id = new_id();
        w.transcript(&id);
        claudius_core::session_locks::acquire_session_lock(&id, false, &me).unwrap();
        let got = at_once(|_| {
            let (mgr, opts) = (w.mgr.clone(), w.resume(&id));
            async move { mgr.create(opts).await.map(|_| ()) }
        })
        .await;
        for r in got {
            assert!(matches!(r, Err(CreateError::Owned(ref e)) if e.owner.pid == me.pid));
        }
        assert_eq!(w.spawns(), 0);
        let got = at_once(|n| {
            let (mgr, opts) = (w.mgr.clone(), w.resume(&id));
            async move { (n == 0, mgr.create_with(opts, n == 0).await.is_ok()) }
        })
        .await;
        assert!(got.contains(&(true, true)), "takeover refused");
        answered(&w.mgr.get(&id).expect("bound"), "hello").await;
        assert_eq!(w.spawns(), 1);
        w.mgr.remove(&id).await;
    }
}

/// An id nothing is starting is still `gone` to a send while it closes, as
/// in the TS once the session is reaped.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_send_to_a_closing_session_nobody_resumes_is_refused() {
    let w = World::new(slow_exit(300));
    let id = new_id();
    w.transcript(&id);
    let old = w.mgr.create(w.resume(&id)).await.unwrap();
    let closing = {
        let (mgr, id) = (w.mgr.clone(), id.clone());
        tokio::spawn(async move { mgr.remove(&id).await })
    };
    eventually("the close", || old.is_done()).await;
    assert_eq!(
        w.mgr.restart_if_dead(&id, false).await.err(),
        Some(DeadReason::Gone)
    );
    closing.await.unwrap();
}

/// The host's exit waits for every CLI: live, already closing, and behind a
/// start that is called off.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn close_all_covers_closing_and_starting_sessions() {
    let w = World::new(slow_exit(500));
    let ids: Vec<String> = (0..3).map(|_| new_id()).collect();
    let mut old = vec![];
    for id in &ids {
        w.transcript(id);
        let s = w.mgr.create(w.resume(id)).await.unwrap();
        answered(&s, "one").await;
        old.push(s);
    }
    let closing = {
        let (mgr, id) = (w.mgr.clone(), ids[0].clone());
        tokio::spawn(async move { mgr.remove(&id).await })
    };
    let switch = {
        let (mgr, id) = (w.mgr.clone(), ids[1].clone());
        tokio::spawn(async move { mgr.restart_in_place(&id).await.is_ok() })
    };
    eventually("both closes", || old[..2].iter().all(|s| s.is_done())).await;
    w.mgr.close_all().await;
    assert!(w.mgr.list().is_empty() && !ids.iter().any(|id| w.mgr.hosts(id)));
    let alive = |p: &String| {
        std::process::Command::new("kill")
            .args(["-0", p])
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap()
            .success()
    };
    let pids = w.lines("pids");
    assert_eq!(pids.len(), 3, "the switch's new CLI never started");
    assert!(!pids.iter().any(alive), "a CLI outlived close_all");
    closing.await.unwrap();
    assert!(!switch.await.unwrap());
}

/// A chat whose folder doesn't answer can be deleted, moved or shut down
/// meanwhile, and doesn't start when the folder answers later.
#[cfg(debug_assertions)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_start_waiting_for_its_folder_can_be_called_off() {
    struct Hang(PathBuf);
    impl Drop for Hang {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let w = World::new(json!({}));
    let hang = Hang(config().with_file_name("hang"));
    let asked = || {
        let log = std::fs::read_to_string(hang.0.with_extension("asked")).unwrap_or_default();
        log.lines().filter(|l| *l == w.cwd()).count()
    };
    let (held, exit) = (new_id(), new_id());
    w.transcript(&held);
    w.transcript(&exit);
    let start = |id: &str| {
        let (mgr, opts) = (w.mgr.clone(), w.resume(id));
        tokio::spawn(async move { mgr.create(opts).await.map(|_| ()) })
    };
    // Never past the test's end, so only calling it off ends the wait.
    std::fs::write(&hang.0, format!("limit_ms=3600000\n{}\n", w.cwd())).unwrap();
    let first = start(&held);
    eventually("the folder is asked", || asked() == 1).await;
    let hold = tokio::time::timeout(DEADLINE, w.mgr.hold(&held)).await;
    let hold = hold.expect("the start went on waiting");
    assert!(hold.is_ok());
    let removed = |r: Result<(), CreateError>| matches!(r, Err(CreateError::Removed));
    assert!(removed(first.await.unwrap()));
    drop(hold);

    let second = start(&exit);
    eventually("the second start", || w.mgr.hosts(&exit)).await;
    tokio::time::timeout(DEADLINE, w.mgr.close_all())
        .await
        .expect("the exit went on waiting");
    assert!(removed(second.await.unwrap()));

    drop(hang);
    assert_eq!(w.spawns(), 0);
    assert!(!w.mgr.hosts(&held) && !w.mgr.hosts(&exit));
}

/// An ended session says it took nothing. A message queued on it after the
/// next one read the queue is still sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_ended_session_takes_nothing_and_hands_its_queue_over() {
    let w = World::new(json!({}));
    let id = new_id();
    w.transcript(&id);
    let old = w.mgr.create(w.resume(&id)).await.unwrap();
    answered(&old, "one").await;
    w.mgr.restart_in_place(&id).await.unwrap();
    let new = w.mgr.get(&id).unwrap();
    assert!(!w.mgr.is_bound(&old) && w.mgr.is_bound(&new));
    assert_eq!(new.queue_length(), 0);
    let send = |s: &Session, t: &str| s.send_input_value(&json!(t), None, SendOptions::default());
    assert_eq!(send(&old, "dropped"), Ok(false));
    let mut sub = new.subscribe(None, None);
    old.enqueue_message(&json!("late"), None, None, false, false, false)
        .unwrap();
    replied(&mut sub, "late").await;
    assert_eq!(new.queue_length(), 0);
    assert!(!w.prompts().iter().any(|p| p.contains("dropped")));
    w.mgr.remove(&id).await;
}

/// A popped row put back is the same row, in the same place.
#[test]
fn a_popped_row_goes_back_where_it_was() {
    use claudius_core::queue_db::{NewQueued, enqueue_tail, list_queue, pop_head, put_back};
    config();
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().canonicalize().unwrap().display().to_string();
    let images = json!([{"data": "AA==", "mediaType": "image/png", "ordinal": 1}]);
    for (n, images) in [Some(&images), None].into_iter().enumerate() {
        enqueue_tail(
            &cwd,
            NewQueued {
                session_id: "s",
                uuid: json!(format!("u{n}")),
                text: json!(format!("text {n}")),
                images,
                slash: n == 1,
                from_suggestion: n == 0,
                from_goal: n == 1,
            },
        )
        .unwrap();
    }
    claudius_core::queue_db::hold_all(&cwd, "s").unwrap();
    let before = list_queue(&cwd, "s");
    let head = pop_head(&cwd, "s", false).unwrap().expect("a head");
    assert_eq!(list_queue(&cwd, "s").len(), 1);
    put_back(&cwd, &head).unwrap();
    assert_eq!(list_queue(&cwd, "s"), before);
}

/// A panic under a chat's lock, on a request's task while the reader goes
/// on: the chat says so once and ends, the others don't notice, and its next
/// message starts it again (GF871).
#[cfg(debug_assertions)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_panic_under_the_lock_ends_that_chat_once() {
    let w = World::new(json!({}));
    let (id, other) = (new_id(), new_id());
    w.transcript(&id);
    w.transcript(&other);
    let s = w.mgr.create(w.resume(&id)).await.unwrap();
    answered(&s, "one").await;
    let mut sub = s.subscribe(None, None);
    let same = s.clone();
    let panicked = tokio::task::spawn_blocking(move || same.panic_under_lock());
    assert!(panicked.await.unwrap_err().is_panic());
    // The first to come by finds out.
    assert!(s.is_dead());
    let pids = w.lines("pids");
    let alive = || {
        let kill = std::process::Command::new("kill")
            .args(["-0", &pids[0]])
            .stderr(std::process::Stdio::null())
            .status();
        kill.unwrap().success()
    };
    eventually("its CLI's exit", || !alive()).await;
    // The reader has ended too by the time a rebuild is over.
    let new = w.mgr.restart_if_dead(&id, false).await.unwrap().session;
    let mut ended = 0;
    while let Ok(ev) = sub.rx.try_recv() {
        ended += usize::from(ev["sessionEnded"] == true);
        assert!(ev["type"] != "error" || ev["sessionEnded"] == true, "{ev}");
    }
    assert_eq!(ended, 1);
    answered(&new, "two").await;
    let third = w.mgr.create(w.resume(&other)).await.unwrap();
    answered(&third, "three").await;
    tokio::time::timeout(DEADLINE, w.mgr.close_all())
        .await
        .unwrap();
}
