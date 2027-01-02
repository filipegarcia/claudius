//! The sessions browser in the shell's headless window (`TestAppContext`,
//! CoreText): the Sessions route draws the list, typing narrows it, the
//! keys move and open, rename and delete ask and send, and resume opens a
//! chat tab. The shell's notifications center is fed the fixture's unread
//! counts (`FixtureSessionsData::notifications`), as main.rs gives the
//! shell both. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_a11y::{Live, Role, Toggled, probe};
use claudius_app::data::{DataFuture, ShellData};
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::sessions::data::{Reply, SessionsChange, SessionsData, SessionsRequest};
use claudius_app::sessions::detail::{COPY_RESET_MS, CopyState};
use claudius_app::sessions::fixture::FixtureSessionsData;
use claudius_app::sessions::view::SessionsScreen;
use claudius_app::shell::{Appearance, Shell};
use claudius_gpui_theme::ThemeName;
use claudius_notifications::NotificationsData;
use claudius_notifications::fixture::{FixtureNotificationsData, row};
use futures::FutureExt as _;
use futures::channel::mpsc::UnboundedReceiver;
use gpui::{
    AppContext as _, Entity, FocusHandle, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers,
    MouseButton, TestAppContext, TestDispatcher, VisualTestContext, WindowOptions, point, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

const W1: &str = "wks_3f2a9c81d0e4";
const W2: &str = "wks_7b41e05c92aa";
const ROOT: &str = "/Users/demo/src/claudius";
const ROOT_Q: &str = "%2FUsers%2Fdemo%2Fsrc%2Fclaudius";
const SHELL: &str = "3e9a7c41-0b2d-4e8f-8c6a-1d2e3f405162";
const FLAKY: &str = "b7d24f19-6c3e-4a5b-9d8e-7f6a5b4c3d2e";
const LOGIN_PAGE: &str = "d4e5f6a7-b8c9-4d0e-9f1a-2b3c4d5e6f7a";
const LOGIN_FIX: &str = "e5f6a7b8-c9d0-4e1f-8a2b-3c4d5e6f7a8b";

struct Ui {
    shell: Entity<Shell>,
    screen: Entity<SessionsScreen>,
    data: Arc<FixtureSessionsData>,
    /// The notifications center's server.
    notifications: FixtureNotificationsData,
    cx: VisualTestContext,
}

fn app() -> TestAppContext {
    app_in(ThemeName::Dark)
}

fn app_in(theme: ThemeName) -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| claudius_app::init(theme, cx));
    cx
}

/// The shell (in the app's `Root`, as `open_main_window` opens it) with the
/// sessions browser over the bundled fixture.
fn open(app: &mut TestAppContext) -> Ui {
    open_in(app, ThemeName::Dark)
}

fn open_in(app: &mut TestAppContext, theme: ThemeName) -> Ui {
    let data = Arc::new(FixtureSessionsData::builtin());
    let sessions: Arc<dyn SessionsData> = data.clone();
    open_with(app, theme, data, sessions)
}

/// Over `sessions`, which `data` (the fixture it records into) answers.
fn open_with(
    app: &mut TestAppContext,
    theme: ThemeName,
    data: Arc<FixtureSessionsData>,
    sessions: Arc<dyn SessionsData>,
) -> Ui {
    let now = data.now();
    let shell_data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let (handle, shell) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    Shell::new(shell_data, Appearance::Fixed(theme), window, cx)
                        .with_sessions(sessions, window, cx)
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1440.), px(900.)));
    let screen = cx.read(|cx| shell.read(cx).sessions_screen().cloned().unwrap());
    cx.update(|_, cx| screen.update(cx, |s, cx| s.set_clock(now, cx)));
    let notifications = data.notifications();
    let center: Arc<dyn NotificationsData> = Arc::new(notifications.clone());
    cx.update(|_, cx| shell.update(cx, |s, cx| s.set_notifications_data(center, cx)));
    let mut ui = Ui {
        shell,
        screen,
        data,
        notifications,
        cx,
    };
    ui.settle();
    ui
}

/// Opened on the workspace's Sessions page.
fn on_list(app: &mut TestAppContext) -> Ui {
    let mut ui = open(app);
    ui.click("nav-nav.sessions");
    assert!(ui.drawn("sessions-screen"));
    ui.data.clear_requests();
    ui
}

/// GP06: a caret blink in the search box replays the rows; typing, the
/// selection and a rename elsewhere build them anew.
#[test]
fn a_caret_blink_builds_no_session_row() {
    let built = claudius_a11y::rows::built;
    let mut app = app();
    let mut ui = on_list(&mut app);
    ui.click("sessions-search");
    // The page's own timers are over.
    ui.wait();
    let rows = ui.listed().len();
    assert!(rows >= 3);
    let screen = ui.screen.clone();
    let before = built();
    for _ in 0..10 {
        ui.cx.executor().advance_clock(Duration::from_millis(500));
        ui.cx.run_until_parked();
        // As the field's own draw has the page drawn.
        screen.update(&mut ui.cx, |_, cx| cx.notify());
        ui.cx.run_until_parked();
    }
    assert_eq!(built() - before, 0);
    ui.cx.simulate_keystrokes("down");
    ui.cx.run_until_parked();
    assert!(built() - before >= rows);
    ui.type_text("login");
    ui.wait();
    let found = ui.listed();
    assert!(!found.is_empty() && found.len() < rows);
    let last = Box::leak(format!("session-row-{}", found.len() - 1).into_boxed_str());
    let past = Box::leak(format!("session-row-{}", found.len()).into_boxed_str());
    assert!(ui.drawn(last) && !ui.drawn(past));
}

