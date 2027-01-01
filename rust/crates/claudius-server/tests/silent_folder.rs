//! One workspace folder that doesn't answer, on the real binary with two
//! async workers: requests that name another folder, chats and jobs there
//! are answered, and a check, a start or a command in that folder ends with
//! the text it has for an unreadable one (GF887, GF893, GF936, GF937).
//!
//! The folder is held by `claudius_agent::folder::test_hang`, which only
//! debug builds have, so no network share is needed. Every wait here has a
//! deadline far past what a working server takes, and none asserts that
//! something is fast: the old behaviour was to wait for ever.
#![cfg(all(unix, debug_assertions))]

mod common;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use common::{Payload, Response, Server, World, request_bytes};
use serde_json::{Value, json};

const DEADLINE: Duration = Duration::from_secs(60);

/// The folders held, and how long the server waits for one of them. Gone
/// with the test, so nothing stays stuck.
struct Hang(PathBuf);

impl Hang {
    fn hold(&self, folders: &[&Path], limit: Duration) {
        self.write(folders, format!("limit_ms={}\n", limit.as_millis()));
    }

    /// With the server's own limits.
    fn hold_as_it_is(&self, folders: &[&Path]) {
        self.write(folders, String::new());
    }

    fn write(&self, folders: &[&Path], mut text: String) {
        for f in folders {
            text += &format!("{}\n", f.display());
        }
        let new = self.0.with_extension("new");
        std::fs::write(&new, text).unwrap();
        std::fs::rename(new, &self.0).unwrap();
    }

    fn release(&self) {
        let _ = std::fs::remove_file(&self.0);
    }

    /// How many calls have had to wait for `folder` so far.
    fn asked(&self, folder: &Path) -> usize {
        let log = PathBuf::from(format!("{}.asked", self.0.display()));
        std::fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .filter(|l| Path::new(l) == folder)
            .count()
    }
}

impl Drop for Hang {
    fn drop(&mut self) {
        self.release();
    }
}

/// Never past the test's end.
const HELD: Duration = Duration::from_secs(3600);
/// A silent folder's limit where the answer is wanted.
const SHORT: Duration = Duration::from_millis(200);

struct Fixture {
    // Dropped first: the calls go on, then the server is stopped.
    hang: Hang,
    server: Server,
    world: World,
    silent: PathBuf,
    fine: PathBuf,
}

fn fixture(scheduler: bool) -> Fixture {
    let world = World::new();
    let base = world.root.path().canonicalize().unwrap();
    let (silent, fine) = (base.join("silent"), base.join("fine"));
    let mut list = Vec::new();
    for (id, dir) in [("wks_silent", &silent), ("wks_fine", &fine)] {
        std::fs::create_dir_all(dir).unwrap();
        list.push(json!({"id": id, "name": id, "rootPath": dir, "createdAt": 1, "updatedAt": 1}));
    }
    let state = world.home.join(".claude/.claudius");
    std::fs::create_dir_all(&state).unwrap();
    let text = json!({"version": 1, "workspaces": list}).to_string();
    std::fs::write(state.join("workspaces.json"), text).unwrap();
    let jobs = world.home.join(".claude/claudius/schedule");
    std::fs::create_dir_all(&jobs).unwrap();
    let job = json!({"jobs": [{"id": "job", "name": "job", "cron": "0 0 29 2 *", "prompt": "p",
        "cwd": silent, "enabled": false, "createdAt": 1, "updatedAt": 1}]});
    std::fs::write(jobs.join("jobs.json"), job.to_string()).unwrap();
    let hang = Hang(base.join("hang"));
    let env = [
        ("CLAUDIUS_TEST_HANG", hang.0.to_str().unwrap()),
        ("TOKIO_WORKER_THREADS", "2"),
        ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ];
    let server = if scheduler {
        Server::spawn_with_scheduler(&world, &env)
    } else {
        Server::spawn(&world, &env)
    };
    Fixture {
        hang,
        server,
        world,
        silent,
        fine,
    }
}

