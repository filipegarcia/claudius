//! N05: the static UI on the real router, from a directory (`--ui-dir`,
//! tower-http's `ServeFile`) and from memory (what the `embed-ui` feature
//! builds), behind N02's page rules.
//!
//! `fixtures/static-export` stands in for N04's export, which can't be built
//! here: the tree `next build` writes with `output: "export"` (Next 16.4,
//! `trailingSlash: false`, `export/index.js`) once each dynamic segment is
//! prerendered with one placeholder (`__ws__`, `__sid__`, `__cust__`). Each
//! page has `<p>.html`, its navigation payload `<p>.txt` and, for some, the
//! prefetch segments `<p>/__next.<key>.txt` (`segment-value-encoding.js`:
//! the key's `/` become `.`, a dynamic segment is `$d$<param>`). The root's
//! files are `index.html` / `index.txt` / `__next.*.txt`; the built-in
//! not-found page is `_not-found.html` and `404.html`. Every HTML file ends
//! with `<!-- fixture page: <route> -->` and every `.txt` names its route,
//! so a test can tell which file answered. The bare `[[...rest]]` stubs are
//! exported with their empty match (`sessions.html`, `dev.html`).
//!
//! The scenarios share one world (`paths::set_home_override` is
//! process-wide): one workspace, one customization, never changed.

mod common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::routing::any;
use claudius_core::session_manager::SessionManager;
use claudius_core::{customizations, paths, workspaces};
use claudius_server::static_ui::{MemoryUi, StaticUi};
use claudius_server::{AppState, app, proxy::Proxy};
use common::{Response, exchange};

const SID: &str = "0f8b5a1e-1111-4222-8333-944445555666";
const MAIN_JS: &str = "/_next/static/chunks/main-app-3a4b5c6d7e8f9a0b.js";
/// What the memory backend reports as every file's mtime.
const MEMORY_MTIME: u64 = 1_700_000_000;

struct World {
    _root: tempfile::TempDir,
    ws: String,
    cust: String,
}

fn world() -> &'static World {
    static WORLD: OnceLock<World> = OnceLock::new();
    WORLD.get_or_init(|| {
        let root = tempfile::tempdir().unwrap();
        let (home, config) = (root.path().join("home"), root.path().join("config"));
        let project = root.path().join("project");
        for d in [&home, &config, &project] {
            std::fs::create_dir_all(d).unwrap();
        }
        paths::set_home_override(home);
        paths::set_config_dir_override(config);
        let ws = workspaces::create(workspaces::NewWorkspace {
            name: "Proj".into(),
            root_path: project.canonicalize().unwrap().display().to_string(),
            icon: None,
            defaults: None,
        })
        .unwrap()
        .id;
        let cust = customizations::Store::from_env()
            .create_customization_record("Fixture")
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        World {
            _root: root,
            ws,
            cust,
        }
    })
}

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/static-export")
}

/// The fixture as the `embed-ui` feature would hold it.
fn memory_ui() -> StaticUi {
    fn walk(root: &Path, dir: &Path, ui: &mut MemoryUi) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, ui);
            } else {
                let name = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .to_owned();
                let mtime = UNIX_EPOCH + Duration::from_secs(MEMORY_MTIME);
                ui.insert(name, std::fs::read(&path).unwrap(), Some(mtime));
            }
        }
    }
    let mut ui = MemoryUi::new();
    walk(&fixture(), &fixture(), &mut ui);
    assert!(ui.len() > 90, "{}", ui.len());
    StaticUi::from_memory(ui)
}

fn dir_ui() -> StaticUi {
    StaticUi::from_dir(&fixture()).unwrap()
}

/// Both backends, by name.
fn backends() -> [(&'static str, StaticUi); 2] {
    [("dir", dir_ui()), ("memory", memory_ui())]
}

/// The real router on a port, on its own runtime, with `ui` and optionally
/// a Next upstream.
fn start(ui: StaticUi, next: Option<String>) -> u16 {
    world();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let proxy = next.map(|n| Arc::new(Proxy::new(&n).unwrap()));
            let state =
                AppState::new(Arc::new(SessionManager::default()), proxy, false).with_ui(Some(ui));
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            tx.send(l.local_addr().unwrap().port()).unwrap();
            axum::serve(l, app(state)).await.unwrap();
        });
    });
    rx.recv().unwrap()
}