/// Opened on the rich session's page.
fn on_session(app: &mut TestAppContext) -> Ui {
    let mut ui = open(app);
    ui.open(&format!("/{W1}/sessions/{SHELL}?dir={ROOT_Q}"));
    assert!(ui.drawn("session-header"));
    ui.data.clear_requests();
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

    /// Past the search's debounces.
    fn wait(&mut self) {
        self.cx.executor().advance_clock(Duration::from_millis(350));
        self.settle();
    }

    fn drawn(&mut self, selector: &'static str) -> bool {
        self.cx.debug_bounds(selector).is_some()
    }

    fn click(&mut self, selector: &'static str) {
        let b = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn keys(&mut self, keystrokes: &str) {
        self.cx.simulate_keystrokes(keystrokes);
        self.settle();
    }

    fn type_text(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.settle();
    }

    fn open(&mut self, url: &str) {
        let shell = self.shell.clone();
        self.cx
            .update(|_, cx| shell.update(cx, |s, cx| s.open_url(url, cx)));
        self.settle();
    }

    fn route(&mut self) -> Route {
        let shell = self.shell.clone();
        self.cx.read(|cx| shell.read(cx).state().route().clone())
    }

    fn screen<T>(&mut self, f: impl FnOnce(&SessionsScreen) -> T) -> T {
        let screen = self.screen.clone();
        self.cx.read(|cx| f(screen.read(cx)))
    }

    fn listed(&mut self) -> Vec<String> {
        self.screen(|s| {
            s.list()
                .expect("the list page")
                .filtered()
                .iter()
                .map(|r| r.session_id.clone())
                .collect()
        })
    }

    fn selected(&mut self) -> Option<String> {
        self.screen(|s| s.list().and_then(|l| l.selected().map(str::to_owned)))
    }

    fn active_tab(&mut self) -> Option<String> {
        let shell = self.shell.clone();
        self.cx.read(|cx| {
            let s = shell.read(cx).state();
            let ws = s.active_workspace()?.id.clone();
            s.strip(&ws)?.active().map(str::to_owned)
        })
    }

    fn tabs(&mut self) -> Vec<String> {
        let shell = self.shell.clone();
        self.cx.read(|cx| {
            let s = shell.read(cx).state();
            s.strip(W1).unwrap().tabs().to_vec()
        })
    }
}

fn session_route(id: &str) -> Route {
    Route::page(
        W1,
        WorkspacePage::Session {
            id: id.into(),
            dir: Some(ROOT.into()),
        },
    )
}

#[test]
fn the_sessions_route_draws_the_workspaces_list() {
    let mut app = app();
    let mut ui = open(&mut app);
    // Elsewhere the screen isn't drawn and fetches nothing.
    assert!(!ui.drawn("sessions-screen"));
    assert!(ui.data.requests().is_empty());
    ui.click("nav-nav.sessions");
    assert_eq!(ui.route(), Route::page(W1, WorkspacePage::Sessions));
    assert_eq!(
        ui.data.requests(),
        [SessionsRequest::List {
            dir: Some(ROOT.into()),
            limit: 200
        }]
    );
    for sel in [
        "sessions-header",
        "sessions-search",
        "sessions-search-transcripts",
        "sessions-refresh",
        "sessions-branches",
        "branch-all",
        "sessions-unread-filter",
        "sessions-list",
        "session-row-0",
        "session-open-0",
        "session-account-0",
        "session-row-unread-1",
    ] {
        assert!(ui.drawn(sel), "{sel}");
    }
    assert!(!ui.drawn("sessions-confirm"));
    assert!(!ui.drawn("sessions-search-status"));
    assert!(!ui.drawn("sessions-load-more"));
    assert_eq!(ui.listed().len(), 16);
    // The list is laid out top to bottom.
    let a = ui.cx.debug_bounds("session-row-0").unwrap();
    let b = ui.cx.debug_bounds("session-row-1").unwrap();
    assert!(b.origin.y >= a.origin.y + a.size.height);
    // A click on a row opens its page.
    ui.click("session-open-1");
    assert_eq!(ui.route(), session_route(FLAKY));
    assert!(ui.drawn("session-header") && ui.drawn("session-transcript"));
    assert!(!ui.drawn("sessions-list"));
}

#[test]
fn typing_in_the_search_box_narrows_the_list_and_enter_opens_the_best() {
    let mut app = app();
    let mut ui = on_list(&mut app);
    ui.click("sessions-search");
    ui.type_text("login");
    // The field search is immediate.
    assert_eq!(ui.listed()[..2], [LOGIN_PAGE, LOGIN_FIX]);
    assert!(ui.drawn("session-row-1"));
    ui.wait();
    // "Search in transcripts" is off: no content scan.
    assert!(ui.data.requests().is_empty());
    ui.type_text(" page");
    assert_eq!(ui.listed(), [LOGIN_PAGE]);
    assert!(!ui.drawn("session-row-1"));
    ui.keys("enter");
    assert_eq!(ui.route(), session_route(LOGIN_PAGE));
}

/// GF349: from the search box, Enter opens the row the arrows went to, and
/// only that.
#[test]
fn enter_in_the_search_box_opens_the_row_the_arrows_chose() {
    let mut app = app();
    let mut ui = on_list(&mut app);
    ui.keys("cmd-f");
    ui.type_text("login");
    let second = ui.listed()[1].clone();
    ui.keys("down");
    ui.keys("down");
    assert_eq!(ui.selected(), Some(second.clone()));
    ui.keys("enter");
    assert_eq!(ui.route(), session_route(&second));
}

#[test]
fn a_query_with_no_match_says_so() {
    let mut app = app();
    let mut ui = on_list(&mut app);
    ui.click("sessions-search");
    ui.type_text("n:zzz-nothing");
    assert!(ui.screen(|s| s.list().unwrap().query_pending()));
    ui.wait();
    // Settled: the older search has nothing more to load.
    assert!(!ui.screen(|s| s.list().unwrap().query_pending()));
    assert!(ui.listed().is_empty());
    assert!(ui.drawn("sessions-search-status"));
    assert!(!ui.drawn("session-row-0"));
    // Coming back to the page starts over, the box emptied.
    ui.keys("cmd-alt-g");
    ui.keys("cmd-alt-s");
    assert_eq!(ui.route(), Route::page(W1, WorkspacePage::Sessions));
    assert_eq!(ui.listed().len(), 16);
    assert_eq!(ui.screen(|s| s.list().unwrap().filter().to_owned()), "");
    ui.click("sessions-search");
    ui.type_text("login");
    assert_eq!(
        ui.screen(|s| s.list().unwrap().filter().to_owned()),
        "login"
    );
}

#[test]
fn search_in_transcripts_asks_the_server_after_the_debounce() {
    let mut app = app();
    let mut ui = on_list(&mut app);
    ui.click("sessions-search-transcripts");
    ui.click("sessions-search");
    ui.type_text("bare scoped");
    assert!(ui.listed().is_empty());
    ui.wait();
    assert_eq!(
        ui.data.requests(),
        [SessionsRequest::Search {
            q: "bare scoped".into(),
            dir: ROOT.into()
        }]
    );
    assert_eq!(ui.listed(), [SHELL]);
    assert!(ui.drawn("session-snippet-0"));
}

#[test]
fn the_keys_move_the_selection_and_open_it() {
    let mut app = app();
    let mut ui = on_list(&mut app);
    // The page has the keyboard on arrival.
    ui.keys("down");
    assert_eq!(ui.selected().as_deref(), Some(SHELL));
    ui.keys("down");
    assert_eq!(ui.selected().as_deref(), Some(FLAKY));
    ui.keys("end");
    let last = ui.listed().last().cloned();
    assert_eq!(ui.selected(), last);
    ui.keys("home");
    ui.keys("down");
    assert_eq!(ui.selected().as_deref(), Some(FLAKY));
    ui.keys("enter");
    assert_eq!(ui.route(), session_route(FLAKY));
    // The shell's shortcuts still work from the page, and after it.
    ui.keys("cmd-alt-g");
    assert_eq!(ui.route(), Route::page(W1, WorkspacePage::Git));
    ui.keys("cmd-alt-s");
    assert_eq!(ui.route(), Route::page(W1, WorkspacePage::Sessions));
    ui.keys("cmd-alt-c");
    assert_eq!(ui.route(), Route::chat(W1));
    ui.keys("cmd-alt-s");
    assert_eq!(ui.route(), Route::page(W1, WorkspacePage::Sessions));
}

/// GF346: a focused control takes Enter as a click; the page's own Enter
/// opens the selected row.
#[test]
fn enter_on_a_focused_button_presses_it() {
    let mut app = app();
    let mut ui = on_list(&mut app);
    ui.keys("down");
    // Escape gives the focus back to the button that asked.
    ui.click("session-delete-2");
    ui.keys("escape");
    assert!(!ui.drawn("sessions-confirm"));
    press_key(&mut ui, "enter");
    assert!(ui.drawn("sessions-confirm"), "Delete pressed again");
    assert_eq!(ui.route(), Route::page(W1, WorkspacePage::Sessions));
    ui.keys("escape");

    // One session's page.
    let mut app = self::app();
    let mut ui = on_session(&mut app);
    let raw = |ui: &mut Ui| ui.screen(|s| s.detail().unwrap().show_raw());
    ui.click("session-raw");
    assert!(raw(&mut ui));
    press_key(&mut ui, "enter");
    assert!(!raw(&mut ui), "Pretty pressed");
}

#[test]
fn find_session_focuses_the_search_box() {
    let mut app = app();
    let mut ui = on_list(&mut app);
    ui.keys("down");
    ui.keys("cmd-f");
    ui.type_text("fork");
    assert_eq!(ui.screen(|s| s.list().unwrap().filter().to_owned()), "fork");
    assert!(ui.listed().len() < 16);
}

#[test]
fn find_session_also_focuses_the_search_box_on_ctrl_f() {
    let mut app = app();
    let mut ui = on_list(&mut app);
    ui.keys("down");
    ui.keys("ctrl-f");
    ui.type_text("fork");
    assert_eq!(ui.screen(|s| s.list().unwrap().filter().to_owned()), "fork");
    assert!(ui.listed().len() < 16);
}

#[test]
fn resume_opens_the_session_in_a_chat_tab() {
    let mut app = app();
    let mut ui = on_list(&mut app);
    assert!(!ui.tabs().contains(&LOGIN_PAGE.to_owned()));
    ui.click("sessions-search");
    ui.type_text("Login page redesign");
    ui.click("session-resume-0");
    let route = ui.route();
    assert!(
        matches!(&route, Route::Workspace { id, page: WorkspacePage::Chat { .. } } if id == W1),
        "{route:?}"
    );
    assert_eq!(ui.active_tab().as_deref(), Some(LOGIN_PAGE));
    assert!(ui.tabs().contains(&LOGIN_PAGE.to_owned()));
    assert!(!ui.drawn("sessions-screen"));
    // Resume is navigation only.
    assert!(ui.data.requests().is_empty());
}

#[test]
fn delete_on_the_list_asks_first() {
    let mut app = app();
    let mut ui = on_list(&mut app);
    let third = ui.listed()[2].clone();
    ui.click("session-delete-2");
    assert!(ui.drawn("sessions-confirm"));
    ui.click("sessions-confirm-no");
    assert!(!ui.drawn("sessions-confirm"));
    assert!(ui.data.requests().is_empty());
    // Escape dismisses too.
    ui.click("session-delete-2");
    ui.keys("escape");
    assert!(!ui.drawn("sessions-confirm"));
    assert!(ui.data.requests().is_empty());
    ui.click("session-delete-2");
    ui.click("sessions-confirm-yes");
    let requests = ui.data.requests();
    assert_eq!(
        requests[0],
        SessionsRequest::Delete {
            id: third.clone(),
            dir: Some(ROOT.into())
        }
    );
    assert!(matches!(requests[1], SessionsRequest::List { .. }));
    assert_eq!(ui.listed().len(), 15);
    assert!(!ui.listed().contains(&third));
    // Enter answers yes.
    let next = ui.listed()[2].clone();
    ui.click("session-delete-2");
    ui.keys("enter");
    assert!(!ui.listed().contains(&next));
    assert_eq!(ui.route(), Route::page(W1, WorkspacePage::Sessions));
}

/// An Enter held since before the question opened doesn't answer it until it
/// comes up (GF345): the shell follows its window's keys.
#[test]
fn a_held_enter_doesn_t_confirm_a_delete() {
    let mut app = app();
    let mut ui = on_list(&mut app);
    let press = |ui: &mut Ui| {
        ui.cx.simulate_event(KeyDownEvent {
            keystroke: Keystroke::parse("enter").unwrap(),
            is_held: false,
            prefer_character_input: false,
        });
        ui.settle();
    };
    press(&mut ui);
    let (route, listed) = (ui.route(), ui.listed());
    ui.data.requests();
    ui.click("session-delete-2");
    press(&mut ui);
    assert!(ui.drawn("sessions-confirm"));
    ui.cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("enter").unwrap(),
    });
    ui.settle();
    assert!(ui.drawn("sessions-confirm"));
    assert_eq!((ui.route(), ui.listed()), (route, listed.clone()));
    press(&mut ui);
    assert!(!ui.drawn("sessions-confirm"));
    assert!(!ui.listed().contains(&listed[2]));
}

