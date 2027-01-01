//! The order in which messages are queued, sent and shown (GF209, GF234).
//!
//! In the TS each of these steps runs without another request in between: the
//! input route's check and its insert or send, a drain's pop and send, a queue
//! edit and its re-read. These tests hold the database, the session lock or
//! the CLI's stdin at one step, or run many at once, and compare what the chat
//! shows with what the CLI read (`FAKE_CLAUDE_STDIN_TAP`), by uuid.
#![cfg(unix)]

#[path = "../../claudius-agent/tests/support/test_bins.rs"]
mod test_bins;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier, Mutex, OnceLock};
use std::time::Duration;

use axum::body::Body;
use claudius_core::db::{Mode, open_db};
use claudius_core::session::{RuntimeOptions, SendOptions, Session, SessionOptions, TurnStatus};
use claudius_core::session_manager::SessionManager;
use claudius_core::{paths, queue_db};
use claudius_server::{AppState, app};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

/// Only bounds a hang.
const DEADLINE: Duration = Duration::from_secs(60);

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

/// One chat in its own folder, on a scripted CLI.
#[derive(Clone)]
struct Chat {
    mgr: Arc<SessionManager>,
    router: axum::Router,
    dir: Arc<tempfile::TempDir>,
    id: String,
    /// The uuids the chat has shown, in order.
    shown: Arc<Mutex<Vec<String>>>,
    events: Arc<Mutex<Vec<Value>>>,
}

impl Chat {
    async fn new(script: Value) -> Chat {
        config();
        let dir = Arc::new(tempfile::tempdir().unwrap());
        let at = |name: &str| dir.path().join(name).display().to_string();
        let mgr = Arc::new(SessionManager::default());
        *mgr.runtime.lock().unwrap() = RuntimeOptions {
            claude_bin: Some(test_bins::fake_claude()),
            env_override: Some(HashMap::from([
                ("PATH".into(), std::env::var("PATH").unwrap_or_default()),
                ("FAKE_CLAUDE_STDIN_TAP".into(), at("stdin")),
                ("FAKE_CLAUDE_PID".into(), at("pid")),
                ("FAKE_CLAUDE_SCRIPT".into(), script.to_string()),
            ])),
        };
        let c = Chat {
            router: app(AppState::new(mgr.clone(), None, true)),
            mgr,
            dir,
            id: uuid::Uuid::new_v4().to_string(),
            shown: Arc::default(),
            events: Arc::default(),
        };
        let cwd = c.cwd();
        let records = [
            json!({"type": "user", "uuid": "u0", "parentUuid": null, "sessionId": c.id, "cwd": cwd,
                "timestamp": "2026-12-30T10:00:00.000Z", "message": {"role": "user", "content": "before"}}),
            json!({"type": "assistant", "uuid": "a0", "parentUuid": "u0", "sessionId": c.id, "cwd": cwd,
                "timestamp": "2026-12-30T10:00:01.000Z",
                "message": {"role": "assistant", "content": [{"type": "text", "text": "ok"}]}}),
        ];
        let project = config()
            .join("projects")
            .join(paths::encode_project_dir(&cwd));
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(
            project.join(format!("{}.jsonl", c.id)),
            records.map(|r| format!("{r}\n")).concat(),
        )
        .unwrap();
        c.mgr
            .create(SessionOptions {
                resume: Some(c.id.clone()),
                cwd: Some(cwd),
                ..Default::default()
            })
            .await
            .unwrap();
        c.watch().await;
        c
    }

    /// Collect what the live session shows from here on.
    async fn watch(&self) {
        let mut sub = self.live().subscribe(None, Some("tab".into()));
        while sub.recv().await.expect("open")["type"] != "holder_changed" {}
        let (shown, events) = (self.shown.clone(), self.events.clone());
        // On its own thread: a task woken by a worker that then waits for a
        // held database would wait with it.
        std::thread::spawn(move || {
            while let Some(ev) = futures::executor::block_on(sub.recv()) {
                let m = &ev["message"];
                if ev["type"] == "sdk" && (m["type"] == "user" || m["subtype"] == "slash_invoked") {
                    let uuid = m["uuid"].as_str().unwrap().to_owned();
                    shown.lock().unwrap().push(uuid);
                }
                events.lock().unwrap().push(ev);
            }
        });
    }

