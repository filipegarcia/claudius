//! U14c1: the schedule on the native app's engine (`AppState` with
//! `with_local_schedule()`, no Next behind it) while it doesn't run the
//! jobs. It used to proxy `/api/schedule/**` to a Next it doesn't have, so
//! the native Schedule page read "HTTP 404".
//!
//! - With the scheduler off (`CLAUDIUS_APP_SCHEDULER=0`), and while another
//!   Claudius process holds `scheduler.lock`, the reads (`GET` the jobs, a
//!   job, its runs) answer from the store as the owner would, and every
//!   mutation and run-now is 409 `{error: "scheduler runs in another Claudius
//!   process"}`. Each answer is marked `x-claudius-scheduler: off` /
//!   `elsewhere`; nothing is armed, written or locked.
//! - Once the holder is gone and this process takes the lock, the routes
//!   answer as the owner, unmarked.
//! - The server (`AppState::new` alone) still proxies with its scheduler
//!   off: the proxy's 404 with no Next.
//!
//! One process-wide scheduler and switch, so the cases run in order, in one
//! test, on a home of their own.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::Body;
use axum::http::Request;
use claudius_core::scheduler::{self, READ_ONLY_HEADER};
use claudius_core::scheduler_lock::{Holder, LOCK_FILE, process_start_ms};
use claudius_core::session_manager::SessionManager;
use claudius_server::schedule::READ_ONLY_ERROR;
use claudius_server::{AppState, app};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const JOBS: &str = r#"{"jobs":[{"id":"j","name":"Nightly","cron":"0 3 * * *","prompt":"p","enabled":true,"createdAt":1,"updatedAt":1}]}"#;
const RUN: &str = r#"{"id":"r1","jobId":"j","startedAt":5,"endedAt":9,"status":"ok"}"#;

struct Answer {
    status: u16,
    marked: Option<String>,
    body: Value,
}

async fn fetch(state: &AppState, method: &str, target: &str, body: Option<Value>) -> Answer {
    let req = Request::builder()
        .method(method)
        .uri(target)
        .header("host", "127.0.0.1")
        .header("content-type", "application/json")
        .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
        .unwrap();
    let res = app(state.clone()).oneshot(req).await.unwrap();
    let status = res.status().as_u16();
    let marked = res
        .headers()
        .get(READ_ONLY_HEADER)
        .map(|v| v.to_str().unwrap().to_owned());
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let body = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
    Answer {
        status,
        marked,
        body,
    }
}

fn seed(home: &Path) -> PathBuf {
    let root = home.join(".claude/claudius/schedule");
    std::fs::create_dir_all(root.join("jobs/j")).unwrap();
    std::fs::write(root.join("jobs.json"), JOBS).unwrap();
    std::fs::write(root.join("jobs/j/runs.jsonl"), format!("{RUN}\n")).unwrap();
    root
}

/// Every mutation and the run-now: 409, marked `why`.
async fn refuses_every_change(engine: &AppState, why: &str) {
    for (method, target, body) in [
        (
            "POST",
            "/api/schedule",
            Some(json!({"name": "n", "cron": "0 4 * * *", "prompt": "p"})),
        ),
        ("PATCH", "/api/schedule/j", Some(json!({"enabled": false}))),
        ("DELETE", "/api/schedule/j", None),
        ("POST", "/api/schedule/j/run-now", None),
    ] {
        let a = fetch(engine, method, target, body).await;
        assert_eq!(a.status, 409, "{method} {target}");
        assert_eq!(
            a.body,
            json!({"error": READ_ONLY_ERROR}),
            "{method} {target}"
        );
        assert_eq!(a.marked.as_deref(), Some(why), "{method} {target}");
    }
}

