//! OS notifications and the dock badge (U15b) in the shell, over the
//! fixture data and the recording platform (no toast reaches the OS, the
//! dock is never touched): the badge follows the center's total from
//! mount, without a frame; a live row the user isn't attending becomes a
//! toast; the active workspace's `enabled: false` silences them; a toast's
//! click raises the window, reads the session's latest row and goes to it
//! (across workspaces too), and only raises it with `onClick: "dismiss"`;
//! the test notification goes through the same platform; off the chat no
//! session is on screen, so the chat just left gets toasts and keeps its
//! rows unread until it's back (U21p6i16). macOS (the CoreText text
//! system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::{LiveStatus, ShellChange, ShellData};
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_gpui_theme::ThemeName;
use claudius_notifications::NotificationsData;
use claudius_notifications::fixture::{Call, FixtureNotificationsData, row};
use claudius_notifications::types::NotificationRow;
use claudius_os_notifications::fake::RecordingDesktop;
use claudius_os_notifications::{OsDelivery, Toast};
use gpui::{
    AppContext as _, Entity, SystemNotificationResponse, TestAppContext, TestDispatcher,
    VisualTestContext, WindowOptions, WindowVisibility, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

/// The fixture's active workspace (`claudius`) and its shown tab.
const W1: &str = "wks_3f2a9c81d0e4";
const SHOWN: &str = "3e9a7c41-0b2d-4e8f-8c6a-1d2e3f405162";
/// Another tab of W1.
const OTHER_TAB: &str = "8c1f0b2e-5d4a-4f7e-9a61-2b3c4d5e6f70";
/// The second workspace (`rust-port`) and one of its sessions.
const W2: &str = "wks_7b41e05c92aa";
const W2_TAB: &str = "c6e5d4f3-2a1b-4c0d-8e9f-7a6b5c4d3e2f";

struct Ui {
    shell: Entity<Shell>,
    shell_data: FixtureShellData,
    data: FixtureNotificationsData,
    desk: RecordingDesktop,
    cx: VisualTestContext,
}

fn idle(id: &str, ws: &str, session: &str, at: f64) -> NotificationRow {
    row(
        id,
        ws,
        Some(session),
        "session_idle",
        "Claude finished a turn",
        Some("Refactor the settings page"),
        at,
    )
}

/// The shell with W1's `defaults.notifications` set to `prefs` (none:
/// the fixture's), and two unread rows: one in W1, one in W2.
fn open(app: &mut TestAppContext, prefs: Option<Value>) -> Ui {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let mut fixture = FixtureShellData::builtin().snapshot();
    if let Some(p) = prefs {
        let w = &mut fixture.workspaces.workspaces[0];
        assert_eq!(w.id, W1);
        w.extra.insert(
            "defaults".into(),
            json!({ "model": "opus", "notifications": p }),
        );
    }
    let fixture = FixtureShellData::new(fixture);
    let shell_data: Arc<dyn ShellData> = Arc::new(fixture.clone());
    let data = FixtureNotificationsData::new(vec![
        idle("n1", W1, OTHER_TAB, 1.),
        idle("n2", W2, W2_TAB, 2.),
    ]);
    let desk = RecordingDesktop::new();
    let delivery = Arc::new(OsDelivery::new(Arc::new(desk.clone()), "run"));
    let (handle, shell) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Shell::new(shell_data, Appearance::Fixed(ThemeName::Dark), window, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1440.), px(900.)));
    let notifications: Arc<dyn NotificationsData> = Arc::new(data.clone());
    // As main.rs: the delivery, then the center's data.
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.set_os_delivery(delivery, cx);
            s.set_notifications_data(notifications, cx);
        })
    });
    let mut ui = Ui {
        shell,
        shell_data: fixture,
        data,
        desk,
        cx,
    };
    ui.settle();
    ui
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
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

    fn route(&mut self) -> Route {
        self.cx
            .read(|cx| self.shell.read(cx).state().route().clone())
    }

    fn title(&mut self) -> Option<String> {
        self.cx
            .read(|cx| self.shell.read(cx).unread_window_title().map(str::to_owned))
    }

    fn active(&mut self) -> bool {
        self.cx.update(|window, _| window.is_window_active())
    }

    /// The user leaves the window (another app in front).
    fn away(&mut self) {
        self.cx.deactivate_window();
        self.settle();
        assert!(!self.active());
    }

    fn click(&mut self, tag: &str) {
        self.cx
            .simulate_system_notification_response(SystemNotificationResponse {
                tag: tag.to_owned().into(),
                action_id: None,
            });
        self.settle();
    }

    fn mark_reads(&self) -> Vec<String> {
        self.data
            .calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::MarkRead { id, .. } => Some(id),
                _ => None,
            })
            .collect()
    }

    /// The `read-by-session` POSTs (`markSessionRead`): workspace, session.
    fn session_reads(&self) -> Vec<(String, String)> {
        self.data
            .calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::MarkSession { workspace, session } => Some((workspace, session)),
                _ => None,
            })
            .collect()
    }

    /// Whether the server still holds row `id` unread.
    fn unread(&self, id: &str) -> bool {
        self.data
            .rows()
            .iter()
            .find(|r| r.id == id)
            .unwrap_or_else(|| panic!("no row {id}"))
            .read_at
            .is_none()
    }

    /// The session the center is told is on screen (`useActiveSessionId`).
    fn on_screen(&mut self) -> Option<String> {
        self.cx.read(|cx| {
            let center = self.shell.read(cx).notification_center().unwrap();
            center.read(cx).host().active_session.clone()
        })
    }

    /// The user comes back to the window.
    fn regain(&mut self) {
        self.cx.update(|window, _| window.activate_window());
        self.settle();
        assert!(self.active());
    }

    /// A link to `route` (a soft navigation: a new history entry).
    fn go(&mut self, route: Route) {
        let shell = self.shell.clone();
        self.cx
            .update(|_, cx| shell.update(cx, |s, cx| s.navigate(route, cx)));
        self.settle();
    }

    /// Back (`back`) or Forward (`!back`).
    fn traverse(&mut self, back: bool) {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| {
            shell.update(cx, |s, cx| {
                s.update_state(cx, |st| if back { st.back() } else { st.forward() })
            })
        });
        self.settle();
    }

    fn on_chat(&mut self) -> bool {
        self.cx.read(|cx| self.shell.read(cx).state().on_chat())
    }

    fn toast_tags(&self) -> Vec<String> {
        self.desk.toasts().into_iter().map(|t| t.tag).collect()
    }
}

