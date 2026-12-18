//! `POST /api/sessions/:id/model`'s body handling on the real binary
//! (U21c1a), replayed from `rust/scripts/session-model-golden.mjs` (the real
//! TS create and model routes and `Session.setModel` against the fake CLI).
//!
//! The route hands `body?.model ?? undefined` to `setModel` untyped, so `""`
//! and a non-string (`5`, `true`, `[]`, `{}`) are switches to that value, not
//! a reset: the engine's `set_model` request, the sessions row (as
//! better-sqlite3 binds it: `5` reads `"5.0"`, `["x"]` stores `"x"`), the
//! sticky user settings (`model || undefined`), the `model_changed`
//! broadcast, the reply and what a new subscriber is re-sent all carry it as
//! it came. Each case creates a session (`model: "start-model"`) in its own
//! workspace dir, waits for its `system/init`, POSTs the case's primes and
//! then its raw body, and compares the status, content type and reply bytes,
//! the control requests the CLI got, the broadcasts' `data:` text, the
//! re-sent `model_changed`, the row's model, the settings file and the
//! permission mode before and after; some cases then switch to auto, whose
//! check reads the stored model (a non-string matches no catalog row).
#![cfg(unix)]

mod common;

use std::io::Read;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use claudius_core::paths::encode_project_dir;
use common::{Server, World, http, request};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};

/// The engine's gates outside `CLAUDE_*` (which the harness strips), off
/// whatever the shell running the tests says (as in `model_warning.rs`).
const NO_GATES: [(&str, &str); 2] = [("DISABLE_AUTO_COMPACT", ""), ("DISABLE_COMPACT", "")];

/// The control requests a case records, and the broadcasts.
const SUBTYPES: [&str; 3] = ["set_model", "set_permission_mode", "apply_flag_settings"];
const EVENT_TYPES: [&str; 3] = [
    "model_changed",
    "mode_changed",
    "advisor_disabled_on_model_change",
];

fn fixture() -> Value {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/session_model_golden.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// Cases whose Rust answer differs from the TS on purpose, with why (a
/// stale entry fails the test). None today.
fn known(_name: &str) -> Option<&'static str> {
    None
}

/// An open `/stream`, read in bursts.
struct Sse {
    sock: TcpStream,
    raw: Vec<u8>,
    /// How much of `raw` earlier calls handed out.
    seen: usize,
}

impl Sse {
    fn open(server: &Server, id: &str) -> Sse {
        let sock = server.open_stream(id);
        sock.set_read_timeout(Some(Duration::from_millis(20)))
            .unwrap();
        Sse {
            sock,
            raw: Vec::new(),
            seen: 0,
        }
    }

    /// Reads until `done` holds for what this call read and then nothing
    /// new arrived for `quiet` (at most 15 s), and returns the `data:`
    /// payloads it read.
    fn read(&mut self, quiet: Duration, done: impl Fn(&[String]) -> bool) -> Vec<String> {
        let (start, mut last) = (Instant::now(), Instant::now());
        let mut buf = [0u8; 16384];
        loop {
            let payloads = data_lines(&self.raw[self.seen..]);
            if (done(&payloads) && last.elapsed() >= quiet)
                || start.elapsed() > Duration::from_secs(15)
            {
                // Only complete lines: what follows the last newline waits.
                let end = self
                    .raw
                    .iter()
                    .rposition(|b| *b == b'\n')
                    .map_or(0, |i| i + 1);
                self.seen = end.max(self.seen);
                return payloads;
            }
            match self.sock.read(&mut buf) {
                Ok(0) => panic!("the stream ended"),
                Ok(n) => {
                    self.raw.extend_from_slice(&buf[..n]);
                    last = Instant::now();
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(e) => panic!("{e}"),
            }
        }
    }
}

/// The `data:` payloads of the complete lines in `raw` (a chunked body:
/// the size lines aren't `data:` lines).
fn data_lines(raw: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(raw);
    let complete = text.rfind('\n').map_or("", |i| &text[..i]);
    complete
        .split('\n')
        .filter_map(|l| l.strip_prefix("data: "))
        .map(str::to_owned)
        .collect()
}

fn event_type(payload: &str) -> String {
    serde_json::from_str::<Value>(payload)
        .ok()
        .and_then(|v| v["type"].as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// The `request` of each control request of [`SUBTYPES`] the CLI logged,
/// as JSON text.
fn control_requests(log: &Path) -> Vec<String> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|m| {
            m["type"] == "control_request"
                && SUBTYPES.contains(&m["request"]["subtype"].as_str().unwrap_or_default())
        })
        .map(|m| m["request"].to_string())
        .collect()
}

/// Waits until `read()` stops changing for 300 ms (at most 5 s).
fn settle(read: impl Fn() -> Option<String>) {
    let (start, mut since) = (Instant::now(), Instant::now());
    let mut last = read();
    while start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
        let now = read();
        if now != last {
            last = now;
            since = Instant::now();
        } else if since.elapsed() >= Duration::from_millis(300) {
            return;
        }
    }
}

