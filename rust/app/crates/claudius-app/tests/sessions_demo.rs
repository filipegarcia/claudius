//! The fixture demo (`main.rs` with no backend, U15a1a): its notifications
//! center is `FixtureSessionsData::demo_notifications()`, which `main.rs`
//! calls: the demo inbox (`FixtureNotificationsData::demo()`) and then the
//! sessions fixture's unread rows. So the demo's Sessions page draws the
//! fixture's badges off the center's one map (U15a1,
//! `app/[workspaceId]/sessions/page.tsx:58-67`), the strip's tabs and the
//! workspace tile count them, and the drawer still lists the demo inbox.
//!
//! The shell is put together as `main.rs` does over the fixture: the
//! bundled shell fixture and transcripts, the bundled sessions moved to a
//! clock, and the center over that seam.
//!
//! macOS (the CoreText text system) for the shell half.

#![cfg(target_os = "macos")]

use std::collections::BTreeMap;
use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::sessions::data::SessionsData;
use claudius_app::sessions::fixture::FixtureSessionsData;
use claudius_app::sessions::view::SessionsScreen;
use claudius_app::shell::{Appearance, Shell};
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_gpui_theme::ThemeName;
use claudius_notifications::fixture::{Call, DEMO_NOW, FixtureNotificationsData};
use claudius_notifications::{NotificationCenter, NotificationsData};
use futures::executor::block_on;
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;

const W1: &str = "wks_3f2a9c81d0e4";
/// W1's newest session, its active tab (the strip's tab 1).
const SHELL: &str = "3e9a7c41-0b2d-4e8f-8c6a-1d2e3f405162";
/// The fixture's 2 unread (W1's row 1, the strip's tab 2).
const FLAKY: &str = "b7d24f19-6c3e-4a5b-9d8e-7f6a5b4c3d2e";
/// The fixture's 1 unread (W1's row 3, the strip's tab 4).
const LEAK: &str = "e2a96d07-4b1c-4f3e-8d5a-6c7b8a9f0e1d";
const YEAR: i32 = 2026;
/// `main.rs` moves the bundled sessions to the real clock; here, to the
/// demo inbox's, so the drawer's order is fixed.
const NOW: f64 = DEMO_NOW;

fn sessions() -> FixtureSessionsData {
    FixtureSessionsData::builtin().rebased(NOW)
}

#[test]
fn the_demo_center_is_the_demo_inbox_then_the_fixture_s_unread_rows() {
    let sessions = sessions();
    let center = sessions.demo_notifications();
    let mut expected = FixtureNotificationsData::demo().rows();
    expected.extend(sessions.notification_rows());
    assert_eq!(center.rows(), expected);
    let ids: Vec<String> = center.rows().into_iter().map(|r| r.id).collect();
    assert_eq!(
        ids,
        [
            "n1".to_owned(),
            "n2".into(),
            "n3".into(),
            "n4".into(),
            format!("{FLAKY}-1"),
            format!("{FLAKY}-2"),
            format!("{LEAK}-1"),
        ]
    );
    // The fixture's rows: unread "finished a turn"s, a minute apart before
    // its (moved) clock.
    let leak = center.rows().pop().unwrap();
    assert_eq!(
        (
            leak.workspace_id.as_str(),
            leak.session_id.as_deref(),
            leak.kind.as_str()
        ),
        (W1, Some(LEAK), "session_idle")
    );
    assert_eq!(leak.created_at, NOW - 60_000.);
    assert!(leak.unread());
    // What the center's counts fetch reads: the demo's workspaces as
    // before, and W1's sessions.
    let body = block_on(center.counts()).expect("the fixture answers");
    let states = &body["states"];
    assert_eq!(states["wks_demo"]["totalUnread"], 3);
    assert_eq!(states["wks_other"]["totalUnread"], 1);
    assert_eq!(states[W1]["totalUnread"], 3);
    let per = states[W1]["perSession"].as_object().unwrap();
    assert_eq!(per.len(), 2, "{per:?}");
    assert_eq!(
        (per[FLAKY].as_u64(), per[LEAK].as_u64()),
        (Some(2), Some(1))
    );
    assert_eq!(states.as_object().unwrap().len(), 3);
}

