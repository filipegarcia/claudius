//! A chat whose transcript takes long to read holds up nobody else (GF879,
//! GF888): the reading of a start and of a connection leaves the async
//! workers, of which this test has one. Debug builds only, for the hold.
#![cfg(all(unix, debug_assertions))]

#[path = "../../claudius-agent/tests/support/test_bins.rs"]
mod test_bins;

use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use claudius_core::session_manager::SessionManager;
use claudius_core::{paths, read_meter, workspaces};
use claudius_server::{AppState, app};
use http_body_util::BodyExt;
use serde_json::json;
use tower::ServiceExt;

/// Reads of `file` wait until the sender goes, 20 s at most.
fn hold(file: &Path) -> std::sync::mpsc::Sender<()> {
    let held = read_meter::hold(file);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = rx.recv_timeout(Duration::from_secs(20));
        drop(held);
    });
    tx
}

#[tokio::test]
async fn other_requests_are_answered_while_a_transcript_is_read() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    assert!(paths::set_home_override(root.clone()));
    assert!(paths::set_config_dir_override(root.join(".claude")));
    let cwd = root.join("w").display().to_string();
    std::fs::create_dir_all(&cwd).unwrap();
    workspaces::create(workspaces::NewWorkspace {
        name: "w".into(),
        root_path: cwd.clone(),
        icon: None,
        defaults: None,
    })
    .unwrap();
    let projects = root.join(".claude/projects");
    let projects = projects.join(paths::sdk_project_dir_name(&cwd));
    std::fs::create_dir_all(&projects).unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let file = projects.join(format!("{id}.jsonl"));
    let row = |uuid: &str, parent: Option<&str>| {
        let line = json!({"type": "user", "uuid": uuid, "parentUuid": parent, "sessionId": id, "cwd": cwd,
            "timestamp": "2026-12-30T10:00:00.000Z", "message": {"role": "user", "content": uuid}});
        format!("{line}\n")
    };
    std::fs::write(&file, row("first", None)).unwrap();
    let mgr = Arc::new(SessionManager::default());
    mgr.runtime.lock().unwrap().claude_bin = Some(test_bins::fake_claude());
    let router = app(AppState::new(mgr.clone(), None, true));
    let get = |url: String| {
        let req = axum::http::Request::builder()
            .uri(url)
            .header("host", "127.0.0.1")
            .body(Body::empty())
            .unwrap();
        router.clone().oneshot(req)
    };
    let stream = || tokio::spawn(get(format!("/api/sessions/{id}/stream")));

    for (what, after) in [("start", "first"), ("connection", "second")] {
        if what == "connection" {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&file)
                .unwrap();
            f.write_all(row("second", Some("first")).as_bytes())
                .unwrap();
        }
        let release = hold(&file);
        let waiting = stream();
        tokio::time::sleep(Duration::from_millis(300)).await;
        let t = Instant::now();
        let answer = get("/api/workspaces".into()).await.unwrap();
        assert_eq!(answer.status(), 200);
        assert!(t.elapsed() < Duration::from_secs(10), "{what}");
        assert!(!waiting.is_finished(), "{what}: nothing was read");
        drop(release);
        let mut body = waiting.await.unwrap().unwrap().into_body();
        let mut got = String::new();
        while !got.contains(&format!(r#""uuid":"{after}""#)) {
            let frame = tokio::time::timeout(Duration::from_secs(60), body.frame());
            let data = frame.await.expect(what).unwrap().unwrap().into_data();
            got += &String::from_utf8_lossy(&data.unwrap_or_default());
        }
    }
    mgr.close_all().await;
}
