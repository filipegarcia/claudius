//! Flow batch 4, the sessions page (U21i): Playwright specs as native flow
//! tests on the headless driver (`claudius-ui-driver`) over the engine in
//! this process (a temporary HOME and config dir, the fake CLI, the updater
//! off). Each test is one spec, named after it, with the spec's steps and
//! assertions in its order and its lines cited; each runs in a process of
//! its own (`world_extra::own_process`). The conventions are `flow_chat.rs`'s
//! (U21f) and `flow_shell.rs`'s (U21h).
//!
//! The shell is on the engine; the sessions browser's requests go through a
//! canned page (`CannedTransport`, the specs' `page.route`) that falls back
//! to the engine, as `main.rs` wires `TransportSessionsData`.
//!
//! What the native port reads from the model, where GPUI has no text query
//! (the drawn element is checked by its selector): a row's title and account
//! label, the header's error, the list area's message. macOS (the CoreText
//! text system).

#![cfg(target_os = "macos")]

#[path = "support/canned.rs"]
mod canned;
#[path = "support/flow.rs"]
mod flow;
#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;
#[path = "support/world_extra.rs"]
mod world_extra;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use canned::{CannedTransport, Reply};
use claudius_app::data::ShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::sessions::data::SessionsData;
use claudius_app::sessions::list::{RowView, SessionsList};
use claudius_app::sessions::live::TransportSessionsData;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_app::tabs::{current_year, short_id};
use claudius_gpui_theme::ThemeName;
use claudius_transport::{CookieJar, Request, StreamResponse, Transport, TransportError};
use claudius_ui_driver::{Drive as _, app};
use flow::{LIMIT, VIEWPORT, close};
use gpui::{Entity, TestAppContext, VisualTestContext, px, size};
use serde_json::{Value, json};
use world::World;
use world_extra::{own_process, world_env};

// ---- what the specs share -----------------------------------------------------

/// A request on the engine, as `page.request` sends it from workspace
/// `ws`'s page.
fn api(w: &World, ws: &str, req: Request) -> (u16, Value) {
    let t = w.data.page(ws);
    let res = w
        .backend
        .handle()
        .block_on(async move { t.fetch(req).await })
        .unwrap();
    (
        res.status,
        serde_json::from_slice(&res.body).unwrap_or(Value::Null),
    )
}

/// A canned page for a sessions spec: what no route takes goes to the
/// engine (as to the dev server), on a jar of its own, as `main.rs` gives
/// the sessions browser.
fn sessions_routes(w: &World) -> CannedTransport {
    CannedTransport::new(Some(w.backend.transport(Arc::new(CookieJar::new()))))
}

/// A page whose sessions browser sends its requests through `transport`
/// (`TransportSessionsData`, as `main.rs` wires it), the rest of the shell
/// on the engine; over the store file `store` (the same name again is a
/// reload).
fn sessions_page<'a>(
    app: &'a mut TestAppContext,
    w: &World,
    transport: Arc<dyn Transport>,
    store: &str,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let store = LocalStore::open(w.root.path().join(store));
    let data: Arc<dyn ShellData> = w.data.clone();
    let sessions: Arc<dyn SessionsData> =
        Arc::new(TransportSessionsData::new(transport, w.backend.handle()));
    let (shell, cx) =
        claudius_ui_driver::window(app, size(px(VIEWPORT.0), px(VIEWPORT.1)), |window, cx| {
            Shell::with_store(data, Appearance::Fixed(ThemeName::Dark), store, window, cx)
                .with_sessions(sessions, window, cx)
        });
    cx.settle();
    cx.wait_until_real("the workspace", LIMIT, |cx| {
        cx.read(|cx| shell.read(cx).state().active_workspace().is_some())
    });
    (shell, cx)
}

/// `page.goto(url)` on an open page: the URL goes through the redirect
/// rules, as the front door's.
fn goto(shell: &Entity<Shell>, cx: &mut VisualTestContext, url: &str) {
    shell.update(cx, |s, cx| s.open_url(url, cx));
    cx.settle();
}

