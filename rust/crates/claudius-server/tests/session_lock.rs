//! U23a: the per-session owner lock on the real binary.
//!
//! `create_and_input_match_the_ts` replays `rust/scripts/session-lock-golden.mjs`
//! (the real TS create and input routes over its session manager and
//! `session-locks.ts`): each case writes the session's lock file, POSTs
//! `/api/sessions`, and compares the status, the answer (the 409 body
//! included) and the lock file afterwards; the last one has the lock taken
//! over under a live session and compares the input route's 409, the
//! `claim_lost` event and the 404 once the session is closed.
//!
//! `two_servers_on_one_home` is two processes sharing a HOME, as the desktop
//! app's server and the native app's engine do: the second one's resume is
//! refused with the first one's pid, its take-over closes the first one's
//! session (the 5 s check, no send needed), and a killed owner's lock is
//! stale.
#![cfg(unix)]

mod common;

use std::io::Read;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use claudius_core::session_locks;
use common::{Server, World, http, wait_until};
use serde_json::{Map, Value, json};

fn fixture() -> Value {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/session_lock_golden.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// The run's values behind the fixture's placeholders.
struct Ids {
    host: String,
    live: i64,
    live_start: f64,
    pid: i64,
    start: f64,
}

impl Ids {
    fn fill(&self, v: &Value, id: &str) -> Value {
        match v {
            Value::String(s) if s == "$ID" => json!(id),
            Value::String(s) if s == "$HOST" => json!(self.host),
            Value::String(s) if s == "$LIVE" => json!(self.live),
            Value::String(s) if s == "$LIVE_START" => json!(self.live_start as i64),
            Value::String(s) => json!(s.replace("$HOST", &self.host).replace("$ID", id)),
            Value::Array(a) => Value::Array(a.iter().map(|x| self.fill(x, id)).collect()),
            Value::Object(o) => Value::Object(
                o.iter()
                    .map(|(k, x)| (k.clone(), self.fill(x, id)))
                    .collect(),
            ),
            v => v.clone(),
        }
    }

    /// `normLock`: an owner or lock's run-specific values as placeholders.
    fn norm_lock(&self, v: &Value) -> Value {
        let Some(o) = v.as_object() else {
            return v.clone();
        };
        let fixed = 1_767_225_600_000.0;
        let mut r = Map::new();
        // By the lock's pid: the two can start within the same second.
        let pid = o.get("pid").and_then(Value::as_f64);
        let (ours, live) = (pid == Some(self.pid as f64), pid == Some(self.live as f64));
        for (k, x) in o {
            // This server's own.
            if k.starts_with("cliPid") {
                continue;
            }
            let f = x.as_f64();
            let out = match k.as_str() {
                "pid" if ours => json!("$PID"),
                "pid" if live => json!("$LIVE"),
                "pidStartedAt" if ours && f == Some(self.start) => json!("$START"),
                "pidStartedAt" if live && f == Some(self.live_start) => json!("$LIVE_START"),
                "host" if x.as_str() == Some(&self.host) => json!("$HOST"),
                "takenAt" if f.is_some_and(|t| t != fixed && (1.5e12..=2.5e12).contains(&t)) => {
                    json!("$NOW")
                }
                _ => x.clone(),
            };
            r.insert(k.clone(), out);
        }
        Value::Object(r)
    }

    fn norm_response(&self, v: &Value, id: &str) -> Value {
        let mut r = Map::new();
        for (k, x) in v.as_object().unwrap() {
            if k == "cwd" || k == "model" {
                continue;
            }
            let out = match (k.as_str(), x) {
                ("owner", _) => self.norm_lock(x),
                (_, Value::String(s)) if !id.is_empty() => json!(s.replace(id, "$ID")),
                _ => x.clone(),
            };
            r.insert(k.clone(), out);
        }
        Value::Object(r)
    }
}

fn lock_dir(world: &World) -> PathBuf {
    world.home.join(".claude/.claudius/session-locks")
}

/// `lockNow(id)`: the lock file, parsed and normalized, and whether its
/// text is `JSON.stringify(parsed, null, 2)` and a newline.
fn lock_now(ids: &Ids, world: &World, id: &str) -> Value {
    let Ok(text) = std::fs::read_to_string(lock_dir(world).join(format!("{id}.json"))) else {
        return json!({"lock": null, "pretty": null});
    };
    let Ok(parsed) = serde_json::from_str::<Value>(&text) else {
        return json!({"lock": text, "pretty": false});
    };
    let pretty = text == format!("{}\n", serde_json::to_string_pretty(&parsed).unwrap());
    json!({"lock": ids.norm_lock(&parsed), "pretty": pretty})
}

/// The `claim_lost` events on an open stream, once one has arrived (or
/// `timeout` passed).
fn claim_lost_events(sse: &mut TcpStream, timeout: Duration) -> Vec<Value> {
    sse.set_read_timeout(Some(Duration::from_millis(50)))
        .unwrap();
    let mut raw = Vec::new();
    let start = Instant::now();
    let mut buf = [0u8; 16384];
    while start.elapsed() < timeout && !String::from_utf8_lossy(&raw).contains("claim_lost") {
        match sse.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => raw.extend_from_slice(&buf[..n]),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(e) => panic!("{e}"),
        }
    }
    String::from_utf8_lossy(&raw)
        .lines()
        .filter_map(|l| l.strip_prefix("data: "))
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|e| e["type"] == "claim_lost")
        .collect()
}