/// The Sessions list delete confirm runs on `claudius-dialog` (U35c): modal
/// `AlertDialog` named by the question, focus moves to OK on open, Tab /
/// Shift-Tab stay inside the dialog, Space presses the focused button, Enter
/// confirms even with Cancel focused, Escape cancels, and focus restores.
#[test]
fn list_delete_confirm_is_a_modal_dialog_with_browser_keys() {
    probe::enable();
    let mut app = app();
    let mut ui = on_list(&mut app);
    let before = ui.cx.update(|window, cx| window.focused(cx));

    let third = ui.listed()[2].clone();
    ui.click("session-delete-2");
    let question = ui
        .screen(|s| s.list().unwrap().delete_question())
        .expect("delete question");
    let card_bounds = ui.cx.debug_bounds("sessions-confirm-card").unwrap();
    assert_eq!(f32::from(card_bounds.size.width), 380.);
    assert!(ui.drawn("sessions-confirm-message"));

    let card = ui
        .cx
        .update(|window, _| probe::find(window, "sessions-confirm-card"))
        .expect("confirm card a11y node");
    assert_eq!(card.role(), Some(Role::AlertDialog));
    assert_eq!(card.name(), Some(question.as_str()));
    assert!(card.modal());
    for (id, label) in [
        ("sessions-confirm-no", "Cancel"),
        ("sessions-confirm-yes", "OK"),
    ] {
        let btn = ui.cx.update(|window, _| probe::find(window, id)).expect(id);
        assert_eq!((btn.role(), btn.name()), (Some(Role::Button), Some(label)));
        assert!(btn.focusable() && btn.clickable());
    }

    let ok_focus = ui.cx.update(|window, cx| window.focused(cx));
    assert!(ok_focus.is_some() && ok_focus != before, "OK has focus");

    // Tab cycles OK -> Cancel -> OK without escaping the dialog.
    ui.keys("tab");
    let cancel_focus = ui.cx.update(|window, cx| window.focused(cx));
    assert!(
        cancel_focus.is_some() && cancel_focus != before && cancel_focus != ok_focus,
        "Tab moves to Cancel"
    );
    ui.keys("tab");
    assert_eq!(
        ui.cx.update(|window, cx| window.focused(cx)),
        ok_focus,
        "Tab wraps back to OK"
    );
    ui.keys("shift-tab");
    assert_eq!(
        ui.cx.update(|window, cx| window.focused(cx)),
        cancel_focus,
        "Shift-Tab moves back to Cancel"
    );

    // Space on Cancel dismisses without deleting and restores focus to the
    // Delete button that opened the dialog.
    ui.keys("space");
    assert!(!ui.drawn("sessions-confirm-card"));
    assert!(ui.data.requests().is_empty());
    let trigger = ui.cx.update(|window, cx| window.focused(cx));
    assert!(
        trigger.is_some() && trigger != ok_focus && trigger != cancel_focus,
        "Cancel restores focus to the Delete trigger"
    );

    // Escape dismisses and restores focus to the same trigger.
    ui.click("session-delete-2");
    ui.keys("escape");
    assert!(!ui.drawn("sessions-confirm-card"));
    assert!(ui.data.requests().is_empty());
    assert_eq!(ui.cx.update(|window, cx| window.focused(cx)), trigger);

    // Enter confirms even with Cancel focused; the deleted row's trigger is
    // gone so focus leaves the closed dialog.
    ui.click("session-delete-2");
    ui.keys("tab");
    ui.keys("enter");
    assert!(!ui.drawn("sessions-confirm-card"));
    assert!(!ui.listed().contains(&third));
    let after_delete = ui.cx.update(|window, cx| window.focused(cx));
    assert!(after_delete != ok_focus && after_delete != cancel_focus);

    // Space on open presses OK (the default button).
    let next = ui.listed()[2].clone();
    ui.click("session-delete-2");
    ui.keys("space");
    assert!(!ui.drawn("sessions-confirm-card"));
    assert!(!ui.listed().contains(&next));
    let after_space = ui.cx.update(|window, cx| window.focused(cx));
    assert!(after_space != ok_focus && after_space != cancel_focus);
}

#[test]
fn a_failed_delete_shows_the_error() {
    let mut app = app();
    let mut ui = on_list(&mut app);
    ui.data.answer_next(
        |r| matches!(r, SessionsRequest::Delete { .. }),
        Ok(Reply::json(
            500,
            &json!({"error": "EACCES: permission denied"}),
        )),
    );
    assert!(!ui.drawn("sessions-action-error"));
    ui.click("session-delete-0");
    ui.click("sessions-confirm-yes");
    assert!(ui.drawn("sessions-action-error"));
    assert_eq!(
        ui.screen(|s| s.list().unwrap().action_error().map(str::to_owned)),
        Some("Delete failed (3e9a7c41): EACCES: permission denied".into())
    );
    assert_eq!(ui.listed().len(), 16);
}

#[test]
fn a_change_elsewhere_rereads_the_list() {
    let mut app = app();
    let mut ui = on_list(&mut app);
    ui.data.change(SessionsChange::List { dir: None }, |f| {
        f.sessions.retain(|s| s.session_id != FLAKY)
    });
    ui.settle();
    assert_eq!(ui.data.requests().len(), 1);
    assert_eq!(ui.listed().len(), 15);
    // A new notification: the center's map, with no re-read.
    assert!(!ui.drawn("session-row-unread-0"));
    ui.notifications.push(row(
        "n-shell",
        W1,
        Some(SHELL),
        "session_idle",
        "Claude finished a turn",
        None,
        ui.data.now(),
    ));
    ui.settle();
    assert!(ui.drawn("session-row-unread-0"));
    assert_eq!(ui.data.requests().len(), 1);
}

#[test]
fn the_session_page_draws_its_header_and_transcript() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.data.clear_requests();
    ui.open(&format!("/{W1}/sessions/{SHELL}?dir={ROOT_Q}"));
    assert_eq!(ui.route(), session_route(SHELL));
    assert_eq!(
        ui.data.requests(),
        [
            SessionsRequest::Info {
                id: SHELL.into(),
                dir: Some(ROOT.into())
            },
            SessionsRequest::Transcript {
                id: SHELL.into(),
                dir: Some(ROOT.into())
            },
        ]
    );
    for sel in [
        "session-header",
        "session-back",
        "session-title",
        "session-rename",
        "session-resume",
        "session-fork",
        "session-copy-conversation",
        "session-export",
        "session-raw",
        "session-delete",
        "session-meta",
        "session-transcript",
        "transcript-user-0",
        "transcript-assistant-1",
        "transcript-compaction-3",
        "transcript-rewind-0",
    ] {
        assert!(ui.drawn(sel), "{sel}");
    }
    assert!(!ui.drawn("session-detail-error"));
    // The divider folds the summary away until asked.
    let folded = ui.cx.debug_bounds("transcript-compaction-3").unwrap();
    ui.click("transcript-summary-3");
    let open = ui.cx.debug_bounds("transcript-compaction-3").unwrap();
    assert!(open.size.height > folded.size.height + px(20.));
    ui.click("transcript-summary-3");
    let closed = ui.cx.debug_bounds("transcript-compaction-3").unwrap();
    assert_eq!(closed.size.height, folded.size.height);
    // "Raw" swaps the rows for the JSON lines.
    ui.click("session-raw");
    assert!(ui.drawn("session-raw-text") && !ui.drawn("transcript-user-0"));
    ui.click("session-raw");
    assert!(ui.drawn("transcript-user-0"));
    // ← goes back to the list.
    ui.click("session-back");
    assert_eq!(ui.route(), Route::page(W1, WorkspacePage::Sessions));
    assert!(ui.drawn("sessions-list"));
}