/// A request, or `None` when it isn't answered within `wait`.
fn within(port: u16, wait: Duration, method: &str, path: &str, body: &Value) -> Option<Response> {
    let end = Instant::now() + wait;
    let bytes = body.to_string();
    let payload = if body.is_null() {
        Payload::None
    } else {
        Payload::Json(bytes.as_bytes())
    };
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.write_all(&request_bytes(method, path, payload)).unwrap();
    s.set_read_timeout(Some(Duration::from_millis(200)))
        .unwrap();
    let (mut raw, mut buf) = (Vec::new(), [0u8; 8192]);
    while Instant::now() < end {
        match s.read(&mut buf) {
            Ok(0) => return Some(Response::parse(raw)),
            Ok(n) => raw.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => {
                return Some(Response::parse(raw));
            }
            Err(_) => {}
        }
    }
    None
}

impl Fixture {
    #[track_caller]
    fn answer(&self, method: &str, path: &str, body: Value) -> (u16, String) {
        let r = within(self.server.port, DEADLINE, method, path, &body);
        let r = r.unwrap_or_else(|| panic!("no answer to {method} {path} {body}"));
        (r.status, r.text())
    }

    /// [`Fixture::answer`]'s request on its own thread, for `wait`.
    fn start(&self, method: &str, path: &str, body: Value, wait: Duration) -> Asked {
        let (port, method, path) = (self.server.port, method.to_owned(), path.to_owned());
        std::thread::spawn(move || {
            within(port, wait, &method, &path, &body).map(|r| (r.status, r.text()))
        })
    }

    /// A new chat in `cwd`: its id.
    #[track_caller]
    fn chat(&self, cwd: &Path) -> String {
        let (status, body) = self.answer("POST", "/api/sessions", json!({"cwd": cwd}));
        assert_eq!(status, 200, "{body}");
        let v: Value = serde_json::from_str(&body).unwrap();
        v["id"].as_str().unwrap().to_owned()
    }

    /// The chat's stream until `needle` shows up on it.
    #[track_caller]
    fn sees(&self, id: &str, needle: &str) {
        let mut s = TcpStream::connect(("127.0.0.1", self.server.port)).unwrap();
        let get = format!("GET /api/sessions/{id}/stream HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        s.write_all(get.as_bytes()).unwrap();
        common::read_until(&mut s, needle, DEADLINE);
    }

    /// A chat in the folder that answers takes a message and gets its reply.
    #[track_caller]
    fn the_others_work(&self) {
        let id = self.chat(&self.fine);
        let (status, body) = self.answer(
            "POST",
            &format!("/api/sessions/{id}/input"),
            json!({"text": "hello"}),
        );
        assert_eq!(status, 200, "{body}");
        self.sees(&id, "\"subtype\":\"success\"");
    }
}

type Asked = JoinHandle<Option<(u16, String)>>;

fn q(p: &Path) -> String {
    p.to_str().unwrap().replace('/', "%2F")
}

/// GF887: requests that name a registered folder as it is stored ask no
/// folder, and a stream goes on.
#[test]
fn requests_for_other_folders_are_answered() {
    let f = fixture(false);
    let id = f.server.create_session(&f.world);
    let mut stream = f.server.open_stream(&id);
    f.hang.hold(&[&f.silent], HELD);
    // Past any list of folders made before (kept for 5 s).
    std::thread::sleep(Duration::from_millis(5_200));
    let path = format!("/api/settings?cwd={}", q(&f.fine));
    let asked: Vec<Asked> = (0..20)
        .map(|_| f.start("GET", &path, Value::Null, DEADLINE))
        .collect();
    let answered = asked
        .into_iter()
        .map(|a| a.join().unwrap())
        .filter(|a| a.as_ref().is_some_and(|(status, _)| *status == 200))
        .count();
    assert_eq!(answered, 20);
    common::read_until(&mut stream, ": ping", DEADLINE);
    assert_eq!(f.answer("GET", "/api/settings", Value::Null).0, 200);
    // None of it asked the silent folder. Any other path does, which also
    // shows that the folder was held.
    assert_eq!(f.hang.asked(&f.silent), 0);
    let stranger = format!("/api/settings?cwd={}", q(&f.world.root.path().join("no")));
    let other = f.start("GET", &stranger, Value::Null, DEADLINE);
    let end = Instant::now() + DEADLINE;
    while f.hang.asked(&f.silent) == 0 {
        assert!(Instant::now() < end, "the silent folder was never asked");
        std::thread::sleep(Duration::from_millis(20));
    }
    f.hang.release();
    assert_eq!(other.join().unwrap().expect("an answer").0, 400);
}

/// The paths that do need the folders asked: a worktree, the real path of a
/// folder registered through a link, and one that isn't registered. With the
/// server's own limit they are answered while the folder stays silent, and
/// so are other requests.
#[test]
fn other_spellings_are_answered_while_a_folder_is_silent() {
    let f = fixture(false);
    let base = f.world.root.path().canonicalize().unwrap();
    let real = base.join("real");
    std::fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&real, base.join("link")).unwrap();
    let link = json!({"name": "link", "rootPath": base.join("link")});
    assert_eq!(f.answer("POST", "/api/workspaces", link).0, 201);
    let worktree = with_worktree(&f.fine, &base.join("fine-wt"));
    let cases = [(worktree, 200), (real, 200), (base.join("stranger"), 400)];