    fn live(&self) -> Arc<Session> {
        self.mgr.get(&self.id).expect("a live session")
    }

    fn cwd(&self) -> String {
        let dir = self.dir.path().canonicalize().unwrap();
        dir.display().to_string()
    }

    fn open_gate(&self, name: &str) {
        std::fs::write(self.dir.path().join(name), "").unwrap();
    }

    async fn call(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let req = axum::http::Request::builder()
            .method(method)
            .uri(format!("/api/sessions/{}{path}", self.id))
            .header("host", "127.0.0.1")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let resp = tokio::time::timeout(DEADLINE, self.router.clone().oneshot(req))
            .await
            .unwrap_or_else(|_| panic!("{method} {path} hung"))
            .unwrap();
        let status = resp.status().as_u16();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }

    /// `POST /input`; whether it was queued.
    async fn input(&self, uuid: &str, extra: Value) -> bool {
        let mut body = json!({"uuid": uuid, "text": format!("say {uuid}")});
        for (k, v) in extra.as_object().into_iter().flatten() {
            body[k] = v.clone();
        }
        let (status, answer) = self.call("POST", "/input", body).await;
        assert_eq!((status, &answer["uuid"]), (200, &json!(uuid)), "{answer}");
        answer["queued"].as_bool().unwrap()
    }

    /// The uuids of the prompts the CLIs read, in order.
    fn read(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.path().join("stdin"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|m| m["type"] == "user")
            .map(|m| m["uuid"].as_str().unwrap().to_owned())
            .collect()
    }

    fn rows(&self) -> Vec<String> {
        queue_db::list_queue(&self.cwd(), &self.id)
            .iter()
            .map(|r| r.uuid.as_str().unwrap().to_owned())
            .collect()
    }

    fn strip(&self) -> Vec<String> {
        self.live()
            .queue_snapshot()
            .iter()
            .map(|r| r["uuid"].as_str().unwrap().to_owned())
            .collect()
    }

    async fn until(&self, what: &str, f: impl Fn() -> bool) {
        let end = tokio::time::Instant::now() + DEADLINE;
        while !f() {
            assert!(
                tokio::time::Instant::now() < end,
                "timed out: {what}\nstatus {:?}, strip {:?}\nshown {:?}\nread {:?}",
                self.live().status(),
                self.strip(),
                self.shown.lock().unwrap(),
                self.read(),
            );
            tokio::time::sleep(Duration::from_millis(3)).await;
        }
    }

    /// Once the CLI has read `total` messages and answered them, nothing
    /// waits, and the chat and the CLI agree on the order. (The count comes
    /// first: a drain between its pop and its send looks idle and empty.)
    async fn settled(&self, total: usize) {
        self.until("the CLI to read every message", || {
            self.read().len() >= total
        })
        .await;
        self.until("an idle session with an empty queue", || {
            self.live().status() == TurnStatus::Idle && self.strip().is_empty()
        })
        .await;
        assert!(self.rows().is_empty(), "a row was left behind");
        let shown = || self.shown.lock().unwrap().clone();
        self.until("the chat to show every message", || shown().len() >= total)
            .await;
        assert_eq!(shown(), self.read(), "the chat's order and the CLI's");
        let once: HashSet<_> = self.read().into_iter().collect();
        assert_eq!((once.len(), self.read().len()), (total, total));
    }

    fn seen(&self, f: impl Fn(&Value) -> bool) -> bool {
        self.events.lock().unwrap().iter().any(f)
    }
}

/// Holds the workspace's database until dropped: a query from the session
/// waits, and nothing else does (GF1121).
struct HeldDb {
    release: Option<std::sync::mpsc::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl HeldDb {
    fn new(cwd: &str) -> HeldDb {
        let db = open_db(cwd, Mode::ReadWrite).unwrap();
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let (held, is_held) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            db.with(|_| {
                held.send(()).unwrap();
                let _ = wait.recv();
                Ok(())
            })
            .unwrap();
        });
        is_held.recv().unwrap();
        HeldDb {
            release: Some(release),
            thread: Some(thread),
        }
    }
}