#[test]
fn an_unknown_session_says_why() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.open(&format!("/{W1}/sessions/no-such-session"));
    assert!(ui.drawn("session-detail-error"));
    assert_eq!(
        ui.screen(|s| s.detail().unwrap().error().map(str::to_owned)),
        Some("info: 404".into())
    );
}

#[test]
fn rename_saves_the_new_title() {
    let mut app = app();
    let mut ui = on_session(&mut app);
    assert!(!ui.drawn("session-rename-input"));
    ui.click("session-rename");
    assert!(ui.drawn("session-rename-input"));
    assert!(ui.drawn("session-rename-save") && ui.drawn("session-rename-cancel"));
    // The box has the title, and the keyboard.
    ui.keys("cmd-a");
    ui.type_text("Shell, ported");
    ui.click("session-rename-save");
    let requests = ui.data.requests();
    assert_eq!(
        requests[0],
        SessionsRequest::Rename {
            session_id: SHELL.into(),
            title: "Shell, ported".into(),
            dir: Some(ROOT.into())
        }
    );
    // Then it reads itself again.
    assert_eq!(requests.len(), 3);
    assert!(!ui.drawn("session-rename-input"));
    assert_eq!(
        ui.screen(|s| s.detail().unwrap().title(2026)),
        "Shell, ported"
    );
    // Enter saves too.
    ui.click("session-rename");
    ui.keys("cmd-a");
    ui.type_text("Again");
    ui.keys("enter");
    assert_eq!(ui.screen(|s| s.detail().unwrap().title(2026)), "Again");
    assert!(!ui.drawn("session-rename-input"));
}

#[test]
fn rename_cancels_on_escape_and_on_cancel() {
    let mut app = app();
    let mut ui = on_session(&mut app);
    ui.click("session-rename");
    ui.type_text(" (draft)");
    ui.keys("escape");
    assert!(!ui.drawn("session-rename-input"));
    ui.click("session-rename");
    ui.click("session-rename-cancel");
    assert!(!ui.drawn("session-rename-input"));
    assert!(ui.data.requests().is_empty());
    assert_eq!(
        ui.screen(|s| s.detail().unwrap().title(2026)),
        "Port the app shell to GPUI"
    );
    // The page has the keyboard back: Escape on the page does nothing,
    // the shell's shortcuts work.
    ui.keys("cmd-alt-s");
    assert_eq!(ui.route(), Route::page(W1, WorkspacePage::Sessions));
}

#[test]
fn a_failed_rename_shows_the_error() {
    let mut app = app();
    let mut ui = on_session(&mut app);
    ui.data.answer_next(
        |r| matches!(r, SessionsRequest::Rename { .. }),
        Ok(Reply::json(500, &json!({"error": "index is read-only"}))),
    );
    ui.click("session-rename");
    ui.keys("enter");
    assert!(ui.drawn("session-detail-error"));
    assert!(ui.drawn("session-rename-input"), "the box stays open");
    assert_eq!(
        ui.screen(|s| s.detail().unwrap().error().map(str::to_owned)),
        Some("Rename failed: index is read-only".into())
    );
}

#[test]
fn delete_on_the_session_page_asks_then_returns_to_the_list() {
    let mut app = app();
    let mut ui = on_session(&mut app);
    ui.click("session-delete");
    assert!(ui.drawn("sessions-confirm"));
    ui.click("sessions-confirm-no");
    assert!(!ui.drawn("sessions-confirm"));
    ui.click("session-delete");
    ui.keys("escape");
    assert!(!ui.drawn("sessions-confirm"));
    assert!(ui.data.requests().is_empty());
    // Enter answers yes.
    ui.click("session-delete");
    ui.keys("enter");
    assert_eq!(
        ui.data.requests()[0],
        SessionsRequest::Delete {
            id: SHELL.into(),
            dir: Some(ROOT.into())
        }
    );
    assert_eq!(ui.route(), Route::page(W1, WorkspacePage::Sessions));
    assert!(!ui.listed().contains(&SHELL.to_owned()));
}

/// The one-session page's delete confirm also runs on `claudius-dialog` (U35c):
/// modal `AlertDialog`, Tab + Space cancels and restores focus, Tab + Enter
/// confirms and returns to the list.
#[test]
fn detail_delete_confirm_is_a_modal_dialog_with_browser_keys() {
    probe::enable();
    let mut app = app();
    let mut ui = on_session(&mut app);
    let before = ui.cx.update(|window, cx| window.focused(cx));

    ui.click("session-delete");
    let card = ui
        .cx
        .update(|window, _| probe::find(window, "sessions-confirm-card"))
        .expect("confirm card a11y node");
    assert_eq!(card.role(), Some(Role::AlertDialog));
    assert!(card.modal());

    let ok_focus = ui.cx.update(|window, cx| window.focused(cx));
    assert!(ok_focus.is_some() && ok_focus != before, "OK has focus");

    // Tab -> Cancel, Space cancels and restores focus to the Delete trigger.
    ui.keys("tab");
    let cancel_focus = ui.cx.update(|window, cx| window.focused(cx));
    ui.keys("space");
    assert!(!ui.drawn("sessions-confirm-card"));
    assert!(ui.data.requests().is_empty());
    let trigger = ui.cx.update(|window, cx| window.focused(cx));
    assert!(
        trigger.is_some() && trigger != ok_focus && trigger != cancel_focus,
        "Cancel restores focus to the Delete trigger"
    );

    // Tab -> Cancel, Enter still confirms (default button).
    ui.click("session-delete");
    ui.keys("tab");
    ui.keys("enter");
    assert!(!ui.drawn("sessions-confirm-card"));
    assert_eq!(ui.route(), Route::page(W1, WorkspacePage::Sessions));
    assert!(!ui.listed().contains(&SHELL.to_owned()));
}

#[test]
fn fork_opens_the_copy_and_resume_the_chat() {
    let mut app = app();
    let mut ui = on_session(&mut app);
    ui.click("session-fork");
    let new = "f0f0f0f0-0000-4000-8000-000000000001";
    assert_eq!(ui.route(), session_route(new));
    assert_eq!(ui.screen(|s| s.detail().unwrap().messages().len()), 13);
    ui.click("session-resume");
    assert_eq!(ui.active_tab().as_deref(), Some(new));
}

#[test]
fn rewind_forks_up_to_the_turn_into_the_chat() {
    let mut app = app();
    let mut ui = on_session(&mut app);
    ui.click("transcript-rewind-0");
    let new = "f0f0f0f0-0000-4000-8000-000000000001";
    assert_eq!(
        ui.data.requests()[0],
        SessionsRequest::Fork {
            session_id: SHELL.into(),
            up_to_message_id: Some("00000000-0000-4000-8000-000000000001".into()),
            dir: Some(ROOT.into())
        }
    );
    assert_eq!(ui.active_tab().as_deref(), Some(new));
}

