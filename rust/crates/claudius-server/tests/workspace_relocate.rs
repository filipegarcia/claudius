//! `GET`/`POST /api/workspaces/:id/move-sessions` (G09) on the real binary,
//! replayed against the `routes` groups `rust/scripts/workspace-relocate-golden.mjs`
//! recorded from `app/api/workspaces/[id]/move-sessions/route.ts`
//! (`claudius-core/tests/fixtures/workspace_relocate_golden.json`). Each
//! group gets a fresh world (temp root, `$ROOT/home` as the state home,
//! umask 022) with the store written verbatim and its setup ops applied,
//! then a server; each request checks status, content type and body, and
//! every watched path it changed (the projects dir, `outside` and the
//! store), as `changes` against the tree after the previous request.
//!
//! * `updatedAt`: the recorder pinned the clock; a stamp the server writes
//!   within a request's window reads as the `now` it recorded (everywhere
//!   it shows up later too).
//! * `threw` (Next's empty 500): status 500 and an empty body.
//! * Live sessions: the recorder put stand-ins with a given status in the
//!   session manager (after upserting their `sessions` rows, as `start()`
//!   does). Here they're real sessions on the fake CLI in the same cwd:
//!   `running` holds a scripted turn open, `needs_input` waits on a tool
//!   permission. Their ids read as the recorded ones, and the three time
//!   columns of their `sessions` rows aren't compared. After each request
//!   `GET /api/sessions` says which are still live; the rest were ended.
#![cfg(unix)]

mod common;
#[path = "../../claudius-core/tests/common_wsrel/mod.rs"]
mod common_wsrel;

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use claudius_core::js_string;
use common::{Server, free_port, wait_until};
use common_wsrel::{STORE, World, changes, perm_enforced, runs_here, str_of};
use serde_json::{Value, json};

/// `claudius` for one world under umask 022, with the fake CLI.
fn spawn(w: &World) -> Server {
    let port = free_port();
    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c")
        .arg("umask 022 && exec \"$0\" \"$@\"")
        .arg(common::server_bin())
        .args(["--port", &port.to_string(), "--no-next", "--claude-bin"])
        .arg(common::fake_bin())
        .current_dir(w.path("project"))
        .env_remove("RUST_LOG")
        .env_remove("CLAUDIUS_DEBUG_SESSIONS")
        .env_remove("NODE_ENV")
        .env_remove("CLAUDIUS_DEV")
        .env_remove("CLAUDIUS_SCHEDULER")
        .env("CLAUDIUS_STATE_HOME", w.path("home"))
        .env("CLAUDE_CONFIG_DIR", w.path("config"))
        .stdout(std::fs::File::create(w.path("server.out")).unwrap())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().unwrap();
    wait_until("health", Duration::from_secs(60), || {
        if let Ok(Some(st)) = child.try_wait() {
            panic!("claudius exited ({st})");
        }
        TcpStream::connect(("127.0.0.1", port)).is_ok()
            && request(port, "GET", "/api/rust/health", None).0 == 200
    });
    Server { child, port }
}

/// One HTTP/1.1 request → (status, content type, body).
fn request(
    port: u16,
    method: &str,
    url: &str,
    body: Option<&[u8]>,
) -> (u16, Option<String>, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let body = body.unwrap_or(b"");
    write!(
        s,
        "{method} {url} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .unwrap();
    s.write_all(body).unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).unwrap();
    let text = String::from_utf8(raw).unwrap();
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    let mut ctype = None;
    for line in head.lines().skip(1) {
        let (k, v) = line.split_once(':').unwrap();
        let k = k.to_ascii_lowercase();
        assert_ne!(k, "transfer-encoding", "chunked answer: {head}");
        if k == "content-type" {
            ctype = Some(v.trim().to_owned());
        }
    }
    (status, ctype, body.to_owned())
}