/// A stub Next that says so, on its own runtime.
fn start_next() -> String {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            tx.send(l.local_addr().unwrap()).unwrap();
            let next = axum::Router::new().fallback(any(|| async { "from-next" }));
            axum::serve(l, next).await.unwrap();
        });
    });
    format!("http://{}", rx.recv().unwrap())
}

/// One raw request, exactly as written (no client normalizes the target).
fn req(port: u16, method: &str, target: &str, headers: &[(&str, &str)]) -> Response {
    let mut raw = format!("{method} {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n");
    for (k, v) in headers {
        raw.push_str(&format!("{k}: {v}\r\n"));
    }
    raw.push_str("Connection: close\r\n\r\n");
    exchange(port, raw.as_bytes())
}

fn get(port: u16, target: &str) -> Response {
    req(port, "GET", target, &[])
}

/// A GET whose cookie already names the workspace, so no `Set-Cookie`.
fn get_in(port: u16, target: &str) -> Response {
    let cookie = format!("claudius.workspace={}", world().ws);
    req(port, "GET", target, &[("Cookie", &cookie)])
}

fn h<'a>(r: &'a Response, name: &str) -> &'a str {
    r.header(name).unwrap_or("")
}

/// The fixture route an HTML answer came from.
fn page_route(r: &Response) -> String {
    let text = r.text();
    let start = text.find("<!-- fixture page: ").expect(&text) + "<!-- fixture page: ".len();
    text[start..text[start..].find(" -->").unwrap() + start].to_owned()
}

#[test]
fn documents_map_onto_the_placeholder_files() {
    let World { ws, cust, .. } = world();
    for (backend, ui) in backends() {
        let port = start(ui, None);
        for (target, route) in [
            (format!("/{ws}"), "/[workspaceId]"),
            (format!("/{ws}?session=abc"), "/[workspaceId]"),
            (format!("/{ws}/git"), "/[workspaceId]/git"),
            (
                format!("/{ws}/git/file?path=a.ts&mode=staged"),
                "/[workspaceId]/git/file",
            ),
            (format!("/{ws}/sessions"), "/[workspaceId]/sessions"),
            (
                format!("/{ws}/sessions/{SID}"),
                "/[workspaceId]/sessions/[id]",
            ),
            (
                format!("/{ws}/dev/chat-empty"),
                "/[workspaceId]/dev/chat-empty",
            ),
            (format!("/{ws}/mcp"), "/[workspaceId]/mcp"),
            // A static sibling wins over the placeholder.
            ("/customize/settings".into(), "/customize/settings"),
            (format!("/customize/{cust}"), "/customize/[id]"),
            // The detail page never redirects; it says "not found" itself.
            ("/customize/cust_000000000000".into(), "/customize/[id]"),
            (format!("/customize/{cust}/chat"), "/customize/[id]/chat"),
            ("/customize".into(), "/customize"),
            ("/settings".into(), "/settings"),
            ("/doctor".into(), "/doctor"),
        ] {
            let r = get_in(port, &target);
            assert_eq!(r.status, 200, "{backend} {target}\n{}", r.head);
            assert_eq!(page_route(&r), route, "{backend} {target}");
            assert_eq!(
                h(&r, "content-type"),
                "text/html; charset=utf-8",
                "{backend} {target}"
            );
            assert_eq!(h(&r, "cache-control"), "no-cache", "{backend} {target}");
            assert_eq!(r.header("set-cookie"), None, "{backend} {target}");
        }
        // R3 still writes the URL's id back, on a served page too.
        let r = get(port, &format!("/{ws}/git"));
        assert_eq!(r.status, 200, "{backend}");
        assert!(
            h(&r, "set-cookie").starts_with(&format!("claudius.workspace={ws}; Path=/; Expires=")),
            "{backend}: {}",
            r.head
        );
    }
}