    f.hang.hold_as_it_is(&[&f.silent]);
    // Each kind alone first, then all together.
    for (dir, status) in &cases {
        let path = format!("/api/settings?cwd={}", q(dir));
        assert_eq!(f.answer("GET", &path, Value::Null).0, *status, "{dir:?}");
    }
    let mut asked = Vec::new();
    for _ in 0..4 {
        for (dir, status) in &cases {
            let path = format!("/api/settings?cwd={}", q(dir));
            asked.push((f.start("GET", &path, Value::Null, DEADLINE), *status));
        }
        let path = format!("/api/settings?cwd={}", q(&f.fine));
        asked.push((f.start("GET", &path, Value::Null, DEADLINE), 200));
    }
    for (a, status) in asked {
        assert_eq!(a.join().unwrap().expect("an answer").0, status);
    }
    assert_eq!(f.hang.asked(&f.silent), 1);
    f.the_others_work();
}

/// Several of them at once are answered, and so is a chat elsewhere.
#[test]
fn several_other_spellings_at_once_are_answered() {
    let f = fixture(false);
    f.hang.hold_as_it_is(&[&f.silent]);
    let stranger = format!("/api/settings?cwd={}", q(&f.fine.join("no")));
    let burst: Vec<Asked> = (0..12)
        .map(|_| f.start("GET", &stranger, Value::Null, DEADLINE))
        .collect();
    f.the_others_work();
    for a in burst {
        assert_eq!(a.join().unwrap().expect("an answer").0, 400);
    }
}

/// GF1117: a folder is looked up apart from the requests that need none.
#[test]
fn a_lookup_holds_up_no_other_request() {
    let f = fixture(false);
    f.hang.hold(&[&f.silent], HELD);
    let other = f.fine.parent().unwrap().join("other");
    std::fs::create_dir_all(&other).unwrap();
    let get = |route: &str| {
        let path = format!("/api/{route}?cwd={}", q(&other));
        f.start("GET", &path, Value::Null, DEADLINE)
    };
    let mut asked: Vec<Asked> = [
        "settings",
        "settings/full",
        "settings/permissions",
        "agents",
        "plugins",
        "mcp",
        "worktrees",
    ]
    .map(get)
    .into();
    asked.push(f.start("POST", "/api/sessions", json!({"cwd": other}), DEADLINE));
    let end = Instant::now() + DEADLINE;
    while f.hang.asked(&f.silent) == 0 {
        assert!(Instant::now() < end, "nothing was asked");
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(500));
    f.the_others_work();
    assert!(asked.iter().all(|a| !a.is_finished()), "none was waiting");
    f.hang.release();
    for a in asked {
        assert_eq!(a.join().unwrap().expect("an answer").0, 400);
    }
}