fn post(port: u16, path: &str, body: &Value) -> (u16, Value) {
    let (st, text) = http(port, "POST", path, &body.to_string());
    (st, serde_json::from_str(&text).unwrap())
}

fn live_ids(server: &Server) -> Ids {
    let live = i64::from(std::process::id());
    let pid = i64::from(server.child.id());
    Ids {
        host: claudius_core::settings_export::hostname(),
        live,
        live_start: session_locks::pid_start_time(live).expect("ps reads the test's start"),
        pid,
        start: session_locks::pid_start_time(pid).expect("ps reads the server's start"),
    }
}

#[test]
fn create_and_input_match_the_ts() {
    let fx = fixture();
    let world = World::new();
    let server = Server::spawn(&world, &[("FAKE_CLAUDE_SCRIPT", "{}")]);
    let ids = live_ids(&server);
    let dir = lock_dir(&world);
    for (i, case) in fx["cases"].as_array().unwrap().iter().enumerate() {
        let name = case["name"].as_str().unwrap();
        let case_id = format!("0b9c3a52-6f1e-4c8e-9d6a-{i:012}");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("{case_id}.json"));
        if let Some(lock) = case.get("lock") {
            let text = serde_json::to_string_pretty(&ids.fill(lock, &case_id)).unwrap();
            std::fs::write(&file, format!("{text}\n")).unwrap();
        } else if let Some(text) = case.get("lockText").and_then(Value::as_str) {
            std::fs::write(&file, text.replace("$HOST", &ids.host)).unwrap();
        }
        let (st, answer) = post(
            server.port,
            "/api/sessions",
            &ids.fill(&case["body"], &case_id),
        );
        assert_eq!(
            u64::from(st),
            case["status"].as_u64().unwrap(),
            "{name}: {answer}"
        );
        let id = if case["body"].get("resume").is_some() {
            case_id.clone()
        } else {
            answer["id"].as_str().unwrap().to_owned()
        };
        assert_eq!(
            ids.norm_response(&answer, &id),
            case["response"],
            "{name}: answer"
        );
        assert_eq!(
            lock_now(&ids, &world, &id),
            case["lockAfter"],
            "{name}: lock"
        );
        if let Some(after) = case.get("afterTakeover") {
            let mut sse = server.open_stream(&id);
            // The start notes its CLI in the lock a moment after it answered.
            let lock = dir.join(format!("{id}.json"));
            wait_until("the CLI in the lock", Duration::from_secs(20), || {
                std::fs::read_to_string(&lock).is_ok_and(|text| text.contains("cliPid"))
            });
            let text = serde_json::to_string_pretty(&ids.fill(&after["lock"], &id)).unwrap();
            std::fs::write(dir.join(format!("{id}.json")), format!("{text}\n")).unwrap();
            let input_path = format!("/api/sessions/{id}/input");
            let (st, first) = post(server.port, &input_path, &after["input"]);
            assert_eq!(
                u64::from(st),
                after["inputStatus"].as_u64().unwrap(),
                "{name}: input"
            );
            assert_eq!(
                ids.norm_response(&first, &id),
                after["inputResponse"],
                "{name}: input"
            );
            let events: Vec<Value> = claim_lost_events(&mut sse, Duration::from_secs(5))
                .iter()
                .map(|e| json!({"type": e["type"], "owner": ids.norm_lock(&e["owner"])}))
                .collect();
            assert_eq!(json!(events), after["events"], "{name}: events");
            let mut again = (0, Value::Null);
            wait_until("the session closed", Duration::from_secs(10), || {
                again = post(server.port, &input_path, &after["input"]);
                again.0 != 409
            });
            assert_eq!(
                u64::from(again.0),
                after["inputAgainStatus"].as_u64().unwrap(),
                "{name}: input again"
            );
            assert_eq!(
                ids.norm_response(&again.1, &id),
                after["inputAgainResponse"],
                "{name}: input again"
            );
            assert_eq!(
                lock_now(&ids, &world, &id),
                after["lockAfter"],
                "{name}: lock"
            );
        }
    }
    // Shutting down drops every lock the server still holds; the others stay.
    let (status, _, _) = server.stop(Duration::from_secs(15));
    assert!(status.success());
    for entry in std::fs::read_dir(&dir).unwrap() {
        let text = std::fs::read_to_string(entry.unwrap().path()).unwrap();
        let lock: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        assert_ne!(lock["pid"].as_i64(), Some(ids.pid), "left behind: {text}");
    }
}