#[test]
fn the_rules_answer_before_any_file() {
    let World { ws, .. } = world();
    for (backend, ui) in backends() {
        let port = start(ui, None);
        for (target, location) in [
            // R1, R2 (cookie, then the active workspace), R5, R6.
            ("/?session=abc".to_owned(), format!("/{ws}?session=abc")),
            ("/git?x=1".into(), format!("/{ws}/git?x=1")),
            (
                "/sessions/deep/er".into(),
                format!("/{ws}/sessions/deep/er"),
            ),
            ("/dev/chat-empty".into(), format!("/{ws}/dev/chat-empty")),
            ("/welcome?a=1".into(), "/".into()),
            (
                "/customize/cust_000000000000/chat".into(),
                "/customize".into(),
            ),
            // R4: an id the store doesn't have.
            ("/wks_abcdef012345/git?a=1".into(), "/".into()),
        ] {
            let r = get(port, &target);
            assert_eq!(
                (r.status, h(&r, "location")),
                (307, location.as_str()),
                "{backend} {target}"
            );
        }
        // HEAD is a page render too (the router's prefetch probe).
        let r = req(port, "HEAD", "/", &[]);
        assert_eq!(
            (r.status, h(&r, "location")),
            (307, format!("/{ws}").as_str()),
            "{backend}"
        );
    }
}

#[test]
fn router_payloads_map_and_keep_their_suffix_on_redirect() {
    let World { ws, .. } = world();
    for (backend, ui) in backends() {
        let port = start(ui, None);
        for (target, file_route) in [
            (
                format!("/{ws}.txt"),
                "/[workspaceId]\",\"payload\":\"navigation",
            ),
            (
                format!("/{ws}/git.txt?_rsc=1x2y3"),
                "/[workspaceId]/git\",\"payload\":\"navigation",
            ),
            (
                format!("/{ws}/sessions/{SID}.txt"),
                "/[workspaceId]/sessions/[id]\",\"payload\":\"navigation",
            ),
            (
                format!("/{ws}/git/__next.$d$workspaceId.git.__PAGE__.txt?_rsc=a"),
                "/[workspaceId]/git\",\"payload\":\"segment /$d$workspaceId/git/__PAGE__",
            ),
            // The router may percent-encode the key; the file is decoded.
            (
                format!("/{ws}/git/__next.%24d%24workspaceId.git.__PAGE__.txt"),
                "/[workspaceId]/git\",\"payload\":\"segment /$d$workspaceId/git/__PAGE__",
            ),
            (
                format!("/{ws}/__next._tree.txt"),
                "/[workspaceId]\",\"payload\":\"segment /_tree",
            ),
            (
                format!("/{ws}/sessions/{SID}/__next._tree.txt"),
                "/[workspaceId]/sessions/[id]\",\"payload\":\"segment /_tree",
            ),
            (
                "/customize/settings.txt".into(),
                "/customize/settings\",\"payload\":\"navigation",
            ),
            (
                format!("/customize/{}/chat/__next._tree.txt", world().cust),
                "/customize/[id]/chat\",\"payload\":\"segment /_tree",
            ),
        ] {
            let r = get_in(port, &target);
            assert_eq!(r.status, 200, "{backend} {target}\n{}", r.head);
            assert!(
                r.text().contains(&format!("\"route\":\"{file_route}\"")),
                "{backend} {target}: {}",
                r.text()
            );
            assert_eq!(
                h(&r, "content-type"),
                "text/plain; charset=utf-8",
                "{backend} {target}"
            );
            assert_eq!(h(&r, "cache-control"), "no-cache", "{backend} {target}");
        }
        // N02's rules run on the page and the suffix comes back.
        for (target, location) in [
            (
                "/index.txt?session=x".to_owned(),
                format!("/{ws}.txt?session=x"),
            ),
            (
                "/__next._tree.txt?_rsc=1".into(),
                format!("/{ws}/__next._tree.txt?_rsc=1"),
            ),
            ("/git.txt".into(), format!("/{ws}/git.txt")),
            (
                "/git/__next._tree.txt".into(),
                format!("/{ws}/git/__next._tree.txt"),
            ),
            (
                "/sessions/abc.txt?_rsc=z".into(),
                format!("/{ws}/sessions/abc.txt?_rsc=z"),
            ),
            ("/welcome.txt?_rsc=1&a=2".into(), "/index.txt?_rsc=1".into()),
            (
                "/welcome/__next._tree.txt".into(),
                "/__next._tree.txt".into(),
            ),
            (
                "/customize/cust_000000000000/chat.txt".into(),
                "/customize.txt".into(),
            ),
            ("/wks_abcdef012345/git.txt".into(), "/index.txt".into()),
        ] {
            let r = get(port, &target);
            assert_eq!(
                (r.status, h(&r, "location")),
                (307, location.as_str()),
                "{backend} {target}"
            );
        }
        // R3 on a payload: a soft navigation keeps the cookie in sync.
        let r = get(port, &format!("/{ws}/git.txt"));
        assert_eq!(r.status, 200, "{backend}");
        assert!(
            h(&r, "set-cookie").starts_with(&format!("claudius.workspace={ws};")),
            "{backend}"
        );
        let r = get(port, "/wks_abcdef012345/git.txt");
        assert!(
            h(&r, "set-cookie").starts_with("claudius.workspace=wks_abcdef012345;"),
            "{backend}"
        );
        // A payload miss is a bare 404: the router then loads the document.
        for target in [
            format!("/{ws}/nope.txt"),
            format!("/{ws}/nope/__next._tree.txt"),
            "/_not-found.txt".into(),
        ] {
            let r = get_in(port, &target);
            assert_eq!(
                (r.status, r.body.len(), h(&r, "cache-control")),
                (404, 0, "no-cache"),
                "{backend} {target}"
            );
        }
    }
}