#[test]
fn the_badge_follows_the_total_from_mount_without_a_frame() {
    let mut app = app();
    let mut ui = open(&mut app, None);
    // Mount clears the dock, then the counts answer: both workspaces.
    assert_eq!(ui.desk.badges(), ["", "2"]);
    // The window title carries it too (`document.title`).
    assert_eq!(ui.title().as_deref(), Some("(2) Claudius"));
    // A new row: the stream's state moves the badge with no draw (the
    // window may be hidden).
    ui.data.push(idle("n3", W2, W2_TAB, 3.));
    ui.cx.run_until_parked();
    assert_eq!(ui.desk.badges().last().map(String::as_str), Some("3"));
    // Reading a workspace clears its share.
    let center = ui
        .cx
        .read(|cx| ui.shell.read(cx).notification_center())
        .unwrap();
    ui.cx
        .update(|_, cx| center.update(cx, |c, cx| c.clear_workspace(W2, cx)));
    ui.cx.run_until_parked();
    assert_eq!(ui.desk.badges().last().map(String::as_str), Some("1"));
    ui.settle();
    assert_eq!(ui.title().as_deref(), Some("(1) Claudius"));
    // No repeat for an unchanged total.
    let n = ui.desk.badges().len();
    ui.settle();
    assert_eq!(ui.desk.badges().len(), n);
}

#[test]
fn a_row_the_user_isnt_attending_becomes_a_toast() {
    let mut app = app();
    let mut ui = open(&mut app, None);
    assert!(ui.desk.toasts().is_empty(), "the boot rows aren't toasted");
    // Attending the window, a row for another tab: shown (only the session
    // on screen is suppressed).
    ui.cx.update(|window, _| window.activate_window());
    ui.settle();
    assert!(ui.active());
    ui.data.push(idle("n3", W1, OTHER_TAB, 3.));
    ui.settle();
    assert_eq!(
        ui.desk.toasts(),
        [Toast {
            tag: format!("{OTHER_TAB}/n3"),
            title: "Claude finished a turn".into(),
            body: "Refactor the settings page".into(),
            silent: false,
        }]
    );
    // The shown session while attending: read on arrival, no toast.
    ui.data.push(idle("n4", W1, SHOWN, 4.));
    ui.settle();
    assert_eq!(ui.desk.toasts().len(), 1);
    // Away from the window: the shown session's rows are toasted too.
    ui.away();
    ui.data.push(idle("n5", W1, SHOWN, 5.));
    ui.settle();
    let toasts = ui.desk.toasts();
    assert_eq!(toasts.len(), 2);
    assert_eq!(toasts[1].tag, format!("{SHOWN}/n5"));
}