/// The Sessions page's list, while the page is drawn.
fn listing(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<SessionsList> {
    if !cx.drawn("sessions-screen") {
        return None;
    }
    cx.read(|cx| shell.read(cx).sessions_screen()?.read(cx).list().cloned())
}

/// The list's rows as drawn, once its listing landed
/// (`[data-testid="session-row"]`, in order: row `i` is `session-row-<i>`).
fn listed_rows(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<Vec<RowView>> {
    listing(shell, cx)
        .filter(|l| !l.loading())
        .map(|l| l.rows(0., current_year()))
}

/// `[data-testid="session-row"][data-session-id="<id>"]`: the row's index
/// and view, while it is drawn.
fn row_of(shell: &Entity<Shell>, cx: &mut VisualTestContext, id: &str) -> Option<(usize, RowView)> {
    let rows = listing(shell, cx)?.rows(0., current_year());
    let i = rows.iter().position(|r| r.id == id)?;
    cx.drawn(&format!("session-row-{i}"))
        .then(|| (i, rows[i].clone()))
}

/// A query parameter of an origin-relative URL, decoded as
/// `URLSearchParams.get` decodes it.
fn query_param(url: &str, name: &str) -> Option<String> {
    let query = url.split_once('?')?.1;
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        (k == name).then(|| {
            let bytes = v.as_bytes();
            let mut out = Vec::new();
            let mut i = 0;
            while i < bytes.len() {
                match bytes[i] {
                    b'+' => out.push(b' '),
                    b'%' if i + 2 < bytes.len() => {
                        let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                        match u8::from_str_radix(hex, 16) {
                            Ok(b) => {
                                out.push(b);
                                i += 2;
                            }
                            Err(_) => out.push(b'%'),
                        }
                    }
                    b => out.push(b),
                }
                i += 1;
            }
            String::from_utf8_lossy(&out).into_owned()
        })
    })
}

/// `Number(new URL(url).searchParams.get("limit") ?? "200")`.
fn limit_of(url: &str) -> u32 {
    query_param(url, "limit").map_or(200, |l| l.parse().expect("a limit"))
}

/// `Date.now()`.
fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as f64
}

/// `getByRole("textbox", {name: "Search sessions"}).fill(text)`: the search
/// box, typed into. The page settles a query 300 ms after the last key
/// (its own timer, which only fires when the test moves the window's
/// clock).
fn fill_search(shell: &Entity<Shell>, cx: &mut VisualTestContext, text: &str) {
    cx.click("sessions-search");
    cx.press("cmd-a backspace");
    cx.simulate_input(text);
    cx.settle();
    assert_eq!(
        listing(shell, cx).map(|l| l.filter().to_owned()).as_deref(),
        Some(text)
    );
}

/// `sessions-search-status`'s text, while it is drawn.
fn search_status(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    if !cx.drawn("sessions-search-status") {
        return None;
    }
    listing(shell, cx)?.empty_state().map(|s| s.message())
}

// ---- cc-parity-2.1.314-session-delete ----------------------------------------

/// The session the page is bound to (`waitForBoundSession`, :35-40): the
/// one the page's URL names (`?session=<id>`). A page that restored its tab
/// (U23) rests on the session without a URL of its own: the strip's bound
/// tab names it. (`flow_shell.rs`'s.)
fn bound_session(shell: &Entity<Shell>, cx: &mut VisualTestContext, ws: &str) -> Option<String> {
    cx.read(|cx| {
        let s = shell.read(cx);
        let in_url = match s.state().route() {
            Route::Workspace {
                page: WorkspacePage::Chat { session },
                ..
            } => session.clone(),
            _ => None,
        };
        let resting = s.live_chat().and_then(|c| c.resting()).map(|r| r.session);
        let bound = s.state().strip(ws)?.bound().map(str::to_owned)?;
        (in_url.as_ref() == Some(&bound) || resting.as_ref() == Some(&bound)).then_some(bound)
    })
}