fn json_request(port: u16, method: &str, url: &str, body: &Value) -> (u16, Value) {
    let body = (!body.is_null()).then(|| body.to_string());
    let (st, _, text) = request(port, method, url, body.as_deref().map(str::as_bytes));
    (st, serde_json::from_str(&text).unwrap_or(Value::Null))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

/// Each `"updatedAt":` / `"updatedAt": ` number in `s`: (start, end).
fn stamps(s: &str) -> Vec<(usize, usize)> {
    let key = "\"updatedAt\":";
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = s[from..].find(key) {
        let mut start = from + i + key.len();
        if s[start..].starts_with(' ') {
            start += 1;
        }
        let end = start + s[start..].bytes().take_while(u8::is_ascii_digit).count();
        if end > start {
            out.push((start, end));
        }
        from = end.max(start);
    }
    out
}

/// What makes this server's output read as the recording: its session
/// ids as the recorded ones, and the `updatedAt` stamps it wrote as the
/// pinned clock's `now` of their request.
#[derive(Default)]
struct Norm {
    ids: Vec<(String, String)>,
    times: HashMap<String, String>,
}

impl Norm {
    /// Learn the stamps in `s` that fall in a request's window.
    fn learn(&mut self, s: &str, window: (u64, u64), now: u64) {
        for (a, b) in stamps(s) {
            let v: u64 = s[a..b].parse().unwrap();
            if (window.0..=window.1).contains(&v) {
                self.times.insert(s[a..b].to_owned(), now.to_string());
            }
        }
    }

    fn text(&self, s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        let mut last = 0;
        for (a, b) in stamps(s) {
            out.push_str(&s[last..a]);
            out.push_str(self.times.get(&s[a..b]).map_or(&s[a..b], String::as_str));
            last = b;
        }
        out.push_str(&s[last..]);
        for (real, recorded) in &self.ids {
            out = out.replace(real, recorded);
        }
        out
    }

    fn deep(&self, v: &Value) -> Value {
        match v {
            Value::String(s) => Value::String(self.text(s)),
            Value::Array(a) => Value::Array(a.iter().map(|x| self.deep(x)).collect()),
            Value::Object(m) => Value::Object(
                m.iter()
                    .map(|(k, x)| (self.text(k), self.deep(x)))
                    .collect(),
            ),
            v => v.clone(),
        }
    }

    fn snapshot(&self, w: &World) -> BTreeMap<String, Value> {
        w.snapshot(&[STORE])
            .into_iter()
            .map(|(k, v)| (k, self.deep(&v)))
            .collect()
    }
}

/// `changes` with the time columns of the live sessions' `sessions` rows
/// masked: theirs were written at the recorder's clock, ours at the real one.
fn mask_live_rows(changes: &Value, live_ids: &[&str]) -> Value {
    let mut changes = changes.clone();
    for ch in changes.as_array_mut().unwrap() {
        let entry = &mut ch[1];
        if entry["kind"] != "db" {
            continue;
        }
        let Some(tables) = entry["db"]["tables"].as_array_mut() else {
            continue;
        };
        for t in tables.iter_mut().filter(|t| t["name"] == "sessions") {
            let cols: Vec<String> = t["cols"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| str_of(c).to_owned())
                .collect();
            let at = |name: &str| cols.iter().position(|c| c == name).map(|i| 2 * i + 1);
            let id = at("id").unwrap();
            for row in t["rows"].as_array_mut().unwrap() {
                if !row[id].as_str().is_some_and(|v| live_ids.contains(&v)) {
                    continue;
                }
                for c in ["created_at", "updated_at", "last_seen_at"] {
                    if let Some(i) = at(c) {
                        row[i] = json!("<time>");
                    }
                }
            }
        }
    }
    changes
}

/// Start the group's live sessions on the fake CLI and bring each to its
/// status: `(key, real id, recorded id)`.
fn start_sessions(w: &World, port: u16, sessions: &[Value]) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for s in sessions {
        let (st, body) = json_request(
            port,
            "POST",
            "/api/sessions",
            &json!({"cwd": w.abs(str_of(&s["cwd"])), "permissionMode": "default"}),
        );
        assert_eq!(st, 200, "{body}");
        let id = str_of(&body["id"]).to_owned();
        let text = match str_of(&s["status"]) {
            "idle" => None,
            // A turn that never ends.
            "running" => Some(r#"script:{"steps":[],"result":false}"#),
            // A tool call waiting on its permission.
            "needs_input" => Some("tool:ls"),
            other => panic!("unknown status {other}"),
        };
        if let Some(text) = text {
            let (st, body) = json_request(
                port,
                "POST",
                &format!("/api/sessions/{id}/input"),
                &json!({ "text": text }),
            );
            assert_eq!(st, 200, "{body}");
        }
        out.push((
            str_of(&s["key"]).to_owned(),
            id,
            str_of(&s["id"]).to_owned(),
        ));
    }
    let want: HashMap<&str, &str> = out
        .iter()
        .zip(sessions)
        .map(|((_, id, _), s)| (id.as_str(), str_of(&s["status"])))
        .collect();
    wait_until(
        "the live sessions' statuses",
        Duration::from_secs(60),
        || {
            let (_, list) = json_request(port, "GET", "/api/sessions", &Value::Null);
            list.as_array().is_some_and(|l| {
                want.iter()
                    .all(|(id, status)| l.iter().any(|s| s["id"] == *id && s["status"] == *status))
            })
        },
    );
    out
}

/// The live sessions' keys still in the manager, in order.
fn live_keys(port: u16, sessions: &[(String, String, String)]) -> Vec<String> {
    let (st, list) = json_request(port, "GET", "/api/sessions", &Value::Null);
    assert_eq!(st, 200);
    let list = list.as_array().unwrap();
    sessions
        .iter()
        .filter(|(_, id, _)| list.iter().any(|s| s["id"] == *id))
        .map(|(k, _, _)| k.clone())
        .collect()
}

fn run_group(g: &Value) -> usize {
    let name = str_of(&g["name"]);
    let w = World::new();
    let mut dirs: Vec<&str> = g["dirs"].as_array().unwrap().iter().map(str_of).collect();
    dirs.push("project");
    w.build(&dirs);
    std::fs::write(w.path(STORE), w.abs(str_of(&g["store"]))).unwrap();
    for op in g["setup"].as_array().unwrap() {
        w.apply(op);
    }
    let server = spawn(&w);
    let port = server.port;
    let recorded: Vec<Value> = g["sessions"].as_array().cloned().unwrap_or_default();
    let sessions = start_sessions(&w, port, &recorded);
    let mut norm = Norm {
        ids: sessions
            .iter()
            .map(|(_, real, rec)| (real.clone(), rec.clone()))
            .collect(),
        ..Norm::default()
    };
    let live_ids: Vec<&str> = sessions.iter().map(|(_, _, rec)| rec.as_str()).collect();

    let mut prev = norm.snapshot(&w);
    let mut last = 0;
    let mut requests = 0;
    for (i, st) in g["steps"].as_array().unwrap().iter().enumerate() {
        if let Some(ops) = st["setup"].as_array() {
            for op in ops {
                w.apply(op);
            }
            continue;
        }
        let req = &st["request"];
        let (method, id) = (str_of(&req["method"]), str_of(&req["id"]));
        let body: Option<Vec<u8>> = match (req.get("bodyBytes"), req.get("body")) {
            (Some(b), _) => Some(
                b.as_array()
                    .unwrap()
                    .iter()
                    .map(|n| n.as_u64().unwrap() as u8)
                    .collect(),
            ),
            (None, Some(b)) => Some(w.abs(str_of(b)).into_bytes()),
            (None, None) => None,
        };
        let url = format!(
            "/api/workspaces/{}/move-sessions",
            js_string::encode_uri_component(id).unwrap()
        );
        // A fresh millisecond per request, so each stamp maps to one `now`.
        while now_ms() <= last {
            std::thread::sleep(Duration::from_millis(1));
        }
        let memories = w.memories();
        let t0 = now_ms();
        let (status, ctype, text) = request(port, method, &url, body.as_deref());
        let t1 = now_ms();
        last = t1;
        let now = st["now"].as_u64().unwrap();
        norm.learn(&text, (t0, t1), now);
        if let Ok(store) = std::fs::read_to_string(w.path(STORE)) {
            norm.learn(&store, (t0, t1), now);
        }
        let what = format!("{name} #{i} {method} {id} {:?}", req.get("body"));
        let want = &st["got"];
        if want.get("threw").is_some() {
            assert_eq!(
                (status, text.as_str()),
                (500, ""),
                "{what}: want Next's empty 500 ({})",
                want["threw"]
            );
        } else {
            assert_eq!(
                (status, ctype.as_deref()),
                (
                    want["status"].as_u64().unwrap() as u16,
                    want["type"].as_str()
                ),
                "{what}: status / type ({text})"
            );
            let mut body = str_of(&want["body"]).to_owned();
            // A known difference: `old/` is `old`, whose chats it has too
            // (GF803).
            if (name, i) == ("validation and the main move", 3) {
                body = body.replace("\"count\":0", "\"count\":2");
            }
            assert_eq!(norm.text(&w.rel(&text)), body, "{what}: body");
        }
        w.memory_as_recorded(&memories);
        let cur = norm.snapshot(&w);
        let ch = mask_live_rows(&changes(&prev, &cur), &live_ids);
        let want_ch = mask_live_rows(&st["changes"], &live_ids);
        // A known difference: a move to `link`, which leads to `new`, leaves
        // the transcripts in `new`'s folder, where the SDK looks, and the
        // next move takes them from there (GF953).
        if name == "validation and the main move" && (i == 45 || i == 47) {
            assert_ne!(ch, want_ch, "{what}: no difference any more");
            prev = cur;
            requests += 1;
            continue;
        }
        assert_eq!(
            ch,
            want_ch,
            "{what}: changes differ\n got: {}\nwant: {}",
            serde_json::to_string_pretty(&ch).unwrap(),
            serde_json::to_string_pretty(&want_ch).unwrap()
        );
        prev = cur;
        if !sessions.is_empty() {
            let live = live_keys(port, &sessions);
            let ended: Vec<String> = sessions
                .iter()
                .map(|(k, _, _)| k.clone())
                .filter(|k| !live.contains(k))
                .collect();
            assert_eq!(json!(live), st["live"], "{what}: live sessions");
            assert_eq!(json!(ended), st["ended"], "{what}: ended sessions");
            // Asking doesn't touch the tree.
            assert_eq!(
                norm.snapshot(&w),
                prev,
                "{what}: GET /api/sessions changed files"
            );
        }
        requests += 1;
    }
    // The server goes before the world.
    drop(server);
    requests
}

#[test]
fn routes_match_the_ts() {
    let perm = perm_enforced();
    let fx = common_wsrel::fixture();
    let (mut groups, mut requests) = (0, 0);
    for g in fx["routes"].as_array().unwrap() {
        if !runs_here(g, perm) {
            continue;
        }
        requests += run_group(g);
        groups += 1;
    }
    assert!(
        groups >= 8 && requests >= 90,
        "only {groups} groups ({requests} requests) ran"
    );
    eprintln!("{groups} groups, {requests} requests replayed");
}

#[test]
fn move_sessions_http_skips_similar_path_sibling() {
    let w = World::new();
    w.build(&["project", "r/my-app", "r/my_app", "r/moved"]);
    let my_app = w.abs("$ROOT/r/my-app");
    let my_underscore_app = w.abs("$ROOT/r/my_app");
    let moved = w.abs("$ROOT/r/moved");

    let store = json!({
        "version": 1,
        "workspaces": [{
            "id": "wks_sim",
            "name": "MyApp",
            "rootPath": my_app,
            "icon": {"kind": "letter", "letter": "M", "color": "#d97757"},
            "createdAt": 1,
            "updatedAt": 1,
            "lastOpenedAt": 1
        }]
    });
    std::fs::write(w.path(STORE), store.to_string()).unwrap();

    let encoded = claudius_core::paths::encode_project_dir(&my_app);
    assert_eq!(
        encoded,
        claudius_core::paths::encode_project_dir(&my_underscore_app)
    );
    let proj_dir = w.path(&format!("home/.claude/projects/{encoded}"));
    std::fs::create_dir_all(&proj_dir).unwrap();

    let mine = "11111111-1111-4111-8111-111111111111";
    let theirs = "22222222-2222-4222-8222-222222222222";
    let mine_line = json!({"type": "user", "cwd": my_app, "sessionId": mine}).to_string();
    let theirs_line =
        json!({"type": "user", "cwd": my_underscore_app, "sessionId": theirs}).to_string();
    std::fs::write(
        proj_dir.join(format!("{mine}.jsonl")),
        format!("{mine_line}\n"),
    )
    .unwrap();
    std::fs::write(
        proj_dir.join(format!("{theirs}.jsonl")),
        format!("{theirs_line}\n"),
    )
    .unwrap();

    let server = spawn(&w);
    let port = server.port;

    // Preview counts only my-app's session, not my_app's.
    let (st, preview) = json_request(
        port,
        "GET",
        "/api/workspaces/wks_sim/move-sessions",
        &Value::Null,
    );
    assert_eq!(st, 200, "{preview}");
    assert_eq!(preview["count"], 1);

    // No-op move (to == rootPath) includes skipped: 0.
    let (st, noop) = json_request(
        port,
        "POST",
        "/api/workspaces/wks_sim/move-sessions",
        &json!({"to": my_app}),
    );
    assert_eq!(st, 200, "{noop}");
    assert_eq!(noop["moved"], 0);
    assert_eq!(noop["skipped"], 0);
    assert_eq!(noop["failed"], json!([]));

    // Actual move reports moved: 1, skipped: 1 and leaves sibling's transcript untouched.
    let (st, res) = json_request(
        port,
        "POST",
        "/api/workspaces/wks_sim/move-sessions",
        &json!({"to": moved}),
    );
    assert_eq!(st, 200, "{res}");
    assert_eq!(res["moved"], 1);
    assert_eq!(res["skipped"], 1);
    assert_eq!(res["failed"], json!([]));
    assert_eq!(res["workspace"]["rootPath"], moved);

    assert!(!proj_dir.join(format!("{mine}.jsonl")).exists());
    assert_eq!(
        std::fs::read_to_string(proj_dir.join(format!("{theirs}.jsonl"))).unwrap(),
        format!("{theirs_line}\n")
    );
    let dst_dir = w.path(&format!(
        "home/.claude/projects/{}",
        claudius_core::paths::encode_project_dir(&moved)
    ));
    assert!(dst_dir.join(format!("{mine}.jsonl")).exists());
    assert!(!dst_dir.join(format!("{theirs}.jsonl")).exists());

    drop(server);
}

/// A workspace at `root` in the store, and a chat of it.
fn one_chat(w: &World, root: &str, cwd: &str, id: &str) -> std::path::PathBuf {
    let store = json!({"version": 1, "workspaces": [{
        "id": "wks_one", "name": "One", "rootPath": root,
        "icon": {"kind": "letter", "letter": "O", "color": "#d97757"},
        "createdAt": 1, "updatedAt": 1, "lastOpenedAt": 1
    }]});
    std::fs::write(w.path(STORE), store.to_string()).unwrap();
    let name = claudius_core::paths::sdk_project_dir_name(cwd);
    let dir = w.path(&format!("config/projects/{name}"));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("{id}.jsonl"));
    let line = json!({"type": "user", "cwd": cwd, "sessionId": id, "uuid": "u",
        "message": {"role": "user", "content": "hello"}});
    std::fs::write(&file, format!("{line}\n")).unwrap();
    file
}