/// GF141: macOS draws no frame for a covered window, so attention can't
/// wait for one: left, or hidden while still the active window, the shown
/// session's row stays unread and is toasted.
#[test]
fn a_window_left_or_hidden_without_a_frame_is_not_attended() {
    for hide in [false, true] {
        let mut app = app();
        let mut ui = open(&mut app, None);
        ui.cx.update(|window, _| window.activate_window());
        ui.settle();
        ui.data.push(idle("n3", W1, SHOWN, 3.));
        ui.settle();
        assert!(!ui.unread("n3"), "read on arrival");
        assert!(ui.desk.toasts().is_empty());
        ui.cx.skip_drawing();
        if hide {
            ui.cx.simulate_visibility_change(WindowVisibility::Hidden);
            assert!(ui.active());
        } else {
            ui.cx.deactivate_window();
        }
        ui.data.push(idle("n4", W1, SHOWN, 4.));
        ui.cx.run_until_parked();
        assert!(ui.unread("n4"), "hide: {hide}");
        assert_eq!(ui.toast_tags(), [format!("{SHOWN}/n4")]);
        // The title counts it, still without a frame (GF149).
        assert_eq!(ui.title().as_deref(), Some("(3) Claudius"));
        // Back: the session on screen is read.
        if hide {
            ui.cx.simulate_visibility_change(WindowVisibility::Visible);
        } else {
            ui.cx.update(|window, _| window.activate_window());
        }
        ui.cx.run_until_parked();
        assert!(!ui.unread("n4"), "hide: {hide}");
        assert_eq!(ui.title().as_deref(), Some("(2) Claudius"));
    }
}

/// GF149: a window covered from the start still opens the stream.
#[test]
fn the_center_needs_no_frame_to_start() {
    let mut app = app();
    let mut ui = open(&mut app, None);
    ui.cx.skip_drawing();
    let data = FixtureNotificationsData::new(vec![idle("n1", W1, OTHER_TAB, 1.)]);
    let source: Arc<dyn NotificationsData> = Arc::new(data.clone());
    ui.cx.update(|_, cx| {
        ui.shell
            .update(cx, |s, cx| s.set_notifications_data(source, cx))
    });
    ui.cx.run_until_parked();
    assert!(data.calls().contains(&Call::Stream));
    assert_eq!(ui.title().as_deref(), Some("(1) Claudius"));
    assert_eq!(ui.desk.badges().last().map(String::as_str), Some("1"));
}

/// GF139: a new notification state reads the sessions again, so a
/// background tab's dot follows, both ways; no state reads nothing.
#[test]
fn a_new_state_moves_the_background_tabs_dots() {
    let mut app = app();
    let mut ui = open(&mut app, None);
    let status = |ui: &mut Ui| {
        ui.cx.read(|cx| {
            let s = ui.shell.read(cx).state();
            let row = s.sessions(W1).iter().find(|r| r.id == OTHER_TAB);
            row.unwrap().status
        })
    };
    let set = |ui: &Ui, to: LiveStatus| {
        // Nothing tells the shell: a server-side change of a session the
        // chat isn't bound to.
        ui.shell_data.change(
            ShellChange::OpenTabs {
                workspace_id: W1.into(),
            },
            |f| {
                let row = f.sessions.iter_mut().find(|r| r.id == OTHER_TAB).unwrap();
                row.status = Some(to);
            },
        );
    };
    for (at, to) in [(3., LiveStatus::Running), (4., LiveStatus::Idle)] {
        let before = status(&mut ui);
        set(&ui, to);
        ui.settle();
        assert_eq!(status(&mut ui), before, "not told yet");
        ui.data.push(idle(&format!("n{at}"), W2, W2_TAB, at));
        ui.cx.run_until_parked();
        assert_eq!(status(&mut ui), Some(to));
    }
}

