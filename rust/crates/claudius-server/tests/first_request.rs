//! A connection has Node's `headersTimeout` to send its first request
//! (GF892); one that has made a request is never ended for being quiet.
//!
//! In process, on a paused clock: the listener hands out in-memory pipes.

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::middleware::from_fn_with_state;
use axum::routing::get;
use claudius_core::session_manager::SessionManager;
use claudius_server::finish::{Accepted, FIRST_REQUEST, Listener};
use claudius_server::{AppState, request_guard};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, duplex};
use tokio::sync::{Mutex, mpsc};
use tokio::time::{Instant, sleep};

const TOKEN: &str = "test-token-xxxxxxxxxxxxxxxxxxxxx";
const HERE: &str = "127.0.0.1:5000";
const ELSEWHERE: &str = "192.0.2.7:5000";

struct Pipes(mpsc::UnboundedReceiver<(DuplexStream, SocketAddr)>);

impl axum::serve::Listener for Pipes {
    type Io = DuplexStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (DuplexStream, SocketAddr) {
        match self.0.recv().await {
            Some(conn) => conn,
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        Ok(HERE.parse().unwrap())
    }
}

struct Rig {
    connect: mpsc::UnboundedSender<(DuplexStream, SocketAddr)>,
    /// What `/events` sends next.
    events: mpsc::UnboundedSender<&'static str>,
}

impl Rig {
    fn new(waiting: usize) -> Rig {
        let (connect, pipes) = mpsc::unbounded_channel();
        let (events, rx) = mpsc::unbounded_channel::<&'static str>();
        let rx = Arc::new(Mutex::new(rx));
        let stream = move || async move {
            Body::from_stream(futures::stream::unfold(rx, |rx| async move {
                let next = rx.lock().await.recv().await?;
                Some((Ok::<_, io::Error>(Bytes::from_static(next.as_bytes())), rx))
            }))
        };
        let state = AppState::new(Arc::new(SessionManager::default()), None, false)
            .with_access_token(Some(TOKEN.to_owned()));
        let app = Router::new()
            .route("/", get(|| async { "hello" }))
            .route("/events", get(stream))
            .layer(from_fn_with_state(state, request_guard::layer))
            .into_make_service_with_connect_info::<Accepted>();
        let listener = Listener::with_limits(Pipes(pipes), FIRST_REQUEST, waiting);
        tokio::spawn(async move { axum::serve(listener, app).await });
        Rig { connect, events }
    }

    fn connect(&self, from: &str) -> DuplexStream {
        let (ours, theirs) = duplex(64 * 1024);
        self.connect.send((theirs, from.parse().unwrap())).unwrap();
        ours
    }
}

fn request(path: &str, token: &str) -> String {
    format!("GET {path} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\n\r\n")
}

async fn read_until(io: &mut DuplexStream, end: &str) -> String {
    let mut seen = Vec::new();
    while !String::from_utf8_lossy(&seen).ends_with(end) {
        let byte = io.read_u8().await;
        seen.push(byte.unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&seen))));
    }
    String::from_utf8(seen).unwrap()
}

/// Everything up to the connection's end, and when that came.
async fn rest(io: &mut DuplexStream) -> (String, Duration) {
    let since = Instant::now();
    let mut out = Vec::new();
    let read = io.read_to_end(&mut out);
    let read = tokio::time::timeout(FIRST_REQUEST * 100, read).await;
    read.expect("still open").unwrap();
    (String::from_utf8(out).unwrap(), since.elapsed())
}

fn on_time(took: Duration) {
    let late = Duration::from_secs(1);
    assert!(
        (FIRST_REQUEST..FIRST_REQUEST + late).contains(&took),
        "{took:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_late_first_request_ends_the_connection() {
    let rig = Rig::new(8);
    for from in [HERE, ELSEWHERE] {
        for head in ["", "GET / HTTP/1.1\r\nHos"] {
            let mut io = rig.connect(from);
            io.write_all(head.as_bytes()).await.unwrap();
            on_time(rest(&mut io).await.1);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_head_that_comes_byte_by_byte_has_the_same_time() {
    let rig = Rig::new(8);
    let since = Instant::now();
    let io = rig.connect(HERE);
    let (mut read, mut write) = tokio::io::split(io);
    tokio::spawn(async move {
        let _ = write.write_all(b"GET / HTTP/1.1\r\nX: ").await;
        while write.write_all(b"x").await.is_ok() {
            sleep(Duration::from_secs(1)).await;
        }
    });
    let mut out = Vec::new();
    let read = tokio::time::timeout(FIRST_REQUEST * 100, read.read_to_end(&mut out));
    read.await.expect("still open").unwrap();
    on_time(since.elapsed());
}

#[tokio::test(start_paused = true)]
async fn a_refused_request_is_answered_and_ends_its_connection() {
    let rig = Rig::new(8);
    let mut io = rig.connect(HERE);
    let text = request("/", "another-token-xxxxxxxxxxxxxxx");
    io.write_all(text.as_bytes()).await.unwrap();
    let (answer, took) = rest(&mut io).await;
    assert!(answer.starts_with("HTTP/1.1 401 "), "{answer}");
    assert!(answer.contains("connection: close\r\n"), "{answer}");
    assert!(took < Duration::from_secs(1), "{took:?}");
}

#[tokio::test(start_paused = true)]
async fn a_quiet_stream_goes_on() {
    let rig = Rig::new(8);
    let mut io = rig.connect(ELSEWHERE);
    io.write_all(request("/events", TOKEN).as_bytes())
        .await
        .unwrap();
    rig.events.send("one").unwrap();
    read_until(&mut io, "one\r\n").await;
    sleep(FIRST_REQUEST * 4).await;
    rig.events.send("two").unwrap();
    read_until(&mut io, "two\r\n").await;
}

#[tokio::test(start_paused = true)]
async fn an_idle_connection_serves_its_next_request() {
    let rig = Rig::new(8);
    let mut io = rig.connect(ELSEWHERE);
    for _ in 0..2 {
        io.write_all(request("/", TOKEN).as_bytes()).await.unwrap();
        let answer = read_until(&mut io, "hello").await;
        assert!(answer.starts_with("HTTP/1.1 200 "), "{answer}");
        sleep(FIRST_REQUEST * 4).await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_late_first_request_is_apart_from_the_others() {
    let rig = Rig::new(1);
    let mut first = rig.connect(ELSEWHERE);
    let mut second = rig.connect(ELSEWHERE);
    assert!(rest(&mut second).await.1 < Duration::from_secs(1));
    let mut own = rig.connect(HERE);
    own.write_all(request("/", TOKEN).as_bytes()).await.unwrap();
    read_until(&mut own, "hello").await;
    first
        .write_all(request("/", TOKEN).as_bytes())
        .await
        .unwrap();
    read_until(&mut first, "hello").await;
    let mut third = rig.connect(ELSEWHERE);
    third
        .write_all(request("/", TOKEN).as_bytes())
        .await
        .unwrap();
    read_until(&mut third, "hello").await;
}
