//! The center in a headless window (`TestAppContext`, CoreText) over the
//! fixture: the mount's fetches and stream, the trigger and its badge,
//! the drawer's rows (the peek, the expand, the workspace label), "Mark
//! read", a row's click (the reads and the jump), "Mark all read", the
//! empty, loading and failed-fetch states, a live row (the refetch, the
//! auto-read of the attended session, the OS seam), `markSessionRead`'s
//! cheap exit, and the stream's reconnect after an error, over its whole
//! backoff curve (1 s doubling to 15 s, back to 1 s on an open). macOS.

#![cfg(target_os = "macos")]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_gpui_theme::ThemeName;
use claudius_notifications::center::Body;
use claudius_notifications::fixture::{Call, DEMO_NOW, FixtureNotificationsData, row};
use claudius_notifications::os::{DeliverGate, OsNotifier};
use claudius_notifications::state::Jump;
use claudius_notifications::types::NotificationRow;
use claudius_notifications::{CenterEvent, Host, NotificationCenter, NotificationsData, StreamMsg};
use futures::StreamExt as _;
use futures::future::BoxFuture;
use futures::stream::BoxStream;
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;

#[derive(Default)]
struct Os {
    rows: Mutex<Vec<(String, DeliverGate)>>,
    tests: Mutex<Vec<(String, String)>>,
}

impl OsNotifier for Os {
    fn notify(&self, row: &NotificationRow, gate: DeliverGate) {
        self.rows.lock().unwrap().push((row.id.clone(), gate));
    }
    fn test(&self, title: &str, body: &str) -> bool {
        self.tests.lock().unwrap().push((title.into(), body.into()));
        true
    }
}

struct Ui {
    center: Entity<NotificationCenter>,
    data: FixtureNotificationsData,
    os: Arc<Os>,
    events: Arc<Mutex<Vec<CenterEvent>>>,
    cx: VisualTestContext,
}

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    cx
}

fn host() -> Host {
    Host {
        active_workspace: Some("wks_demo".into()),
        active_session: Some("s9".into()),
        attending: true,
        names: BTreeMap::from([
            ("wks_demo".to_owned(), "Demo".to_owned()),
            ("wks_other".to_owned(), "Other".to_owned()),
        ]),
        theme: ThemeName::Dark,
        ..Host::default()
    }
}

fn open(app: &mut TestAppContext, data: FixtureNotificationsData) -> Ui {
    let d: Arc<dyn NotificationsData> = Arc::new(data.clone());
    open_over(app, data, d)
}

/// The center over `d`, which answers from `data` (its calls are the
/// fixture's).
fn open_over(
    app: &mut TestAppContext,
    data: FixtureNotificationsData,
    d: Arc<dyn NotificationsData>,
) -> Ui {
    let os = Arc::new(Os::default());
    let o: Arc<dyn OsNotifier> = os.clone();
    let (handle, center) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| {
                    let mut c = NotificationCenter::new(d, o, cx);
                    c.set_now(Some(DEMO_NOW));
                    c.set_host(host(), cx);
                    c
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(700.), px(700.)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&center, move |_, ev: &CenterEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
    });
    let mut ui = Ui {
        center,
        data,
        os,
        events,
        cx,
    };
    ui.settle();
    ui
}