#[test]
fn assets_get_their_type_and_cache_policy() {
    for (backend, ui) in backends() {
        let port = start(ui, None);
        for (target, ctype, cache, body) in [
            (MAIN_JS, "application/javascript; charset=utf-8", "public, max-age=31536000, immutable", &b"/* fixture main-app */\n"[..]),
            (
                "/_next/static/chunks/app/%5BworkspaceId%5D/git/page-0f1e2d3c4b5a6978.js",
                "application/javascript; charset=utf-8",
                "public, max-age=31536000, immutable",
                b"/* fixture app/[workspaceId]/git/page */\n",
            ),
            ("/_next/static/css/0c1d2e3f4a5b6c7d.css", "text/css; charset=utf-8", "public, max-age=31536000, immutable", b"body{margin:0}/* fixture css */\n"),
            ("/_next/static/media/e4af272ccee01ff0-s.p.woff2", "font/woff2", "public, max-age=31536000, immutable", b"wOF2\x00\x01\x00\x00fixture-font"),
            ("/_next/static/fixture-build/_buildManifest.js", "application/javascript; charset=utf-8", "public, max-age=31536000, immutable", b"/* fixture build manifest */\n"),
            ("/icon.svg?icon.0a1b2c3d.svg", "image/svg+xml", "public, max-age=0", b"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 16 16\"><!-- fixture icon --></svg>\n"),
            ("/apple-icon.png", "image/png", "public, max-age=0", b"\x89PNG\r\n\x1a\nfixture-apple-icon"),
            ("/release-notes.json", "application/json; charset=utf-8", "public, max-age=0", b"{\"fixture\":\"release-notes\"}\n"),
            ("/voice-recorder-worklet.js", "application/javascript; charset=utf-8", "public, max-age=0", b"/* fixture public worklet */\n"),
        ] {
            let r = get(port, target);
            assert_eq!(r.status, 200, "{backend} {target}\n{}", r.head);
            assert_eq!((h(&r, "content-type"), h(&r, "cache-control")), (ctype, cache), "{backend} {target}");
            assert_eq!(r.body, body, "{backend} {target}");
            assert_eq!(h(&r, "content-length"), body.len().to_string(), "{backend} {target}");
        }
        // A missing asset is a bare 404, not the not-found page.
        for target in [
            "/_next/static/chunks/missing.js",
            "/favicon.ico",
            "/welcome.html",
            "/404.html",
        ] {
            let r = get(port, target);
            assert_eq!(
                (r.status, r.body.len(), h(&r, "cache-control")),
                (404, 0, "no-cache"),
                "{backend} {target}"
            );
        }
    }
}

