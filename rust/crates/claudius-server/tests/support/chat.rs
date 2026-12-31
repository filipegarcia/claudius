//! A chat behind the real router, on a stand-in CLI that a test can change
//! or take away.
#![allow(dead_code)]

#[path = "../../../claudius-agent/tests/support/test_bins.rs"]
mod test_bins;

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use axum::body::Body;
use claudius_core::session::{RuntimeOptions, TurnStatus};
use claudius_core::session_manager::SessionManager;
use claudius_core::{paths, queue_db, workspaces};
use claudius_server::{AppState, app};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

/// Only bounds a hang.
const DEADLINE: Duration = Duration::from_secs(20);

fn config() -> &'static Path {
    static E: OnceLock<(tempfile::TempDir, PathBuf)> = OnceLock::new();
    &E.get_or_init(|| {
        let root = tempfile::tempdir().unwrap();
        let (home, config) = (root.path().join("home"), root.path().join("config"));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&config).unwrap();
        assert!(paths::set_home_override(home));
        assert!(paths::set_config_dir_override(config.clone()));
        (root, config)
    })
    .1
}

/// A chat with a transcript, in a folder of its own.
pub struct Chat {
    pub mgr: Arc<SessionManager>,
    pub router: axum::Router,
    dir: tempfile::TempDir,
    pub id: String,
    /// Added to the clock of the restart budget.
    pub later: Arc<AtomicI64>,
}

impl Chat {
    pub fn new() -> Chat {
        Chat::with(json!({}))
    }

    /// In a workspace with these defaults.
    pub fn with(defaults: Value) -> Chat {
        config();
        let mgr = Arc::new(SessionManager::default());
        let later = Arc::new(AtomicI64::new(0));
        let ms = later.clone();
        *mgr.dead_restart_clock.lock().unwrap() = Some(Arc::new(move || {
            claudius_core::now_ms() + ms.load(Ordering::SeqCst)
        }));
        let c = Chat {
            router: app(AppState::new(mgr.clone(), None, true)),
            mgr,
            dir: tempfile::tempdir().unwrap(),
            id: uuid::Uuid::new_v4().to_string(),
            later,
        };
        std::fs::create_dir(c.dir.path().join("proj")).unwrap();
        let cwd = c.cwd();
        workspaces::create(workspaces::NewWorkspace {
            name: c.id.clone(),
            root_path: cwd.clone(),
            icon: None,
            defaults: defaults.as_object().cloned(),
        })
        .unwrap();
        let record = json!({"type": "user", "uuid": "u0", "parentUuid": null, "sessionId": c.id,
            "cwd": cwd, "timestamp": "2026-12-30T10:00:00.000Z",
            "message": {"role": "user", "content": "before"}});
        let project = config()
            .join("projects")
            .join(paths::encode_project_dir(&cwd));
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(
            project.join(format!("{}.jsonl", c.id)),
            format!("{record}\n"),
        )
        .unwrap();
        c.cli(&json!({}));
        c
    }

    pub fn root(&self) -> PathBuf {
        self.dir.path().canonicalize().unwrap()
    }

    pub fn cwd(&self) -> String {
        self.root().join("proj").display().to_string()
    }

    /// What the chat's CLI does from its next start on. The file stands in
    /// for the binary, since a chat keeps the path it was opened with.
    pub fn cli(&self, script: &Value) {
        let at = |name: &str| self.root().join(name).display().to_string();
        let fake = test_bins::fake_claude();
        let run = format!("#!/bin/sh\nexec '{}' \"$@\"\n", fake.display());
        std::fs::write(at("script"), script.to_string()).unwrap();
        let run = run.replace(
            "exec",
            &format!("FAKE_CLAUDE_SCRIPT=\"$(cat '{}')\" exec", at("script")),
        );
        std::fs::write(at("claude"), run).unwrap();
        std::fs::set_permissions(at("claude"), std::fs::Permissions::from_mode(0o755)).unwrap();
        *self.mgr.runtime.lock().unwrap() = RuntimeOptions {
            claude_bin: Some(at("claude").into()),
            env_override: Some(HashMap::from([
                ("PATH".into(), std::env::var("PATH").unwrap_or_default()),
                ("FAKE_CLAUDE_LOG".into(), at("read")),
                ("FAKE_CLAUDE_PID".into(), at("pid")),
                ("FAKE_CLAUDE_ARGV".into(), at("argv")),
            ])),
        };
    }