fn sel(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

impl Ui {
    fn settle(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        self.cx.run_until_parked();
    }

    fn drawn(&mut self, s: &str) -> bool {
        self.cx.debug_bounds(sel(s)).is_some()
    }

    fn click(&mut self, s: &str) {
        let b = self
            .cx
            .debug_bounds(sel(s))
            .unwrap_or_else(|| panic!("{s} isn't drawn"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn read<T>(&mut self, f: impl FnOnce(&NotificationCenter) -> T) -> T {
        self.cx.read(|cx| f(self.center.read(cx)))
    }

    fn calls(&self) -> Vec<Call> {
        self.data.calls()
    }

    fn ids(&mut self) -> Vec<String> {
        self.read(|c| c.drawer().items.iter().map(|r| r.id.clone()).collect())
    }
}

#[gpui::test]
fn mounting_fetches_the_counts_the_list_and_opens_the_stream() {
    let mut a = app();
    let mut ui = open(&mut a, FixtureNotificationsData::demo());
    let calls = ui.calls();
    assert_eq!(&calls[..2], &[Call::Counts, Call::List]);
    assert_eq!(calls.iter().filter(|c| **c == Call::Stream).count(), 1);
    assert_eq!(ui.read(|c| c.unread().total_unread()), 4);
    assert_eq!(ui.read(|c| c.unread().count("wks_demo")), 3);
    assert_eq!(ui.ids(), ["n1", "n2", "n3", "n4"].map(String::from));
    // The trigger and its badge; the drawer is closed.
    assert!(ui.drawn("notifications-drawer-trigger"));
    assert!(ui.drawn("notifications-drawer-badge"));
    assert!(!ui.drawn("notifications-drawer-panel"));
    assert_eq!(ui.data.streams(), 1);
}

#[gpui::test]
fn the_drawer_lists_the_rows_as_the_tsx_draws_them() {
    let mut a = app();
    let mut ui = open(&mut a, FixtureNotificationsData::demo());
    ui.click("notifications-drawer-trigger");
    assert!(ui.drawn("notifications-drawer-panel"));
    assert_eq!(ui.calls().last(), Some(&Call::List), "opening refetches");
    assert!(ui.drawn("notifications-mark-all"));
    for id in ["n1", "n2", "n3", "n4"] {
        assert!(ui.drawn(&format!("notification-row-{id}")), "{id}");
    }
    let rows = ui.read(|c| c.rows());
    let q = rows.iter().find(|r| r.id == "n2").unwrap();
    assert!(q.peek && q.expandable && !q.expanded);
    assert_eq!(q.clock, "waiting 12m");
    let run = rows.iter().find(|r| r.id == "n4").unwrap();
    assert_eq!(run.workspace_label.as_deref(), Some("Other"));
    assert_eq!(run.clock, "1d ago");
    assert!(ui.drawn("notification-peek-expand-n2"));
    assert!(!ui.drawn("notification-peek-expand-n1"));
    ui.click("notification-peek-expand-n2");
    assert!(ui.read(|c| c.drawer().is_expanded("n2")));
    assert!(ui.read(|c| c.drawer().open), "the expand doesn't jump");
    assert!(ui.events.lock().unwrap().is_empty());
}

/// cc-parity-2.1.283-notification-expand, "a long blocked question
/// truncates with an expand toggle that reveals the full text" (:77-140):
/// the row the server stores for the spec's `permission_request`
/// (notification-bus.ts:679-689: "Claude needs permission", the event's
/// `title` as the body) in another session. The peek is the question, one
/// truncated line; the toggle lets it wrap, and the row stays unread.
#[gpui::test]
fn cc_2_1_283_the_toggle_wraps_the_question_and_the_row_stays_unread() {
    let long_question = "Delete every generated build artifact under dist/, .next/, and node_modules/.cache, then reinstall \
        all workspace dependencies from a clean lockfile before re-running the full test suite?";
    let mut spec_row = row(
        "n-expand",
        "wks_demo",
        Some("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"),
        "permission_request",
        "Claude needs permission",
        Some(long_question),
        DEMO_NOW - 60_000.,
    );
    spec_row.payload =
        Some(serde_json::json!({"toolName": "Bash", "toolUseId": "tool-e2e-expand-1"}));
    let mut a = app();
    let mut ui = open(&mut a, FixtureNotificationsData::new(vec![spec_row]));
    // :109: the badge counts one.
    assert_eq!(ui.read(|c| c.unread().total_unread()), 1);
    assert!(ui.drawn("notifications-drawer-badge"));
    ui.click("notifications-drawer-trigger");
    assert!(ui.drawn("notifications-drawer-panel"));
    // :114-115: the primary line is the whole question.
    let r = ui.read(|c| c.rows()).into_iter().next().unwrap();
    assert_eq!(r.primary, long_question);
    assert!(r.peek && r.unread && r.expandable && !r.expanded);
    // :117-120: the toggle, collapsed.
    assert!(ui.drawn("notification-peek-expand-n-expand"));
    // :124-125: one truncated line.
    let collapsed = ui.cx.debug_bounds("notification-primary-n-expand").unwrap();
    assert_eq!(collapsed.size.height, px(16.), "one 16 px line");
    // :130-138: open, it's the same text, wrapped onto more lines.
    ui.click("notification-peek-expand-n-expand");
    let r = ui.read(|c| c.rows()).into_iter().next().unwrap();
    assert!(r.expanded);
    assert_eq!(r.primary, long_question);
    let expanded = ui.cx.debug_bounds("notification-primary-n-expand").unwrap();
    assert!(
        expanded.size.height > collapsed.size.height,
        "{expanded:?} vs {collapsed:?}"
    );
    // :134, :139: nothing navigated, nothing was read: the row is unread,
    // the badge still counts one, and no mark-read went out.
    assert!(ui.read(|c| c.drawer().open), "the drawer stays");
    assert!(ui.events.lock().unwrap().is_empty(), "no jump");
    assert!(r.unread);
    assert_eq!(ui.read(|c| c.unread().total_unread()), 1);
    assert!(ui.drawn("notifications-drawer-badge"));
    assert!(
        !ui.calls()
            .iter()
            .any(|c| matches!(c, Call::MarkRead { .. } | Call::MarkSession { .. })),
        "{:?}",
        ui.calls()
    );
}

#[gpui::test]
fn mark_read_removes_the_row_after_the_post() {
    let mut a = app();
    let mut ui = open(&mut a, FixtureNotificationsData::demo());
    ui.click("notifications-drawer-trigger");
    ui.click("notification-mark-read-n3");
    assert!(ui.calls().contains(&Call::MarkRead {
        id: "n3".into(),
        workspace: "wks_demo".into()
    }));
    assert_eq!(ui.ids(), ["n1", "n2", "n4"].map(String::from));
    assert_eq!(
        ui.read(|c| c.unread().count("wks_demo")),
        2,
        "the state event"
    );
    assert!(ui.read(|c| c.drawer().open), "Mark read keeps it open");
    assert!(!ui.drawn("notification-row-n3"));
}

#[gpui::test]
fn a_row_click_closes_reads_and_jumps() {
    let mut a = app();
    let mut ui = open(&mut a, FixtureNotificationsData::demo());
    ui.click("notifications-drawer-trigger");
    ui.click("notification-row-n1");
    assert!(!ui.read(|c| c.drawer().open));
    let reads = ui
        .calls()
        .iter()
        .filter(|c| matches!(c, Call::MarkRead { id, .. } if id == "n1"))
        .count();
    assert_eq!(reads, 2, "the center's markRead and jumpTo's, as the TS");
    assert_eq!(
        ui.events.lock().unwrap().clone(),
        vec![CenterEvent::Jump(Jump::Session("s1".into()))]
    );
    // Another workspace's row: its workspace.
    ui.click("notifications-drawer-trigger");
    ui.click("notification-row-n4");
    assert_eq!(
        ui.events.lock().unwrap().last(),
        Some(&CenterEvent::Jump(Jump::Workspace {
            workspace: "wks_other".into(),
            path: "/schedule?job=job1&run=run1".into()
        }))
    );
}

#[gpui::test]
fn mark_all_read_clears_every_workspace_then_the_list() {
    let mut a = app();
    let mut ui = open(&mut a, FixtureNotificationsData::demo());
    ui.click("notifications-drawer-trigger");
    ui.click("notifications-mark-all");
    let calls = ui.calls();
    assert!(calls.contains(&Call::MarkAll {
        workspace: "wks_demo".into()
    }));
    assert!(calls.contains(&Call::MarkAll {
        workspace: "wks_other".into()
    }));
    assert!(ui.ids().is_empty());
    assert_eq!(ui.read(|c| c.unread().total_unread()), 0);
    assert!(ui.drawn("notifications-empty"));
    assert!(!ui.drawn("notifications-mark-all"));
    assert!(!ui.drawn("notifications-drawer-badge"));
}

#[gpui::test]
fn empty_and_failed_fetches() {
    let mut a = app();
    let data = FixtureNotificationsData::new(vec![]);
    data.fail_list(Some("HTTP 500"));
    let mut ui = open(&mut a, data);
    assert_eq!(
        ui.read(|c| c.drawer().error.clone()),
        Some("HTTP 500".into())
    );
    ui.click("notifications-drawer-trigger");
    // The failed fetch shows no error: the caught-up line.
    assert!(ui.drawn("notifications-empty"));
    assert_eq!(ui.read(|c| c.drawer().body()), Body::Empty);
    assert!(!ui.drawn("notifications-drawer-badge"));
    ui.data.fail_list(None);
    ui.cx
        .update(|_, cx| ui.center.update(cx, |c, cx| c.close(cx)));
    ui.settle();
    assert!(!ui.drawn("notifications-drawer-panel"));
}

#[gpui::test]
fn loading_shows_until_the_first_answer() {
    let mut a = app();
    let mut ui = open(&mut a, FixtureNotificationsData::new(vec![]));
    ui.cx.update(|window, cx| {
        ui.center.update(cx, |c, cx| c.toggle(window, cx));
    });
    // Before the refetch answers: loading over no rows.
    assert_eq!(ui.read(|c| c.drawer().body()), Body::Loading);
    ui.settle();
    assert_eq!(ui.read(|c| c.drawer().body()), Body::Empty);
}

#[gpui::test]
fn a_live_row_refetches_and_reaches_the_os_seam() {
    let mut a = app();
    let mut ui = open(&mut a, FixtureNotificationsData::new(vec![]));
    let lists = |ui: &Ui| ui.calls().iter().filter(|c| **c == Call::List).count();
    let before = lists(&ui);
    ui.data.push(row(
        "live1",
        "wks_demo",
        Some("s2"),
        "session_idle",
        "Claude finished a turn",
        None,
        DEMO_NOW,
    ));
    ui.settle();
    assert_eq!(ui.read(|c| c.unread().total_unread()), 1);
    assert!(lists(&ui) > before, "the state tick refetches");
    assert_eq!(ui.ids(), ["live1"]);
    assert_eq!(ui.read(|c| c.recent().rows().len()), 1);
    let os = ui.os.rows.lock().unwrap().clone();
    assert_eq!(os.len(), 1);
    assert_eq!(
        os[0].1,
        DeliverGate {
            attending: true,
            is_same_session: false,
            is_actionable_kind: false
        }
    );
    assert_eq!(
        ui.read(|c| c.unread().per_session("wks_demo")).get("s2"),
        Some(&1)
    );
}

#[gpui::test]
fn a_row_for_the_attended_session_is_read_on_arrival() {
    let mut a = app();
    let mut ui = open(&mut a, FixtureNotificationsData::new(vec![]));
    ui.data.push(row(
        "a1",
        "wks_demo",
        Some("s9"),
        "session_idle",
        "Done",
        None,
        DEMO_NOW,
    ));
    ui.settle();
    assert!(ui.calls().contains(&Call::MarkRead {
        id: "a1".into(),
        workspace: "wks_demo".into()
    }));
    assert_eq!(ui.read(|c| c.unread().total_unread()), 0);
    assert_eq!(ui.read(|c| c.recent().rows()[0].read_at), Some(DEMO_NOW));
    assert!(ui.os.rows.lock().unwrap().is_empty(), "no OS notification");
    // An actionable one stays unread and reaches the seam.
    ui.data.push(row(
        "a2",
        "wks_demo",
        Some("s9"),
        "permission_request",
        "Allow?",
        None,
        DEMO_NOW,
    ));
    ui.settle();
    assert_eq!(ui.read(|c| c.unread().total_unread()), 1);
    let os = ui.os.rows.lock().unwrap().clone();
    assert_eq!(os.len(), 1);
    assert!(os[0].1.is_same_session && os[0].1.is_actionable_kind);
}

#[gpui::test]
fn mark_session_read_skips_when_nothing_would_clear() {
    let mut a = app();
    let mut ui = open(&mut a, FixtureNotificationsData::demo());
    let sessions = |ui: &Ui| {
        ui.calls()
            .iter()
            .filter(|c| matches!(c, Call::MarkSession { .. }))
            .count()
    };
    ui.cx.update(|_, cx| {
        ui.center
            .update(cx, |c, cx| c.mark_session_read("nope", cx))
    });
    ui.settle();
    assert_eq!(sessions(&ui), 0);
    ui.cx
        .update(|_, cx| ui.center.update(cx, |c, cx| c.mark_session_read("s3", cx)));
    ui.settle();
    assert_eq!(sessions(&ui), 1);
    assert_eq!(ui.read(|c| c.unread().count("wks_demo")), 2);
    // s1's row is actionable: the server keeps it, the next call still goes
    // (the map still counts it), and it stays unread.
    ui.cx
        .update(|_, cx| ui.center.update(cx, |c, cx| c.mark_session_read("s1", cx)));
    ui.settle();
    assert_eq!(ui.read(|c| c.unread().count("wks_demo")), 2);
}

#[gpui::test]
fn the_tile_menus_clear_and_the_test_notification() {
    let mut a = app();
    let mut ui = open(&mut a, FixtureNotificationsData::demo());
    ui.cx.update(|_, cx| {
        ui.center
            .update(cx, |c, cx| c.clear_workspace("wks_other", cx))
    });
    ui.settle();
    assert!(ui.calls().contains(&Call::MarkAll {
        workspace: "wks_other".into()
    }));
    assert_eq!(ui.read(|c| c.unread().count("wks_other")), 0);
    assert!(ui.read(|c| c.send_test("Claudius", "hi")));
    assert_eq!(
        ui.os.tests.lock().unwrap().clone(),
        vec![("Claudius".to_owned(), "hi".to_owned())]
    );
}

#[gpui::test]
fn the_stream_reopens_after_an_error_with_the_counts_again() {
    let mut a = app();
    let mut ui = open(&mut a, FixtureNotificationsData::demo());
    let count = |ui: &Ui, call: Call| ui.calls().iter().filter(|c| **c == call).count();
    assert_eq!(count(&ui, Call::Stream), 1);
    ui.data.drop_streams();
    ui.settle();
    assert_eq!(count(&ui, Call::Counts), 2, "refreshCounts on error");
    assert_eq!(count(&ui, Call::Stream), 1, "not before the backoff");
    ui.cx.executor().advance_clock(Duration::from_millis(1000));
    ui.settle();
    assert_eq!(count(&ui, Call::Stream), 2);
    // Its open resets the backoff: the next error waits 1 s again.
    ui.data.drop_streams();
    ui.settle();
    ui.cx.executor().advance_clock(Duration::from_millis(1000));
    ui.settle();
    assert_eq!(count(&ui, Call::Stream), 3);
}

/// The fixture behind a server that can be down: while it is, each stream
/// connection fails before it opens (`onerror` with no `onopen`), as an
/// EventSource to a bounced server does. Each attempt is still one of the
/// fixture's calls (`Call::Stream`).
struct Bouncing {
    data: FixtureNotificationsData,
    down: Arc<AtomicBool>,
}

impl NotificationsData for Bouncing {
    fn list(&self) -> BoxFuture<'static, Result<Vec<NotificationRow>, String>> {
        self.data.list()
    }
    fn counts(&self) -> BoxFuture<'static, Option<serde_json::Value>> {
        self.data.counts()
    }
    fn mark_read(&self, id: &str, workspace_id: &str) -> BoxFuture<'static, ()> {
        self.data.mark_read(id, workspace_id)
    }
    fn mark_all_read(&self, workspace_id: &str) -> BoxFuture<'static, ()> {
        self.data.mark_all_read(workspace_id)
    }
    fn mark_session_read(&self, workspace_id: &str, session_id: &str) -> BoxFuture<'static, ()> {
        self.data.mark_session_read(workspace_id, session_id)
    }
    fn stream(&self) -> BoxStream<'static, StreamMsg> {
        let connection = self.data.stream();
        if self.down.load(Ordering::SeqCst) {
            drop(connection);
            futures::stream::iter([StreamMsg::Error]).boxed()
        } else {
            connection
        }
    }
}