#[test]
fn unknown_pages_get_the_not_found_page() {
    let World { ws, .. } = world();
    let page_404 = std::fs::read(fixture().join("404.html")).unwrap();
    for (backend, ui) in backends() {
        let port = start(ui, None);
        for target in [
            format!("/{ws}/nope"),
            format!("/{ws}/git/file/deeper"),
            format!("/{ws}/sessions/{SID}/x"),
            "/nope".into(),
            // Not the minted id shape: no workspace page behind it.
            "/wks_0123/git".into(),
            // Next has no route at these.
            "/404".into(),
            "/_not-found".into(),
            "/__ws__/git".into(),
            "/_next/static/chunks".into(),
            "/customize/a/b/c".into(),
        ] {
            let r = get_in(port, &target);
            assert_eq!(r.status, 404, "{backend} {target}\n{}", r.head);
            assert_eq!(r.body, page_404, "{backend} {target}");
            assert_eq!(
                page_route(&r),
                "/_not-found (404.html)",
                "{backend} {target}"
            );
            assert_eq!(
                (h(&r, "content-type"), h(&r, "cache-control")),
                ("text/html; charset=utf-8", "no-cache")
            );
        }
        let r = req(port, "HEAD", &format!("/{ws}/nope"), &[]);
        assert_eq!((r.status, r.body.len()), (404, 0), "{backend}");
        assert_eq!(
            h(&r, "content-length"),
            page_404.len().to_string(),
            "{backend}"
        );
    }
}

#[test]
fn a_trailing_slash_is_dropped_first() {
    let World { ws, .. } = world();
    let port = start(dir_ui(), None);
    for (target, location) in [
        (format!("/{ws}/git/?a=1"), format!("/{ws}/git?a=1")),
        (format!("/{ws}/"), format!("/{ws}")),
        ("/welcome/".into(), "/welcome".into()),
        ("/a//b//".into(), "/a/b".into()),
        // Never a protocol-relative `Location`.
        ("//evil.example/".into(), "/evil.example".into()),
        ("/api/x/".into(), "/api/x".into()),
        (format!("/{ws}/git.txt/"), format!("/{ws}/git.txt")),
    ] {
        let r = get(port, &target);
        assert_eq!(
            (r.status, h(&r, "location")),
            (308, location.as_str()),
            "{target}"
        );
        assert_eq!(h(&r, "refresh"), format!("0;url={location}"), "{target}");
        assert_eq!(r.text(), location, "{target}");
        // Next's redirect runs before its proxy: no cookie yet.
        assert_eq!(r.header("set-cookie"), None, "{target}");
    }
    // POST too, as Next's redirect matches any method.
    let r = req(port, "POST", "/x/", &[("Content-Length", "0")]);
    assert_eq!((r.status, h(&r, "location")), (308, "/x"));
}

#[test]
fn files_on_disk_revalidate_with_last_modified() {
    let World { ws, .. } = world();
    let port = start(dir_ui(), None);
    let target = format!("/{ws}/git");
    let first = get_in(port, &target);
    let lm = h(&first, "last-modified").to_owned();
    assert!(httpdate::parse_http_date(&lm).is_ok(), "{}", first.head);
    let r = req(port, "GET", &target, &[("If-Modified-Since", &lm)]);
    assert_eq!(
        (r.status, r.body.len(), h(&r, "cache-control")),
        (304, 0, "no-cache"),
        "{}",
        r.head
    );
    let old = httpdate::fmt_http_date(UNIX_EPOCH + Duration::from_secs(1_000_000_000));
    let r = req(port, "GET", &target, &[("If-Modified-Since", &old)]);
    assert_eq!(r.status, 200);
    // `If-Unmodified-Since` in the past: 412.
    let r = req(port, "GET", MAIN_JS, &[("If-Unmodified-Since", &old)]);
    assert_eq!(r.status, 412, "{}", r.head);
    let r = req(port, "HEAD", MAIN_JS, &[]);
    assert_eq!((r.status, r.body.len()), (200, 0));
    assert_eq!(h(&r, "content-length"), "23");
    assert_eq!(
        h(&r, "content-type"),
        "application/javascript; charset=utf-8"
    );
    assert_eq!(
        h(&r, "cache-control"),
        "public, max-age=31536000, immutable"
    );
    let r = req(port, "GET", MAIN_JS, &[("Range", "bytes=3-9")]);
    assert_eq!(
        (r.status, r.body.as_slice()),
        (206, &b"fixture"[..]),
        "{}",
        r.head
    );
    assert_eq!(
        h(&r, "content-type"),
        "application/javascript; charset=utf-8"
    );
}