impl Drop for HeldDb {
    fn drop(&mut self) {
        drop(self.release.take());
        self.thread.take().unwrap().join().unwrap();
    }
}

fn result(subtype: &str) -> Value {
    json!({"type": "result", "subtype": subtype, "is_error": subtype != "success",
        "duration_ms": 1, "duration_api_ms": 1, "num_turns": 1, "total_cost_usd": 0.0,
        "usage": {"input_tokens": 0, "output_tokens": 0}})
}

/// Keeps a turn open until it's answered or its CLI ends.
fn open_prompt() -> Value {
    json!({"$control": {"subtype": "can_use_tool", "tool_name": "Bash",
        "input": {"command": "ls"}, "tool_use_id": "toolu_1"}})
}

/// The message is found busy (a prompt is open), the prompt is answered while
/// the database keeps the row from being written, and nothing else would send
/// it: it goes out as soon as the row is there. Meanwhile the answer, Stop and
/// the status don't wait for the database.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_message_queued_as_the_session_goes_idle_is_sent() {
    let c = Chat::new(
        json!({"turns": [{"match": "say first", "result": false, "steps": [
            result("error_during_execution"),
            open_prompt(),
        ]}]}),
    )
    .await;
    assert!(!c.input("first", json!({})).await);
    c.until("the prompt", || {
        c.live().status() == TurnStatus::NeedsInput
            && c.seen(|e| e["message"]["type"] == "result")
            && c.seen(|e| e["type"] == "permission_request")
    })
    .await;
    let request = {
        let events = c.events.lock().unwrap();
        let ask = events.iter().find(|e| e["type"] == "permission_request");
        ask.unwrap()["requestId"].clone()
    };
    // The turn's own bookkeeping is over.
    tokio::time::sleep(Duration::from_millis(200)).await;

    let db = HeldDb::new(&c.cwd());
    let sender = {
        let c = c.clone();
        tokio::spawn(async move { c.input("second", json!({})).await })
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!sender.is_finished(), "the row waits for the database");
    let free = async {
        let answer = json!({"requestId": request, "decision": {"kind": "allow_once"}});
        assert_eq!(c.call("POST", "/permission", answer).await.0, 200);
        assert_eq!(c.live().status(), TurnStatus::Idle);
        assert_eq!(c.call("POST", "/interrupt", json!({})).await.0, 200);
    };
    tokio::time::timeout(Duration::from_secs(20), free)
        .await
        .expect("the answer or Stop waited for the database");
    tokio::time::sleep(Duration::from_millis(200)).await;
    drop(db);
    assert!(sender.await.unwrap(), "it was queued");
    c.settled(2).await;
    assert_eq!(c.read(), ["first", "second"]);
}