/// The whole reconnect curve (NotificationsProvider.tsx:287-380): `backoff`
/// starts at 1000 (:274); each `onerror` closes the stream, refetches the
/// counts (:348), reopens after `backoff` (:349) and doubles it, capped at
/// 15000 (:350); `onopen` puts it back to 1000 (:352-354). The clock is the
/// test dispatcher's: each reopen is checked 1 ms early (none) and on time.
#[gpui::test]
fn the_reopen_backoff_doubles_to_15_s_and_a_good_open_resets_it() {
    let mut a = app();
    let data = FixtureNotificationsData::demo();
    let down = Arc::new(AtomicBool::new(false));
    let d: Arc<dyn NotificationsData> = Arc::new(Bouncing {
        data: data.clone(),
        down: down.clone(),
    });
    let mut ui = open_over(&mut a, data, d);
    // The mount: the counts, the list (again on the counts' states), the
    // stream.
    assert_eq!(
        ui.calls(),
        [Call::Counts, Call::List, Call::List, Call::Stream]
    );
    assert_eq!(ui.data.streams(), 1);

    // Waits `ms` - 1 (no reopen yet), then 1 more: the calls since.
    let reopen = |ui: &mut Ui, ms: u64| {
        let from = ui.calls().len();
        ui.cx
            .executor()
            .advance_clock(Duration::from_millis(ms - 1));
        ui.settle();
        let early = ui.calls()[from..].to_vec();
        assert!(early.is_empty(), "no reopen before {ms} ms: {early:?}");
        ui.cx.executor().advance_clock(Duration::from_millis(1));
        ui.settle();
        ui.calls()[from..].to_vec()
    };
    let failed = [Call::Stream, Call::Counts];

    // The server goes down: the open stream errors; the counts are
    // fetched at once, the reopen waits.
    down.store(true, Ordering::SeqCst);
    ui.data.drop_streams();
    ui.settle();
    assert_eq!(ui.calls()[4..], [Call::Counts]);
    // Each reopen fails before it opens: the counts again, and the next
    // wait doubles, up to 15 s and no further.
    for ms in [1000, 2000, 4000, 8000, 15000, 15000, 15000] {
        assert_eq!(reopen(&mut ui, ms), failed, "the reopen after {ms} ms");
    }
    assert_eq!(ui.data.streams(), 0);

    // The server is back: the next reopen (15 s on) opens, and its `onopen`
    // resets the backoff. The seed states are no newer: no refetch.
    down.store(false, Ordering::SeqCst);
    assert_eq!(reopen(&mut ui, 15000), [Call::Stream]);
    assert_eq!(ui.data.streams(), 1);

    // Down again: the curve starts over at 1 s, then 2 s.
    down.store(true, Ordering::SeqCst);
    let from = ui.calls().len();
    ui.data.drop_streams();
    ui.settle();
    assert_eq!(ui.calls()[from..], [Call::Counts]);
    for ms in [1000, 2000] {
        assert_eq!(reopen(&mut ui, ms), failed, "after the reset, {ms} ms");
    }
    // The badges held through it all (the counts answered each time).
    assert_eq!(ui.read(|c| c.unread().total_unread()), 4);
}

#[gpui::test]
fn escape_and_a_click_outside_close_the_drawer() {
    let mut a = app();
    let mut ui = open(&mut a, FixtureNotificationsData::demo());
    ui.click("notifications-drawer-trigger");
    assert!(ui.read(|c| c.drawer().open));
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    assert!(!ui.read(|c| c.drawer().open));
    ui.click("notifications-drawer-trigger");
    assert!(ui.read(|c| c.drawer().open));
    ui.cx
        .simulate_click(gpui::point(px(690.), px(690.)), Modifiers::none());
    ui.settle();
    assert!(!ui.read(|c| c.drawer().open));
    // The trigger opens it again after a press elsewhere closed it, and a
    // click on the trigger while it's open closes it (and keeps it shut).
    ui.click("notifications-drawer-trigger");
    assert!(ui.read(|c| c.drawer().open));
    ui.click("notifications-drawer-trigger");
    assert!(!ui.read(|c| c.drawer().open));
    ui.click("notifications-drawer-trigger");
    assert!(ui.read(|c| c.drawer().open));
}