/// Another program, for whose life a session lock holds.
struct Other(std::process::Child);

impl Other {
    fn holding(w: &World, id: &str) -> Other {
        let child = Command::new("sleep").arg("600").spawn().unwrap();
        let pid = i64::from(child.id());
        let lock = json!({
            "pid": pid,
            "pidStartedAt": claudius_core::session_locks::pid_start_time(pid),
            "host": claudius_core::settings_export::hostname(),
            "takenAt": now_ms(),
        });
        let dir = w.path("home/.claude/.claudius/session-locks");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{id}.json")), lock.to_string()).unwrap();
        Other(child)
    }
}

impl Drop for Other {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

const CHAT: &str = "77777777-7777-4777-8777-777777777777";
const MOVE: &str = "/api/workspaces/wks_one/move-sessions";

/// GF422, GF423, GF440: nothing is taken from under another Claudius's chat;
/// the lock it leaves when it is gone stops nobody.
#[test]
fn what_another_claudius_uses_stays() {
    let w = World::new();
    w.build(&["project", "r/one", "r/two"]);
    let (one, two) = (w.abs("$ROOT/r/one"), w.abs("$ROOT/r/two"));
    let file = one_chat(&w, &one, &one, CHAT);
    let before = std::fs::read(&file).unwrap();
    let server = spawn(&w);
    let port = server.port;
    let (st, accounts) = json_request(
        port,
        "POST",
        "/api/accounts",
        &json!({"label": "A", "kind": "api-key", "secret": "FAKE-key"}),
    );
    assert_eq!(st, 200, "{accounts}");
    let account = str_of(&accounts["profileId"]).to_owned();
    let db = w.db_file(&one);
    // The account the chat runs on, as its app records it.
    let c = {
        let (st, _) = json_request(
            port,
            "PUT",
            &format!("/api/sessions/{CHAT}/prompt-draft"),
            &json!({"text": "draft", "images": []}),
        );
        assert_eq!(st, 200);
        rusqlite::Connection::open(&db).unwrap()
    };
    c.execute(
        "INSERT INTO sessions(id, cwd, state, created_at, updated_at, last_seen_at)
         VALUES (?1, ?2, ?3, 1, 1, 1) ON CONFLICT(id) DO UPDATE SET state = ?3",
        [
            CHAT,
            &one,
            &json!({"accountProfileId": account}).to_string(),
        ],
    )
    .unwrap();
    drop(c);

    let other = Other::holding(&w, CHAT);
    let delete = format!("/api/sessions/file/{CHAT}");
    let account = format!("/api/accounts?id={account}");
    let asks = [
        ("POST", MOVE, json!({"to": two})),
        ("DELETE", delete.as_str(), Value::Null),
        ("DELETE", account.as_str(), Value::Null),
    ];
    for (method, url, body) in &asks {
        let (st, res) = json_request(port, method, url, body);
        assert_eq!(st, 409, "{method} {url}: {res}");
        assert!(str_of(&res["error"]).contains("another Claudius"), "{res}");
        assert_eq!(std::fs::read(&file).unwrap(), before);
    }
    let (_, res) = json_request(port, "GET", "/api/accounts", &Value::Null);
    assert_eq!(res["profiles"].as_array().unwrap().len(), 1);

    drop(other);
    for (method, url, body) in asks.iter().rev() {
        // The chat is moved after all, then deleted where it went.
        if *method == "POST" {
            break;
        }
        let (st, res) = json_request(port, method, url, body);
        assert_eq!(st, 200, "{method} {url}: {res}");
    }
    assert!(!file.exists());
    let file = one_chat(&w, &one, &one, CHAT);
    let (st, res) = json_request(port, "POST", MOVE, &json!({"to": two}));
    assert_eq!((st, &res["moved"]), (200, &json!(1)), "{res}");
    assert!(!file.exists());
}

/// GF1023: chats that can't be counted aren't none.
#[test]
fn a_count_that_fails_is_no_zero() {
    use std::os::unix::fs::PermissionsExt;
    if !perm_enforced() {
        return;
    }
    let w = World::new();
    w.build(&["project", "r/one"]);
    let one = w.abs("$ROOT/r/one");
    let file = one_chat(&w, &one, &one, CHAT);
    let dir = file.parent().unwrap();
    let server = spawn(&w);
    let count = || json_request(server.port, "GET", MOVE, &Value::Null).1["count"].clone();
    assert_eq!(count(), 1);
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o000)).unwrap();
    let hidden = count();
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(hidden, Value::Null);
}

