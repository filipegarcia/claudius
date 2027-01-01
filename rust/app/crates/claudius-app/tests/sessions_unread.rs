//! The Sessions page's unread badges read the notifications center's one
//! map (U15a1), as `app/[workspaceId]/sessions/page.tsx:58-67` reads
//! `unreadBySessionByWorkspace[workspaceId]` from NotificationsProvider and
//! opens no stream of its own:
//!
//! - over one transport, the app opens one `/api/notifications/stream` (the
//!   center's), and the drawer's "Mark read" clears the page's badge through
//!   the server's next `state` event on it, with no request of the page's;
//! - over the fixtures, a read from anywhere (the drawer, a tab, the page's
//!   own Resume) clears the page's badge, a new row badges it, a change
//!   elsewhere in the center leaves the page alone, the page reads its own
//!   workspace's map, a replaced center is read at once, and a shell with
//!   no center draws no badge (the provider's `EMPTY`).
//!
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use bytes::Bytes;
use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::sessions::data::{SessionsData, SessionsRequest};
use claudius_app::sessions::fixture::FixtureSessionsData;
use claudius_app::sessions::live::TransportSessionsData;
use claudius_app::sessions::view::SessionsScreen;
use claudius_app::shell::{Appearance, Shell};
use claudius_gpui_theme::ThemeName;
use claudius_notifications::fixture::{Call, FixtureNotificationsData, row};
use claudius_notifications::{NotificationCenter, NotificationsData, TransportNotificationsData};
use claudius_transport::{Request, StreamResponse, Transport, TransportError};
use futures::executor::block_on;
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;
use http::HeaderMap;
use serde_json::{Value, json};

const W1: &str = "wks_3f2a9c81d0e4";
const W2: &str = "wks_7b41e05c92aa";
const ROOT: &str = "/Users/demo/src/claudius";
/// W1's newest session, its active tab.
const SHELL: &str = "3e9a7c41-0b2d-4e8f-8c6a-1d2e3f405162";
/// The fixture's 2 unread (W1's row 1).
const FLAKY: &str = "b7d24f19-6c3e-4a5b-9d8e-7f6a5b4c3d2e";
/// The fixture's 1 unread (W1's row 3), the strip's tab 4.
const LEAK: &str = "e2a96d07-4b1c-4f3e-8d5a-6c7b8a9f0e1d";
/// W2's second newest session (its row 1).
const W2_SECOND: &str = "c6e5d4f3-2a1b-4c0d-8e9f-7a6b5c4d3e2f";
const YEAR: i32 = 2026;
const LIMIT: Duration = Duration::from_secs(20);

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    cx
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

fn sel(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

struct Ui {
    shell: Entity<Shell>,
    screen: Entity<SessionsScreen>,
    cx: VisualTestContext,
}

/// The shell (wide enough for every tab) with the sessions browser over
/// `sessions`, and the notifications center over `notifications` when
/// given, as main.rs wires them.
fn open(
    app: &mut TestAppContext,
    sessions: Arc<dyn SessionsData>,
    notifications: Option<Arc<dyn NotificationsData>>,
) -> Ui {
    let shell_data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let (handle, shell) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    Shell::new(shell_data, Appearance::Fixed(ThemeName::Dark), window, cx)
                        .with_sessions(sessions, window, cx)
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1800.), px(900.)));
    if let Some(data) = notifications {
        cx.update(|_, cx| shell.update(cx, |s, cx| s.set_notifications_data(data, cx)));
    }
    cx.update(|window, cx| shell.update(cx, |s, cx| s.make_all_pages(window, cx)));
    let screen = cx.read(|cx| shell.read(cx).sessions_screen().cloned().unwrap());
    let mut ui = Ui { shell, screen, cx };
    ui.settle();
    ui
}

impl Ui {
    fn settle(&mut self) {
        settle(&mut self.cx);
    }

