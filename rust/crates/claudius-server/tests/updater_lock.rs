//! GF401: one updater per checkout, across processes
//! (`claudius_core::updater::lock`). Real servers (and a node process on the
//! real `lib/server/updater/*.ts`, `tests/unit/helpers/updater-process.mjs`)
//! on one throwaway clone: a second update joins the first, whichever
//! backend has it. The TS pair is `tests/unit/updater-lock.test.ts`.
//!
//! The mixed tests need a node with `--experimental-transform-types` (22.7
//! or later; `$CLAUDIUS_TEST_NODE`, else `node`) and are skipped without one.
//!
//! SAFETY: every update runs on a clone under the test's temp dir, with its
//! own HOME, a fake `bun` and a fake `bin/claudiusd` that only log.
#![cfg(unix)]

mod common;

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use common::{free_port, http, server_bin, wait_healthy, wait_until};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(40);

/// Stop at a `gate-<name>` file until it is removed.
const HOLD: &str = r#"
hold() {
  [ -e "$W/gate-$1" ] || return 0
  : > "$W/at-$1"
  i=0
  while [ -e "$W/gate-$1" ] && [ $i -lt 1200 ]; do sleep 0.05; i=$((i + 1)); done
}
"#;

struct World {
    dir: PathBuf,
    install: PathBuf,
    env: Vec<(String, String)>,
    _tmp: tempfile::TempDir,
}