    pub fn no_cli(&self) {
        std::fs::remove_file(self.root().join("claude")).unwrap();
    }

    pub async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        let req = axum::http::Request::post(path)
            .header("host", "localhost")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let resp = self.router.clone().oneshot(req).await.unwrap();
        let status = resp.status().as_u16();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }

    pub async fn open(&self) {
        let (status, body) = self
            .post(
                "/api/sessions",
                json!({"resume": self.id, "cwd": self.cwd()}),
            )
            .await;
        assert_eq!(status, 200, "{body}");
    }

    pub async fn send(&self, text: &str) -> (u16, Value) {
        let path = format!("/api/sessions/{}/input", self.id);
        self.post(&path, json!({"text": text})).await
    }

    pub fn path(&self, rest: &str) -> String {
        format!("/api/sessions/{}/{rest}", self.id)
    }

    /// Deletes the chat; the status.
    pub async fn delete(&self) -> u16 {
        let req = axum::http::Request::delete(format!("/api/sessions/file/{}", self.id))
            .header("host", "localhost")
            .body(Body::empty())
            .unwrap();
        self.router
            .clone()
            .oneshot(req)
            .await
            .unwrap()
            .status()
            .as_u16()
    }

    /// The file a `$wait_file` step waits for.
    pub fn touch(&self, name: &str) {
        std::fs::write(self.root().join("proj").join(name), "").unwrap();
    }

    pub fn enqueue(&self, texts: &[&str]) {
        for text in texts {
            let new = queue_db::NewQueued {
                session_id: &self.id,
                uuid: json!(uuid::Uuid::new_v4().to_string()),
                text: json!(text),
                ..Default::default()
            };
            queue_db::enqueue_tail(&self.cwd(), new).unwrap();
        }
    }

    pub fn queued(&self) -> Vec<String> {
        let rows = queue_db::list_queue(&self.cwd(), &self.id);
        rows.iter()
            .map(|r| r.text.as_str().unwrap().to_owned())
            .collect()
    }

    /// The prompts CLIs have read, in order.
    pub fn read(&self) -> Vec<String> {
        std::fs::read_to_string(self.root().join("read"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .filter(|v| v["type"] == "user")
            .map(|v| v["message"]["content"].as_str().unwrap().to_owned())
            .collect()
    }

    pub fn argv(&self) -> String {
        std::fs::read_to_string(self.root().join("argv")).unwrap()
    }

    /// What a tab that opens now is shown as the user's rows.
    pub fn shown(&self) -> Vec<String> {
        let events = self.mgr.get(&self.id).unwrap().buffer_snapshot();
        events
            .iter()
            .filter(|ev| ev["message"]["type"] == "user")
            .filter_map(|ev| ev["message"]["message"]["content"].as_str())
            .map(str::to_owned)
            .collect()
    }

    pub fn is_dead(&self) -> bool {
        self.mgr.get(&self.id).is_some_and(|s| s.is_dead())
    }

    pub fn is_idle(&self) -> bool {
        let s = self.mgr.get(&self.id);
        s.is_some_and(|s| s.status() == TurnStatus::Idle && !s.is_dead())
    }

    pub async fn until(&self, what: &str, f: impl Fn(&Chat) -> bool) {
        self.until_mut(what, || f(self)).await;
    }

    pub async fn until_mut(&self, what: &str, mut f: impl FnMut() -> bool) {
        let end = std::time::Instant::now() + DEADLINE;
        while !f() {
            assert!(
                std::time::Instant::now() < end,
                "never: {what}; read {:?}, queued {:?}",
                self.read(),
                self.queued()
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}