/// GF893: chats and a job that wait for their folder hold up nobody, and go
/// on once it answers.
#[test]
fn starts_and_jobs_wait_for_their_own_folder_only() {
    let f = fixture(true);
    f.hang.hold(&[&f.silent], HELD);
    let mut waiting: Vec<Asked> = (0..4)
        .map(|_| {
            let body = json!({"cwd": f.silent});
            f.start("POST", "/api/sessions", body, DEADLINE * 3)
        })
        .collect();
    waiting.push(f.start(
        "POST",
        "/api/schedule/job/run-now",
        Value::Null,
        DEADLINE * 3,
    ));
    let end = Instant::now() + DEADLINE;
    while f.hang.asked(&f.silent) == 0 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    f.the_others_work();
    assert!(waiting.iter().all(|a| !a.is_finished()));
    // One question for the five of them.
    assert_eq!(f.hang.asked(&f.silent), 1);
    f.hang.release();
    for a in waiting {
        let (status, body) = a.join().unwrap().expect("an answer after the release");
        assert!(matches!(status, 200 | 202), "{status} {body}");
    }
    let runs = f.answer("GET", "/api/schedule/job/runs", Value::Null).1;
    assert!(runs.contains("\"status\":\"success\""), "{runs}");
}

/// What each caller gets once its folder's limit is over.
#[test]
fn a_silent_folder_is_reported_as_unreadable() {
    let f = fixture(true);
    // A chat from before, whose folder then stops answering.
    let old = f.chat(&f.silent);
    f.sees(&old, "\"type\":\"ready\"");
    f.hang.hold(&[&f.silent], SHORT);

    let id = f.chat(&f.silent);
    f.sees(
        &id,
        &format!(
            "Can't read workspace folder `{}` (ETIMEDOUT). Fix the path or pick a different folder.",
            f.silent.display()
        ),
    );

    let (status, body) = f.answer("POST", "/api/schedule/job/run-now", Value::Null);
    assert_eq!(status, 202, "{body}");
    let runs = f.answer("GET", "/api/schedule/job/runs", Value::Null).1;
    assert!(runs.contains("workspace_folder_missing"), "{runs}");

    let gone = (400, r#"{"error":"rootPath does not exist"}"#.to_owned());
    let root = json!({"name": "again", "rootPath": f.silent});
    assert_eq!(f.answer("POST", "/api/workspaces", root.clone()), gone);
    assert_eq!(f.answer("PATCH", "/api/workspaces/wks_fine", root), gone);
    assert_eq!(
        f.answer(
            "POST",
            "/api/workspaces/wks_fine/move-sessions",
            json!({"to": f.silent})
        ),
        gone
    );
    assert_eq!(
        f.answer("POST", "/api/workspaces/wks_silent/reveal", json!({})),
        (404, r#"{"error":"path not found on disk"}"#.to_owned())
    );
    // Node's `spawn()` throws this errno.
    let echo = json!({"command": "echo hi"});
    let (status, _) = f.answer("POST", "/api/workspaces/wks_silent/shell", echo.clone());
    assert_eq!(status, 500);
    let (status, body) = f.answer("POST", &format!("/api/sessions/{old}/bash"), echo.clone());
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(status, 200, "{body}");
    assert_eq!(v["stderr"], "\nspawn /bin/bash ETIMEDOUT", "{body}");
    // Not a repository, as for any folder git can't be started in.
    let (_, body) = f.answer("GET", "/api/workspaces/wks_silent/git/status", Value::Null);
    let (_, plain) = f.answer("GET", "/api/workspaces/wks_fine/git/status", Value::Null);
    assert_eq!(body, plain);

    f.the_others_work();
    // The shell starts again once the folder answers.
    f.hang.release();
    let (_, body) = f.answer("POST", &format!("/api/sessions/{old}/bash"), echo);
    assert!(body.contains(r#""stdout":"hi""#), "{body}");
}

fn git(dir: &Path, args: &[&str]) {
    let mut cmd = std::process::Command::new("git");
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(k);
        }
    }
    let out = cmd
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

/// Makes `dir` a repository with a worktree at `wt`.
fn with_worktree(dir: &Path, wt: &Path) -> PathBuf {
    git(dir, &["init", "-q"]);
    git(dir, &["commit", "-q", "--allow-empty", "-m", "one"]);
    git(dir, &["worktree", "add", "-q", wt.to_str().unwrap()]);
    wt.to_owned()
}

/// A worktree of the silent folder: while its repository can't be asked it
/// isn't known as one, so neither a request nor a chat that is opened again
/// may use it on its own. A worktree elsewhere is as before.
#[test]
fn a_worktree_waits_for_its_repository() {
    let f = fixture(false);
    let base = f.world.root.path().canonicalize().unwrap();
    let wt = with_worktree(&f.silent, &base.join("wt"));
    let fine_wt = with_worktree(&f.fine, &base.join("fine-wt"));
    let settings = |dir: &Path| {
        f.answer("GET", &format!("/api/settings?cwd={}", q(dir)), Value::Null)
            .0
    };
    assert_eq!(settings(&wt), 200);
    // A chat of the worktree, from before.
    let id = "5b0f7f0e-7d0c-4a53-9a51-0d6c1f6a3b10";
    let projects = f
        .world
        .config
        .join("projects")
        .join(claudius_core::paths::encode_project_dir(
            wt.to_str().unwrap(),
        ));
    std::fs::create_dir_all(&projects).unwrap();
    let line = json!({"type": "user", "uuid": "u0", "parentUuid": null, "sessionId": id, "cwd": wt,
        "timestamp": "2026-12-30T10:00:00.000Z", "message": {"role": "user", "content": "before"}});
    std::fs::write(projects.join(format!("{id}.jsonl")), format!("{line}\n")).unwrap();

    // An accepted folder is kept for 5 s (GF79).
    std::thread::sleep(Duration::from_millis(5500));
    f.hang.hold(&[&f.silent], SHORT);
    assert_eq!(settings(&wt), 400);
    assert_eq!(settings(&base.join("stranger")), 400);
    assert_eq!(settings(&fine_wt), 200);
    assert_eq!(settings(&f.fine), 200);
    let (status, body) = f.answer("POST", "/api/sessions", json!({"resume": id}));
    assert_eq!(status, 200, "{body}");
    f.sees(
        id,
        &format!(
            "Can't read workspace folder `{}` (ETIMEDOUT). Fix the path or pick a different folder.",
            f.silent.display()
        ),
    );
    let other = f.chat(&fine_wt);
    f.sees(&other, "\"type\":\"ready\"");

    f.hang.release();
    assert_eq!(settings(&wt), 200);
}

/// GF936: `reads` that never return don't keep the server from exiting.
fn exits_while_reads_hang(reads: usize) {
    let f = fixture(false);
    let file = f.fine.join(".claude/settings.json");
    f.hang.hold(&[&file], HELD);
    let path = format!("/api/settings?cwd={}", q(&f.fine));
    let asked: Vec<Asked> = (0..reads)
        .map(|_| f.start("GET", &path, Value::Null, DEADLINE))
        .collect();
    let end = Instant::now() + DEADLINE;
    while f.hang.asked(&file) == 0 {
        assert!(Instant::now() < end, "the server never read it");
        std::thread::sleep(Duration::from_millis(20));
    }
    let (status, log, took) = f.server.stop(DEADLINE);
    assert!(status.success(), "{status:?} after {took:?}\n{log}");
    println!("{reads} reads: exited after {took:?}");
    for a in asked {
        let _ = a.join();
    }
}

#[test]
fn sigterm_ends_the_server_while_a_read_hangs() {
    exits_while_reads_hang(1);
}

#[test]
fn sigterm_ends_the_server_while_many_reads_hang() {
    exits_while_reads_hang(6);
}

/// Two chats of the folder that answers, being moved to another one; the
/// move is held at one of them.
fn half_a_move(f: &Fixture) -> (PathBuf, PathBuf, Asked) {
    let projects = f.world.home.join(".claude/projects");
    let dir = |cwd: &Path| {
        projects.join(claudius_core::paths::encode_project_dir(
            cwd.to_str().unwrap(),
        ))
    };
    let to = f.fine.with_file_name("new");
    std::fs::create_dir(&to).unwrap();
    let (old, new) = (dir(&f.fine), dir(&to));
    std::fs::create_dir_all(&old).unwrap();
    for n in 1..=2 {
        let id = format!("5b0f7f0e-7d0c-4a53-9a51-0d6c1f6a3b1{n}");
        let line = json!({"type": "user", "uuid": "u0", "parentUuid": null, "sessionId": id,
            "cwd": f.fine, "timestamp": "2026-12-30T10:00:00.000Z",
            "message": {"role": "user", "content": "before"}});
        std::fs::write(old.join(format!("{id}.jsonl")), format!("{line}\n")).unwrap();
    }
    let held = old.join("5b0f7f0e-7d0c-4a53-9a51-0d6c1f6a3b11.jsonl");
    f.hang.hold(&[&held], HELD);
    let asked = f.start(
        "POST",
        "/api/workspaces/wks_fine/move-sessions",
        json!({"to": to}),
        DEADLINE,
    );
    let end = Instant::now() + DEADLINE;
    while f.hang.asked(&held) == 0 {
        assert!(Instant::now() < end, "the move never got there");
        std::thread::sleep(Duration::from_millis(20));
    }
    (new, to, asked)
}

/// A move under way when the server is stopped is completed: both chats and
/// the workspace's folder. It goes on 5 s after the signal, past the 3 s
/// that open requests get and the 1 s for what is left.
#[test]
fn sigterm_lets_a_move_finish() {
    let f = fixture(false);
    let (new, to, asked) = half_a_move(&f);
    let hang = Hang(f.hang.0.clone());
    let later = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(5));
        drop(hang);
    });
    let (status, log, took) = f.server.stop(DEADLINE);
    assert!(status.success(), "{status:?} after {took:?}\n{log}");
    println!("a move of 5 s: exited after {took:?}");
    later.join().unwrap();
    let _ = asked.join();
    assert_eq!(std::fs::read_dir(new).unwrap().count(), 2, "{log}");
    let list = f.world.home.join(".claude/.claudius/workspaces.json");
    let list: Value = serde_json::from_str(&std::fs::read_to_string(list).unwrap()).unwrap();
    let ws = list["workspaces"].as_array().unwrap();
    let fine = ws.iter().find(|w| w["id"] == "wks_fine").unwrap();
    assert_eq!(fine["rootPath"], json!(to), "{log}");
}