    fn drawn(&mut self, s: &str) -> bool {
        self.cx.debug_bounds(sel(s)).is_some()
    }

    fn click(&mut self, s: &str) {
        let b = self
            .cx
            .debug_bounds(sel(s))
            .unwrap_or_else(|| panic!("{s} isn't on screen"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn open(&mut self, url: &str) {
        let shell = self.shell.clone();
        self.cx
            .update(|_, cx| shell.update(cx, |s, cx| s.open_url(url, cx)));
        self.settle();
    }

    /// The listed rows' unread counts, by session id (those above 0).
    fn badges(&mut self) -> BTreeMap<String, u32> {
        let screen = self.screen.clone();
        self.cx.read(|cx| {
            screen
                .read(cx)
                .list()
                .expect("the list page")
                .rows(0., YEAR)
                .into_iter()
                .filter(|r| r.unread > 0)
                .map(|r| (r.id, r.unread))
                .collect()
        })
    }

    fn pill(&mut self) -> Option<String> {
        let screen = self.screen.clone();
        self.cx.read(|cx| {
            screen
                .read(cx)
                .list()
                .and_then(|l| l.unread_pill())
                .map(|(label, _)| label)
        })
    }

    fn center(&mut self) -> Entity<NotificationCenter> {
        let shell = self.shell.clone();
        self.cx
            .read(|cx| shell.read(cx).notification_center())
            .expect("the shell's notifications center")
    }

    /// The drawer's "Mark read" on a row (`markRowRead`,
    /// useNotificationCenter.ts:101-109).
    fn drawer_mark_read(&mut self, id: &str) {
        let center = self.center();
        self.cx
            .update(|_, cx| center.update(cx, |c, cx| c.mark_row_read(id, cx)));
        self.settle();
    }

    /// Counts the screen's notifications (its repaints asked for).
    fn count_notifies(&mut self) -> Rc<Cell<u32>> {
        let n = Rc::new(Cell::new(0));
        let screen = self.screen.clone();
        let m = n.clone();
        self.cx.update(|_, cx| {
            cx.observe(&screen, move |_, _| m.set(m.get() + 1)).detach();
        });
        n
    }

    /// Settles until `f` holds (another thread answers the requests).
    fn wait(&mut self, what: &str, mut f: impl FnMut(&mut Ui) -> bool) {
        let t0 = Instant::now();
        loop {
            self.settle();
            if f(self) {
                return;
            }
            assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn badges(pairs: &[(&str, u32)]) -> BTreeMap<String, u32> {
    pairs.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect()
}

fn idle(id: &str, ws: &str, session: &str) -> claudius_notifications::types::NotificationRow {
    row(
        id,
        ws,
        Some(session),
        "session_idle",
        "Claude finished a turn",
        None,
        1.,
    )
}

// ---- one transport: the requests the app makes ----------------------------------

/// The server's notifications: W1's rows and the bus's version.
struct Inner {
    log: Vec<(String, String)>,
    streams: Vec<futures::channel::mpsc::UnboundedSender<Result<Bytes, TransportError>>>,
    rows: Vec<Value>,
    version: f64,
}

impl Inner {
    /// The bus's `WorkspaceUnreadState` for W1.
    fn state(&self) -> Value {
        let mut per = BTreeMap::<String, u32>::new();
        let unread: Vec<&Value> = self.rows.iter().filter(|r| r["readAt"].is_null()).collect();
        for r in &unread {
            *per.entry(r["sessionId"].as_str().unwrap().to_owned())
                .or_default() += 1;
        }
        json!({"workspaceId": W1, "version": self.version, "totalUnread": unread.len(), "perSession": per})
    }

    /// A `state` message's frame.
    fn frame(&self) -> Bytes {
        let mut m = serde_json::Map::new();
        m.insert("type".into(), "state".into());
        if let Value::Object(s) = self.state() {
            m.extend(s);
        }
        Bytes::from(format!("data: {}\n\n", Value::Object(m)))
    }

    /// Reads the unread rows `pick` takes; a change is the bus's state emit
    /// on every open stream.
    fn read(&mut self, pick: impl Fn(&Value) -> bool) {
        let mut changed = false;
        for r in self.rows.iter_mut() {
            if r["readAt"].is_null() && pick(r) {
                r["readAt"] = json!(2.);
                changed = true;
            }
        }
        if changed {
            self.version += 1.;
            let frame = self.frame();
            self.streams
                .retain(|tx| tx.unbounded_send(Ok(frame.clone())).is_ok());
        }
    }
}

/// The engine's sessions and notifications routes, as one transport sees
/// them: the sessions listing from the bundled fixture, W1's notification
/// rows, and the stream (its seed state, then one per change).
#[derive(Clone)]
struct Server {
    inner: Arc<Mutex<Inner>>,
    sessions: Arc<String>,
}

impl Server {
    fn new(rows: &[(&str, &str)]) -> Server {
        let fixture = FixtureSessionsData::builtin();
        let listing = block_on(fixture.send(SessionsRequest::List {
            dir: Some(ROOT.into()),
            limit: 200,
        }))
        .unwrap();
        let rows = rows
            .iter()
            .map(|(id, session)| {
                json!({"id": id, "workspaceId": W1, "sessionId": session, "runId": null,
                       "jobId": null, "kind": "session_idle", "title": "Claude finished a turn",
                       "body": null, "payload": null, "createdAt": 1.0, "readAt": null})
            })
            .collect();
        Server {
            inner: Arc::new(Mutex::new(Inner {
                log: Vec::new(),
                streams: Vec::new(),
                rows,
                version: 1.,
            })),
            sessions: Arc::new(listing.body),
        }
    }

    /// Every request so far, as `METHOD path?query`.
    fn log(&self) -> Vec<String> {
        self.inner
            .lock()
            .unwrap()
            .log
            .iter()
            .map(|(m, u)| format!("{m} {u}"))
            .collect()
    }

    /// How many times the stream was opened.
    fn stream_opens(&self) -> usize {
        self.log()
            .iter()
            .filter(|l| *l == "GET /api/notifications/stream")
            .count()
    }

    /// Stream connections the app still holds.
    fn streams_open(&self) -> usize {
        let mut i = self.inner.lock().unwrap();
        i.streams.retain(|tx| !tx.is_closed());
        i.streams.len()
    }
}

fn answer(status: u16, ct: &str, body: String) -> StreamResponse {
    let mut headers = HeaderMap::new();
    headers.insert("content-type", ct.parse().unwrap());
    let chunk: Result<Bytes, TransportError> = Ok(Bytes::from(body));
    StreamResponse {
        status,
        headers,
        body: Box::pin(futures::stream::iter([chunk])),
    }
}

#[async_trait]
impl Transport for Server {
    async fn send(&self, req: Request) -> Result<StreamResponse, TransportError> {
        let mut i = self.inner.lock().unwrap();
        i.log.push((req.method.clone(), req.url.clone()));
        let path = req.url.split('?').next().unwrap_or_default().to_owned();
        let json_ok = |v: Value| answer(200, "application/json", v.to_string());
        let body: Value = req
            .body
            .as_ref()
            .and_then(|b| serde_json::from_slice(b).ok())
            .unwrap_or(Value::Null);
        Ok(match (req.method.as_str(), path.as_str()) {
            ("GET", "/api/sessions/all") => {
                answer(200, "application/json", (*self.sessions).clone())
            }
            ("GET", "/api/notifications/counts") => json_ok(json!({"states": {W1: i.state()}})),
            ("GET", "/api/notifications") => {
                let items: Vec<&Value> = i.rows.iter().filter(|r| r["readAt"].is_null()).collect();
                json_ok(json!({ "items": items }))
            }
            ("GET", "/api/notifications/stream") => {
                let (tx, rx) = futures::channel::mpsc::unbounded();
                tx.unbounded_send(Ok(i.frame())).unwrap();
                i.streams.push(tx);
                let mut headers = HeaderMap::new();
                headers.insert("content-type", "text/event-stream".parse().unwrap());
                StreamResponse {
                    status: 200,
                    headers,
                    body: Box::pin(rx),
                }
            }
            ("POST", "/api/notifications/read-by-session") => {
                let sid = body["sessionId"].clone();
                i.read(|r| r["sessionId"] == sid);
                json_ok(json!({"ok": true}))
            }
            ("POST", p) if p.starts_with("/api/notifications/") && p.ends_with("/read") => {
                let id = p
                    .trim_start_matches("/api/notifications/")
                    .trim_end_matches("/read")
                    .to_owned();
                i.read(|r| r["id"] == id.as_str());
                json_ok(json!({"ok": true}))
            }
            _ => answer(404, "application/json", "{}".into()),
        })
    }

    fn shared(&self) -> Arc<dyn Transport> {
        Arc::new(self.clone())
    }
}

#[test]
fn one_stream_feeds_the_center_and_the_sessions_page() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let server = Server::new(&[("n1", FLAKY), ("n2", FLAKY), ("n3", LEAK)]);
    let transport: Arc<dyn Transport> = Arc::new(server.clone());
    let sessions: Arc<dyn SessionsData> = Arc::new(TransportSessionsData::new(
        transport.clone(),
        rt.handle().clone(),
    ));
    let notifications: Arc<dyn NotificationsData> = Arc::new(TransportNotificationsData::new(
        transport,
        rt.handle().clone(),
    ));
    let mut app = app();
    let mut ui = open(&mut app, sessions, Some(notifications));
    ui.open(&format!("/{W1}/sessions"));
    ui.wait("the badges", |ui| {
        let screen = ui.screen.clone();
        ui.cx
            .read(|cx| screen.read(cx).list().is_some_and(|l| !l.loading()))
            && ui.badges() == badges(&[(FLAKY, 2), (LEAK, 1)])
    });
    assert!(ui.drawn("session-row-unread-1") && ui.drawn("session-row-unread-3"));
    assert_eq!(ui.pill().as_deref(), Some("3 new"));
    // One stream for the app (the center's), held open; the page opened
    // none and fetched no counts.
    assert_eq!(server.stream_opens(), 1, "{:#?}", server.log());
    assert_eq!(server.streams_open(), 1);
    assert_eq!(
        server
            .log()
            .iter()
            .filter(|l| l.starts_with("GET /api/notifications/counts"))
            .count(),
        1,
        "{:#?}",
        server.log()
    );

    // ── the drawer's "Mark read" on one of FLAKY's rows: the server's next
    // state, on the one stream, moves the page's badge
    ui.wait("the drawer's list", |ui| {
        let center = ui.center();
        ui.cx.read(|cx| center.read(cx).drawer().items.len()) == 3
    });
    let before = server.log().len();
    ui.drawer_mark_read("n1");
    ui.wait("FLAKY's badge to drop", |ui| {
        ui.badges() == badges(&[(FLAKY, 1), (LEAK, 1)])
    });
    ui.drawer_mark_read("n2");
    ui.wait("FLAKY's badge to go", |ui| {
        ui.badges() == badges(&[(LEAK, 1)])
    });
    assert!(!ui.drawn("session-row-unread-1"));
    assert!(ui.drawn("session-row-unread-3"));
    assert_eq!(ui.pill().as_deref(), Some("1 new"));
    // What was asked since: the two reads and the drawer's own refetches;
    // nothing from the page, no counts, no second stream.
    let since: Vec<String> = server.log()[before..].to_vec();
    assert!(
        since.iter().all(|l| l == "POST /api/notifications/n1/read"
            || l == "POST /api/notifications/n2/read"
            || l.starts_with("GET /api/notifications?workspace=all")),
        "{since:#?}"
    );
    assert!(since.contains(&"POST /api/notifications/n1/read".to_owned()));
    assert!(since.contains(&"POST /api/notifications/n2/read".to_owned()));
    assert_eq!(server.stream_opens(), 1);
    assert_eq!(server.streams_open(), 1);
}

// ---- the fixtures: a read from anywhere ------------------------------------------

/// The shell over the bundled sessions, its center over their unread rows.
fn open_fixtures(
    app: &mut TestAppContext,
) -> (Ui, Arc<FixtureSessionsData>, FixtureNotificationsData) {
    let data = Arc::new(FixtureSessionsData::builtin());
    let notifications = data.notifications();
    let center: Arc<dyn NotificationsData> = Arc::new(notifications.clone());
    let sessions: Arc<dyn SessionsData> = data.clone();
    let ui = open(app, sessions, Some(center));
    (ui, data, notifications)
}

fn calls_since(n: &FixtureNotificationsData, from: usize) -> Vec<Call> {
    n.calls()[from..].to_vec()
}

#[test]
fn a_read_from_anywhere_clears_the_page_s_badge() {
    let mut app = app();
    let (mut ui, data, n) = open_fixtures(&mut app);
    ui.click("nav-nav.sessions");
    // On arrival: the fixture's counts, off the center's map.
    assert_eq!(ui.badges(), badges(&[(FLAKY, 2), (LEAK, 1)]));
    assert!(ui.drawn("session-row-unread-1") && ui.drawn("session-row-unread-3"));
    assert_eq!(ui.pill().as_deref(), Some("3 new"));
    assert!(ui.drawn("sessions-unread-filter"));
    // The center's one stream.
    assert_eq!(n.streams(), 1);
    data.clear_requests();
    let from = n.calls().len();
    let notified = ui.count_notifies();

    // ── the drawer's "Mark read": the badge drops at the next state
    ui.drawer_mark_read(&format!("{FLAKY}-1"));
    assert_eq!(ui.badges(), badges(&[(FLAKY, 1), (LEAK, 1)]));
    assert_eq!(ui.pill().as_deref(), Some("2 new"));
    assert!(notified.get() > 0, "the page repaints");
    assert_eq!(
        calls_since(&n, from),
        [
            Call::MarkRead {
                id: format!("{FLAKY}-1"),
                workspace: W1.into()
            },
            // The drawer's own refetch on the state tick.
            Call::List,
        ]
    );
    assert!(data.requests().is_empty(), "no request of the page's own");

    // ── a change elsewhere in the center leaves the page alone
    notified.set(0);
    n.push(idle("w2-1", W2, W2_SECOND));
    ui.settle();
    assert_eq!(ui.badges(), badges(&[(FLAKY, 1), (LEAK, 1)]));
    assert_eq!(notified.get(), 0, "a W2 state doesn't repaint W1's page");

    // ── a new row for this workspace badges its session at once
    n.push(idle("shell-1", W1, SHELL));
    ui.settle();
    assert_eq!(ui.badges(), badges(&[(SHELL, 1), (FLAKY, 1), (LEAK, 1)]));
    assert!(ui.drawn("session-row-unread-0"));
    assert!(notified.get() > 0);
    assert!(data.requests().is_empty(), "no re-read of the list");

    // ── a tab: back on the chat (its tab on screen, SHELL, is read there,
    // ChatSurface.tsx:1132-1136), LEAK's tab clicked (:2366-2373)
    ui.click("sessions-back-chat");
    let tab = ui.cx.read(|cx| {
        let s = ui.shell.read(cx).state();
        s.strip(W1).unwrap().tabs().iter().position(|t| t == LEAK)
    });
    ui.click(&format!("tab-{}", tab.unwrap()));
    let reads: Vec<(String, String)> = n
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::MarkSession { workspace, session } => Some((workspace, session)),
            _ => None,
        })
        .collect();
    assert_eq!(
        reads,
        [
            (W1.to_owned(), SHELL.to_owned()),
            (W1.to_owned(), LEAK.to_owned())
        ]
    );
    ui.click("nav-nav.sessions");
    assert_eq!(ui.badges(), badges(&[(FLAKY, 1)]));
    assert!(ui.drawn("session-row-unread-1"));
    assert!(!ui.drawn("session-row-unread-0") && !ui.drawn("session-row-unread-3"));

    // ── the page's own Resume: FLAKY opens in a chat tab, which reads it
    ui.click("session-resume-1");
    ui.click("nav-nav.sessions");
    assert!(ui.badges().is_empty());
    assert_eq!(ui.pill(), None);
    assert!(!ui.drawn("sessions-unread-filter"));
    // All of it over the center's one stream.
    assert_eq!(n.streams(), 1);
    assert_eq!(n.calls().iter().filter(|c| **c == Call::Stream).count(), 1);
}

#[test]
fn the_page_reads_the_map_on_arrival_and_its_own_workspace_s() {
    let mut app = app();
    let (mut ui, _data, n) = open_fixtures(&mut app);
    // A W1 row for a W2 session: W1's map, so not W2's page's.
    n.push(idle("odd-1", W1, W2_SECOND));
    // From a session's page (the center is settled and unchanged) back to
    // the list: the counts are there on arrival.
    ui.open(&format!(
        "/{W1}/sessions/{SHELL}?dir=%2FUsers%2Fdemo%2Fsrc%2Fclaudius"
    ));
    assert!(ui.drawn("session-header"));
    ui.open(&format!("/{W1}/sessions"));
    assert_eq!(ui.badges(), badges(&[(FLAKY, 2), (LEAK, 1)]));
    // W2's page reads W2's map: empty, then its own row.
    ui.open(&format!("/{W2}/sessions"));
    assert!(ui.badges().is_empty(), "{:?}", ui.badges());
    assert!(!ui.drawn("sessions-unread-filter"));
    n.push(idle("w2-1", W2, W2_SECOND));
    ui.settle();
    assert_eq!(ui.badges(), badges(&[(W2_SECOND, 1)]));
    assert!(ui.drawn("session-row-unread-1"));
    assert_eq!(ui.pill().as_deref(), Some("1 new"));
}

#[test]
fn a_new_center_is_read_at_once_and_none_is_empty() {
    let mut app = app();
    let (mut ui, data, _n) = open_fixtures(&mut app);
    ui.click("nav-nav.sessions");
    assert_eq!(ui.badges(), badges(&[(FLAKY, 2), (LEAK, 1)]));
    // New notifications data: a new center, read as soon as it's made
    // (empty here, so the badges go).
    data.clear_requests();
    let empty: Arc<dyn NotificationsData> = Arc::new(FixtureNotificationsData::new(Vec::new()));
    let shell = ui.shell.clone();
    ui.cx
        .update(|_, cx| shell.update(cx, |s, cx| s.set_notifications_data(empty, cx)));
    ui.settle();
    assert!(ui.badges().is_empty(), "{:?}", ui.badges());
    assert!(!ui.drawn("session-row-unread-1"));
    assert!(data.requests().is_empty(), "{:?}", data.requests());

    // No notifications data at all: no center, no badge (`EMPTY`).
    let mut app = self::app();
    let sessions: Arc<dyn SessionsData> = Arc::new(FixtureSessionsData::builtin());
    let mut ui = open(&mut app, sessions, None);
    ui.click("nav-nav.sessions");
    assert!(
        ui.cx
            .read(|cx| ui.shell.read(cx).notification_center())
            .is_none()
    );
    assert!(ui.badges().is_empty());
    assert!(!ui.drawn("sessions-unread-filter"));
}
