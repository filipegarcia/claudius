//! Requests that arrive while a session's CLI is still exiting (GF78): a
//! send or a stream gets the next session, and a delete or a workspace move
//! waits for the CLI and isn't undone by a tab that reconnects meanwhile.
//! The TS has no such window (`end()` never waits). The manager's side is
//! `claudius-core/tests/session_lifecycle.rs`.
#![cfg(unix)]

#[path = "../../claudius-agent/tests/support/test_bins.rs"]
mod test_bins;

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use claudius_core::session::{RuntimeOptions, Session, SessionOptions};
use claudius_core::session_manager::SessionManager;
use claudius_core::{paths, workspaces};
use claudius_server::{AppState, app};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const DEADLINE: Duration = Duration::from_secs(60);

struct World {
    root: PathBuf,
    config: PathBuf,
    mgr: Arc<SessionManager>,
    router: axum::Router,
}

/// One chat in its own workspace, live, its CLI slow to exit.
struct Chat {
    id: String,
    ws: String,
    cwd: String,
    file: PathBuf,
    live: Arc<Session>,
}

impl World {
    async fn chat(&self, name: &str) -> Chat {
        let dir = self.root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let cwd = dir.canonicalize().unwrap().display().to_string();
        let ws = workspaces::create(workspaces::NewWorkspace {
            name: name.into(),
            root_path: cwd.clone(),
            icon: None,
            defaults: None,
        })
        .unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let projects = self
            .config
            .join("projects")
            .join(paths::encode_project_dir(&cwd));
        std::fs::create_dir_all(&projects).unwrap();
        let file = projects.join(format!("{id}.jsonl"));
        std::fs::write(
            &file,
            [
                json!({"type": "user", "uuid": "u0", "parentUuid": null, "sessionId": id, "cwd": cwd,
                "timestamp": "2026-12-30T10:00:00.000Z", "message": {"role": "user", "content": "before"}}),
                json!({"type": "assistant", "uuid": "a0", "parentUuid": "u0", "sessionId": id, "cwd": cwd,
                "timestamp": "2026-12-30T10:00:01.000Z",
                "message": {"role": "assistant", "content": [{"type": "text", "text": "ok"}]}}),
            ]
            .iter()
            .map(|v| format!("{v}\n"))
            .collect::<String>(),
        )
        .unwrap();
        // Its CLIs, one pid a line, and any two alive together.
        let wrapper = dir.join("claude.sh");
        std::fs::write(
            &wrapper,
            format!(
                "#!/bin/sh\necho $$ >> '{cwd}/pids'\nwhile read -r p; do\n  if [ \"$p\" != $$ ] && kill -0 \"$p\" 2>/dev/null; then echo \"$p $$\" >> '{cwd}/overlap'; fi\ndone < '{cwd}/pids'\nexec '{}' \"$@\"\n",
                test_bins::fake_claude().display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
        *self.mgr.runtime.lock().unwrap() = RuntimeOptions {
            claude_bin: Some(wrapper),
            env_override: Some(HashMap::from([
                ("PATH".into(), std::env::var("PATH").unwrap_or_default()),
                (
                    "FAKE_CLAUDE_SCRIPT".into(),
                    json!({"on_eof": [{"$delay_ms": 900}]}).to_string(),
                ),
            ])),
        };
        let live = self
            .mgr
            .create(SessionOptions {
                resume: Some(id.clone()),
                cwd: Some(cwd.clone()),
                ..Default::default()
            })
            .await
            .unwrap();
        Chat {
            id,
            ws: ws.id,
            cwd,
            file,
            live,
        }
    }

    async fn send(&self, method: &str, url: String, body: Value) -> (u16, Body) {
        let req = axum::http::Request::builder()
            .method(method)
            .uri(url)
            .header("host", "127.0.0.1")
            .header("content-type", "application/json")
            .body(if body.is_null() {
                Body::empty()
            } else {
                Body::from(body.to_string())
            })
            .unwrap();
        let resp = tokio::time::timeout(DEADLINE, self.router.clone().oneshot(req))
            .await
            .expect("the request hung")
            .unwrap();
        (resp.status().as_u16(), resp.into_body())
    }

    async fn call(&self, method: &str, url: String, body: Value) -> (u16, Value) {
        let (status, body) = self.send(method, url, body).await;
        let bytes = body.collect().await.unwrap().to_bytes();
        let text = String::from_utf8_lossy(&bytes).into_owned();
        (
            status,
            serde_json::from_str(&text).unwrap_or(Value::String(text)),
        )
    }

    async fn input(&self, c: &Chat, text: &str) -> (u16, Value) {
        let url = format!("/api/sessions/{}/input", c.id);
        self.call("POST", url, json!({"text": text})).await
    }

    fn stream_url(c: &Chat) -> String {
        format!("/api/sessions/{}/stream", c.id)
    }

    /// Close the chat as the idle cleanup or an account switch does, and
    /// return once its session has ended (its CLI hasn't).
    async fn close(&self, c: &Chat, rebuild: bool) -> tokio::task::JoinHandle<()> {
        let (mgr, id) = (self.mgr.clone(), c.id.clone());
        let task = tokio::spawn(async move {
            if rebuild {
                let _ = mgr.restart_in_place(&id).await;
            } else {
                mgr.remove(&id).await;
            }
        });
        let end = tokio::time::Instant::now() + DEADLINE;
        while !c.live.is_done() {
            assert!(tokio::time::Instant::now() < end, "never closed");
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        task
    }
}

impl Chat {
    fn lines(&self, name: &str) -> Vec<String> {
        std::fs::read_to_string(PathBuf::from(&self.cwd).join(name))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn running(&self) -> Vec<String> {
        self.lines("pids")
            .into_iter()
            .filter(|p| {
                std::process::Command::new("kill")
                    .args(["-0", p])
                    .stderr(std::process::Stdio::null())
                    .status()
                    .unwrap()
                    .success()
            })
            .collect()
    }
}

/// Read an SSE body until the answer to `text`.
async fn answer_on(body: &mut Body, text: &str) {
    tokio::time::timeout(DEADLINE, async {
        let (mut buf, mut asked) = (String::new(), false);
        loop {
            let frame = body.frame().await.expect("the stream ended").unwrap();
            buf.push_str(&String::from_utf8_lossy(&frame.into_data().unwrap()));
            while let Some(i) = buf.find("\n\n") {
                let line: String = buf.drain(..i + 2).collect();
                let Some(data) = line.strip_prefix("data: ") else {
                    continue;
                };
                let ev: Value = serde_json::from_str(data.trim_end()).unwrap();
                let m = &ev["message"];
                asked |= m["type"] == "user" && m["message"]["content"] == text;
                if asked && m["type"] == "assistant" {
                    return;
                }
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no answer to {text:?} on the stream"));
}

/// `homedir()` can be pinned once per process: one test, run in steps.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn requests_during_a_close() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (home, config) = (root.join("home"), root.join("home/.claude"));
    for d in [&home, &config] {
        std::fs::create_dir_all(d).unwrap();
    }
    assert!(paths::set_home_override(home));
    assert!(paths::set_config_dir_override(config.clone()));
    let mgr = Arc::new(SessionManager::default());
    let w = Arc::new(World {
        root,
        config,
        router: app(AppState::new(mgr.clone(), None, true)),
        mgr,
    });

    // An account switch: the send waits for the new session, which answers.
    let c = w.chat("switch").await;
    let closing = w.close(&c, true).await;
    let (status, body) = w.input(&c, "during the switch").await;
    assert_eq!((status, &body["queued"]), (200, &json!(false)), "{body}");
    let (status, mut sse) = w.send("GET", World::stream_url(&c), Value::Null).await;
    assert_eq!(status, 200);
    answer_on(&mut sse, "during the switch").await;
    closing.await.unwrap();
    assert_eq!((c.lines("pids").len(), c.lines("overlap").len()), (2, 0));
    drop(sse);

    // The idle cleanup: a send alone gets the TS's 404; a stream gets the
    // next session, and then the send its answer.
    let c = w.chat("idle").await;
    let closing = w.close(&c, false).await;
    assert_eq!(
        w.input(&c, "too early").await,
        (404, json!({"error": "session not found"}))
    );
    let (status, mut sse) = w.send("GET", World::stream_url(&c), Value::Null).await;
    assert_eq!(status, 200);
    let (status, body) = w.input(&c, "back again").await;
    assert_eq!(status, 200, "{body}");
    answer_on(&mut sse, "back again").await;
    closing.await.unwrap();
    assert_eq!((c.lines("pids").len(), c.lines("overlap").len()), (2, 0));
    drop(sse);

    // A delete during either close, with a tab reconnecting and a send
    // waiting: the chat stays deleted.
    for (name, rebuild) in [("delete-idle", false), ("delete-switch", true)] {
        let c = w.chat(name).await;
        let closing = w.close(&c, rebuild).await;
        let (w2, url) = (w.clone(), World::stream_url(&c));
        let stream = tokio::spawn(async move { w2.send("GET", url, Value::Null).await.0 });
        tokio::time::sleep(Duration::from_millis(50)).await;
        let (status, body) = w
            .call(
                "DELETE",
                format!("/api/sessions/file/{}", c.id),
                Value::Null,
            )
            .await;
        assert_eq!((status, body), (200, json!({"ok": true})), "{name}");
        assert!(c.running().is_empty(), "{name}: a CLI outlived the delete");
        assert_eq!(stream.await.unwrap(), 404, "{name}: the stream");
        closing.await.unwrap();
        assert!(!c.file.exists(), "{name}: the transcript is back");
        assert!(w.mgr.get(&c.id).is_none(), "{name}: the session is back");
        assert_eq!(c.lines("pids").len(), 1, "{name}: a second CLI");
        assert_eq!(w.input(&c, "gone").await.0, 404, "{name}");
    }

    // A workspace move during a close: it waits for the CLI, and a tab that
    // reconnects meanwhile gets the chat in its new folder.
    let c = w.chat("move").await;
    let to = w.root.join("moved");
    std::fs::create_dir_all(&to).unwrap();
    let to = to.canonicalize().unwrap().display().to_string();
    let closing = w.close(&c, false).await;
    let (w2, url) = (w.clone(), World::stream_url(&c));
    let stream = tokio::spawn(async move { w2.send("GET", url, Value::Null).await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    let (status, body) = w
        .call(
            "POST",
            format!("/api/workspaces/{}/move-sessions", c.ws),
            json!({"to": to}),
        )
        .await;
    assert_eq!((status, &body["moved"]), (200, &json!(1)), "{body}");
    let (status, _sse) = stream.await.unwrap();
    assert_eq!(status, 200);
    closing.await.unwrap();
    assert_eq!(w.mgr.get(&c.id).expect("resumed").cwd, to);
    assert!(!c.file.exists(), "the old transcript is back");
    assert_eq!(c.lines("overlap").len(), 0);
    w.mgr.remove(&c.id).await;
}