/// GF803: a workspace opened through a link has the chats that record its
/// real path, in History, with the draft and title of its own database.
#[test]
fn a_workspace_opened_through_a_link_keeps_its_chats() {
    let w = World::new();
    w.build(&["project", "r/real"]);
    let (real, link) = (w.abs("$ROOT/r/real"), w.abs("$ROOT/r/link"));
    std::os::unix::fs::symlink(&real, &link).unwrap();
    one_chat(&w, &link, &real, CHAT);
    let server = spawn(&w);
    let port = server.port;
    let draft = format!("/api/sessions/{CHAT}/prompt-draft");
    let put = json!({"text": "draft", "images": []});
    assert_eq!(json_request(port, "PUT", &draft, &put).0, 200);
    assert!(w.db_file(&link).exists());

    let url = format!("/api/sessions/all?dir={link}");
    let (_, all) = json_request(port, "GET", &url, &Value::Null);
    assert_eq!(all["sessions"][0]["cwd"], link, "{all}");
    let (st, opened) = json_request(port, "POST", "/api/sessions", &json!({"resume": CHAT}));
    assert_eq!((st, &opened["cwd"]), (200, &json!(link)), "{opened}");
    let (_, live) = json_request(port, "GET", "/api/sessions", &Value::Null);
    assert_eq!(live[0]["cwd"], link);
    let (_, kept) = json_request(port, "GET", &draft, &Value::Null);
    assert_eq!(kept["text"], "draft");
}