impl World {
    /// A daemon-mode install one commit behind upstream, with a local edit.
    fn new() -> World {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        let install = dir.join("install");
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let path = std::env::var("PATH").unwrap();
        let env = [
            ("PATH", path.as_str()),
            ("HOME", &s(&dir.join("home"))),
            ("CLAUDE_CONFIG_DIR", &s(&dir.join("config"))),
            ("CLAUDIUS_INSTALL_ROOT", &s(&install)),
            ("CLAUDIUS_UPDATER_DISABLED", "1"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_CEILING_DIRECTORIES", &s(&dir)),
            ("GIT_AUTHOR_NAME", "t"),
            ("GIT_AUTHOR_EMAIL", "t@example.com"),
            ("GIT_COMMITTER_NAME", "t"),
            ("GIT_COMMITTER_EMAIL", "t@example.com"),
        ]
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .to_vec();
        let w = World {
            dir,
            install,
            env,
            _tmp: tmp,
        };
        w.write("test-world", "");
        w.git(".", &["init", "-q", "--bare", "-b", "main", "remote.git"]);
        w.git(".", &["init", "-q", "-b", "main", "seed"]);
        w.write("seed/.gitignore", ".claudius/\nbin/\n");
        w.write("seed/mine.txt", "base\n");
        w.git("seed", &["remote", "add", "origin", "../remote.git"]);
        w.push("1\n");
        w.git(".", &["clone", "-q", "remote.git", "install"]);
        let real_git = Command::new("/bin/sh")
            .args(["-c", "command -v git"])
            .output()
            .unwrap();
        let real_git = String::from_utf8(real_git.stdout).unwrap();
        w.script(
            "home/.bun/bin/git",
            &format!(
                "echo \"git $*\" >> \"$W/calls\"\nhold \"git-$1\"\nexec '{}' \"$@\"",
                real_git.trim()
            ),
        );
        w.script(
            "home/.bun/bin/bun",
            "echo \"bun $*\" >> \"$W/calls\"\nhold \"bun-$1\"",
        );
        w.script(
            "install/bin/claudiusd",
            "echo \"claudiusd $*\" >> \"$W/calls\"",
        );
        w.write("install/.claudius/claudius.pid", "4242\n");
        w.push("2\n");
        w.write("install/mine.txt", "my edit\n");
        w
    }

    fn write(&self, rel: &str, text: &str) {
        let p = self.dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn script(&self, rel: &str, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        let w = self.dir.display();
        self.write(rel, &format!("#!/bin/sh\nW='{w}'\n{HOLD}\n{body}\n"));
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(self.dir.join(rel), mode).unwrap();
    }

    fn command(&self, program: impl AsRef<std::ffi::OsStr>, cwd: &Path) -> Command {
        let mut c = Command::new(program);
        c.current_dir(cwd)
            .env_clear()
            .envs(self.env.iter().map(|(k, v)| (k, v)));
        c
    }

    fn git(&self, cwd: &str, args: &[&str]) -> String {
        let out = self
            .command("git", &self.dir.join(cwd))
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    /// One more commit upstream.
    fn push(&self, text: &str) {
        self.write("seed/upstream.txt", text);
        self.git("seed", &["add", "-A"]);
        self.git("seed", &["commit", "-q", "-m", "up"]);
        self.git("seed", &["push", "-q", "origin", "main"]);
    }

    fn gate(&self, name: &str) {
        self.write(&format!("gate-{name}"), "");
    }

    fn reached(&self, name: &str) {
        wait_until(name, WAIT, || self.dir.join(format!("at-{name}")).exists());
    }

    fn open(&self, name: &str) {
        std::fs::remove_file(self.dir.join(format!("gate-{name}"))).unwrap();
    }

    /// What an update does: stash, pull, install, build, restart.
    fn counts(&self) -> [usize; 5] {
        let calls = std::fs::read_to_string(self.dir.join("calls")).unwrap_or_default();
        [
            "git stash push",
            "git pull",
            "bun install",
            "bun run build",
            "claudiusd up",
        ]
        .map(|p| calls.lines().filter(|l| l.starts_with(p)).count())
    }

    fn assert_edit_back(&self) {
        let read = |f: &str| std::fs::read_to_string(self.install.join(f)).unwrap();
        assert_eq!(read("mine.txt"), "my edit\n");
        assert_eq!(read("upstream.txt"), "2\n");
        assert_eq!(self.git("install", &["stash", "list"]), "");
        assert_eq!(
            self.git("install", &["status", "--porcelain"]),
            " M mine.txt\n"
        );
    }

    fn rust(&self) -> Updater {
        let port = free_port();
        let mut child = self
            .command(server_bin(), &self.install)
            .args(["--port", &port.to_string(), "--no-next", "--no-scheduler"])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        wait_healthy(&mut child, port, WAIT);
        Updater {
            child,
            to: To::Http(port),
        }
    }

    fn ts(&self, node: &str) -> Updater {
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../tests/unit/helpers/updater-process.mjs");
        let mut child = self
            .command(node, &self.install)
            .args(["--experimental-transform-types", "--no-warnings"])
            .arg(script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        assert_eq!(lines.next().unwrap().unwrap(), "ready");
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for line in lines.map_while(Result::ok) {
                let v: Value = serde_json::from_str(&line).unwrap();
                let _ = tx.send((200, v["result"].clone()));
            }
        });
        Updater {
            child,
            to: To::Lines(Some(rx)),
        }
    }
}

enum To {
    Http(u16),
    Lines(Option<Receiver<(u16, Value)>>),
}

struct Updater {
    child: Child,
    to: To,
}

impl Updater {
    /// Ask for an apply or a check; the answer's status and body come later.
    fn ask(&mut self, op: &'static str) -> Receiver<(u16, Value)> {
        match &mut self.to {
            To::Http(port) => {
                let port = *port;
                let (tx, rx) = channel();
                std::thread::spawn(move || {
                    let (status, body) = http(port, "POST", &format!("/api/updater/{op}"), "{}");
                    let _ = tx.send((status, serde_json::from_str(&body).unwrap_or_default()));
                });
                rx
            }
            To::Lines(rx) => {
                let mut stdin = self.child.stdin.as_ref().unwrap();
                writeln!(stdin, "{op}").unwrap();
                rx.take().expect("one question per TS process")
            }
        }
    }
}

impl Drop for Updater {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The child's exit, waiting up to 15 s for it.
fn wait_timeout(child: &mut Child) -> Option<std::process::ExitStatus> {
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_secs(15) {
        if let Ok(Some(status)) = child.try_wait() {
            return Some(status);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

fn node() -> Option<String> {
    let node = std::env::var("CLAUDIUS_TEST_NODE").unwrap_or_else(|_| "node".to_owned());
    let ok = Command::new(&node)
        .args(["--experimental-transform-types", "-e", "0"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        eprintln!("skipped: no node with --experimental-transform-types");
    }
    ok.then_some(node)
}

/// `b` asks while `a` is between its stash and its pull.
fn joins(w: &World, mut a: Updater, mut b: Updater) {
    w.gate("git-pull");
    let first = a.ask("apply");
    w.reached("git-pull");
    let second = b.ask("apply");
    std::thread::sleep(Duration::from_millis(1500));
    assert!(second.try_recv().is_err(), "the second update didn't wait");
    w.open("git-pull");
    let first = first.recv_timeout(WAIT).unwrap();
    let second = second.recv_timeout(WAIT).unwrap();
    // Reap `a` once it has ended itself: the restarter waits for its pid, and
    // a zombie still has one. No restart shows in the counts below.
    let _ = wait_timeout(&mut a.child);
    let start = std::time::Instant::now();
    while w.counts()[4] == 0 && start.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        w.counts(),
        [1; 5],
        "stash, pull, install, build, restart\n{first:?}\n{second:?}"
    );
    assert_eq!(first.1["kind"], "applied", "{first:?}");
    assert_eq!(first.1["strategy"], "stash-ff");
    assert_eq!(first.1["restart"]["kind"], "scheduled");
    assert_eq!(second, first);
    w.assert_edit_back();

    // `a` is gone and its restart isn't through: a server from before it
    // starts nothing, the restarted one can.
    if matches!(b.to, To::Http(_)) {
        w.push("3\n");
        let again = b.ask("apply").recv_timeout(WAIT).unwrap();
        assert_eq!(again, first, "an update started during the restart");
        assert_eq!(w.counts(), [1; 5]);
        let checked = w.rust().ask("check").recv_timeout(WAIT).unwrap();
        assert_eq!(checked.1["kind"], "update-available", "{checked:?}");
    }
}

/// `a` dies after its build, before the restart: `b` isn't blocked.
fn survives_a_crash(w: &World, mut a: Updater, mut b: Updater) {
    w.gate("bun-run");
    let _first = a.ask("apply");
    w.reached("bun-run");
    w.gate("git-rev-parse"); // the HEAD read after the build
    w.open("bun-run");
    w.reached("git-rev-parse");
    // A Rust server asked now would stop at the gate itself (its `git
    // rev-parse` comes after the lock for an apply, so it waits there).
    let second = b.ask("apply");
    std::thread::sleep(Duration::from_millis(1000));
    assert!(second.try_recv().is_err(), "the second update didn't wait");
    drop(a);
    w.open("git-rev-parse");
    let second = second.recv_timeout(WAIT).unwrap();
    assert_eq!(second, (200, json!({"kind": "no-update"})));
    assert_eq!(w.counts(), [1, 1, 1, 1, 0]);
    w.assert_edit_back();
}

#[test]
fn a_second_rust_server_joins_the_update() {
    let w = World::new();
    joins(&w, w.rust(), w.rust());
}

#[test]
fn rust_joins_the_ts_update() {
    let Some(node) = node() else { return };
    let w = World::new();
    joins(&w, w.ts(&node), w.rust());
}

#[test]
fn ts_joins_the_rust_update() {
    let Some(node) = node() else { return };
    let w = World::new();
    joins(&w, w.rust(), w.ts(&node));
}

#[test]
fn rust_takes_over_from_a_ts_crash_before_the_restart() {
    let Some(node) = node() else { return };
    let w = World::new();
    survives_a_crash(&w, w.ts(&node), w.rust());
}

#[test]
fn ts_takes_over_from_a_rust_crash_before_the_restart() {
    let Some(node) = node() else { return };
    let w = World::new();
    survives_a_crash(&w, w.rust(), w.ts(&node));
}

#[test]
fn rust_joins_the_ts_check() {
    let Some(node) = node() else { return };
    let w = World::new();
    let (mut a, mut b) = (w.ts(&node), w.rust());
    w.gate("git-fetch");
    let first = a.ask("check");
    w.reached("git-fetch");
    let second = b.ask("check");
    std::thread::sleep(Duration::from_millis(1000));
    w.open("git-fetch");
    let first = first.recv_timeout(WAIT).unwrap();
    assert_eq!(first.1["kind"], "update-available");
    assert_eq!(second.recv_timeout(WAIT).unwrap(), first);
}

#[test]
fn two_requests_to_one_server_share_a_run() {
    let w = World::new();
    let mut a = w.rust();
    w.gate("git-pull");
    let first = a.ask("apply");
    w.reached("git-pull");
    let second = a.ask("apply");
    std::thread::sleep(Duration::from_millis(500));
    w.open("git-pull");
    let first = first.recv_timeout(WAIT).unwrap();
    assert_eq!(first.1["kind"], "applied");
    assert_eq!(second.recv_timeout(WAIT).unwrap(), first);
    assert_eq!(w.counts()[..4], [1; 4]);
    w.assert_edit_back();
}
