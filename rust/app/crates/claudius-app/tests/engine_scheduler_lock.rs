//! U14c1: two native apps (two in-process engines, `SchedulerMode::Auto`,
//! the app's default) on one home: exactly one runs the scheduled jobs.
//!
//! The engine is process-wide (one scheduler, one session manager), so the
//! first app is this test binary run again as a child
//! ([`child_engine_holds_the_lock`], a no-op unless `U14C1_CHILD_HOME` is
//! set). It takes `scheduler.lock` and says so; the second engine, here,
//! doesn't run the jobs: its Schedule routes answer the reads from the
//! store and refuse a change with 409, marked read-only. The child is then
//! killed outright, leaving its lock behind: the engine's retry takes the
//! stale lock over and the routes answer as the owner. Its shutdown gives
//! the lock up.

// The scheduler lock needs Unix process checks.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::engine::{Backend, EngineOptions, SchedulerMode};
use claudius_core::scheduler::{self, READ_ONLY_HEADER};
use claudius_core::scheduler_lock::{Holder, LOCK_FILE};
use claudius_transport::{CookieJar, Request, Response, Transport};
use serde_json::{Value, json};

const CHILD_ENV: &str = "U14C1_CHILD_HOME";
/// One job, armed for a slot years away (29 February).
const JOBS: &str = r#"{"jobs":[{"id":"j","name":"Leap","cron":"0 0 29 2 *","prompt":"p","enabled":true,"createdAt":1,"updatedAt":1}]}"#;

fn schedule_root(home: &Path) -> PathBuf {
    home.join(".claude/claudius/schedule")
}

fn engine(retry: Duration) -> Backend {
    Backend::in_process(EngineOptions {
        scheduler: SchedulerMode::Auto,
        scheduler_retry: Some(retry),
        ..EngineOptions::default()
    })
    .unwrap()
}

fn wait_for(what: &str, limit: Duration, mut ok: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ok() {
        assert!(start.elapsed() < limit, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// The first app: an engine on `$U14C1_CHILD_HOME`, which writes
/// `child-ready` (`{owner, pid}`) once it's up and then idles until killed.
#[test]
fn child_engine_holds_the_lock() {
    let Some(home) = std::env::var_os(CHILD_ENV).map(PathBuf::from) else {
        return;
    };
    assert!(claudius_core::paths::set_home_override(home.clone()));
    let backend = engine(Duration::from_secs(30));
    let sched = scheduler::scheduler();
    backend.handle().block_on(sched.started());
    let owner = sched.runs_jobs();
    let ready = json!({"owner": owner, "pid": std::process::id()});
    std::fs::write(home.join("child-ready.tmp"), ready.to_string()).unwrap();
    std::fs::rename(home.join("child-ready.tmp"), home.join("child-ready")).unwrap();
    std::thread::sleep(Duration::from_secs(120));
    drop(backend);
}

struct Kill(Child);

impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn fetch(backend: &Backend, t: &Arc<dyn Transport>, req: Request) -> Response {
    backend.handle().block_on(t.fetch(req)).unwrap()
}

fn body(res: &Response) -> Value {
    serde_json::from_slice(&res.body).unwrap()
}

fn marked(res: &Response) -> Option<&str> {
    res.headers
        .get(READ_ONLY_HEADER)
        .map(|v| v.to_str().unwrap())
}

#[test]
fn two_engines_on_one_home_give_one_owner_and_a_dead_owner_is_taken_over() {
    if std::env::var_os(CHILD_ENV).is_some() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let root = schedule_root(&home);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("jobs.json"), JOBS).unwrap();

    // The first app starts and takes the lock.
    let mut child = Kill(
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "child_engine_holds_the_lock", "--nocapture"])
            .env(CHILD_ENV, &home)
            .env("HOME", &home)
            .spawn()
            .unwrap(),
    );
    wait_for("the first engine", Duration::from_secs(60), || {
        home.join("child-ready").exists()
    });
    let ready: Value =
        serde_json::from_str(&std::fs::read_to_string(home.join("child-ready")).unwrap()).unwrap();
    assert_eq!(ready["owner"], true, "the first engine runs the jobs");
    let child_pid = ready["pid"].as_f64().unwrap();
    let lock_holder =
        || Holder::parse(&std::fs::read_to_string(root.join(LOCK_FILE)).unwrap_or_default());
    assert_eq!(lock_holder().map(|h| h.pid), Some(child_pid));
    // As the first app armed it (`nextRunAt`).
    let armed = std::fs::read_to_string(root.join("jobs.json")).unwrap();
    assert!(armed.contains("\"nextRunAt\""), "{armed}");

    // The second, here: not the owner, the Schedule read-only.
    assert!(claudius_core::paths::set_home_override(home.clone()));
    let backend = engine(Duration::from_millis(200));
    let t = backend.transport(Arc::new(CookieJar::new()));
    let sched = scheduler::scheduler();
    backend.handle().block_on(sched.started());
    assert!(!sched.runs_jobs(), "both engines run the jobs");
    assert!(sched.debug_state().timers.is_empty());

    let jobs = fetch(&backend, &t, Request::get("/api/schedule"));
    assert_eq!(jobs.status, 200, "{}", jobs.text());
    assert_eq!(body(&jobs)["jobs"][0]["id"], "j");
    assert_eq!(marked(&jobs), Some("elsewhere"));
    let runs = fetch(&backend, &t, Request::get("/api/schedule/j/runs"));
    assert_eq!((runs.status, body(&runs)), (200, json!({"runs": []})));
    let patch = Request::new("PATCH", "/api/schedule/j").json(r#"{"enabled":false}"#);
    let refused = fetch(&backend, &t, patch.clone());
    assert_eq!(refused.status, 409);
    assert_eq!(
        body(&refused),
        json!({"error": "scheduler runs in another Claudius process"})
    );
    assert_eq!(
        std::fs::read_to_string(root.join("jobs.json")).unwrap(),
        armed
    );
    // Still the first app's a few retries later.
    std::thread::sleep(Duration::from_millis(700));
    assert!(!sched.runs_jobs());
    assert_eq!(lock_holder().map(|h| h.pid), Some(child_pid));

    // The first app dies without giving the lock up: taken over.
    let _ = child.0.kill();
    let _ = child.0.wait();
    assert!(
        root.join(LOCK_FILE).exists(),
        "the killed app left its lock"
    );
    // The lock reads as ours as soon as it is taken; the job is armed once
    // that boot is through.
    wait_for("the takeover", Duration::from_secs(10), || {
        sched.runs_jobs() && sched.debug_state().timers.len() == 1
    });
    assert_eq!(
        lock_holder().map(|h| h.pid),
        Some(f64::from(std::process::id()))
    );
    let jobs = fetch(&backend, &t, Request::get("/api/schedule"));
    assert_eq!((jobs.status, marked(&jobs)), (200, None));
    let edited = fetch(&backend, &t, patch);
    assert_eq!(
        (edited.status, marked(&edited)),
        (200, None),
        "{}",
        edited.text()
    );
    assert_eq!(body(&edited)["enabled"], false);

    backend.shutdown(Duration::from_secs(5));
    assert!(!root.join(LOCK_FILE).exists(), "shutdown gives the lock up");
}