#[test]
fn a_workspace_with_notifications_off_shows_no_toast() {
    let mut app = app();
    let mut ui = open(&mut app, Some(json!({ "enabled": false })));
    ui.away();
    ui.data.push(idle("n3", W2, W2_TAB, 3.));
    ui.data.push(row(
        "n4",
        W1,
        Some(OTHER_TAB),
        "permission_request",
        "Permission needed: Bash",
        Some("ls"),
        4.,
    ));
    ui.settle();
    assert!(ui.desk.toasts().is_empty());
    // The badge still counts them.
    assert_eq!(ui.desk.badges().last().map(String::as_str), Some("4"));
    // The test notification ignores the pref.
    let center = ui
        .cx
        .read(|cx| ui.shell.read(cx).notification_center())
        .unwrap();
    let sent = ui
        .cx
        .read(|cx| center.read(cx).send_test("Claudius", "Test"));
    assert!(sent);
    let toasts = ui.desk.toasts();
    assert_eq!(toasts.len(), 1);
    assert_eq!(toasts[0].tag, "/test-run-1");
    assert_eq!(toasts[0].title, "Claudius");
    // Its click only raises the window.
    ui.click(&toasts[0].tag);
    assert!(ui.active());
    assert!(ui.mark_reads().is_empty());
}

#[test]
fn a_click_raises_the_window_and_jumps_to_the_session() {
    let mut app = app();
    let mut ui = open(&mut app, None);
    let start = ui.route();
    ui.away();
    ui.data.push(idle("n3", W1, OTHER_TAB, 3.));
    ui.settle();
    let tag = ui.desk.toasts()[0].tag.clone();
    ui.click(&tag);
    assert!(ui.active(), "the click raises the window");
    assert_eq!(ui.mark_reads(), ["n3"], "jumpTo reads the row");
    let route = ui.route();
    assert_ne!(route, start);
    assert_eq!(
        route,
        Route::page(
            W1,
            WorkspacePage::Chat {
                session: Some(OTHER_TAB.into())
            }
        )
    );
    // Another workspace's row: its workspace's session.
    ui.away();
    ui.data.push(idle("n4", W2, W2_TAB, 4.));
    ui.settle();
    let tag = ui.desk.toasts()[1].tag.clone();
    ui.click(&tag);
    assert!(ui.active());
    assert_eq!(ui.mark_reads(), ["n3", "n4"]);
    assert_eq!(
        ui.route(),
        Route::page(
            W2,
            WorkspacePage::Chat {
                session: Some(W2_TAB.into())
            }
        )
    );
    // A toast of an earlier run (no row for its session): only the raise.
    ui.away();
    let before = ui.route();
    ui.click("s-gone/n-gone");
    assert!(ui.active());
    assert_eq!(ui.mark_reads().len(), 2);
    assert_eq!(ui.route(), before);
}

#[test]
fn a_click_with_dismiss_only_raises_the_window() {
    let mut app = app();
    let mut ui = open(&mut app, Some(json!({ "onClick": "dismiss" })));
    let start = ui.route();
    ui.away();
    ui.data.push(idle("n3", W1, OTHER_TAB, 3.));
    ui.settle();
    let tag = ui.desk.toasts()[0].tag.clone();
    ui.click(&tag);
    assert!(ui.active());
    assert!(ui.mark_reads().is_empty());
    assert_eq!(ui.route(), start);
}