#[test]
fn export_writes_the_text_where_it_was_told() {
    let mut app = app();
    let mut ui = on_session(&mut app);
    let dir = std::env::temp_dir().join(format!("claudius-sessions-export-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let screen = ui.screen.clone();
    let d = dir.clone();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, _| s.set_export_dir(d)));
    ui.click("session-export");
    let file = dir.join(format!("claudius-session-{SHELL}.txt"));
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.starts_with("User: Port the Next.js"));
    assert!(ui.drawn("session-notice"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_light_theme_draws_the_same_screen() {
    let mut app = app_in(ThemeName::Light);
    let mut ui = open_in(&mut app, ThemeName::Light);
    ui.click("nav-nav.sessions");
    assert!(ui.drawn("session-row-0"));
    let shell = ui.shell.clone();
    assert_eq!(ui.cx.read(|cx| shell.read(cx).theme()), ThemeName::Light);
    ui.click("session-open-0");
    assert!(ui.drawn("transcript-user-0"));
}

/// A source that holds the answers `hold` picks until released (a slow
/// server), the rest answered at once.
struct Held {
    inner: Arc<FixtureSessionsData>,
    hold: fn(&SessionsRequest) -> bool,
    gates: Mutex<Vec<futures::channel::oneshot::Sender<()>>>,
}

impl Held {
    fn new(inner: Arc<FixtureSessionsData>, hold: fn(&SessionsRequest) -> bool) -> Arc<Held> {
        Arc::new(Held {
            inner,
            hold,
            gates: Mutex::new(Vec::new()),
        })
    }

    fn take(&self) -> Vec<futures::channel::oneshot::Sender<()>> {
        std::mem::take(&mut *self.gates.lock().unwrap())
    }

    fn take_count_pending(&self) -> usize {
        self.gates.lock().unwrap().len()
    }
}

impl SessionsData for Held {
    fn send(&self, request: SessionsRequest) -> DataFuture<Reply> {
        let held = (self.hold)(&request);
        let reply = self.inner.send(request);
        if !held {
            return reply;
        }
        let (tx, rx) = futures::channel::oneshot::channel();
        self.gates.lock().unwrap().push(tx);
        async move {
            rx.await.ok();
            reply.await
        }
        .boxed()
    }

    fn subscribe(&self) -> UnboundedReceiver<SessionsChange> {
        self.inner.subscribe()
    }
}

#[test]
fn a_late_answer_for_a_page_left_behind_is_dropped() {
    let mut app = app();
    let inner = Arc::new(FixtureSessionsData::builtin());
    let held = Held::new(inner.clone(), |r| matches!(r, SessionsRequest::List { .. }));
    let sessions: Arc<dyn SessionsData> = held.clone();
    let mut ui = open_with(&mut app, ThemeName::Dark, inner, sessions);
    ui.click("nav-nav.sessions");
    assert!(ui.screen(|s| s.list().unwrap().loading()));
    // Another workspace's Sessions page before the first answer lands:
    // both are their list's first fetch.
    ui.open(&format!("/{W2}/sessions"));
    let gates = held.take();
    assert_eq!(gates.len(), 2);
    let mut gates = gates.into_iter();
    gates.next().unwrap().send(()).unwrap();
    ui.settle();
    assert!(ui.screen(|s| s.list().unwrap().loading()));
    assert!(
        ui.listed().is_empty(),
        "the first workspace's rows stay out"
    );
    gates.next().unwrap().send(()).unwrap();
    ui.settle();
    assert_eq!(ui.listed().len(), 9);
    assert!(!ui.screen(|s| s.list().unwrap().loading()));
}

#[test]
fn a_late_answer_for_a_session_left_behind_is_dropped() {
    let mut app = app();
    let inner = Arc::new(FixtureSessionsData::builtin());
    let held = Held::new(inner.clone(), |r| {
        matches!(
            r,
            SessionsRequest::Info { .. } | SessionsRequest::Transcript { .. }
        )
    });
    let sessions: Arc<dyn SessionsData> = held.clone();
    let mut ui = open_with(&mut app, ThemeName::Dark, inner, sessions);
    ui.open(&format!("/{W1}/sessions/{SHELL}?dir={ROOT_Q}"));
    // Another session's page before the first one's answers land: both
    // are their page's first load.
    ui.open(&format!("/{W1}/sessions/{FLAKY}?dir={ROOT_Q}"));
    let gates = held.take();
    assert_eq!(gates.len(), 4);
    let mut gates = gates.into_iter();
    for gate in gates.by_ref().take(2) {
        gate.send(()).unwrap();
    }
    ui.settle();
    assert!(ui.screen(|s| s.detail().unwrap().loading()));
    assert!(ui.screen(|s| s.detail().unwrap().info().is_none()));
    for gate in gates {
        gate.send(()).unwrap();
    }
    ui.settle();
    assert_eq!(
        ui.screen(|s| s.detail().unwrap().title(2026)),
        "Fix flaky e2e: session tabs"
    );
}

fn press_key(ui: &mut Ui, key: &'static str) {
    let ks = Keystroke::parse(key).unwrap();
    ui.cx.simulate_event(KeyDownEvent {
        keystroke: ks.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    ui.cx.simulate_event(KeyUpEvent { keystroke: ks });
    ui.settle();
}

#[test]
fn sessions_list_controls_have_roles_names_and_keyboard_activation() {
    probe::enable();
    let mut app = app();
    let mut ui = on_list(&mut app);

    let check = |ui: &mut Ui, id: &str, role: Role, name: &str| {
        let n = ui
            .cx
            .update(|window, _| probe::find(window, id))
            .unwrap_or_else(|| panic!("no probed node with id {id:?}"));
        assert_eq!(n.role(), Some(role), "{id}");
        assert_eq!(n.name(), Some(name), "{id}");
        assert!(n.focusable() && n.clickable(), "{id}");
        n
    };

    check(&mut ui, "sessions-back-chat", Role::Link, "Chat");
    check(&mut ui, "sessions-refresh", Role::Button, "Refresh");
    let cb = check(
        &mut ui,
        "sessions-search-transcripts",
        Role::CheckBox,
        "Search in transcripts",
    );
    assert_eq!(cb.toggled(), Some(Toggled::False));

    // The search Input carries its accessible label ("Search sessions").
    let fields = ui.cx.update(|window, _| probe::fields(window));
    assert!(
        fields.iter().any(|f| f.name() == Some("Search sessions")),
        "sessions-search Input has aria-label 'Search sessions': {:?}",
        fields.iter().map(|f| f.name()).collect::<Vec<_>>()
    );

    // Row link and row action buttons (including Delete).
    let first = ui.listed()[0].clone();
    let open = ui
        .cx
        .update(|window, _| probe::find(window, &format!("open-{first}")))
        .expect("row open link");
    assert_eq!(open.role(), Some(Role::Link));
    assert!(open.name().is_some_and(|n| !n.is_empty()));
    assert!(open.focusable() && open.clickable());

    check(&mut ui, &format!("resume-{first}"), Role::Button, "Resume");
    check(&mut ui, &format!("export-{first}"), Role::Button, "Export");
    check(&mut ui, &format!("delete-{first}"), Role::Button, "Delete");

    // Keyboard activation: focus the search box via Cmd+F, Tab to the
    // "Search in transcripts" checkbox, and toggle it with Space.
    ui.keys("cmd-f");
    ui.keys("tab");
    press_key(&mut ui, "space");
    assert!(
        ui.screen(|s| s.list().unwrap().search_transcripts()),
        "Space toggles Search in transcripts"
    );
    let cb = check(
        &mut ui,
        "sessions-search-transcripts",
        Role::CheckBox,
        "Search in transcripts",
    );
    assert_eq!(cb.toggled(), Some(Toggled::True));
}

#[test]
fn sessions_detail_controls_have_roles_names_and_keyboard_activation() {
    probe::enable();
    let mut app = app();
    let mut ui = on_session(&mut app);

    let check = |ui: &mut Ui, id: &str, role: Role, name: &str| {
        let n = ui
            .cx
            .update(|window, _| probe::find(window, id))
            .unwrap_or_else(|| panic!("no probed node with id {id:?}"));
        assert_eq!(n.role(), Some(role), "{id}");
        assert_eq!(n.name(), Some(name), "{id}");
        assert!(n.focusable() && n.clickable(), "{id}");
        n
    };

    check(&mut ui, "session-back", Role::Link, "Sessions");
    check(&mut ui, "session-rename", Role::Button, "Rename");
    check(&mut ui, "session-resume", Role::Button, "Resume");
    check(&mut ui, "session-fork", Role::Button, "Fork");
    check(&mut ui, "session-copy-conversation", Role::Button, "Copy");
    check(&mut ui, "session-export", Role::Button, "Export");
    check(&mut ui, "session-raw", Role::Button, "Raw");
    check(&mut ui, "session-delete", Role::Button, "Delete");

    // Keyboard activation: click Rename to enter rename mode, verify Save &
    // Cancel roles/names, then Tab from the rename input to Save / Cancel.
    ui.click("session-rename");
    check(&mut ui, "session-rename-save", Role::Button, "Save");
    check(&mut ui, "session-rename-cancel", Role::Button, "Cancel");
    ui.keys("tab"); // -> Save
    ui.keys("tab"); // -> Cancel
    press_key(&mut ui, "space");
    assert!(
        !ui.screen(|s| s.detail().unwrap().renaming()),
        "Space on Cancel exits rename mode"
    );
}

#[test]
fn u34_history_error_compaction_summary_and_system_rows() {
    probe::enable();
    const SSE: &str = "e2a96d07-4b1c-4f3e-8d5a-6c7b8a9f0e1d";

    let mut app = app();
    let mut ui = open(&mut app);

    // (1) Session without historyError: no partial-history banner; (3) system
    // row labelled by subtype (`— api error —`) is drawn on SHELL.
    ui.open(&format!("/{W1}/sessions/{SHELL}?dir={ROOT_Q}"));
    assert!(!ui.drawn("session-history-partial"));
    assert!(ui.drawn("transcript-system-6"));

    // (1) Session with historyError: notice banner with Role::Status and exact copy.
    ui.open(&format!("/{W1}/sessions/{SSE}?dir={ROOT_Q}"));
    assert!(ui.drawn("session-history-partial"));
    let notice = ui
        .cx
        .update(|window, _| probe::find(window, "session-history-partial"))
        .expect("partial history status node");
    assert_eq!(notice.role(), Some(Role::Status));
    assert_eq!(
        notice.value(),
        Some(
            "Showing only the messages since the last compaction. The earlier ones couldn't be read."
        )
    );
    assert_eq!(
        ui.screen(|s| s.detail().unwrap().history_error().map(str::to_owned)),
        Some("ENOENT: the pre-compaction transcript is gone".into())
    );

    // (1) Empty historyError string does not show the banner.
    ui.data.answer_next(
        |r| matches!(r, SessionsRequest::Transcript { .. }),
        Ok(Reply::json(
            200,
            &json!({
                "historyError": "",
                "messages": [
                    {
                        "type": "user",
                        "uuid": "sum-only",
                        "message": {
                            "content": "This session is being continued from a previous conversation. Earlier details here."
                        }
                    },
                    {
                        "type": "system",
                        "subtype": "microcompact_boundary",
                        "uuid": "sys-sub"
                    }
                ]
            }),
        )),
    );
    ui.open(&format!("/{W1}/sessions/{FLAKY}?dir={ROOT_Q}"));
    assert!(!ui.drawn("session-history-partial"));
    // (2) Standalone summary (no boundary row) marks the compaction behind
    // "show summary" instead of rendering as a user bubble.
    assert!(ui.drawn("transcript-compaction-0"));
    assert!(ui.drawn("transcript-summary-0"));
    assert!(!ui.drawn("transcript-user-0"));
    let folded = ui.cx.debug_bounds("transcript-compaction-0").unwrap();
    ui.click("transcript-summary-0");
    let opened = ui.cx.debug_bounds("transcript-compaction-0").unwrap();
    assert!(opened.size.height > folded.size.height + px(20.));
    // (3) System row labelled by subtype (`— microcompact boundary —`).
    assert!(ui.drawn("transcript-system-1"));
}

#[test]
fn u34_delete_rename_and_fork_failures_show_alerts_and_clear_on_retry() {
    probe::enable();
    let mut app = app();

    // (5a) History list: 409 body.error, HTTP status fallback, network error;
    // list does NOT refresh on failure; error clears on next try and refreshes on success.
    let mut ui = on_list(&mut app);
    for (reply, want) in [
        (
            Ok(Reply::json(
                409,
                &json!({"error": "session is currently active"}),
            )),
            "Delete failed (3e9a7c41): session is currently active",
        ),
        (
            Ok(Reply {
                status: 502,
                body: "Bad Gateway".into(),
                filename: None,
            }),
            "Delete failed (3e9a7c41): HTTP 502",
        ),
        (
            Err("Failed to fetch".into()),
            "Delete failed (3e9a7c41): Failed to fetch",
        ),
    ] {
        ui.data.clear_requests();
        ui.data
            .answer_next(|r| matches!(r, SessionsRequest::Delete { .. }), reply);
        ui.click("session-delete-0");
        ui.click("sessions-confirm-yes");
        let alert = ui
            .cx
            .update(|window, _| probe::find(window, "sessions-action-error"))
            .expect("list action error alert");
        assert_eq!(alert.role(), Some(Role::Alert));
        assert_eq!(alert.value(), Some(want));
        // Only the DELETE was sent; no List refresh on failure.
        assert_eq!(ui.data.requests().len(), 1);
        assert!(matches!(
            ui.data.requests()[0],
            SessionsRequest::Delete { .. }
        ));
    }
    // Next try succeeds: error clears and list refreshes.
    ui.data.clear_requests();
    ui.click("session-delete-0");
    ui.click("sessions-confirm-yes");
    assert!(!ui.drawn("sessions-action-error"));
    assert_eq!(ui.data.requests().len(), 2);
    assert!(matches!(
        ui.data.requests()[1],
        SessionsRequest::List { .. }
    ));

    // (5b) Detail page: Delete failed (409), Rename failed (HTTP fallback),
    // Fork failed (full fork + rewind), cleared on next try.
    let mut ui = on_session(&mut app);
    ui.data.answer_next(
        |r| matches!(r, SessionsRequest::Delete { .. }),
        Ok(Reply::json(
            409,
            &json!({"error": "cannot delete active session"}),
        )),
    );
    ui.click("session-delete");
    ui.click("sessions-confirm-yes");
    let alert = ui
        .cx
        .update(|window, _| probe::find(window, "session-detail-error"))
        .expect("detail delete error alert");
    assert_eq!(alert.role(), Some(Role::Alert));
    assert_eq!(
        alert.value(),
        Some("Delete failed: cannot delete active session")
    );

    // Rename failed with non-JSON 503 -> HTTP 503 fallback.
    ui.data.answer_next(
        |r| matches!(r, SessionsRequest::Rename { .. }),
        Ok(Reply {
            status: 503,
            body: "Service Unavailable".into(),
            filename: None,
        }),
    );
    ui.click("session-rename");
    ui.keys("enter");
    assert_eq!(
        ui.screen(|s| s.detail().unwrap().error().map(str::to_owned)),
        Some("Rename failed: HTTP 503".into())
    );
    ui.click("session-rename-cancel");

    // Fork failed (full fork).
    ui.data.answer_next(
        |r| matches!(r, SessionsRequest::Fork { .. }),
        Ok(Reply::json(500, &json!({"error": "disk full"}))),
    );
    ui.click("session-fork");
    assert_eq!(
        ui.screen(|s| s.detail().unwrap().error().map(str::to_owned)),
        Some("Fork failed".into())
    );

    // Fork failed (rewind).
    ui.data.answer_next(
        |r| matches!(r, SessionsRequest::Fork { .. }),
        Err("Failed to fetch".into()),
    );
    ui.click("transcript-rewind-0");
    assert_eq!(
        ui.screen(|s| s.detail().unwrap().error().map(str::to_owned)),
        Some("Fork failed".into())
    );
}

/// GF181: what a session's page was asked for still comes once the page was
/// left, as the TS's handlers run on. Another workspace is a new document in
/// the TS: only a download outlives it.
#[test]
fn a_session_s_page_that_was_left_finishes() {
    let clicked = |app: &mut TestAppContext, button: &'static str, to: &str| {
        let inner = Arc::new(FixtureSessionsData::builtin());
        let held = Held::new(inner.clone(), |r| {
            matches!(
                r,
                SessionsRequest::Fork { .. } | SessionsRequest::Export { .. }
            )
        });
        let mut ui = open_with(app, ThemeName::Dark, inner, held.clone());
        ui.cx
            .write_to_clipboard(gpui::ClipboardItem::new_string("before".into()));
        let dir = std::env::temp_dir().join(format!("claudius-left-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("claudius-session-{SHELL}.txt"));
        std::fs::remove_file(&file).ok();
        let screen = ui.screen.clone();
        ui.cx
            .update(|_, cx| screen.update(cx, |s, _| s.set_export_dir(dir)));
        ui.open(&format!("/{W1}/sessions/{SHELL}?dir={ROOT_Q}"));
        ui.click(button);
        ui.open(to);
        for gate in held.take() {
            gate.send(()).unwrap();
        }
        ui.settle();
        let copied = ui.cx.read_from_clipboard().and_then(|c| c.text());
        let saved = file.exists();
        (
            ui.route(),
            ui.active_tab(),
            copied,
            saved,
            ui.drawn("session-notice"),
        )
    };
    let new = "f0f0f0f0-0000-4000-8000-000000000001";
    let other = format!("/{W1}/sessions/{FLAKY}?dir={ROOT_Q}");
    let away = format!("/{W2}/sessions");
    let mut app = app();

    assert_eq!(
        clicked(&mut app, "session-fork", &other).0,
        session_route(new)
    );
    let rewound = clicked(&mut app, "transcript-rewind-0", &other);
    assert_eq!(rewound.1.as_deref(), Some(new));
    let copied = clicked(&mut app, "session-copy-conversation", &other).2;
    assert!(copied.unwrap().starts_with("User: Port the Next.js"));
    // Saved, and the page shown since doesn't say so.
    let (route, _, _, saved, notice) = clicked(&mut app, "session-export", &other);
    assert!(saved && !notice);
    assert_eq!(route, session_route(FLAKY));

    let sessions = clicked(&mut app, "session-fork", &away).0;
    assert_eq!(sessions, Route::page(W2, WorkspacePage::Sessions));
    let copied = clicked(&mut app, "session-copy-conversation", &away).2;
    assert_eq!(copied.as_deref(), Some("before"));
    assert!(clicked(&mut app, "session-export", &away).3);
}

#[test]
fn copy_conversation_writes_clipboard_shows_confirmation_and_resets() {
    probe::enable();
    let mut app = app();
    let data = Arc::new(FixtureSessionsData::builtin());
    let held = Held::new(data.clone(), |r| {
        matches!(r, SessionsRequest::Export { .. })
    });
    let mut ui = open_with(&mut app, ThemeName::Dark, data, held.clone());
    ui.open(&format!("/{W1}/sessions/{SHELL}?dir={ROOT_Q}"));
    ui.data.clear_requests();

    // Button is placed right beside Export (to its left) with accessible role,
    // name, and polite live region.
    let copy_bounds = ui
        .cx
        .debug_bounds("session-copy-conversation")
        .expect("copy button bounds");
    let export_bounds = ui
        .cx
        .debug_bounds("session-export")
        .expect("export button bounds");
    assert!(
        copy_bounds.right() <= export_bounds.left(),
        "Copy should sit beside (left of) Export: copy={copy_bounds:?} export={export_bounds:?}"
    );
    let node = ui
        .cx
        .update(|window, _| probe::find(window, "session-copy-conversation"))
        .expect("copy button a11y node");
    assert_eq!(node.role(), Some(Role::Button));
    assert_eq!(node.name(), Some("Copy"));
    assert_eq!(node.live(), Some(Live::Polite));
    assert!(!node.disabled());

    // Clicking while export is in flight enters Copying… and disables the button.
    ui.click("session-copy-conversation");
    assert_eq!(
        ui.screen(|s| s.detail().unwrap().copy_state()),
        CopyState::Copying
    );
    let copying_node = ui
        .cx
        .update(|window, _| probe::find(window, "session-copy-conversation"))
        .expect("copying button a11y node");
    assert_eq!(copying_node.name(), Some("Copying…"));
    assert_eq!(copying_node.value(), None);
    assert!(copying_node.disabled());

    // A second click while in flight does not send a duplicate export request.
    ui.click("session-copy-conversation");
    assert_eq!(held.take_count_pending(), 1);

    // Release the held export -> writes plain-text transcript to clipboard and
    // shows "Copied".
    for tx in held.take() {
        let _ = tx.send(());
    }
    ui.settle();

    assert_eq!(
        ui.data.requests(),
        [SessionsRequest::Export {
            id: SHELL.into(),
            dir: Some(ROOT.into()),
        }]
    );
    let clip = ui
        .cx
        .update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert!(
        clip.as_deref()
            .is_some_and(|t| t.starts_with("User: Port the Next.js")),
        "unexpected clipboard text: {clip:?}"
    );
    assert_eq!(
        ui.screen(|s| s.detail().unwrap().copy_state()),
        CopyState::Copied
    );
    let copied_node = ui
        .cx
        .update(|window, _| probe::find(window, "session-copy-conversation"))
        .expect("copied button a11y node");
    assert_eq!(copied_node.name(), Some("Copied"));
    assert_eq!(copied_node.value(), Some("Copied"), "what macOS speaks");
    assert!(!copied_node.disabled());

    // Still "Copied" before the 1500 ms house-style timer elapses.
    ui.cx
        .executor()
        .advance_clock(Duration::from_millis(COPY_RESET_MS - 500));
    ui.settle();
    assert_eq!(
        ui.screen(|s| s.detail().unwrap().copy_state()),
        CopyState::Copied
    );

    // Resets back to "Copy" once the 1500 ms timer fires.
    ui.cx.executor().advance_clock(Duration::from_millis(600));
    ui.settle();
    assert_eq!(
        ui.screen(|s| s.detail().unwrap().copy_state()),
        CopyState::Idle
    );
    let reset_node = ui
        .cx
        .update(|window, _| probe::find(window, "session-copy-conversation"))
        .expect("reset button a11y node");
    assert_eq!(reset_node.name(), Some("Copy"));
}

impl Ui {
    /// The focus a middle-button press on `selector` leaves: GPUI focuses a
    /// focusable element on any button's press and only a left press
    /// clicks, so this names a pressable's own focus handle without
    /// running it.
    fn press_focus(&mut self, selector: &'static str) -> Option<FocusHandle> {
        let b = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx
            .simulate_mouse_down(b.center(), MouseButton::Middle, Modifiers::none());
        self.cx
            .simulate_mouse_up(b.center(), MouseButton::Middle, Modifiers::none());
        self.settle();
        self.cx.update(|window, cx| window.focused(cx))
    }

    /// Tab (what gpui-kit's `Root` binds it to) from `from`.
    fn tab_from(&mut self, from: &FocusHandle) -> Option<FocusHandle> {
        self.cx.update(|window, cx| {
            window.focus(from, cx);
            window.focus_next(cx);
        });
        self.settle();
        self.cx.update(|window, cx| window.focused(cx))
    }
}

/// `<button disabled={copyState === "copying"}>` is no Tab stop while the
/// export is out (T07b2d6): Tab from Fork goes to Copy, then straight to
/// Export, then to Copy again once it is copied.
#[test]
fn copying_takes_copy_out_of_the_tab_order() {
    probe::enable();
    let mut app = app();
    let data = Arc::new(FixtureSessionsData::builtin());
    let held = Held::new(data.clone(), |r| {
        matches!(r, SessionsRequest::Export { .. })
    });
    let mut ui = open_with(&mut app, ThemeName::Dark, data, held.clone());
    ui.open(&format!("/{W1}/sessions/{SHELL}?dir={ROOT_Q}"));
    let fork = ui.press_focus("session-fork").expect("Fork is focusable");
    let copy = ui
        .press_focus("session-copy-conversation")
        .expect("Copy is focusable");
    let export = ui
        .press_focus("session-export")
        .expect("Export is focusable");
    assert_eq!(ui.tab_from(&fork), Some(copy.clone()));
    assert_eq!(ui.tab_from(&copy), Some(export.clone()));

    ui.click("session-copy-conversation");
    assert_eq!(
        ui.screen(|s| s.detail().unwrap().copy_state()),
        CopyState::Copying
    );
    assert_eq!(
        ui.tab_from(&fork),
        Some(export.clone()),
        "Tab skips Copying…"
    );
    let node = ui
        .cx
        .update(|window, _| probe::find(window, "session-copy-conversation"))
        .expect("drawn");
    assert!(node.disabled() && !node.focusable() && !node.clickable());

    for tx in held.take() {
        let _ = tx.send(());
    }
    ui.settle();
    assert_eq!(
        ui.screen(|s| s.detail().unwrap().copy_state()),
        CopyState::Copied
    );
    assert_eq!(ui.tab_from(&fork), Some(copy), "a stop again");
}

#[test]
fn copy_conversation_failure_shows_explanation_and_resets() {
    probe::enable();
    let mut app = app();
    let mut ui = on_session(&mut app);

    ui.data.answer_next(
        |r| matches!(r, SessionsRequest::Export { .. }),
        Ok(Reply {
            status: 500,
            body: "failed to export session".into(),
            filename: None,
        }),
    );
    ui.click("session-copy-conversation");

    assert_eq!(
        ui.screen(|s| s.detail().unwrap().copy_state()),
        CopyState::Failed
    );
    assert!(
        !ui.drawn("session-detail-error"),
        "copy failure is shown on the Copy button, not the header error banner"
    );
    let failed_node = ui
        .cx
        .update(|window, _| probe::find(window, "session-copy-conversation"))
        .expect("failed copy button a11y node");
    assert_eq!(failed_node.role(), Some(Role::Button));
    assert_eq!(failed_node.name(), Some("Couldn't copy"));
    assert_eq!(failed_node.live(), Some(Live::Polite));
    let explanation = failed_node
        .value()
        .expect("failure explanation on aria value");
    assert!(
        explanation.contains("failed to export session"),
        "{explanation}"
    );
    assert!(
        explanation.contains("Use Export to download it instead."),
        "{explanation}"
    );

    // Resets to "Copy" after 1500 ms.
    ui.cx
        .executor()
        .advance_clock(Duration::from_millis(COPY_RESET_MS + 100));
    ui.settle();
    assert_eq!(
        ui.screen(|s| s.detail().unwrap().copy_state()),
        CopyState::Idle
    );
    let reset_node = ui
        .cx
        .update(|window, _| probe::find(window, "session-copy-conversation"))
        .expect("reset copy button a11y node");
    assert_eq!(reset_node.name(), Some("Copy"));
}

// ---- U21p13n: the text boxes --------------------------------------------------

impl Ui {
    /// The box `selector` draws, and the line of the text field inside it
    /// (its editor, as `claudius_a11y`'s probe finds it).
    fn text_box(
        &mut self,
        selector: &str,
    ) -> (gpui::Bounds<gpui::Pixels>, gpui::Bounds<gpui::Pixels>) {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let frame = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't drawn"));
        let line = self.cx.update(|window, _| {
            claudius_a11y::probe::fields(window)
                .into_iter()
                .find(|f| frame.contains(&f.bounds.center()))
                .map(|f| f.bounds)
        });
        (
            frame,
            line.unwrap_or_else(|| panic!("{selector} holds no text field")),
        )
    }

    /// U21p13n: `selector` is the TS's box as headless Chromium draws it
    /// (`rust/scripts/text-inputs-chromium.test.mjs`): `height` tall, its
    /// text `left` px in, on a `line` px line `top` px down. GPUI lays the
    /// line out at a whole pixel, centred on the TS's.
    #[track_caller]
    fn assert_text_box(&mut self, selector: &str, height: f32, left: f32, top: f32, line: f32) {
        let (frame, editor) = self.text_box(selector);
        let at = |v: gpui::Pixels| f32::from(v);
        let (h, x, l, y) = (
            at(frame.size.height),
            at(editor.left() - frame.left()),
            at(editor.size.height),
            at(editor.top() - frame.top()),
        );
        let top = top + (line - line.round()) / 2.;
        let drawn = format!(
            "{selector}: {h} px tall, its text {x} px in on a {l} px line {y} px down; the TS's {height}, {left}, {line}, {top}"
        );
        assert_eq!(h, height, "{drawn}");
        assert!((x - left).abs() <= 0.5, "{drawn}");
        assert_eq!(l, line.round(), "{drawn}");
        assert!((y - top).abs() <= 0.5, "{drawn}");
    }
}

/// U21p13n: the search is the TS's `py-1 pl-8 pr-7 text-xs` box
/// (sessions/page.tsx:321-334): 26 px, the icon 10 px and the text 33 px in
/// on a 16 px line 5 px down; a session's rename box `px-2 py-0.5 text-xs`
/// (sessions/[id]/page.tsx:209-217), 22 px, the text 9 px in, 3 px down.
/// Not gpui-component's 32 px input.
#[test]
fn the_search_and_the_rename_box_are_the_ts_s() {
    let mut list = app();
    let mut ui = open(&mut list);
    ui.click("nav-nav.sessions");
    ui.assert_text_box("sessions-search", 26., 33., 5., 16.);
    let mut detail = app();
    let mut ui = on_session(&mut detail);
    ui.click("session-rename");
    ui.assert_text_box("session-rename-input", 22., 9., 3., 16.);
}

/// U21p13n3: the search's icon and clear button sit where Chromium draws
/// the TS's (page.tsx:320-345, `rust/scripts/text-inputs-chromium.test.mjs`):
/// the 14 px icon 10 px from the box's edge and 6 down, the 20 px clear
/// button `absolute right-1.5 top-1/2`, 6 px from the box's right edge and
/// 3 down, named "Clear search", a Tab stop; a press empties the box and
/// the list, and the button goes. Not gpui-component's `cleanable` button
/// on the box's own 10 px end padding, with the text clear of `pr-7`.
#[test]
fn the_search_s_clear_button_sits_where_the_ts_s_does() {
    probe::enable();
    let mut app = app();
    let mut ui = on_list(&mut app);
    assert!(!ui.drawn("sessions-search-clear"), "no text, no button");
    ui.click("sessions-search");
    ui.type_text("login");
    let at = |v: gpui::Pixels| f32::from(v);
    let frame = ui.cx.debug_bounds("sessions-search").unwrap();
    let icon = ui.cx.debug_bounds("sessions-search-icon").unwrap();
    let clear = ui.cx.debug_bounds("sessions-search-clear").unwrap();
    assert_eq!(
        (
            at(icon.left() - frame.left()),
            at(icon.top() - frame.top()),
            at(icon.size.width),
        ),
        (10., 6., 14.)
    );
    assert_eq!(
        (
            at(frame.right() - clear.right()),
            at(clear.top() - frame.top()),
            at(clear.size.width),
            at(clear.size.height),
        ),
        (6., 3., 20., 20.)
    );
    let node = ui
        .cx
        .update(|window, _| probe::find(window, "sessions-search-clear"))
        .expect("the clear button's node");
    assert_eq!(
        (node.role(), node.name(), node.description()),
        (Some(Role::Button), Some("Clear search"), None)
    );
    assert!(node.focusable() && node.clickable());
    // The text keeps clear of the `pr-7`: its line ends 29 px from the
    // box's right edge (the border and `pr-7`), not 10 px before the
    // `cleanable` button.
    let (frame, editor) = ui.text_box("sessions-search");
    assert_eq!(at(frame.right() - editor.right()), 29.);
    ui.click("sessions-search-clear");
    assert!(!ui.drawn("sessions-search-clear"));
    assert!(ui.listed().len() > 2, "the whole list again");
}

/// Drags over the first lines of the padded text `selector`, then Cmd+C: what
/// is copied.
fn drag_copy(cx: &mut VisualTestContext, selector: &'static str) -> String {
    let b = cx.debug_bounds(selector).expect("on screen");
    let end = b.origin + point(px(300.), px(24. + 16. * 3.5));
    cx.simulate_mouse_down(
        b.origin + point(px(17.), px(26.)),
        gpui::MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_mouse_move(end, gpui::MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(end, gpui::MouseButton::Left, Modifiers::none());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_keystrokes("cmd-c");
    cx.read_from_clipboard()
        .and_then(|c| c.text())
        .unwrap_or_default()
}

/// GF269: the Raw view's text is selected by a drag and copied.
#[test]
fn the_raw_view_is_selected_and_copied() {
    let mut app = app();
    let mut ui = on_session(&mut app);
    ui.click("session-raw");
    let raw = ui.screen(|s| s.detail().unwrap().raw());
    let copied = drag_copy(&mut ui.cx, "session-raw-text");
    assert!(copied.len() > 40 && raw.contains(&copied), "{copied}");
}

/// GF476: the page hears its keys after the control that had the focus went
/// away with its press.
#[test]
fn the_page_s_keys_work_after_its_button_disappears() {
    let mut app = app();
    let mut ui = on_list(&mut app);
    ui.click("sessions-search");
    ui.type_text("login");
    press_key(&mut ui, "tab");
    press_key(&mut ui, "enter");
    assert!(
        !ui.drawn("sessions-search-clear"),
        "cleared by the keyboard"
    );
    ui.keys("cmd-f");
    ui.type_text("fork");
    assert_eq!(ui.screen(|s| s.list().unwrap().filter().to_owned()), "fork");

    let mut app = self::app();
    let mut ui = on_list(&mut app);
    ui.click("session-delete-2");
    ui.click("sessions-confirm-yes");
    assert_eq!(ui.listed().len(), 15);
    ui.keys("cmd-f");
    ui.type_text("fork");
    assert_eq!(ui.screen(|s| s.list().unwrap().filter().to_owned()), "fork");
}

/// GF668: the request carries the text in the box, whenever the load lands.
#[test]
fn a_rename_during_a_load_saves_what_the_box_shows() {
    for typed in [true, false] {
        let mut app = app();
        let inner = Arc::new(FixtureSessionsData::builtin());
        let held = Held::new(inner.clone(), |r| matches!(r, SessionsRequest::Info { .. }));
        let sessions: Arc<dyn SessionsData> = held.clone();
        let mut ui = open_with(&mut app, ThemeName::Dark, inner.clone(), sessions);
        ui.open(&format!("/{W1}/sessions/{SHELL}?dir={ROOT_Q}"));
        ui.click("session-rename");
        if typed {
            ui.type_text("Mine");
        }
        for gate in held.take() {
            gate.send(()).unwrap();
        }
        ui.settle();
        inner.clear_requests();
        ui.type_text("!");
        ui.keys("enter");
        let want = if typed {
            "Mine!"
        } else {
            "Port the app shell to GPUI!"
        };
        assert!(
            matches!(&inner.requests()[0], SessionsRequest::Rename { title, .. } if title == want),
            "{:?}",
            inner.requests()
        );
    }
}