// ---- the demo's shell -------------------------------------------------------------

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    cx
}

fn sel(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

struct Ui {
    shell: Entity<Shell>,
    screen: Entity<SessionsScreen>,
    cx: VisualTestContext,
}

/// The shell as `main.rs` opens it over the fixture (wide enough for every
/// tab), its notifications data the seam's.
fn open_demo(app: &mut TestAppContext, center: FixtureNotificationsData) -> Ui {
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let transcripts: Arc<dyn TranscriptSource> = FixtureTranscripts::builtin();
    let sessions: Arc<dyn SessionsData> = Arc::new(sessions());
    let (handle, shell) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    Shell::with_transcripts(
                        data,
                        transcripts,
                        Appearance::Fixed(ThemeName::Dark),
                        window,
                        cx,
                    )
                    .with_sessions(sessions, window, cx)
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1800.), px(900.)));
    let center: Arc<dyn NotificationsData> = Arc::new(center);
    cx.update(|_, cx| shell.update(cx, |s, cx| s.set_notifications_data(center, cx)));
    cx.update(|window, cx| shell.update(cx, |s, cx| s.make_all_pages(window, cx)));
    let screen = cx.read(|cx| shell.read(cx).sessions_screen().cloned().unwrap());
    let mut ui = Ui { shell, screen, cx };
    ui.settle();
    ui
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
            .unwrap_or_else(|| panic!("{s} isn't on screen"));
        self.cx.simulate_click(b.center(), Modifiers::none());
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
}

#[test]
fn the_demo_sessions_page_badges_the_fixture_s_sessions() {
    let mut app = app();
    let center = sessions().demo_notifications();
    let mut ui = open_demo(&mut app, center.clone());

    // The Sessions page: the fixture's counts, off the center's map.
    ui.click("nav-nav.sessions");
    let expected: BTreeMap<String, u32> = [(FLAKY.to_owned(), 2), (LEAK.to_owned(), 1)].into();
    assert_eq!(ui.badges(), expected);
    assert!(ui.drawn("session-row-unread-1") && ui.drawn("session-row-unread-3"));
    assert!(!ui.drawn("session-row-unread-0"), "the tab on screen: none");
    assert_eq!(ui.pill().as_deref(), Some("3 new"));
    assert!(ui.drawn("sessions-unread-filter"));
    // The rail's tile reads the same map.
    assert!(ui.drawn(&format!("workspace-notification-badge-{W1}")));

    // The center keeps the demo inbox beside them.
    let c = ui.center();
    let (w1, demo, other, total) = ui.cx.read(|cx| {
        let u = c.read(cx).unread();
        (
            u.count(W1),
            u.count("wks_demo"),
            u.count("wks_other"),
            u.total_unread(),
        )
    });
    assert_eq!((w1, demo, other, total), (3, 3, 1, 7));
    let listed: Vec<String> = ui.cx.read(|cx| {
        c.read(cx)
            .drawer()
            .items
            .iter()
            .map(|r| r.id.clone())
            .collect()
    });
    assert_eq!(
        listed,
        [
            format!("{FLAKY}-1"),
            format!("{LEAK}-1"),
            format!("{FLAKY}-2"),
            "n1".into(),
            "n2".into(),
            "n3".into(),
            "n4".into(),
        ],
        "newest first"
    );

    // Back on the chat: the strip's FLAKY and LEAK tabs carry theirs, and
    // the tab on screen (SHELL, nothing to read) sends no read.
    ui.click("sessions-back-chat");
    assert!(ui.drawn("tab-unread-2") && ui.drawn("tab-unread-4"));
    assert!(!ui.drawn("tab-unread-1"));
    let active = ui.cx.read(|cx| {
        let s = ui.shell.read(cx).state();
        s.strip(W1).unwrap().active().map(str::to_owned)
    });
    assert_eq!(active.as_deref(), Some(SHELL));
    assert!(
        !center
            .calls()
            .iter()
            .any(|c| matches!(c, Call::MarkSession { .. })),
        "{:?}",
        center.calls()
    );
}