/// GF511: a worktree fork of the workspace is one of its chats: at work it
/// blocks the move, idle it is ended first. Its worktree works afterwards.
#[test]
fn a_worktree_fork_is_not_moved_while_it_works() {
    let w = World::new();
    w.build(&["project", "r/one"]);
    let (one, two) = (w.abs("$ROOT/r/one"), w.abs("$ROOT/r/two"));
    let git = |dir: &str, args: &[&str]| {
        let mut cmd = Command::new("git");
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("GIT_") {
                cmd.env_remove(k);
            }
        }
        let who = ["-c", "user.name=a", "-c", "user.email=a@b", "-C", dir];
        cmd.env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .args(who)
            .args(args)
            .stderr(Stdio::null())
            .stdout(Stdio::null());
        cmd.status().unwrap().success()
    };
    assert!(git(&one, &["init", "-q"]));
    assert!(git(&one, &["commit", "-q", "--allow-empty", "-m", "x"]));
    let forks = "home/.claude/.claudius/fork-worktrees";
    std::fs::create_dir_all(w.path(forks)).unwrap();
    let out = w.path(forks).join("fork-7").display().to_string();
    let inside = format!("{one}/in");
    assert!(git(&one, &["worktree", "add", "-q", &out, "-b", "o"]));
    assert!(git(&one, &["worktree", "add", "-q", &inside, "-b", "i"]));
    let index = json!({"version": 1, "forks": {(CHAT): {
        "cwd": out, "branch": "o", "sourceCwd": one}}});
    std::fs::write(w.path(forks).join("index.json"), index.to_string()).unwrap();
    let file = one_chat(&w, &one, &one, CHAT);
    let server = spawn(&w);
    let port = server.port;
    let body = json!({"resume": CHAT, "cwd": out});
    let (st, opened) = json_request(port, "POST", "/api/sessions", &body);
    assert_eq!((st, &opened["cwd"]), (200, &json!(out)), "{opened}");
    let input = format!("/api/sessions/{CHAT}/input");
    let go = w.path("go");
    let turn = json!([{"$wait_file": go}, {"$text": "done"}]);
    let text = format!("script:{turn}");
    let (st, _) = json_request(port, "POST", &input, &json!({"text": text}));
    assert_eq!(st, 200);

    std::fs::rename(&one, &two).unwrap();
    assert!(!git(&out, &["status"]));
    wait_until("a turn", Duration::from_secs(20), || {
        json_request(port, "GET", MOVE, &Value::Null).1["busy"] == 1
    });
    let (st, res) = json_request(port, "POST", MOVE, &json!({"to": two}));
    assert_eq!(st, 409, "{res}");
    assert!(file.exists());

    std::fs::write(&go, "").unwrap();
    wait_until("idle", Duration::from_secs(20), || {
        json_request(port, "GET", MOVE, &Value::Null).1["busy"] == 0
    });
    let (st, res) = json_request(port, "POST", MOVE, &json!({"to": two}));
    assert_eq!((st, &res["moved"]), (200, &json!(1)), "{res}");
    assert_eq!(res["dataError"], Value::Null, "{res}");
    let (_, live) = json_request(port, "GET", "/api/sessions", &Value::Null);
    assert_eq!(live, json!([]), "ended first");
    assert!(git(&out, &["status"]) && git(&format!("{two}/in"), &["status"]));
}

