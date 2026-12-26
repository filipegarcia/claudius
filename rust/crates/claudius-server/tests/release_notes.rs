//! U14e3: `/release-notes.json` (`public/release-notes.json`, which
//! `scripts/release-notes.mjs` writes and `loadReleaseNotes` reads) on an
//! engine with no static UI and no Next behind it: the native app's
//! in-process engine (`claudius-app`'s `Engine`, `AppState::new` with no
//! proxy) and `claudius --no-next --no-ui`. It used to be the proxy's 404,
//! so the native Release notes page always said the build had no notes.
//!
//! Requests go through the real router as `InProcessTransport` sends them
//! (`app(state).oneshot(req)`).
//! - The build's own copy (build.rs) answers, byte for byte, when the tree
//!   had `public/release-notes.json`; without one, the 404 stays.
//! - A copy answers with the status and headers the static UI's memory
//!   export gives the same file (N05).
//! - A static UI (`--ui-dir`, `embed-ui`) and Next still serve their own
//!   file, as before.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use axum::body::Body;
use axum::http::{HeaderMap, Request};
use axum::routing::any;
use bytes::Bytes;
use claudius_core::session_manager::SessionManager;
use claudius_server::static_ui::{self, MemoryUi, RELEASE_NOTES, StaticUi};
use claudius_server::{AppState, app, proxy::Proxy};
use http_body_util::BodyExt;
use sha2::{Digest, Sha256};
use tower::ServiceExt;

/// A `release-notes.json` as `scripts/release-notes.mjs` writes it.
const FILE: &[u8] = br#"{"version":1,"head":"v0.3.12.1","releases":[{"tag":"v0.3.12.1","previous":"v0.3.12.0","date":"2026-01-03T00:00:00Z","commits":[{"sha":"b1","subject":"feat(chat): a feature"}]}]}
"#;

/// The proxy's answer with no Next (`proxy::handler`).
const NO_NEXT: &str = "not found (no Next upstream configured)";

/// A request: its method, target and headers.
type Case<'a> = (&'a str, &'a str, &'a [(&'a str, &'a str)]);

#[derive(Debug, PartialEq)]
struct Answer {
    status: u16,
    headers: HeaderMap,
    body: Bytes,
}

impl Answer {
    fn header(&self, name: &str) -> &str {
        self.headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
    }
}

/// The engine as `claudius-app` builds it: no proxy, no UI.
fn engine() -> AppState {
    AppState::new(Arc::new(SessionManager::default()), None, false)
}

async fn fetch(state: AppState, method: &str, target: &str, headers: &[(&str, &str)]) -> Answer {
    let mut req = Request::builder()
        .method(method)
        .uri(target)
        .header("host", "127.0.0.1");
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let res = app(state)
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status().as_u16();
    let headers = res.headers().clone();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    Answer {
        status,
        headers,
        body,
    }
}

async fn get(state: AppState, target: &str) -> Answer {
    fetch(state, "GET", target, &[]).await
}

fn etag(data: &[u8]) -> String {
    let sha: [u8; 32] = Sha256::digest(data).into();
    let hex: String = sha.iter().map(|b| format!("{b:02x}")).collect();
    format!("\"{hex}\"")
}

/// `public/release-notes.json` in this tree, which build.rs builds in.
fn source_file() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../public/release-notes.json")
}

fn export_fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/static-export")
}

#[tokio::test]
async fn the_engine_answers_the_notes_built_into_it() {
    let source = std::fs::read(source_file()).ok();
    // build.rs builds the file in whenever the tree has it (compared by
    // hash: the real file is ~200 KB).
    assert_eq!(
        static_ui::bundled_release_notes().map(etag),
        source.as_deref().map(etag),
        "the built-in copy of {}",
        source_file().display()
    );
    let r = get(engine(), RELEASE_NOTES).await;
    let Some(source) = source else {
        // A tree without the file (a fresh clone, CI): the 404 as before.
        assert_eq!((r.status, &r.body[..]), (404, NO_NEXT.as_bytes()));
        return;
    };
    assert_eq!(r.status, 200, "{:?}", r.headers);
    assert!(r.body == source, "not the file byte for byte");
    assert_eq!(
        (
            r.header("content-type"),
            r.header("cache-control"),
            r.header("content-length"),
            r.header("etag"),
        ),
        (
            "application/json; charset=utf-8",
            "public, max-age=0",
            source.len().to_string().as_str(),
            etag(&source).as_str(),
        )
    );
    // Its mtime when it was built in, as rust-embed records the `embed-ui`
    // files'.
    let mtime = std::fs::metadata(source_file())
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let lm = httpdate::fmt_http_date(UNIX_EPOCH + Duration::from_secs(mtime));
    assert_eq!(r.header("last-modified"), lm);
    let since = fetch(
        engine(),
        "GET",
        RELEASE_NOTES,
        &[("if-modified-since", &lm)],
    )
    .await;
    assert_eq!((since.status, since.body.len()), (304, 0));
}

