//! GP29: the engine starts without waiting for the scheduler to read its
//! jobs' runs; the Schedule page and the quit wait for it. One test: the
//! engine is the process's.
#![cfg(unix)]

use std::io::Write as _;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use claudius_app::engine::{Backend, EngineOptions, SchedulerMode};
use claudius_core::scheduler::{self, READ_ONLY_HEADER};
use claudius_core::scheduler_lock::LOCK_FILE;
use claudius_transport::{CookieJar, Request};
use serde_json::{Value, json};

const JOBS: usize = 200;

/// Its reader waits until somebody writes.
fn pipe(path: &Path) {
    assert!(Command::new("mkfifo").arg(path).status().unwrap().success());
}

#[test]
fn the_engine_starts_while_the_scheduler_still_reads() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let root = home.join(".claude/claudius/schedule");
    let job = |n: usize| {
        json!({"id": format!("j{n}"), "name": "Leap", "cron": "0 0 29 2 *", "prompt": "p",
            "enabled": true, "createdAt": 1, "updatedAt": 1})
    };
    let jobs: Vec<Value> = (0..JOBS).map(job).collect();
    std::fs::create_dir_all(root.join("jobs/j0")).unwrap();
    std::fs::write(root.join("jobs.json"), json!({ "jobs": jobs }).to_string()).unwrap();
    let runs = root.join("jobs/j0/runs.jsonl");
    pipe(&runs);
    assert!(claudius_core::paths::set_home_override(home.clone()));

    // Opened for writing once the scheduler reads it. Let go after 5 s at the
    // latest, so a start that waits fails instead of hanging.
    let go = Arc::new(AtomicBool::new(false));
    let writer = std::thread::spawn({
        let go = go.clone();
        move || {
            let mut pipe = std::fs::OpenOptions::new().write(true).open(runs).unwrap();
            let begun = Instant::now();
            while !go.load(Ordering::SeqCst) && begun.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(10));
            }
            let early = go.load(Ordering::SeqCst);
            let _ = pipe.write_all(b"\n");
            early
        }
    });

    let begun = Instant::now();
    let backend = Backend::in_process(EngineOptions {
        scheduler: SchedulerMode::Auto,
        ..EngineOptions::default()
    })
    .unwrap();
    eprintln!("the engine started after {:?}", begun.elapsed());
    let t = backend.transport(Arc::new(CookieJar::new()));
    let sched = scheduler::scheduler();
    // The page asks meanwhile: it waits, and isn't told that it is read-only.
    let asked = backend
        .handle()
        .spawn(async move { t.fetch(Request::get("/api/schedule")).await.unwrap() });
    std::thread::sleep(Duration::from_millis(200));
    assert!(!asked.is_finished(), "answered before the scheduler knew");
    let begun = Instant::now();
    go.store(true, Ordering::SeqCst);
    assert!(writer.join().unwrap(), "the start waited for the scheduler");

    let answer = backend.handle().block_on(asked).unwrap();
    assert_eq!(answer.status, 200, "{}", answer.text());
    assert!(answer.headers.get(READ_ONLY_HEADER).is_none());
    backend.handle().block_on(sched.started());
    eprintln!("the scheduler read {JOBS} jobs in {:?}", begun.elapsed());
    // Each job has one timer: it runs once.
    assert_eq!(sched.debug_state().timers.len(), JOBS);
    assert!(root.join(LOCK_FILE).exists());
    backend.shutdown(Duration::from_secs(5));
    assert!(sched.debug_state().timers.is_empty());
    assert!(!root.join(LOCK_FILE).exists(), "the quit gives the lock up");
}
