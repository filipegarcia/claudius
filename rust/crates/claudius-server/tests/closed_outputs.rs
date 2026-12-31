//! The server's own output is gone or stuck (GF856): a full disk under
//! `make up`, a closed terminal, Electron gone, a pipe nobody reads. Logging
//! then loses its lines and nothing else.
#![cfg(unix)]

mod common;

use std::io::{ErrorKind, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use common::{
    Server, World, fake_bin, free_port, healthy, http, process_alive, read_pid, read_until,
    wait_until,
};

const LONG: Duration = Duration::from_secs(30);

/// One server at a time: a child another test starts could inherit an end
/// of a pipe this one closes.
fn alone() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Rig {
    world: World,
    server: Server,
    pid_file: PathBuf,
}

fn start(out: Stdio, err: Stdio, args: &[&str], env: &[(&str, &str)]) -> Rig {
    let world = World::new();
    let pid_file = world.root.path().join("cli.pid");
    let port = free_port();
    let mut cmd = Command::new(common::server_bin());
    for (k, _) in std::env::vars_os() {
        let k = k.to_string_lossy();
        if k.starts_with("CLAUDE_") || k == "CLAUDECODE" || k.starts_with("__NEXT_PRIVATE_") {
            cmd.env_remove(&*k);
        }
    }
    cmd.args(["--port", &port.to_string(), "--no-next", "--no-scheduler"])
        .args(args)
        .arg("--claude-bin")
        .arg(fake_bin())
        .current_dir(&world.project)
        .env_remove("RUST_LOG")
        .env_remove("NODE_ENV")
        .env("CLAUDIUS_STATE_HOME", &world.home)
        .env("CLAUDE_CONFIG_DIR", &world.config)
        .env("FAKE_CLAUDE_PID", &pid_file)
        .envs(env.iter().copied())
        .stdin(Stdio::piped())
        .stdout(out)
        .stderr(err);
    let server = Server {
        child: cmd.spawn().unwrap(),
        port,
    };
    wait_until("health", LONG, || healthy(port));
    Rig {
        world,
        server,
        pid_file,
    }
}

impl Rig {
    /// A chat, and its CLI's pid.
    fn chat(&self) -> (String, u32) {
        let _ = std::fs::remove_file(&self.pid_file);
        let id = self.server.create_session(&self.world);
        wait_until("the CLI", LONG, || read_pid(&self.pid_file).is_some());
        (id, read_pid(&self.pid_file).unwrap())
    }

    fn say(&self, id: &str, text: &str) {
        let mut sse = self.server.open_stream(id);
        let (st, body) = http(
            self.server.port,
            "POST",
            &format!("/api/sessions/{id}/input"),
            &format!(r#"{{"text":"{text}"}}"#),
        );
        assert_eq!(st, 200, "{body}");
        read_until(&mut sse, &format!("echo:{text}"), LONG);
    }

    fn lock(&self, id: &str) -> PathBuf {
        let locks = self.world.home.join(".claude/.claudius/session-locks");
        locks.join(format!("{id}.json"))
    }

    /// The server exits by itself, 0, with the CLI and its lock gone.
    fn assert_clean_exit(mut self, id: &str, cli: u32) {
        let mut status = None;
        wait_until("the server's exit", LONG, || {
            status = self.server.child.try_wait().unwrap();
            status.is_some()
        });
        assert!(!process_alive(cli), "CLI {cli} orphaned");
        assert!(!self.lock(id).exists(), "its lock is left");
        assert!(status.unwrap().success(), "{status:?}");
    }

    fn sigterm(&self) {
        let pid = self.server.child.id().to_string();
        let sent = Command::new("kill").args(["-TERM", &pid]).status();
        assert!(sent.unwrap().success());
    }
}

#[test]
fn with_both_outputs_closed_requests_chats_and_the_exit_work() {
    let _one = alone();
    let mut rig = start(Stdio::piped(), Stdio::piped(), &[], &[]);
    let (id, cli) = rig.chat();
    assert!(rig.lock(&id).exists());
    drop((
        rig.server.child.stdout.take(),
        rig.server.child.stderr.take(),
    ));
    // A route that logs why it fails.
    let store = rig.world.home.join(".claude/.claudius/workspaces.json");
    let before = std::fs::read(&store).ok();
    std::fs::create_dir_all(store.parent().unwrap()).unwrap();
    std::fs::write(&store, "{ not json").unwrap();
    let (st, body) = http(rig.server.port, "GET", "/api/workspaces", "");
    assert_eq!((st, body.as_str()), (500, ""));
    match before {
        Some(text) => std::fs::write(&store, text).unwrap(),
        None => std::fs::remove_file(&store).unwrap(),
    }
    rig.say(&id, "still here");
    rig.sigterm();
    rig.assert_clean_exit(&id, cli);
}

/// The app that owns the server is gone, and all three pipes with it.
#[test]
fn with_all_three_pipes_closed_at_once_the_server_ends_its_chats() {
    let _one = alone();
    let args = ["--exit-on-stdin-eof"];
    let mut rig = start(Stdio::piped(), Stdio::piped(), &args, &[]);
    let (id, cli) = rig.chat();
    let child = &mut rig.server.child;
    drop((child.stdout.take(), child.stderr.take(), child.stdin.take()));
    rig.assert_clean_exit(&id, cli);
}

/// A stdout that takes nothing more, from the start.
#[test]
fn an_output_nobody_reads_holds_nothing_up() {
    let _one = alone();
    let (_reader, mut full) = UnixStream::pair().unwrap();
    full.set_nonblocking(true).unwrap();
    for chunk in [512, 1] {
        loop {
            match full.write(&[b'x'; 512][..chunk]) {
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) => panic!("{e}"),
            }
        }
    }
    // The flag is the socket's, so the server's end blocks too.
    full.set_nonblocking(false).unwrap();
    let env = [("RUST_LOG", "claudius=debug")];
    let rig = start(OwnedFd::from(full).into(), Stdio::null(), &[], &env);
    let (id, cli) = rig.chat();
    rig.say(&id, "one");
    rig.say(&id, "two");
    rig.sigterm();
    rig.assert_clean_exit(&id, cli);
}
