//! The server raises its open-file limit as Node does (GF889): started with
//! the low one a Mac gives a program opened from the Finder, open chats and
//! streams would soon use it up.
//!
//! The low limits are the started server's own, never this test program's.
#![cfg(unix)]

mod common;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::Duration;

use common::{Server, World, fake_bin, free_port, http, wait_healthy};

const LONG: Duration = Duration::from_secs(30);

fn start(world: &World, soft: libc::rlim_t, hard: Option<libc::rlim_t>) -> Server {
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
        .env("CLAUDIUS_STATE_HOME", &world.home)
        .env("CLAUDE_CONFIG_DIR", &world.config)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: only system calls, in the child before exec.
    unsafe {
        cmd.pre_exec(move || {
            let mut lim = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            if libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            lim.rlim_cur = soft;
            lim.rlim_max = hard.unwrap_or(lim.rlim_max);
            if libc::setrlimit(libc::RLIMIT_NOFILE, &lim) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut server = Server {
        child: cmd.spawn().unwrap(),
        port,
    };
    wait_healthy(&mut server.child, port, LONG);
    server
}

/// What a `!` shell of the server has as its soft limit.
fn limit_in_a_shell(server: &Server, id: &str) -> u64 {
    let (st, body) = http(
        server.port,
        "POST",
        &format!("/api/sessions/{id}/bash"),
        r#"{"command":"ulimit -Sn"}"#,
    );
    assert_eq!(st, 200, "{body}");
    let body: serde_json::Value = serde_json::from_str(&body).unwrap();
    let out = body["stdout"].as_str().unwrap().trim().to_owned();
    out.parse().unwrap_or(u64::MAX) // "unlimited"
}

#[test]
fn more_streams_than_the_first_limit_leave_room_for_a_chat() {
    let world = World::new();
    let server = start(&world, 64, None);
    let first = server.create_session(&world);
    let streams: Vec<TcpStream> = (0..80)
        .map(|n| {
            let mut s = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
            s.set_read_timeout(Some(LONG)).unwrap();
            write!(
                s,
                "GET /api/sessions/{first}/stream HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"
            )
            .unwrap();
            let mut head = [0u8; 12];
            s.read_exact(&mut head)
                .unwrap_or_else(|e| panic!("stream {n}: {e}"));
            assert_eq!(&head, b"HTTP/1.1 200", "stream {n}");
            s
        })
        .collect();
    let second = server.create_session(&world);
    assert!(limit_in_a_shell(&server, &second) > 64);
    drop(streams);
}

#[test]
fn a_hard_limit_is_kept() {
    let world = World::new();
    let server = start(&world, 100, Some(200));
    let id = server.create_session(&world);
    assert_eq!(limit_in_a_shell(&server, &id), 200);
}