/// A list written while a manual clear is being saved stays on screen.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_todo_list_written_during_a_clear_is_not_hidden() {
    let write = |id: &str, text: &str| {
        json!({"type": "assistant", "message": {"role": "assistant", "content": [
            {"type": "tool_use", "id": id, "name": "TodoWrite",
             "input": {"todos": [{"content": text, "status": "pending"}]}}]}})
    };
    let c = Chat::new(json!({"turns": [{"match": "say first", "steps": [
        write("toolu_old", "old"), {"$wait_file": "gate"}, write("toolu_new", "new"),
        {"$wait_file": "end"},
    ]}]}))
    .await;
    let wrote = |id: &'static str| {
        let c = c.clone();
        move || c.seen(|e| e["message"]["message"]["content"][0]["id"] == id)
    };
    c.input("first", json!({})).await;
    c.until("the old list", wrote("toolu_old")).await;

    let db = HeldDb::new(&c.cwd());
    let clear = {
        let c = c.clone();
        tokio::spawn(async move { c.call("POST", "/clear-todos", json!({})).await })
    };
    // The list is gone (a tab that opens now is told so).
    let end = tokio::time::Instant::now() + DEADLINE;
    loop {
        let mut late = c.live().subscribe(None, None);
        let todos = loop {
            let ev = late.recv().await.unwrap();
            if ev["type"] == "session_snapshot" {
                break ev["todos"].clone();
            }
        };
        if todos == json!([]) {
            break;
        }
        assert!(tokio::time::Instant::now() < end, "never cleared");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    c.open_gate("gate");
    c.until("the new list", wrote("toolu_new")).await;
    drop(db);
    assert_eq!(clear.await.unwrap(), (200, json!({"ok": true})));
    let cleared = |e: &Value| e["type"] == "session_snapshot" && e["todos"] == json!([]);
    c.until("the clear", || c.seen(cleared)).await;
    {
        let events = c.events.lock().unwrap();
        let clear = events.iter().rposition(cleared).unwrap();
        let new = events
            .iter()
            .position(|e| e["message"]["message"]["content"][0]["id"] == "toolu_new");
        assert!(clear < new.unwrap(), "the clear hid the new list");
    }
    // The saved cutoff doesn't cover the new list either.
    let state = claudius_core::sessions_db::get_session_state(&c.cwd(), &c.id);
    let at = |e: &Value| e["at"].as_i64().unwrap();
    let events = c.events.lock().unwrap().clone();
    let new = events
        .iter()
        .find(|e| e["message"]["message"]["content"][0]["id"] == "toolu_new")
        .unwrap();
    assert!(state["todosClearedAt"].as_i64().unwrap() <= at(new));
    c.open_gate("end");
    c.settled(1).await;
}

/// Sends that arrive together reach the CLI in the order the chat shows.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn direct_sends_at_once_keep_the_chat_order() {
    let c = Chat::new(json!({})).await;
    for round in 0..10 {
        let gate = Arc::new(Barrier::new(16));
        let threads: Vec<_> = (0..16)
            .map(|n| {
                let (s, gate) = (c.live(), gate.clone());
                std::thread::spawn(move || {
                    gate.wait();
                    for i in 0..5 {
                        let opts = SendOptions {
                            uuid: Some(json!(format!("{round}-{n}-{i}"))),
                            slash: i == 3,
                            ..Default::default()
                        };
                        let text = if i == 3 { "/compact" } else { "hello" };
                        assert_eq!(s.send_input_value(&json!(text), None, opts), Ok(true));
                    }
                })
            })
            .collect();
        threads.into_iter().for_each(|t| t.join().unwrap());
    }
    c.settled(800).await;
}

/// GF919: a delete the database refuses isn't "there's no such message".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queued_message_that_cannot_be_deleted_is_a_failure() {
    let c = Chat::new(json!({})).await;
    assert!(c.input("kept", json!({"forceQueue": true})).await);
    let db = open_db(&c.cwd(), Mode::ReadWrite).unwrap();
    let run = |sql: &'static str| db.with(|c| c.execute_batch(sql)).unwrap();
    run("CREATE TRIGGER no_delete BEFORE DELETE ON queued_messages
         BEGIN SELECT RAISE(ABORT, 'disk is unhappy'); END");
    assert_eq!(c.call("DELETE", "/queue/kept", json!({})).await.0, 500);
    assert_eq!(c.rows(), ["kept"]);
    assert_eq!(c.strip(), ["kept"]);
    run("DROP TRIGGER no_delete");
    assert_eq!(c.call("DELETE", "/queue/other", json!({})).await.0, 404);
    assert_eq!(c.call("DELETE", "/queue/kept", json!({})).await.0, 200);
    assert!(c.rows().is_empty());
}