fn wait_for_bound_session(shell: &Entity<Shell>, cx: &mut VisualTestContext, ws: &str) -> String {
    let id = cx.wait_until_real("the bound session", LIMIT, |cx| {
        bound_session(shell, cx, ws)
    });
    // :38: `^[0-9a-f-]{36}$`.
    assert!(
        id.len() == 36
            && id
                .bytes()
                .all(|b| b == b'-' || b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "{id}"
    );
    id
}

/// `listedIds(page)` (:42-46): `GET /api/sessions/all?limit=200`.
fn listed_ids(w: &World, ws: &str) -> Vec<String> {
    let (status, body) = api(w, ws, Request::get("/api/sessions/all?limit=200"));
    assert_eq!(status, 200, "{body}");
    body["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .map(|s| s["sessionId"].as_str().expect("a session id").to_owned())
        .collect()
}

/// `namedSession(page, title)` (:60-66): a live session with an index-row
/// title and no transcript yet, on a page at `/`.
fn named_session(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    w: &World,
    title: &str,
) -> String {
    let ws = w.workspaces[0].id.clone();
    let id = wait_for_bound_session(shell, cx, &ws);
    let body = json!({"sessionId": id, "title": title}).to_string();
    let (status, v) = api(w, &ws, Request::post("/api/sessions/rename").json(body));
    assert_eq!(status, 200, "{v}");
    id
}

/// `clickDelete(page, sessionId)` (:68-74): the row is visible, hovered,
/// and its "Delete" clicked; the browser's `confirm()` is the page's own
/// dialog natively, accepted with its OK.
fn click_delete(shell: &Entity<Shell>, cx: &mut VisualTestContext, id: &str) {
    let (i, _) = cx.wait_until_real("the session's row", LIMIT, |cx| row_of(shell, cx, id));
    cx.hover(format!("session-row-{i}").as_str());
    cx.click(format!("session-delete-{i}").as_str());
    assert!(cx.drawn("sessions-confirm"));
    let question = listing(shell, cx).and_then(|l| l.delete_question());
    assert!(question.is_some(), "the confirm asks about the session");
    cx.click("sessions-confirm-yes");
}

#[test]
fn cc_parity_2_1_314_session_delete() {
    own_process("cc_parity_2_1_314_session_delete", session_delete_flow);
}

fn session_delete_flow() {
    // `activateClaudiusWorkspace` (:76-78): the world's workspace.
    let w = world_env(test_bins::fake_claude(), &["Claudius"], true, &[]);
    let ws = w.workspaces[0].id.clone();
    let mut app = app();

    // ── "a deleted session stays deleted after a reload" (:80-108)
    let t = sessions_routes(&w);
    let (shell, cx) = sessions_page(&mut app, &w, t.shared(), "store-1.json");
    // :82-84
    let id = named_session(&shell, cx, &w, "Delete me flow1");
    assert!(listed_ids(&w, &ws).contains(&id));
    // :86-88
    goto(&shell, cx, &format!("/{ws}/sessions"));
    click_delete(&shell, cx, &id);
    // :90-92: the row is gone, and no error shows.
    cx.wait_until_real("the row to go", LIMIT, |cx| {
        listed_rows(&shell, cx).is_some_and(|rows| rows.iter().all(|r| r.id != id))
    });
    assert!(row_of(&shell, cx, &id).is_none());
    assert!(cx.hidden("sessions-action-error"));
    assert_eq!(
        listing(&shell, cx).and_then(|l| l.action_error().map(str::to_owned)),
        None
    );
    assert_eq!(
        t.count(Some("DELETE"), &format!("**/api/sessions/file/{id}**")),
        1
    );
    // :95-99: a reload (a new window on the same store), its listing read
    // again; the title-only index row didn't come back.
    close(cx);
    let lists = t.count(Some("GET"), "**/api/sessions/all**");
    let (shell, cx) = sessions_page(&mut app, &w, t.shared(), "store-1.json");
    goto(&shell, cx, &format!("/{ws}/sessions"));
    cx.wait_until_real("the listing, read again", LIMIT, |cx| {
        t.count(Some("GET"), "**/api/sessions/all**") > lists && listed_rows(&shell, cx).is_some()
    });
    assert!(row_of(&shell, cx, &id).is_none());
    assert!(listed_rows(&shell, cx).unwrap().iter().all(|r| r.id != id));
    assert!(!listed_ids(&w, &ws).contains(&id));
    // :103-106: it was the open (active) chat tab; the next chat boot
    // doesn't resume it, nor list it again.
    goto(&shell, cx, "/");
    let next = wait_for_bound_session(&shell, cx, &ws);
    assert_ne!(next, id);
    assert!(!listed_ids(&w, &ws).contains(&id));
    close(cx);

    // ── "a delete the server refuses says why instead of failing silently"
    // (:110-137)
    let t = sessions_routes(&w);
    let (shell, cx) = sessions_page(&mut app, &w, t.shared(), "store-2.json");
    // :112-113
    let id = named_session(&shell, cx, &w, "Can't delete flow2");
    // :116-120: the DELETE answers 500; anything else continues.
    t.route(&format!("**/api/sessions/file/{id}**"), |r| {
        (r.method == "DELETE").then(|| Reply {
            status: 500,
            headers: vec![("content-type", "application/json".into())],
            body: json!({"error": "EACCES: permission denied, unlink"}).to_string(),
        })
    });
    // :121-122
    goto(&shell, cx, &format!("/{ws}/sessions"));
    click_delete(&shell, cx, &id);
    // :124-127: the header says why.
    cx.wait_until_real("the delete's error", LIMIT, |cx| {
        cx.drawn("sessions-action-error")
    });
    let error = listing(&shell, cx)
        .and_then(|l| l.action_error().map(str::to_owned))
        .expect("the action error");
    assert!(
        error.contains(&format!("Delete failed ({})", short_id(&id))),
        "{error}"
    );
    assert_eq!(short_id(&id), id[..8]);
    assert!(error.contains("EACCES: permission denied"), "{error}");
    // :129: the row is still there: nothing was deleted.
    assert!(row_of(&shell, cx, &id).is_some());
    assert_eq!(
        t.count(Some("DELETE"), &format!("**/api/sessions/file/{id}**")),
        1
    );
    // :135-136: clean up the fixture session for real (`page.unroute`, then
    // `page.request.delete`: the request on the engine itself).
    let (status, v) = api(
        &w,
        &ws,
        Request::new("DELETE", format!("/api/sessions/file/{id}")),
    );
    assert_eq!(status, 200, "{v}");
    close(cx);
    w.shutdown();
}

// ---- cc-parity-2.1.326-sessions-search-older ---------------------------------

/// `OLD_ID` and `QUERY` (cc-parity-2.1.326-sessions-search-older.spec.ts:
/// 27-28).
const OLD_ID: &str = "00000000-0000-4000-8000-000000009999";
const QUERY: &str = "quokka";

/// `recentSessions(cwd, count)` (:42-57): hex-only ids, so the (non-hex)
/// query can't match them.
fn recent_sessions(cwd: &str, count: usize) -> Vec<Value> {
    let now = now_ms();
    (0..count)
        .map(|i| {
            let n = i + 1;
            let at = now - (n as f64) * 60_000.;
            json!({
                "sessionId": format!("00000000-0000-4000-8000-{n:012}"),
                "summary": format!("Recent session {n}"),
                "claudiusTitle": format!("Recent session {n}"),
                "firstPrompt": format!("Refactor module {n}"),
                "lastModified": at,
                "createdAt": at,
                "fileSize": 4096,
                "gitBranch": "main",
                "cwd": cwd,
            })
        })
        .collect()
}

/// `olderMatch(cwd)` (:59-72).
fn older_match(cwd: &str) -> Value {
    let t = now_ms() - 90. * 86_400_000.;
    json!({
        "sessionId": OLD_ID,
        "summary": "Quokka migration notes",
        "claudiusTitle": "Quokka migration notes",
        "firstPrompt": "Plan the quokka data migration",
        "lastModified": t,
        "createdAt": t,
        "fileSize": 18_432,
        "gitBranch": "main",
        "cwd": cwd,
    })
}

/// The spec's `page.route("**/api/sessions/all**")` handler with its
/// `olderGate` (:92-116): every listing's `limit` is noted as it arrives
/// (`limits.push`), and a listing past the first page waits until the gate
/// opens (`await olderGate`) before the canned page answers it.
#[derive(Clone)]
struct Gated {
    inner: CannedTransport,
    limits: Arc<Mutex<Vec<u32>>>,
    open: Arc<AtomicBool>,
}

#[async_trait]
impl Transport for Gated {
    async fn send(&self, req: Request) -> Result<StreamResponse, TransportError> {
        if req.method.eq_ignore_ascii_case("GET") && req.url.starts_with("/api/sessions/all") {
            let limit = limit_of(&req.url);
            self.limits.lock().unwrap().push(limit);
            if limit > 200 {
                while !self.open.load(Ordering::SeqCst) {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            }
        }
        self.inner.send(req).await
    }

    fn shared(&self) -> Arc<dyn Transport> {
        Arc::new(self.clone())
    }
}

/// `{sessions, accountsConfigured: 0}` as the route fulfils it.
fn sessions_body(sessions: &[Value]) -> Reply {
    Reply::json(json!({"sessions": sessions, "accountsConfigured": 0}).to_string())
}

/// `expect(rows).toHaveCount(200)`: the list's rows, all drawn (the driver's
/// families stop at 64, so the last row and the one past it are probed by
/// name).
fn wait_for_rows(shell: &Entity<Shell>, cx: &mut VisualTestContext, count: usize) {
    cx.wait_until_real("the rows", LIMIT, |cx| {
        listed_rows(shell, cx).is_some_and(|rows| rows.len() == count)
    });
    assert!(cx.drawn("session-row-0"));
    assert!(cx.drawn(&format!("session-row-{}", count - 1)));
    assert!(cx.hidden(&format!("session-row-{count}")));
}

#[test]
fn cc_parity_2_1_326_sessions_search_older() {
    own_process(
        "cc_parity_2_1_326_sessions_search_older",
        sessions_search_older_flow,
    );
}

fn sessions_search_older_flow() {
    // `activateClaudiusWorkspace` (:82-84), `activeWorkspace` (:30-40).
    let w = world_env(test_bins::fake_claude(), &["Claudius"], true, &[]);
    let ws = w.workspaces[0].clone();
    let mut app = app();

    // ── "search keeps loading older pages and finds an older session"
    // (:86-141)
    // :88-89
    let recent = recent_sessions(&ws.root_path, 200);
    // :93-116: the second page is held so the in-between state shows.
    let t = sessions_routes(&w);
    {
        let (recent, root) = (recent.clone(), ws.root_path.clone());
        t.route("**/api/sessions/all**", move |r| {
            if r.method != "GET" {
                return None;
            }
            let limit = limit_of(&r.url) as usize;
            if limit <= 200 {
                // A full page: the hook reads that as "more may exist".
                return Some(sessions_body(&recent[..limit.min(recent.len())]));
            }
            let mut all = recent.clone();
            all.push(older_match(&root));
            Some(sessions_body(&all))
        });
    }
    let gated = Gated {
        inner: t.clone(),
        limits: Arc::default(),
        open: Arc::default(),
    };
    let limits = gated.limits.clone();
    // :118-121
    let (shell, cx) = sessions_page(&mut app, &w, gated.shared(), "store-1.json");
    goto(&shell, cx, &format!("/{}/sessions", ws.id));
    wait_for_rows(&shell, cx, 200);
    assert!(cx.drawn("sessions-load-more"));
    // :123
    fill_search(&shell, cx, QUERY);
    // :126-129. The bug: this said "No sessions match." while older pages
    // existed.
    assert_eq!(
        search_status(&shell, cx).as_deref(),
        Some("Searching older sessions…")
    );
    cx.advance(Duration::from_millis(300));
    cx.wait_until_real("a listing past the first page", LIMIT, |_| {
        limits.lock().unwrap().iter().any(|l| *l > 200)
    });
    // Held: the page keeps saying it searches, and never "No sessions
    // match.".
    for _ in 0..5 {
        std::thread::sleep(Duration::from_millis(40));
        cx.settle();
        assert_eq!(
            search_status(&shell, cx).as_deref(),
            Some("Searching older sessions…")
        );
    }
    // :131
    gated.open.store(true, Ordering::SeqCst);
    // :133-136
    let (i, row) = cx.wait_until_real("the older session's row", LIMIT, |cx| {
        row_of(&shell, cx, OLD_ID)
    });
    assert!(row.title.contains("Quokka migration notes"), "{row:?}");
    assert_eq!(listed_rows(&shell, cx).map(|rows| rows.len()), Some(1));
    assert_eq!(i, 0);
    // `session-row` is the React id of the row family: exactly one drawn.
    assert_eq!(cx.members("session-row"), ["session-row-0"]);
    assert!(cx.hidden("sessions-search-status"));
    // :138-139: 201 < 400: everything is loaded, so no further page was
    // asked for.
    assert_eq!(limits.lock().unwrap().iter().copied().max(), Some(400));
    assert!(cx.hidden("sessions-load-more"));
    close(cx);

    // ── "only says no match once every session is loaded" (:147-169)
    // :149-150
    let recent = recent_sessions(&ws.root_path, 200);
    // :152-162: 200 on the first page, then 230 in all: no more after
    // page 2.
    let t = sessions_routes(&w);
    {
        let (recent, root) = (recent.clone(), ws.root_path.clone());
        t.route("**/api/sessions/all**", move |r| {
            if r.method != "GET" {
                return None;
            }
            if limit_of(&r.url) <= 200 {
                return Some(sessions_body(&recent));
            }
            let mut all = recent.clone();
            all.extend(recent_sessions(&root, 230).into_iter().skip(200));
            Some(sessions_body(&all))
        });
    }
    // :164-166
    let (shell, cx) = sessions_page(&mut app, &w, t.shared(), "store-2.json");
    goto(&shell, cx, &format!("/{}/sessions", ws.id));
    wait_for_rows(&shell, cx, 200);
    fill_search(&shell, cx, QUERY);
    cx.advance(Duration::from_millis(300));
    // :168-169
    cx.wait_until_real("the no-match message", LIMIT, |cx| {
        search_status(&shell, cx).as_deref() == Some("No sessions match.")
    });
    assert!(cx.hidden("sessions-load-more"));
    // The listings the page asked for, each for its workspace's folder
    // (`?dir=`): the first page, then one more.
    let asked: Vec<(Option<String>, u32)> = t
        .requests()
        .iter()
        .filter(|r| r.method == "GET" && r.url.starts_with("/api/sessions/all"))
        .map(|r| (query_param(&r.url, "dir"), limit_of(&r.url)))
        .collect();
    assert_eq!(
        asked,
        [
            (Some(ws.root_path.clone()), 200),
            (Some(ws.root_path.clone()), 400)
        ]
    );
    close(cx);
    w.shutdown();
}

// ---- session-account-attribution ---------------------------------------------

/// The spec's sessions (session-account-attribution.spec.ts:26-28).
const SESSION_A: &str = "aaaaaaaa-bbbb-cccc-dddd-00000000ac01";
const SESSION_B: &str = "aaaaaaaa-bbbb-cccc-dddd-00000000ac02";
const SESSION_C: &str = "aaaaaaaa-bbbb-cccc-dddd-00000000ac03";

/// `stubSessions(page, accountsConfigured)` (:34-81): two pinned sessions
/// and one unpinned, each in the folder the page asked for (`?dir=`).
fn stub_sessions(t: &CannedTransport, accounts_configured: u32) {
    t.route("**/api/sessions/all**", move |r| {
        let now = now_ms();
        let dir = query_param(&r.url, "dir").unwrap_or_else(|| "/tmp/acct-spec".into());
        Some(Reply::json(
            json!({
                "accountsConfigured": accounts_configured,
                "sessions": [
                    {
                        "sessionId": SESSION_A,
                        "claudiusTitle": "Billed to work",
                        "summary": "",
                        "lastModified": now,
                        "fileSize": 1024,
                        "cwd": dir,
                        "accountId": "acc_work",
                        "accountLabel": "Work Max",
                    },
                    {
                        "sessionId": SESSION_B,
                        "claudiusTitle": "Billed to personal",
                        "summary": "",
                        "lastModified": now - 1000.,
                        "fileSize": 2048,
                        "cwd": dir,
                        "accountId": "acc_personal",
                        "accountLabel": "Personal",
                    },
                    {
                        // Predates account pinning: no badge.
                        "sessionId": SESSION_C,
                        "claudiusTitle": "Legacy, never pinned",
                        "summary": "",
                        "lastModified": now - 2000.,
                        "fileSize": 512,
                        "cwd": dir,
                    },
                ],
            })
            .to_string(),
        ))
    });
}

#[test]
fn session_account_attribution() {
    own_process("session_account_attribution", account_attribution_flow);
}

fn account_attribution_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], true, &[]);
    let ws = w.workspaces[0].clone();
    let mut app = app();

    // ── "sessions page labels each session with its pinned account"
    // (:84-99)
    // :85-86: `/sessions` goes to the active workspace's Sessions page.
    let t = sessions_routes(&w);
    stub_sessions(&t, 3);
    let (shell, cx) = sessions_page(&mut app, &w, t.shared(), "store-1.json");
    goto(&shell, cx, "/sessions");
    let rows = cx.wait_until_real("the three rows", LIMIT, |cx| {
        listed_rows(&shell, cx).filter(|rows| rows.len() == 3)
    });
    assert!(matches!(
        cx.read(|cx| shell.read(cx).state().route().clone()),
        Route::Workspace { id, page: WorkspacePage::Sessions } if id == ws.id
    ));
    // :88-91: two badges, in row order (`session-account` is the React id
    // of the per-row `session-account-<i>`).
    assert_eq!(
        cx.members("session-account"),
        ["session-account-0", "session-account-1"]
    );
    assert_eq!(rows[0].account.as_deref(), Some("Work Max"));
    assert_eq!(rows[1].account.as_deref(), Some("Personal"));
    // :94: `data-account` is the row's session's account id (no attribute
    // natively: read from the list).
    let list = listing(&shell, cx).unwrap();
    assert_eq!(rows[0].id, SESSION_A);
    assert_eq!(
        list.sessions()
            .iter()
            .find(|s| s.session_id == SESSION_A)
            .and_then(|s| s.account_id.as_deref()),
        Some("acc_work")
    );
    // :98: the unpinned session is there, unbadged.
    let (i, legacy) = row_of(&shell, cx, SESSION_C).expect("the unpinned session's row");
    assert_eq!(legacy.title, "Legacy, never pinned");
    assert_eq!(legacy.account, None);
    assert!(cx.hidden(&format!("session-account-{i}")));
    // The stub echoed the page's `?dir=`: its workspace's folder.
    assert_eq!(rows[0].cwd.as_deref(), Some(ws.root_path.as_str()));
    close(cx);

    // ── "badge is suppressed when only one account is configured"
    // (:101-111)
    // :105-106
    let t = sessions_routes(&w);
    stub_sessions(&t, 1);
    let (shell, cx) = sessions_page(&mut app, &w, t.shared(), "store-2.json");
    goto(&shell, cx, "/sessions");
    // :108
    let (_, work) = cx.wait_until_real("the pinned session's row", LIMIT, |cx| {
        row_of(&shell, cx, SESSION_A)
    });
    assert_eq!(work.title, "Billed to work");
    // :109: the payload carries labels, the page stays quiet.
    assert_eq!(cx.count("session-account"), 0);
    let list = listing(&shell, cx).unwrap();
    assert!(!list.show_accounts());
    assert_eq!(
        list.sessions()
            .iter()
            .filter(|s| s.account_label.is_some())
            .count(),
        2
    );
    assert!(
        list.rows(0., current_year())
            .iter()
            .all(|r| r.account.is_none())
    );
    close(cx);
    w.shutdown();
}
