//! `--exit-on-stdin-eof` (N08): the Electron shell spawns `claudius` with a
//! pipe on its stdin and never writes to it. When the shell exits, however it
//! exits, the pipe reaches EOF and the server shuts down as on SIGTERM:
//! sessions end and their CLIs are reaped, so nothing outlives the app.
//! Without the flag stdin means nothing. The health check names the pid, so
//! the shell can tell its own child from another server on the port.
#![cfg(unix)]

mod common;

use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use common::{
    Server, World, fake_bin, free_port, http, process_alive, read_pid, wait_healthy, wait_until,
};

/// The binary as the shell starts it: stdin a pipe we hold, stdout piped.
/// A [`Server`], so a failed assertion doesn't leave it running.
fn spawn(world: &World, flag: bool, env: &[(&str, &str)]) -> Server {
    let port = free_port();
    let mut cmd = Command::new(common::server_bin());
    for (k, _) in std::env::vars_os() {
        let k = k.to_string_lossy();
        if k.starts_with("CLAUDE_") || k == "CLAUDECODE" || k.starts_with("__NEXT_PRIVATE_") {
            cmd.env_remove(&*k);
        }
    }
    cmd.args(["--port", &port.to_string(), "--no-next", "--no-scheduler"])
        .arg("--claude-bin")
        .arg(fake_bin())
        .current_dir(&world.project)
        .env_remove("RUST_LOG")
        .env_remove("NODE_ENV")
        .env("CLAUDIUS_STATE_HOME", &world.home)
        .env("CLAUDE_CONFIG_DIR", &world.config)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if flag {
        cmd.arg("--exit-on-stdin-eof");
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    let mut server = Server {
        child: cmd.spawn().unwrap(),
        port,
    };
    wait_healthy(&mut server.child, port, Duration::from_secs(20));
    server
}

fn create_session(world: &World, port: u16) -> String {
    let (st, body) = http(
        port,
        "POST",
        "/api/sessions",
        &format!(r#"{{"cwd":{:?}}}"#, world.project.display().to_string()),
    );
    assert_eq!(st, 200, "{body}");
    serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// Wait (≤ `timeout`) for the child to exit; its status, stdout, and how long.
fn wait_exit(child: &mut Child, timeout: Duration) -> (std::process::ExitStatus, String, Duration) {
    let t0 = Instant::now();
    let mut status = None;
    wait_until("server exit", timeout, || {
        status = child.try_wait().unwrap();
        status.is_some()
    });
    let mut log = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut log)
        .unwrap();
    (status.unwrap(), log, t0.elapsed())
}

fn sigterm(child: &Child) {
    let ok = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap()
        .success();
    assert!(ok);
}

#[test]
fn stdin_eof_shuts_down_and_reaps_the_clis() {
    let world = World::new();
    let pid_file = world.root.path().join("cli.pid");
    let mut s = spawn(
        &world,
        true,
        &[
            ("FAKE_CLAUDE_PID", &pid_file.display().to_string()),
            ("RUST_LOG", "claudius=info"),
        ],
    );
    create_session(&world, s.port);
    wait_until("fake CLI pid", Duration::from_secs(10), || {
        read_pid(&pid_file).is_some()
    });
    let cli_pid = read_pid(&pid_file).unwrap();
    assert!(process_alive(cli_pid));

    // The parent dies: its end of the pipe closes.
    drop(s.child.stdin.take());
    let (status, log, took) = wait_exit(&mut s.child, Duration::from_secs(15));
    assert!(status.success(), "server exit: {status:?}\n{log}");
    assert!(log.contains("stdin closed: shutting down"), "{log}");
    assert!(!process_alive(cli_pid), "CLI {cli_pid} orphaned");
    assert!(took < Duration::from_secs(10), "shutdown took {took:?}");
}

/// Input on the pipe is read and dropped; only its end stops the server.
#[test]
fn stdin_input_is_not_a_shutdown() {
    use std::io::Write;
    let world = World::new();
    let mut s = spawn(&world, true, &[]);
    let mut stdin = s.child.stdin.take().unwrap();
    stdin.write_all(b"anything\n").unwrap();
    stdin.flush().unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(http(s.port, "GET", "/api/rust/health", "").0, 200);
    assert!(s.child.try_wait().unwrap().is_none());
    drop(stdin);
    let (status, _, _) = wait_exit(&mut s.child, Duration::from_secs(15));
    assert!(status.success());
}

/// SIGTERM still works while the parent holds the pipe open: the watcher's
/// blocked read must not hold the shutdown (as `tokio::io::stdin` would).
#[test]
fn sigterm_with_the_pipe_still_open_exits_promptly() {
    let world = World::new();
    let mut s = spawn(&world, true, &[("RUST_LOG", "claudius=info")]);
    let stdin = s.child.stdin.take();
    sigterm(&s.child);
    let (status, log, took) = wait_exit(&mut s.child, Duration::from_secs(15));
    drop(stdin);
    assert!(status.success(), "server exit: {status:?}\n{log}");
    assert!(log.contains("SIGTERM: shutting down"), "{log}");
    assert!(took < Duration::from_secs(5), "shutdown took {took:?}");
}

/// Without the flag a closed stdin means nothing (`claudiusd` starts it
/// with `</dev/null`).
#[test]
fn without_the_flag_stdin_eof_is_ignored() {
    let world = World::new();
    let mut s = spawn(&world, false, &[]);
    drop(s.child.stdin.take());
    std::thread::sleep(Duration::from_millis(1500));
    assert!(s.child.try_wait().unwrap().is_none(), "exited on stdin EOF");
    assert_eq!(http(s.port, "GET", "/api/rust/health", "").0, 200);
    sigterm(&s.child);
    let (status, _, _) = wait_exit(&mut s.child, Duration::from_secs(15));
    assert!(status.success());
}

#[test]
fn health_names_the_server_pid() {
    let world = World::new();
    let mut s = spawn(&world, true, &[]);
    let (st, body) = http(s.port, "GET", "/api/rust/health", "");
    assert_eq!(st, 200);
    assert_eq!(
        body,
        format!(
            r#"{{"ok":true,"backend":"rust","version":"{}","pid":{}}}"#,
            env!("CARGO_PKG_VERSION"),
            s.child.id()
        )
    );
    drop(s.child.stdin.take());
    let (status, _, _) = wait_exit(&mut s.child, Duration::from_secs(15));
    assert!(status.success());
}