/// GF664: Edit takes the message out of the queue, and its text is only in the
/// answer. When nobody is left to read that, it becomes the chat's draft.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_edited_message_whose_answer_is_lost_becomes_the_draft() {
    let c = Chat::new(json!({})).await;
    let draft = || claudius_core::sessions_db::get_prompt_draft(&c.cwd(), &c.id);
    for uuid in ["read", "lost", "lost too"] {
        assert!(c.input(uuid, json!({"forceQueue": true})).await);
    }
    assert_eq!(c.call("DELETE", "/queue/read", json!({})).await.0, 200);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(draft(), None);
    for (path, want) in [
        ("lost", "say lost"),
        ("lost%20too", "say lost too\n\nsay lost"),
    ] {
        let req = axum::http::Request::delete(format!("/api/sessions/{}/queue/{path}", c.id))
            .header("host", "127.0.0.1")
            .header("accept-encoding", "gzip");
        let answer = c.router.clone().oneshot(req.body(Body::empty()).unwrap());
        let answer = answer.await.unwrap();
        assert_eq!(answer.status(), 200);
        drop(answer);
        c.until("the draft", || draft().is_some_and(|d| d["text"] == want))
            .await;
    }
    assert!(c.rows().is_empty());
}

/// A drain is held between taking the queued message and sending it (its
/// check of the session lock reads a pipe nobody writes to). A message sent
/// meanwhile goes after it.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_message_sent_during_a_drain_waits_its_turn() {
    let c = Chat::new(json!({"turns": [
        {"match": "say first", "steps": [{"$wait_file": "gate"}]},
        {"match": "say queued", "steps": [{"$wait_file": "end"}]},
    ]}))
    .await;
    assert!(!c.input("first", json!({})).await);
    assert!(c.input("queued", json!({})).await);

    let locks = PathBuf::from(claudius_core::session_locks::session_locks_dir());
    let lock = locks.join(format!("{}.json", c.id));
    // The start notes its CLI in the lock a little later. It mustn't read the
    // pipe too: macOS wakes only one of two readers when a pipe is closed.
    c.until("the lock to name the CLI", || {
        std::fs::read_to_string(&lock).is_ok_and(|text| text.contains("cliPid"))
    })
    .await;
    let (saved, pipe) = (c.dir.path().join("saved"), c.dir.path().join("pipe"));
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    std::fs::copy(&lock, &saved).unwrap();
    let text = std::fs::read(&saved).unwrap();
    std::fs::rename(&pipe, &lock).unwrap();
    c.open_gate("gate");
    c.until("the drain", || c.strip().is_empty()).await;
    // Once the drain has opened the pipe (only then does this succeed),
    // everyone else reads the real lock.
    let opened = Mutex::new(None);
    c.until("the drain to read its lock", || {
        use std::os::unix::fs::OpenOptionsExt;
        let mut opts = std::fs::OpenOptions::new();
        let end = opts.write(true).custom_flags(libc::O_NONBLOCK).open(&lock);
        *opened.lock().unwrap() = end.ok();
        opened.lock().unwrap().is_some()
    })
    .await;
    let mut end = opened.into_inner().unwrap().unwrap();
    std::fs::rename(&lock, &pipe).unwrap();
    std::fs::rename(&saved, &lock).unwrap();

    let sender = {
        let c = c.clone();
        tokio::spawn(async move { c.input("new", json!({})).await })
    };
    tokio::time::sleep(Duration::from_millis(300)).await;
    std::io::Write::write_all(&mut end, &text).unwrap();
    drop(end);
    assert!(sender.await.unwrap(), "it was sent ahead of the queued one");
    c.open_gate("end");
    c.settled(3).await;
    assert_eq!(c.read(), ["first", "queued", "new"]);
}

/// One person's messages, each sent once the one before was accepted, while
/// turns end all the time: none overtakes another.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_message_never_overtakes_a_queued_one() {
    let c = Chat::new(json!({})).await;
    let mut sent = vec![];
    let mut queued = 0;
    for n in 0..400 {
        let uuid = format!("m{n:03}");
        queued += usize::from(c.input(&uuid, json!({})).await);
        sent.push(uuid);
        if n % 3 == 0 {
            tokio::time::sleep(Duration::from_micros(n * 37 % 1500)).await;
        }
    }
    assert!(queued > 0, "nothing was ever queued");
    c.settled(sent.len()).await;
    assert_eq!(c.read(), sent);
}

