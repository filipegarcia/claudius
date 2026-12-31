//! One workspace folder that doesn't answer, on the real binary with two
//! async workers, so two calls stuck on them stop everything: requests for
//! other folders are answered and streams go on (GF887).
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

/// The folders held. Gone with the test, so nothing stays stuck.
struct Hang(PathBuf);

impl Hang {
    fn hold(&self, folders: &[&Path]) {
        let text: String = folders
            .iter()
            .map(|f| format!("{}\n", f.display()))
            .collect();
        let new = self.0.with_extension("new");
        std::fs::write(&new, text).unwrap();
        std::fs::rename(new, &self.0).unwrap();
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
        let _ = std::fs::remove_file(&self.0);
    }
}

struct Fixture {
    // Dropped first: the calls go on, then the server is stopped.
    hang: Hang,
    server: Server,
    world: World,
    silent: PathBuf,
    fine: PathBuf,
}

fn fixture() -> Fixture {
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
    let hang = Hang(base.join("hang"));
    let env = [
        ("CLAUDIUS_TEST_HANG", hang.0.to_str().unwrap()),
        ("TOKIO_WORKER_THREADS", "2"),
        ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ];
    let server = Server::spawn(&world, &env);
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
}

type Asked = JoinHandle<Option<(u16, String)>>;

fn q(p: &Path) -> String {
    p.to_str().unwrap().replace('/', "%2F")
}

/// GF887: requests for a registered folder ask no other folder, and a
/// stream goes on.
#[test]
fn requests_for_other_folders_are_answered() {
    let f = fixture();
    let id = f.server.create_session(&f.world);
    let mut stream = f.server.open_stream(&id);
    f.hang.hold(&[&f.silent]);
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
    // None of it asked the silent folder.
    assert_eq!(f.hang.asked(&f.silent), 0);
}