/// The reads answer from the store, marked `why` (`None`: unmarked).
async fn reads_answer(engine: &AppState, why: Option<&str>) {
    let jobs = fetch(engine, "GET", "/api/schedule", None).await;
    assert_eq!(jobs.status, 200);
    assert_eq!(jobs.body["jobs"][0]["id"], "j");
    assert_eq!(jobs.marked.as_deref(), why);
    let job = fetch(engine, "GET", "/api/schedule/j", None).await;
    assert_eq!(
        (job.status, job.body["name"].clone()),
        (200, json!("Nightly"))
    );
    assert_eq!(job.marked.as_deref(), why);
    let missing = fetch(engine, "GET", "/api/schedule/nope", None).await;
    assert_eq!(
        (missing.status, missing.body),
        (404, json!({"error": "not found"}))
    );
    let runs = fetch(engine, "GET", "/api/schedule/j/runs", None).await;
    assert_eq!(runs.status, 200);
    assert_eq!(runs.body["runs"][0]["id"], "r1");
    assert_eq!(runs.marked.as_deref(), why);
}

#[tokio::test]
async fn the_engine_answers_the_schedule_read_only_while_it_does_not_run_the_jobs() {
    let home = tempfile::tempdir().unwrap();
    let home_path = home.path().canonicalize().unwrap();
    assert!(claudius_core::paths::set_home_override(home_path.clone()));
    let root = seed(&home_path);
    let engine =
        AppState::new(Arc::new(SessionManager::default()), None, false).with_local_schedule();
    let server = AppState::new(Arc::new(SessionManager::default()), None, false);

    // The scheduler off here (`CLAUDIUS_APP_SCHEDULER=0`).
    scheduler::set_enabled(false);
    reads_answer(&engine, Some("off")).await;
    refuses_every_change(&engine, "off").await;
    assert_eq!(
        std::fs::read_to_string(root.join("jobs.json")).unwrap(),
        JOBS
    );
    assert!(scheduler::scheduler().debug_state().timers.is_empty());
    assert!(!root.join(LOCK_FILE).exists());
    // The server still sends the schedule to Next.
    let proxied = fetch(&server, "GET", "/api/schedule", None).await;
    assert_eq!(proxied.status, 404);
    assert_eq!(
        proxied.body,
        json!("not found (no Next upstream configured)")
    );

    // On, but another live Claudius holds the lock.
    let mut other = std::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .unwrap();
    let pid = other.id() as i32;
    let holder = Holder {
        pid: f64::from(pid),
        started_at: process_start_ms(pid).unwrap_or(0.0),
        host: "other".into(),
    };
    std::fs::write(root.join(LOCK_FILE), holder.to_text()).unwrap();
    scheduler::set_enabled(true);
    scheduler::scheduler().boot().unwrap();
    assert!(!scheduler::scheduler().runs_jobs());
    reads_answer(&engine, Some("elsewhere")).await;
    refuses_every_change(&engine, "elsewhere").await;
    assert_eq!(
        std::fs::read_to_string(root.join("jobs.json")).unwrap(),
        JOBS
    );
    assert!(scheduler::scheduler().debug_state().timers.is_empty());
    assert_eq!(
        std::fs::read_to_string(root.join(LOCK_FILE)).unwrap(),
        holder.to_text()
    );

    // It dies: the next boot (the engine's 30 s retry, or a read) takes the
    // lock over, arms the job, and the routes answer as the owner.
    other.kill().unwrap();
    other.wait().unwrap();
    reads_answer(&engine, None).await;
    assert!(scheduler::scheduler().runs_jobs());
    assert_eq!(scheduler::scheduler().debug_state().timers.len(), 1);
    let disabled = fetch(
        &engine,
        "PATCH",
        "/api/schedule/j",
        Some(json!({"enabled": false})),
    )
    .await;
    assert_eq!((disabled.status, disabled.marked), (200, None));
    assert_eq!(disabled.body["enabled"], false);
    assert!(scheduler::scheduler().debug_state().timers.is_empty());

    scheduler::scheduler().shutdown().await;
    assert!(!root.join(LOCK_FILE).exists());
}