/// Rows moved while turns end and take the head: the strip never keeps a row
/// that was sent (which would hold up every later message).
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn moves_racing_the_drain_leave_no_ghost() {
    let c = Chat::new(json!({})).await;
    for round in 0..12 {
        let uuids: Vec<String> = (0..12).map(|n| format!("{round}-{n}")).collect();
        for u in &uuids {
            c.input(u, json!({"forceQueue": true})).await;
        }
        // An idle session with staged rows: this one starts the turns.
        let start = format!("{round}-start");
        let opts = SendOptions {
            uuid: Some(json!(start)),
            ..Default::default()
        };
        let movers: Vec<_> = (0..4)
            .map(|m| {
                let (c, uuids) = (c.clone(), uuids.clone());
                tokio::spawn(async move {
                    for i in 0..60 {
                        let path = format!("/queue/{}/move", uuids[(i * 5 + m) % uuids.len()]);
                        let direction = ["up", "down"][(i + m) % 2];
                        let (status, body) =
                            c.call("POST", &path, json!({"direction": direction})).await;
                        assert_eq!(status, 200);
                        assert_eq!(body["ok"], body["moved"]);
                    }
                })
            })
            .collect();
        c.live()
            .send_input_value(&json!("start"), None, opts)
            .unwrap();
        for m in movers {
            m.await.unwrap();
        }
        c.settled(round * 14 + 13).await;
        assert!(!c.input(&format!("{round}-after"), json!({})).await);
        c.settled(round * 14 + 14).await;
    }
}

/// Many clients at once send, stage, move, take back, "Send now", "Send all"
/// and Stop while turns end. Every message is sent once or handed back once,
/// and the chat, the queue and the CLI agree.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn everything_at_once() {
    let c = Chat::new(json!({})).await;
    let clients: Vec<_> = (0..8usize)
        .map(|n| {
            let c = c.clone();
            tokio::spawn(async move {
                let (mut sent, mut back) = (vec![], vec![]);
                for i in 0..40usize {
                    let uuid = format!("{n}-{i}");
                    let extra = match i % 5 {
                        0 => json!({"forceQueue": true}),
                        3 => json!({"slash": true, "text": "/compact"}),
                        _ => json!({}),
                    };
                    c.input(&uuid, extra).await;
                    let row = format!("/queue/{uuid}");
                    match (n + i) % 8 {
                        0 | 1 => {
                            let (status, body) = c.call("DELETE", &row, json!({})).await;
                            match status {
                                200 => {
                                    assert_eq!(body["uuid"], json!(uuid));
                                    back.push(uuid.clone());
                                }
                                _ => assert_eq!(
                                    (status, body),
                                    (404, json!({"error": "queued message not found"}))
                                ),
                            }
                        }
                        2 | 3 => {
                            let body = json!({"direction": "up"});
                            let (status, _) = c.call("POST", &format!("{row}/move"), body).await;
                            assert_eq!(status, 200);
                        }
                        4 => {
                            let path = format!("{row}/send-now");
                            let (status, body) = c.call("POST", &path, json!({})).await;
                            assert_eq!((status, &body["ok"]), (200, &json!(true)));
                        }
                        5 if i % 3 == 0 => {
                            let (status, _) = c.call("POST", "/queue/send-all", json!({})).await;
                            assert_eq!(status, 200);
                        }
                        6 if i % 4 == 0 => {
                            let (status, _) = c.call("POST", "/interrupt", json!({})).await;
                            assert_eq!(status, 200);
                        }
                        // A tab that opens now ends with the right strip.
                        _ => drop(c.live().subscribe(None, None)),
                    }
                    sent.push(uuid);
                }
                (sent, back)
            })
        })
        .collect();
    // A tab opened in the middle.
    tokio::time::sleep(Duration::from_millis(30)).await;
    let mut late = c.live().subscribe(None, None);
    let (mut sent, mut back) = (HashSet::new(), HashSet::new());
    for t in clients {
        let (s, b) = t.await.unwrap();
        sent.extend(s);
        back.extend(b);
    }
    // The staged rows of an idle session wait for a turn.
    c.input("last", json!({})).await;
    sent.insert("last".into());
    if c.live().status() == TurnStatus::Idle {
        c.call("POST", "/queue/send-all", json!({})).await;
    }
    c.settled(sent.len() - back.len()).await;
    let read: HashSet<String> = c.read().into_iter().collect();
    assert!(read.is_disjoint(&back), "sent and handed back");
    let accounted: HashSet<String> = read.union(&back).cloned().collect();
    assert_eq!(accounted, sent, "lost or invented");
    let mut strip = json!([]);
    while let Ok(Some(ev)) = tokio::time::timeout(Duration::from_millis(300), late.recv()).await {
        if ev["type"] == "queue:updated" {
            strip = ev["queue"].clone();
        }
    }
    assert_eq!(strip, json!([]), "a late tab was left with an old strip");
}