/// A transcript for `id` in the world's project, so a resume finds its cwd
/// (and `get_or_resume` would resume it, lock aside).
fn transcript(world: &World, id: &str) {
    let cwd = world.project.display().to_string();
    let line = json!({"type": "user", "cwd": cwd, "sessionId": id, "uuid": "u-1",
                      "timestamp": "2026-12-26T10:00:00.000Z",
                      "message": {"role": "user", "content": "hi"}});
    for root in [world.config.clone(), world.home.join(".claude")] {
        let dir = root
            .join("projects")
            .join(claudius_core::paths::encode_project_dir(&cwd));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{id}.jsonl")), format!("{line}\n")).unwrap();
    }
}

#[test]
fn two_servers_on_one_home() {
    let world = World::new();
    let a = Server::spawn(&world, &[("FAKE_CLAUDE_SCRIPT", "{}")]);
    let mut b = Server::spawn(&world, &[("FAKE_CLAUDE_SCRIPT", "{}")]);
    let id = "5e3c2a1b-0d9f-4e8a-b7c6-d5e4f3a2b1c0";
    transcript(&world, id);
    let resume = json!({"resume": id});
    let (st, body) = post(a.port, "/api/sessions", &resume);
    assert_eq!(st, 200, "{body}");
    let lock_file = lock_dir(&world).join(format!("{id}.json"));
    // Without the CLI, which is noted a moment later.
    let lock = || {
        let text = std::fs::read_to_string(&lock_file).unwrap();
        let mut lock = serde_json::from_str::<Map<String, Value>>(&text).unwrap();
        lock.retain(|k, _| !k.starts_with("cliPid"));
        Value::Object(lock)
    };
    let a_lock = lock();
    assert_eq!(a_lock["pid"], json!(a.child.id()));

    // B is refused, with A as the owner, and starts nothing.
    let (st, body) = post(b.port, "/api/sessions", &resume);
    assert_eq!(st, 409, "{body}");
    assert_eq!(
        body,
        json!({
            "error": "session owned by another process",
            "owner": {"pid": a.child.id(), "host": a_lock["host"], "takenAt": a_lock["takenAt"]},
        })
    );
    // B's polls don't resume it either (`get_or_resume` refuses).
    let (st, _) = http(b.port, "GET", &format!("/api/sessions/{id}/context"), "");
    assert_eq!(st, 404);
    assert_eq!(lock(), a_lock);

    // B takes over; A's session hears it on its 5 s check, without a send.
    let mut sse = a.open_stream(id);
    let (st, body) = post(
        b.port,
        "/api/sessions",
        &json!({"resume": id, "takeover": true}),
    );
    assert_eq!(st, 200, "{body}");
    let b_lock = lock();
    assert_eq!(b_lock["pid"], json!(b.child.id()));
    // B holds it now, so its polls reach the session (the 404 above was the
    // lock, not an unknown id).
    let (st, _) = http(b.port, "GET", &format!("/api/sessions/{id}/context"), "");
    assert_ne!(st, 404);
    let events = claim_lost_events(&mut sse, Duration::from_secs(12));
    assert_eq!(
        events,
        vec![json!({
            "type": "claim_lost",
            "owner": {"pid": b.child.id(), "host": b_lock["host"], "takenAt": b_lock["takenAt"]},
        })]
    );
    wait_until("A closed the session", Duration::from_secs(10), || {
        http(
            a.port,
            "POST",
            &format!("/api/sessions/{id}/input"),
            r#"{"text":"hi"}"#,
        )
        .0 == 404
    });
    // A closing it left B's lock alone, and now A is the one refused.
    assert_eq!(lock(), b_lock);
    let (st, body) = post(a.port, "/api/sessions", &resume);
    assert_eq!(st, 409, "{body}");
    assert_eq!(body["owner"]["pid"], json!(b.child.id()));

    // A killed owner can't drop its lock: it reads stale, and A resumes.
    b.child.kill().unwrap();
    b.child.wait().unwrap();
    assert_eq!(lock()["pid"], json!(b.child.id()));
    let (st, body) = post(a.port, "/api/sessions", &resume);
    assert_eq!(st, 200, "{body}");
    assert_eq!(lock()["pid"], json!(a.child.id()));
}