/// GF510: a chat in a git worktree names the workspace it belongs to, and the
/// workspace's search finds it. GF708: a chat without a transcript says so,
/// and whether its unsent text is there; one the list only cut off doesn't.
#[test]
fn a_worktree_chat_and_one_without_a_transcript_are_told_apart() {
    const LOST: &str = "88888888-8888-4888-8888-888888888888";
    const CUT: &str = "99999999-9999-4999-8999-999999999999";
    let w = World::new();
    w.build(&["project", "r/one"]);
    let (one, tree) = (w.abs("$ROOT/r/one"), w.abs("$ROOT/r/tree"));
    let git = |args: &[&str]| {
        let mut cmd = Command::new("git");
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("GIT_") {
                cmd.env_remove(k);
            }
        }
        cmd.env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .args(["-c", "user.name=a", "-c", "user.email=a@b", "-C", &one])
            .args(args);
        assert!(cmd.status().unwrap().success());
    };
    git(&["init", "-q"]);
    git(&["commit", "-q", "--allow-empty", "-m", "x"]);
    git(&["worktree", "add", "-q", &tree, "-b", "t"]);
    let file = one_chat(&w, &one, &tree, CHAT);
    let cut = file.with_file_name(format!("{CUT}.jsonl"));
    std::fs::copy(&file, &cut).unwrap();
    let old = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
    let opened = std::fs::File::options().write(true).open(&cut).unwrap();
    opened.set_modified(old).unwrap();

    let server = spawn(&w);
    let port = server.port;
    let strip = "/api/sessions/open-tabs?workspaceId=wks_one";
    let (st, res) = json_request(port, "PUT", strip, &json!({"tabs": [CHAT]}));
    assert_eq!(st, 200, "{res}");
    let db = rusqlite::Connection::open(w.db_file(&one)).unwrap();
    for (id, cwd, at) in [(LOST, &one, 8e15), (CUT, &one, 9e15)] {
        db.execute(
            "INSERT INTO sessions(id, cwd, title, created_at, updated_at, last_seen_at)
             VALUES (?1, ?2, 'named', ?3, ?3, ?3)",
            rusqlite::params![id, cwd, at],
        )
        .unwrap();
    }
    db.execute(
        "INSERT INTO prompt_drafts(session_id, text, images, updated_at)
         VALUES (?1, 'not sent', '[]', 1)",
        [LOST],
    )
    .unwrap();
    drop(db);

    let list = |limit: u32| {
        let url = format!("/api/sessions/all?dir={one}&limit={limit}");
        let (_, all) = json_request(port, "GET", &url, &Value::Null);
        move |id: &str| {
            let rows = all["sessions"].as_array().unwrap();
            rows.iter().find(|r| r["sessionId"] == id).cloned()
        }
    };
    let all = list(50);
    let chat = all(CHAT).unwrap();
    let of = |row: &Value| (row["workspaceRoot"].clone(), row["worktree"].clone());
    assert_eq!(chat["cwd"], tree);
    assert_eq!(of(&chat), (json!(one), json!("tree")));
    let lost = all(LOST).unwrap();
    assert_eq!(of(&lost), (Value::Null, Value::Null));
    assert_eq!(lost["transcriptMissing"], true, "{lost}");
    assert_eq!(lost["hasDraft"], true);
    // The SDK lists one transcript here, the newest, and the DB this chat.
    let row = list(1)(CUT).unwrap();
    assert_eq!(row["transcriptMissing"], Value::Null, "{row}");

    let (st, res) = json_request(port, "POST", "/api/sessions", &json!({"resume": CHAT}));
    assert_eq!((st, &res["cwd"]), (200, &json!(tree)), "{res}");
    let (_, live) = json_request(port, "GET", "/api/sessions", &Value::Null);
    assert_eq!(of(&live[0]), (json!(one), json!("tree")), "{live}");
    // GF517: the workspace's own list has it too.
    let own = "/api/sessions?workspaceId=wks_one";
    let (_, live) = json_request(port, "GET", own, &Value::Null);
    assert_eq!(live[0]["id"], CHAT, "{live}");

    let text = std::fs::read_to_string(&file).unwrap();
    let first: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    let said = str_of(&first["message"]["content"]).to_owned();
    let url = format!("/api/sessions/search?q={said}&dir={one}");
    let (_, found) = json_request(port, "GET", &url, &Value::Null);
    let found = found["matches"].as_array().unwrap();
    assert!(found.iter().any(|m| m["sessionId"] == CHAT), "{found:?}");
}