/// One that never ends doesn't keep the server.
#[test]
fn sigterm_ends_the_server_while_a_move_hangs() {
    let f = fixture(false);
    let (_, _, asked) = half_a_move(&f);
    let (status, log, took) = f.server.stop(DEADLINE);
    assert!(status.success(), "{status:?} after {took:?}\n{log}");
    println!("a stuck move: exited after {took:?}");
    assert!(log.contains("file jobs still running: 1"), "{log}");
    let _ = asked.join();
}

/// With nothing under way there is nothing to wait for.
#[test]
fn sigterm_ends_an_idle_server() {
    let f = fixture(false);
    f.the_others_work();
    let (status, log, took) = f.server.stop(DEADLINE);
    assert!(status.success(), "{status:?} after {took:?}\n{log}");
    println!("idle: exited after {took:?}");
    assert!(!log.contains("file jobs"), "{log}");
}

/// The same with chats and a job that wait for their folder.
#[test]
fn sigterm_ends_the_server_while_starts_wait() {
    let f = fixture(true);
    f.hang.hold(&[&f.silent], HELD);
    let body = json!({"cwd": f.silent});
    let chat = f.start("POST", "/api/sessions", body, DEADLINE);
    let job = f.start("POST", "/api/schedule/job/run-now", Value::Null, DEADLINE);
    let end = Instant::now() + DEADLINE;
    while f.hang.asked(&f.silent) == 0 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    let (status, log, took) = f.server.stop(DEADLINE);
    assert!(status.success(), "{status:?} after {took:?}\n{log}");
    println!("exited after {took:?}");
    let _ = (chat.join(), job.join());
}