/// A move off the chat (U21p6i16). Another page has no session on screen,
/// so a row for the chat just left gets a toast and stays unread, and the
/// regain reads nothing; the chat's return reads it. The TS matches since
/// U21p6i17: `useActiveSessionId` keeps a `claudius:session-bound` id only
/// while the page it was bound on is shown (useActiveSessionId.ts:78-85),
/// so after a `<Link>` or `router.push` off the chat its provider toasts
/// such a row and leaves it unread (NotificationsProvider.tsx:320-350) and
/// reads nothing at the regain (:551-553).
#[test]
fn the_chat_left_for_another_page_isnt_on_screen() {
    let mut app = app();
    let mut ui = open(&mut app, None);
    ui.regain();
    assert!(ui.on_chat());
    assert_eq!(ui.on_screen().as_deref(), Some(SHOWN));
    assert!(
        ui.session_reads().is_empty(),
        "nothing of SHOWN to read yet"
    );

    // The rail's Settings tile (or ChatSurface's `router.push("/settings")`).
    ui.go(Route::Settings);
    ui.data.push(idle("n3", W1, SHOWN, 3.));
    ui.settle();
    assert_eq!(
        ui.toast_tags(),
        [format!("{SHOWN}/n3")],
        "the chat just left gets a toast"
    );
    assert!(ui.unread("n3"), "and its row stays unread");
    assert!(ui.mark_reads().is_empty());
    assert_eq!(ui.desk.badges().last().map(String::as_str), Some("3"));
    assert_eq!(ui.on_screen(), None, "Settings shows no session");

    // Away, a row (a toast in the TS too), then the regain: nothing read.
    ui.away();
    ui.data.push(idle("n4", W1, SHOWN, 4.));
    ui.settle();
    assert_eq!(ui.toast_tags().len(), 2);
    ui.regain();
    assert!(ui.session_reads().is_empty(), "the regain reads no session");
    assert!(ui.unread("n3") && ui.unread("n4"));

    // A workspace page (the rail's Git link): no session either.
    ui.go(Route::page(W1, WorkspacePage::Git));
    ui.data.push(idle("n5", W1, SHOWN, 5.));
    ui.settle();
    assert_eq!(ui.toast_tags().last(), Some(&format!("{SHOWN}/n5")));
    assert!(ui.unread("n5"));
    assert_eq!(ui.on_screen(), None, "Git shows no session");

    // Back to Settings, then to the chat: its session is on screen again
    // and read (ChatSurface's effect on the bound id, ChatSurface.tsx:1132-1136).
    ui.traverse(true);
    assert_eq!(ui.route(), Route::Settings);
    assert!(ui.session_reads().is_empty());
    ui.traverse(true);
    assert!(ui.on_chat());
    assert_eq!(ui.session_reads(), [(W1.to_owned(), SHOWN.to_owned())]);
    assert!(!ui.unread("n3") && !ui.unread("n4") && !ui.unread("n5"));
    assert_eq!(ui.on_screen().as_deref(), Some(SHOWN));
    // There, attending: read on arrival, no toast.
    ui.data.push(idle("n6", W1, SHOWN, 6.));
    ui.settle();
    assert_eq!(ui.mark_reads(), ["n6"]);
    assert_eq!(ui.toast_tags().len(), 3);
}

/// Back and Forward between the chat and another page (U21p6i16) match the
/// TS, whose `popstate` re-reads the URL (useActiveSessionId.ts:56-58):
/// Forward onto Settings shows no session (a toast, the row unread), and
/// Back onto the chat reads it.
#[test]
fn back_and_forward_off_the_chat_show_no_session() {
    let mut app = app();
    let mut ui = open(&mut app, None);
    ui.regain();
    ui.go(Route::Settings);
    ui.traverse(true);
    assert!(ui.on_chat());
    ui.traverse(false);
    assert_eq!(ui.route(), Route::Settings);
    ui.data.push(idle("n3", W1, SHOWN, 3.));
    ui.settle();
    assert_eq!(ui.toast_tags(), [format!("{SHOWN}/n3")]);
    assert!(ui.unread("n3"));
    assert!(ui.mark_reads().is_empty());
    assert_eq!(
        ui.on_screen(),
        None,
        "Forward onto Settings shows no session"
    );
    ui.traverse(true);
    assert!(ui.on_chat());
    assert_eq!(ui.session_reads(), [(W1.to_owned(), SHOWN.to_owned())]);
    assert!(!ui.unread("n3"));
}

/// GF837: a window that shows again reads the workspaces and the unread
/// counts, focused or not, and once when it gets the focus too.
#[test]
fn a_window_shown_again_reads_once() {
    for focused in [false, true] {
        let mut app = app();
        let mut ui = open(&mut app, None);
        ui.away();
        ui.cx.simulate_visibility_change(WindowVisibility::Hidden);
        ui.settle();
        ui.cx
            .executor()
            .advance_clock(std::time::Duration::from_secs(5));
        let counts = |ui: &Ui| {
            let calls = ui.data.calls();
            calls.iter().filter(|c| matches!(c, Call::Counts)).count()
        };
        let before = (ui.shell_data.workspace_reads(), counts(&ui));
        ui.cx.simulate_visibility_change(WindowVisibility::Visible);
        ui.settle();
        if focused {
            ui.regain();
        }
        let after = (ui.shell_data.workspace_reads(), counts(&ui));
        let read = (after.0 - before.0, after.1 - before.1);
        assert_eq!(read, (1, 1), "focused: {focused}");
    }
}
