//! GF428: with the scheduler off here, Next runs the jobs, and what it says of
//! a finished run reaches the clients of this server.
#![cfg(unix)]

mod common;

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::time::Duration;

use claudius_core::notifications_db::{NewNotification, insert_notification};
use common::{Server, World, fake_bin, read_until};
use serde_json::json;

/// A Next whose notification stream is given to the test.
fn next() -> (u16, mpsc::Receiver<TcpStream>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { return };
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && conn.read(&mut byte).is_ok_and(|n| n > 0) {
                head.push(byte[0]);
            }
            if head.starts_with(b"GET /api/notifications/stream ") {
                let _ = conn.write_all(
                    b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\r\n: connected\n\n",
                );
                let _ = tx.send(conn);
            }
        }
    });
    (port, rx)
}

#[test]
fn a_run_that_next_finished_reaches_the_stream() {
    let world = World::new();
    claudius_core::paths::set_home_override(world.home.clone());
    let cwd = world.project.to_str().unwrap();
    let store = world.home.join(".claude/.claudius");
    std::fs::create_dir_all(&store).unwrap();
    let workspaces =
        json!({"version": 1, "workspaces": [{"id": "wks_a", "name": "A", "rootPath": cwd}]});
    std::fs::write(store.join("workspaces.json"), workspaces.to_string()).unwrap();

    let (port, streams) = next();
    let url = format!("http://127.0.0.1:{port}");
    let env = [("CLAUDIUS_SCHEDULER", "0")];
    let args = ["--next", url.as_str(), "--no-scheduler"];
    let server = Server::spawn_args(&world, &fake_bin(), &args, &env);
    let mut client = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
    write!(
        client,
        "GET /api/notifications/stream HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"
    )
    .unwrap();
    read_until(&mut client, "\"totalUnread\":0", Duration::from_secs(10));
    let mut next = streams
        .recv_timeout(Duration::from_secs(10))
        .expect("Next's stream is followed");

    let row = NewNotification {
        run_id: Some("run-1".into()),
        job_id: Some("job-1".into()),
        kind: "scheduled_run_finished".into(),
        title: "Nightly finished".into(),
        ..Default::default()
    };
    let row = insert_notification(cwd, "wks_a", &row, &|| 1_000.0, &|| "n-1".into())
        .unwrap()
        .unwrap();
    let event = json!({"type": "notification", "notification": row.to_json()});
    write!(
        next,
        "data: {{\"type\":\"state\",\"version\":99}}\n\ndata: {event}\n\n"
    )
    .unwrap();
    let got = read_until(&mut client, "\"totalUnread\":1", Duration::from_secs(10));
    assert!(got.contains("Nightly finished"), "{got}");
    assert!(!got.contains("\"version\":99"), "{got}");
}