/// A CLI that stops reading its stdin holds up no send, answer, edit or
/// status, and then reads everything in order.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cli_that_stops_reading_holds_nobody_up() {
    let c = Chat::new(json!({})).await;
    c.input("first", json!({})).await;
    c.settled(1).await;
    let pid = std::fs::read_to_string(c.dir.path().join("pid")).unwrap();
    let signal = |name: &str| {
        let ok = std::process::Command::new("kill")
            .args([name, pid.trim()])
            .status();
        assert!(ok.unwrap().success());
    };
    signal("-STOP");
    let big = "x".repeat(300_000);
    let work = async {
        // More than a pipe holds: the first is sent, the rest queue.
        assert!(!c.input("big", json!({"text": big})).await);
        for n in 0..4 {
            assert!(c.input(&format!("q{n}"), json!({"text": big})).await);
        }
        let (status, body) = c.call("POST", "/queue/q1/send-now", json!({})).await;
        assert_eq!((status, &body["dispatched"]), (200, &json!(true)));
        let (_, body) = c
            .call("POST", "/queue/q3/move", json!({"direction": "up"}))
            .await;
        assert_eq!(body, json!({"ok": true, "moved": true}));
        assert_eq!(c.call("DELETE", "/queue/q0", json!({})).await.0, 200);
        // Behind messages the CLI hasn't read: too late for all three.
        assert_eq!(c.call("DELETE", "/queue/q1", json!({})).await.0, 404);
        let (_, body) = c
            .call("POST", "/queue/q1/move", json!({"direction": "up"}))
            .await;
        assert_eq!(body, json!({"ok": false, "moved": false}));
        let (_, body) = c.call("POST", "/queue/q1/send-now", json!({})).await;
        assert_eq!(body, json!({"ok": true, "dispatched": false}));
        assert_eq!(c.live().status(), TurnStatus::Running);
        assert_eq!(c.strip(), ["q3", "q2"]);
    };
    let done = tokio::time::timeout(Duration::from_secs(30), work).await;
    signal("-CONT");
    done.expect("something waited for the CLI");
    c.settled(5).await;
    assert_eq!(c.read(), ["first", "big", "q1", "q3", "q2"]);
}

/// The CLI dies while a send is on its way: the message goes to the next one.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_message_sent_as_the_cli_dies_reaches_the_next_one() {
    let c = Chat::new(json!({})).await;
    c.input("first", json!({})).await;
    c.settled(1).await;
    // The turn's own bookkeeping is over.
    tokio::time::sleep(Duration::from_millis(200)).await;
    let old = c.live();
    let pid = std::fs::read_to_string(c.dir.path().join("pid")).unwrap();

    let db = HeldDb::new(&c.cwd());
    let sender = {
        let c = c.clone();
        // Noting where the text came from waits for the database, between
        // the session's lookup and the send.
        tokio::spawn(async move { c.input("second", json!({"fromSuggestion": true})).await })
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    let killed = std::process::Command::new("kill")
        .args(["-KILL", pid.trim()])
        .status();
    assert!(killed.unwrap().success());
    c.until("the CLI's end", || old.is_dead()).await;
    assert!(!sender.is_finished(), "the send waits for the database");
    drop(db);
    assert!(!sender.await.unwrap(), "it was sent");
    c.until("the message", || c.read() == ["first", "second"])
        .await;
    assert!(!Arc::ptr_eq(&old, &c.live()));
}