/// The sessions row's `{model, type}`, or `null`.
fn db_row(db: &Path, id: &str) -> Value {
    let c = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let row = c.query_row(
        "SELECT model, typeof(model) FROM sessions WHERE id = ?",
        [id],
        |r| {
            let model = match r.get::<_, rusqlite::types::Value>(0)? {
                rusqlite::types::Value::Text(t) => json!(t),
                rusqlite::types::Value::Null => Value::Null,
                other => panic!("model stored as {other:?}"),
            };
            Ok(json!({"model": model, "type": r.get::<_, String>(1)?}))
        },
    );
    match row {
        Ok(v) => v,
        Err(rusqlite::Error::QueryReturnedNoRows) => Value::Null,
        Err(e) => panic!("{e}"),
    }
}

fn mode(server: &Server, id: &str) -> Value {
    let (st, body) = http(server.port, "GET", &format!("/api/sessions/{id}/mode"), "");
    assert_eq!(st, 200, "{body}");
    serde_json::from_str::<Value>(&body).unwrap()["mode"].clone()
}

/// `POST /:id/mode` `{mode}`: `{mode, status, reply, modeAfter}`, as the
/// recorder's `then` (the auto check reads the model the switch stored).
fn switch_mode(server: &Server, id: &str, to: &str) -> Value {
    let (status, reply) = http(
        server.port,
        "POST",
        &format!("/api/sessions/{id}/mode"),
        &json!({"mode": to}).to_string(),
    );
    json!({"mode": to, "status": status, "reply": reply, "modeAfter": mode(server, id)})
}

fn write_settings(file: &Path, text: &Value) {
    match text.as_str() {
        Some(t) => std::fs::write(file, t).unwrap(),
        None => {
            let _ = std::fs::remove_file(file);
        }
    }
}

/// `text` with the warning's id (a v4 UUID, checked) as `$UUID`.
fn norm_uuid(text: &str, id: Option<&str>) -> String {
    match id {
        Some(id) => text.replace(id, "$UUID"),
        None => text.to_owned(),
    }
}

fn assert_uuid_v4(id: &str) {
    let groups: Vec<&str> = id.split('-').collect();
    assert_eq!(
        groups.iter().map(|g| g.len()).collect::<Vec<_>>(),
        [8, 4, 4, 4, 12],
        "{id}"
    );
    assert!(
        id.chars()
            .all(|c| c == '-' || c.is_ascii_digit() || ('a'..='f').contains(&c)),
        "{id}"
    );
    assert!(groups[2].starts_with('4'), "{id}");
    assert!(matches!(&groups[3][..1], "8" | "9" | "a" | "b"), "{id}");
}