/// GF740: a CLI that goes on after its server was killed must be gone before
/// another starts on the transcript.
#[test]
fn a_cli_left_by_a_crash_is_ended_first() {
    let world = World::new();
    let at = |name: &str| world.root.path().join(name).display().to_string();
    // It ignores the end of its input, and SIGTERM.
    let script = json!({"on_eof": [{"$delay_ms": 120_000}], "on_sigterm": "ignore"}).to_string();
    let left = at("left.pid");
    let mut crashed = Server::spawn(
        &world,
        &[("FAKE_CLAUDE_SCRIPT", &script), ("FAKE_CLAUDE_PID", &left)],
    );
    let id = "5e3c2a1b-0d9f-4e8a-b7c6-d5e4f3a2b1c1";
    transcript(&world, id);
    let resume = json!({"resume": id});
    assert_eq!(post(crashed.port, "/api/sessions", &resume).0, 200);
    let lock_file = lock_dir(&world).join(format!("{id}.json"));
    let lock =
        || serde_json::from_str::<Value>(&std::fs::read_to_string(&lock_file).unwrap()).unwrap();
    let mut pid = 0_i64;
    wait_until("the CLI's pid", Duration::from_secs(10), || {
        let text = std::fs::read_to_string(&left).unwrap_or_default();
        pid = text.trim().parse().unwrap_or(0);
        pid > 0
    });
    wait_until("the lock names it", Duration::from_secs(10), || {
        lock()["cliPid"] == json!(pid)
    });
    crashed.child.kill().unwrap();
    crashed.child.wait().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let runs = |pid: i64| claudius_core::scheduler::pid_alive(pid as f64);
    assert!(runs(pid), "it goes on");

    // A process with that pid but another start isn't ours.
    let mut other = lock();
    let started = other["cliPidStartedAt"].as_f64().unwrap();
    other["cliPidStartedAt"] = json!(started - 1000.0);
    let me = claudius_core::session_locks::self_identity();
    assert!(claudius_core::paths::set_home_override(world.home.clone()));
    std::fs::write(lock_dir(&world).join("other.json"), other.to_string()).unwrap();
    claudius_core::session_locks::end_left_cli("other", &me);
    assert!(runs(pid));

    let next = Server::spawn(&world, &[("FAKE_CLAUDE_SCRIPT", "{}")]);
    assert_eq!(post(next.port, "/api/sessions", &resume).0, 200);
    assert!(!runs(pid), "two CLIs on one transcript");
}