/// The automatic recovery re-sends the failed prompt into the rebuilt
/// session; a message queued behind it waits for that turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_recovery_sends_its_prompt_before_the_queue() {
    for round in 0..15 {
        let c = Chat::new(json!({"turns": [
            {"match": "say failed", "steps": [{"$text": "API Error"}, open_prompt()]},
            {"match": "again", "steps": [{"$wait_file": "gate"}]},
        ]}))
        .await;
        c.input("failed", json!({})).await;
        // A recovery starts from the CLI's own error: it has the prompt.
        c.until("the failed turn", || {
            let events = c.live().buffer_snapshot();
            events.iter().any(|e| e.to_string().contains("API Error"))
        })
        .await;
        assert!(c.input("queued", json!({})).await);
        c.mgr
            .recover_in_place(&c.id, "a0", "again", &[])
            .await
            .unwrap();
        c.until("the prompt", || c.read().len() == 2).await;
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(c.rows(), ["queued"], "round {round}: sent mid-turn");
        assert_eq!(c.read().len(), 2, "round {round}");
        c.open_gate("gate");
        c.until("the queued one", || c.read().len() == 3).await;
        assert_eq!(c.read()[2], "queued");
        c.mgr.remove(&c.id).await;
    }
}

/// A row taken back through a session that was just replaced: the next one
/// forgets it too.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_edit_on_a_replaced_session_reaches_the_next_one() {
    let c = Chat::new(json!({"turns": [{"steps": [open_prompt()]}]})).await;
    // Queued behind a running turn: no drain takes them.
    for uuid in ["busy", "a", "b"] {
        c.input(uuid, json!({})).await;
    }
    queue_db::hold_all(&c.cwd(), &c.id).unwrap();
    let old = c.live();
    c.mgr.restart_in_place(&c.id).await.unwrap();
    c.until("the next session's strip", || c.strip() == ["a", "b"])
        .await;
    assert!(old.move_queued("b", true).unwrap());
    c.until("the move", || c.strip() == ["b", "a"]).await;
    assert!(old.remove_queued("a").unwrap());
    c.until("the removal", || c.strip() == ["b"]).await;
    c.mgr.remove(&c.id).await;
}

/// A queue that can't be read just now isn't one without the message: the
/// strip keeps it, and taking it back works once the read does (GF859).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_queued_message_outlives_a_failed_read() {
    let c = Chat::new(json!({"turns": [{"steps": [open_prompt()]}]})).await;
    for uuid in ["busy", "a"] {
        c.input(uuid, json!({})).await;
    }
    let sql = |sql: &str| {
        let db = claudius_core::db::open_db(&c.cwd(), claudius_core::db::Mode::ReadWrite);
        db.unwrap().with(|d| d.execute_batch(sql)).unwrap();
    };
    sql("ALTER TABLE queued_messages RENAME TO away");
    let (status, answer) = c.call("DELETE", "/queue/a", Value::Null).await;
    assert_eq!((status, answer), (500, Value::Null));
    assert_eq!(c.strip(), ["a"]);
    sql("ALTER TABLE away RENAME TO queued_messages");
    let (status, answer) = c.call("DELETE", "/queue/a", Value::Null).await;
    assert_eq!((status, &answer["text"]), (200, &json!("say a")));
    c.until("the removal", || c.strip().is_empty()).await;
    c.mgr.remove(&c.id).await;
}

/// GF827: a message posted again under its id (its first answer was lost) is
/// taken once, sent or queued, and answered as the first time.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_posted_again_is_taken_once() {
    let c = Chat::new(json!({})).await;
    assert!(!c.input("once", json!({})).await);
    assert!(!c.input("once", json!({})).await);
    c.settled(1).await;
    assert!(!c.input("once", json!({})).await, "after its turn too");
    assert_eq!(c.read(), ["once"]);

    let queued = || c.input("row", json!({"forceQueue": true}));
    assert_eq!(tokio::join!(queued(), queued()), (true, true));
    assert_eq!(
        (c.rows(), c.strip()),
        (vec!["row".into()], vec!["row".into()])
    );
}