/// GF1109: a commit under way when the server is stopped is completed by git
/// itself, even when it takes longer than the exit waits. Its hook sets the
/// unstaged text aside, as formatters of staged files do, and brings it back.
#[cfg(unix)]
#[test]
fn sigterm_leaves_a_commit_to_finish() {
    use std::os::unix::fs::PermissionsExt;
    let f = fixture(false);
    let dir = &f.fine;
    git(dir, &["init", "-q"]);
    git(dir, &["config", "user.name", "t"]);
    git(dir, &["config", "user.email", "t@example.com"]);
    for name in ["a", "b"] {
        std::fs::write(dir.join(name), "1\n").unwrap();
    }
    git(dir, &["add", "a", "b"]);
    git(dir, &["commit", "-qm", "one"]);
    std::fs::write(dir.join("a"), "2\n").unwrap();
    git(dir, &["add", "a"]);
    std::fs::write(dir.join("b"), "unstaged\n").unwrap();
    let hook = dir.join(".git/hooks/pre-commit");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(
        &hook,
        "#!/bin/sh\ncp b .git/aside && echo 1 > b\ntouch .git/began\nsleep 9\ncp .git/aside b\n",
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let asked = f.start(
        "POST",
        "/api/workspaces/wks_fine/git/commit",
        json!({"message": "two"}),
        DEADLINE,
    );
    let end = Instant::now() + DEADLINE;
    while !dir.join(".git/began").exists() {
        assert!(Instant::now() < end, "the hook never ran");
        std::thread::sleep(Duration::from_millis(20));
    }
    let (status, log, took) = f.server.stop(DEADLINE);
    assert!(status.success(), "{status:?} after {took:?}\n{log}");
    println!("a commit of 9 s: exited after {took:?}");
    let _ = asked.join();
    let end = Instant::now() + DEADLINE;
    let subject = || {
        let log = std::fs::read_to_string(dir.join(".git/logs/HEAD")).unwrap();
        log.contains("commit: two") && !dir.join(".git/index.lock").exists()
    };
    while !subject() {
        assert!(Instant::now() < end, "the commit was cut off");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        std::fs::read_to_string(dir.join("b")).unwrap(),
        "unstaged\n"
    );
}

/// GF1116: a stop doesn't wait for them either. Electron ends a server that
/// takes 8 s.
#[test]
fn a_stop_leaves_waiting_starts_and_jobs() {
    let f = fixture(true);
    f.hang.hold(&[&f.silent], HELD);
    let body = json!({"cwd": f.silent});
    let _chat = f.start("POST", "/api/sessions", body, DEADLINE);
    let run_now = "/api/schedule/job/run-now";
    let _job = f.start("POST", run_now, Value::Null, DEADLINE);
    let end = Instant::now() + DEADLINE;
    while f.hang.asked(&f.silent) == 0 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    let Fixture {
        hang: _hang,
        server,
        world: _world,
        ..
    } = f;
    let (status, log, took) = server.stop(DEADLINE);
    assert!(status.success(), "{status:?}\n{log}");
    assert!(took < Duration::from_millis(7900), "{took:?}\n{log}");
}