#[test]
fn model_bodies_match_the_ts() {
    let fx = fixture();
    let cases = fx["cases"].as_array().unwrap();
    let world = World::new();
    let root: PathBuf = world.root.path().canonicalize().unwrap();
    let cwd = |i: usize| root.join("cases").join(i.to_string());
    let workspaces: Vec<Value> = (0..cases.len())
        .map(|i| {
            std::fs::create_dir_all(cwd(i)).unwrap();
            json!({
                "id": format!("wks_case{i}"),
                "name": format!("case {i}"),
                "rootPath": cwd(i).display().to_string(),
                "icon": {"kind": "letter", "letter": "C", "color": "#d97757"},
                "createdAt": 1767225600000_i64,
                "updatedAt": 1767225600000_i64,
            })
        })
        .collect();
    let state = world.home.join(".claude/.claudius");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(
        state.join("workspaces.json"),
        format!(
            "{}\n",
            serde_json::to_string_pretty(&json!({"version": 1, "workspaces": workspaces})).unwrap()
        ),
    )
    .unwrap();
    let settings = world.home.join(".claude/settings.json");
    let script = fx["script"].to_string();
    let mut env = vec![
        ("FAKE_CLAUDE_SCRIPT", script.as_str()),
        ("FAKE_CLAUDE_CONTROL_LOG", "control.log"),
    ];
    env.extend(NO_GATES);
    let server = Server::spawn(&world, &env);
    let mut known_seen = Vec::new();

    for (i, case) in cases.iter().enumerate() {
        let name = case["name"].as_str().unwrap();
        let dir = cwd(i);
        let log = dir.join("control.log");
        let db = world
            .home
            .join(".claude/projects")
            .join(encode_project_dir(&dir.display().to_string()))
            .join(".claudius.db");
        write_settings(&settings, &case["createSettings"]);
        let mut create = json!({"cwd": dir.display().to_string(), "model": "start-model"});
        if let Some(m) = case["mode"].as_str() {
            create["permissionMode"] = json!(m);
        }
        let (st, body) = http(server.port, "POST", "/api/sessions", &create.to_string());
        assert_eq!(st, 200, "{name}: create {body}");
        let id = serde_json::from_str::<Value>(&body).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let mut sse = Sse::open(&server, &id);
        sse.read(Duration::ZERO, |p| {
            p.iter().any(|d| d.contains(r#""subtype":"init""#))
        });
        settle(|| std::fs::read_to_string(&log).ok());

        let post = |body: &str| {
            request(
                server.port,
                "POST",
                &format!("/api/sessions/{id}/model"),
                Some(body.as_bytes()),
            )
        };
        for prime in case["primes"].as_array().unwrap() {
            let (st, _, reply) = post(prime["body"].as_str().unwrap());
            assert_eq!(
                (st, reply.as_str()),
                (
                    prime["status"].as_u64().unwrap() as u16,
                    prime["reply"].as_str().unwrap()
                ),
                "{name}: prime {prime}"
            );
        }
        write_settings(&settings, &case["settingsBefore"]);
        settle(|| std::fs::read_to_string(&log).ok());
        let before = control_requests(&log).len();
        assert_eq!(
            mode(&server, &id),
            case["modeBefore"],
            "{name}: mode before"
        );
        assert_eq!(db_row(&db, &id), case["dbBefore"], "{name}: row before");
        // Drain the replay and the subscribe snapshot.
        sse.read(Duration::from_millis(300), |_| true);

        let (status, content_type, reply) = post(case["body"].as_str().unwrap());
        let warning_id = serde_json::from_str::<Value>(&reply)
            .ok()
            .and_then(|v| v["unrecognizedModelWarningId"].as_str().map(str::to_owned));
        if let Some(w) = &warning_id {
            assert_uuid_v4(w);
        }
        let want_events: Vec<String> = case["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e.as_str().unwrap().to_owned())
            .collect();
        let events: Vec<String> = sse
            .read(Duration::from_millis(200), |p| {
                p.iter()
                    .filter(|d| EVENT_TYPES.contains(&event_type(d).as_str()))
                    .count()
                    >= want_events.len()
            })
            .iter()
            .filter(|d| EVENT_TYPES.contains(&event_type(d).as_str()))
            .map(|d| norm_uuid(d, warning_id.as_deref()))
            .collect();
        settle(|| std::fs::read_to_string(&log).ok());
        let requests = control_requests(&log)[before..].to_vec();
        drop(sse);
        let resubscribe = {
            let mut again = Sse::open(&server, &id);
            again
                .read(Duration::from_millis(300), |_| true)
                .into_iter()
                .rfind(|d| {
                    serde_json::from_str::<Value>(d)
                        .is_ok_and(|v| v["type"] == "model_changed" && v["source"] == "sdk")
                })
        };

        let got = json!({
            "status": status,
            "contentType": content_type,
            "reply": norm_uuid(&reply, warning_id.as_deref()),
            "requests": requests,
            "events": events,
            "resubscribe": resubscribe,
            "dbAfter": db_row(&db, &id),
            "settingsAfter": std::fs::read_to_string(&settings).ok(),
            "modeAfter": mode(&server, &id),
            "then": case["then"]["mode"].as_str().map(|m| switch_mode(&server, &id, m)),
        });
        let want = json!({
            "status": case["status"],
            "contentType": case["contentType"],
            "reply": case["reply"],
            "requests": case["requests"]
                .as_array()
                .unwrap()
                .iter()
                .map(Value::to_string)
                .collect::<Vec<_>>(),
            "events": want_events,
            "resubscribe": case["resubscribe"],
            "dbAfter": case["dbAfter"],
            "settingsAfter": case["settingsAfter"],
            "modeAfter": case["modeAfter"],
            "then": case["then"],
        });
        match known(name) {
            Some(why) => {
                assert_ne!(got, want, "{name}: KNOWN ({why}) but matches the TS now");
                known_seen.push(name);
            }
            None => {
                for key in want.as_object().unwrap().keys() {
                    assert_eq!(got[key], want[key], "{name}: {key}");
                }
            }
        }
        http(
            server.port,
            "POST",
            &format!("/api/sessions/{id}/dev-reap"),
            "",
        );
    }
    eprintln!("{} cases, KNOWN: {known_seen:?}", cases.len());
    server.stop(Duration::from_secs(15));
}