#[tokio::test]
async fn a_copy_answers_as_the_static_ui_serves_the_file() {
    let notes = engine().with_release_notes(Some(Bytes::from_static(FILE)));
    let mut files = MemoryUi::new();
    files.insert("release-notes.json", FILE, None);
    let ui = engine()
        .with_release_notes(None)
        .with_ui(Some(StaticUi::from_memory(files)));
    let tag = etag(FILE);
    let weak = format!("W/{tag}");
    let cases: [Case; 6] = [
        ("GET", RELEASE_NOTES, &[]),
        ("GET", "/release-notes.json?v=2", &[]),
        ("HEAD", RELEASE_NOTES, &[]),
        ("GET", RELEASE_NOTES, &[("if-none-match", &tag)]),
        ("GET", RELEASE_NOTES, &[("if-none-match", &weak)]),
        ("POST", RELEASE_NOTES, &[]),
    ];
    let mut statuses = Vec::new();
    for (method, target, headers) in cases {
        let got = fetch(notes.clone(), method, target, headers).await;
        let want = fetch(ui.clone(), method, target, headers).await;
        assert_eq!(got, want, "{method} {target} {headers:?}");
        statuses.push(got.status);
    }
    assert_eq!(statuses, [200, 200, 200, 304, 304, 405]);
    let r = get(notes.clone(), RELEASE_NOTES).await;
    assert_eq!(&r.body[..], FILE);
    assert_eq!(
        (r.header("content-type"), r.header("etag")),
        ("application/json; charset=utf-8", tag.as_str())
    );
    let head = fetch(notes.clone(), "HEAD", RELEASE_NOTES, &[]).await;
    assert_eq!(
        (head.body.len(), head.header("content-length")),
        (0, FILE.len().to_string().as_str())
    );
    let post = fetch(notes, "POST", RELEASE_NOTES, &[]).await;
    assert_eq!(post.header("allow"), "GET, HEAD");
}

#[tokio::test]
async fn only_the_notes_url_and_only_with_a_copy() {
    // Nothing built in: the proxy's 404, as before.
    let none = engine().with_release_notes(None);
    for (method, body) in [("GET", NO_NEXT), ("HEAD", ""), ("POST", NO_NEXT)] {
        let r = fetch(none.clone(), method, RELEASE_NOTES, &[]).await;
        assert_eq!((r.status, &r.body[..]), (404, body.as_bytes()), "{method}");
    }
    // A copy answers its URL alone.
    let notes = engine().with_release_notes(Some(Bytes::from_static(FILE)));
    for target in [
        "/release-notes.json/",
        "/Release-Notes.json",
        "/release-notes",
        "/x/release-notes.json",
        "/voice-recorder-worklet.js",
    ] {
        let r = get(notes.clone(), target).await;
        assert_eq!(
            (r.status, &r.body[..]),
            (404, NO_NEXT.as_bytes()),
            "{target}"
        );
    }
}

#[tokio::test]
async fn a_static_ui_still_serves_its_own_file() {
    let disk = std::fs::read(export_fixture().join("release-notes.json")).unwrap();
    let dir = || StaticUi::from_dir(&export_fixture()).unwrap();
    let copy = Some(Bytes::from_static(FILE));
    // The export on disk: its own file, exactly as without a copy.
    let today = get(
        engine().with_release_notes(None).with_ui(Some(dir())),
        RELEASE_NOTES,
    )
    .await;
    let now = get(
        engine()
            .with_release_notes(copy.clone())
            .with_ui(Some(dir())),
        RELEASE_NOTES,
    )
    .await;
    assert_eq!(now, today);
    assert_eq!((now.status, &now.body[..]), (200, &disk[..]));
    assert!(!now.header("last-modified").is_empty());
    // The export in memory: the same.
    let mut files = MemoryUi::new();
    files.insert("release-notes.json", "{\"in\":\"memory\"}\n", None);
    let r = get(
        engine()
            .with_release_notes(copy.clone())
            .with_ui(Some(StaticUi::from_memory(files))),
        RELEASE_NOTES,
    )
    .await;
    assert_eq!(
        (r.status, &r.body[..]),
        (200, &b"{\"in\":\"memory\"}\n"[..])
    );
    // An export without the file is a build without notes: its bare 404.
    let r = get(
        engine()
            .with_release_notes(copy)
            .with_ui(Some(StaticUi::from_memory(MemoryUi::new()))),
        RELEASE_NOTES,
    )
    .await;
    assert_eq!(
        (r.status, r.body.len(), r.header("cache-control")),
        (404, 0, "no-cache")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn next_still_serves_its_own_file() {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    let next = axum::Router::new().fallback(any(|| async { "from-next" }));
    tokio::spawn(async move { axum::serve(l, next).await.unwrap() });
    let proxy = Arc::new(Proxy::new(&format!("http://{addr}")).unwrap());
    let state = AppState::new(Arc::new(SessionManager::default()), Some(proxy), false)
        .with_release_notes(Some(Bytes::from_static(FILE)));
    let r = get(state, RELEASE_NOTES).await;
    assert_eq!((r.status, &r.body[..]), (200, &b"from-next"[..]));
}