#[test]
fn embedded_files_revalidate_with_their_etag() {
    let World { ws, .. } = world();
    let port = start(memory_ui(), None);
    let target = format!("/{ws}/git");
    let first = get_in(port, &target);
    let etag = h(&first, "etag").to_owned();
    let html = std::fs::read(fixture().join("__ws__/git.html")).unwrap();
    let sha: String = <sha2::Sha256 as sha2::Digest>::digest(&html)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(etag, format!("\"{sha}\""));
    let lm = httpdate::fmt_http_date(UNIX_EPOCH + Duration::from_secs(MEMORY_MTIME));
    assert_eq!(h(&first, "last-modified"), lm);
    for headers in [
        vec![("If-None-Match", etag.as_str())],
        vec![("If-None-Match", &format!("W/{etag}"))],
        vec![("If-Modified-Since", lm.as_str())],
    ] {
        let r = req(port, "GET", &target, &headers);
        assert_eq!((r.status, r.body.len()), (304, 0), "{headers:?}");
        assert_eq!(
            (h(&r, "etag"), h(&r, "cache-control")),
            (etag.as_str(), "no-cache")
        );
    }
    // A changed file (another tag) wins over a matching date.
    let r = req(
        port,
        "GET",
        &target,
        &[("If-None-Match", "\"old\""), ("If-Modified-Since", &lm)],
    );
    assert_eq!(r.status, 200);
    let r = req(port, "HEAD", MAIN_JS, &[]);
    assert_eq!(
        (r.status, r.body.len(), h(&r, "content-length")),
        (200, 0, "23")
    );
    assert_eq!(
        h(&r, "content-type"),
        "application/javascript; charset=utf-8"
    );
    let later = httpdate::fmt_http_date(SystemTime::now());
    let r = req(port, "GET", MAIN_JS, &[("If-Modified-Since", &later)]);
    assert_eq!(
        (r.status, h(&r, "cache-control")),
        (304, "public, max-age=31536000, immutable")
    );
}

#[test]
fn other_methods_get_a_405_on_a_file() {
    let World { ws, .. } = world();
    for (backend, ui) in backends() {
        let port = start(ui, None);
        // `/` too: R1 is a page rule, so a POST is the root shell's 405.
        for target in [
            format!("/{ws}/git"),
            MAIN_JS.into(),
            format!("/{ws}/git.txt"),
            "/".into(),
        ] {
            let r = req(port, "POST", &target, &[("Content-Length", "0")]);
            assert_eq!(
                (r.status, h(&r, "allow")),
                (405, "GET, HEAD"),
                "{backend} {target}"
            );
        }
        // The page rules are GET/HEAD's; R3 still writes the cookie.
        let r = req(port, "DELETE", &format!("/{ws}/git"), &[]);
        assert_eq!(r.status, 405, "{backend}");
        assert!(
            h(&r, "set-cookie").starts_with(&format!("claudius.workspace={ws};")),
            "{backend}"
        );
        let r = req(
            port,
            "POST",
            &format!("/{ws}/nope"),
            &[("Content-Length", "0")],
        );
        assert_eq!(r.status, 404, "{backend}");
    }
}

#[test]
fn only_api_misses_reach_the_proxy() {
    let World { ws, .. } = world();
    let port = start(dir_ui(), Some(start_next()));
    let r = get(port, "/api/not-ported-yet?x=1");
    assert_eq!((r.status, r.text().as_str()), (200, "from-next"));
    for target in [
        format!("/{ws}/git"),
        MAIN_JS.into(),
        format!("/{ws}/nope"),
        "/api".into(),
    ] {
        let r = get_in(port, &target);
        assert_ne!(r.text(), "from-next", "{target}");
    }
    // Ported routes are still Rust's.
    assert_eq!(get(port, "/api/rust/health").status, 200);
    // Without an upstream, the proxy's own 404.
    let port = start(dir_ui(), None);
    let r = get(port, "/api/not-ported-yet");
    assert_eq!(
        (r.status, r.text().as_str()),
        (404, "not found (no Next upstream configured)")
    );
}

/// Nothing outside the export: `fixtures/` next to it holds other files
/// (`community_golden.json`), and the crate's `Cargo.toml` is above that.
#[test]
fn no_path_leaves_the_export() {
    let World { ws, .. } = world();
    let secret = std::fs::read_to_string(fixture().join("../community_golden.json")).unwrap();
    let probe = &secret[..secret.len().min(40)];
    for (backend, ui) in backends() {
        let port = start(ui, None);
        for target in [
            "/../community_golden.json".to_owned(),
            "/../../Cargo.toml".into(),
            "/_next/../../community_golden.json".into(),
            "/_next/static/../../../community_golden.json".into(),
            "/%2e%2e/community_golden.json".into(),
            "/%2E%2E/%2e%2e/Cargo.toml".into(),
            "/..%2fcommunity_golden.json".into(),
            "/%2e%2e%2fcommunity_golden.json".into(),
            "/_next/%2e%2e%2f%2e%2e%2fcommunity_golden.json".into(),
            "/%5c..%5ccommunity_golden.json".into(),
            "/..%5ccommunity_golden.json".into(),
            "/..\\community_golden.json".into(),
            "//etc/passwd".into(),
            "/etc/passwd".into(),
            "/%2fetc%2fpasswd".into(),
            "/static-export/../community_golden.json".into(),
            format!("/{ws}/..%2f..%2fcommunity_golden.json"),
            format!("/{ws}/../../community_golden.json.txt"),
            format!("/{ws}/git/__next.%2f..%2f..%2f..%2fcommunity_golden.json.txt"),
            format!("/{ws}/git/__next..%5c..%5ccommunity_golden.json.txt"),
            "/../community_golden".into(),
            "/%2e%2e/community_golden.txt".into(),
            "/x%00/../community_golden.json".into(),
        ] {
            let r = get_in(port, &target);
            assert_ne!(r.status, 200, "{backend} {target}");
            let body = String::from_utf8_lossy(&r.body);
            assert!(!body.contains(probe), "{backend} {target}");
            assert!(!body.contains("[package]"), "{backend} {target}");
        }
        // An absolute-form request target is its path (`/etc/passwd`).
        let r = get_in(port, "http://127.0.0.1/../../community_golden.json");
        assert_ne!(r.status, 200, "{backend}");
    }
}

#[test]
fn the_ui_dir_must_be_a_directory() {
    assert!(StaticUi::from_dir(&fixture().join("404.html")).is_err());
    assert!(StaticUi::from_dir(&fixture().join("missing")).is_err());
    assert!(StaticUi::from_dir(Path::new("/")).is_err());
    // A relative path is the cwd's, and a trailing slash doesn't matter.
    let ui = StaticUi::from_dir(Path::new("tests/fixtures/static-export/")).unwrap();
    assert_eq!(ui.describe(), fixture().to_str().unwrap());
}

/// The `embed-ui` build: whatever export it embedded answers, and a page
/// miss is its `404.html` (build.rs refuses an export without one). With
/// `CLAUDIUS_UI_EMBED_DIR` at the fixture, the fixture's pages too.
#[cfg(feature = "embed-ui")]
#[test]
fn the_embedded_ui_serves_pages() {
    let World { ws, .. } = world();
    let ui = claudius_server::static_ui::embedded().expect("embed-ui");
    let port = start(ui, None);
    let r = get_in(port, &format!("/{ws}/definitely-not-a-page"));
    assert_eq!(
        (r.status, h(&r, "content-type")),
        (404, "text/html; charset=utf-8")
    );
    assert!(!r.body.is_empty());
    // build.rs's folder, which it hands to every target of the crate.
    let folder = Path::new(env!("CLAUDIUS_UI_EMBED_FOLDER"));
    if folder == fixture().canonicalize().unwrap() {
        let r = get_in(port, &format!("/{ws}/git"));
        assert_eq!(
            (r.status, page_route(&r)),
            (200, "/[workspaceId]/git".to_owned())
        );
        assert!(h(&r, "etag").starts_with('"'));
        let r = get(port, MAIN_JS);
        assert_eq!(
            h(&r, "cache-control"),
            "public, max-age=31536000, immutable"
        );
    }
}
