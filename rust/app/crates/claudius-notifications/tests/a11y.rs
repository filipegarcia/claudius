//! The drawer's accessibility (U22h) through claudius-a11y's probe and the
//! keyboard: the trigger, "Mark all read", the rows, the peek's expander and
//! "Mark read" are named Buttons; Tab reaches a row and Enter or Space opens
//! it, as NotificationsDrawer.tsx:246-256's `role="button" tabIndex={0}`
//! with its Enter / Space handler. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::{Role, probe};
use claudius_gpui_theme::ThemeName;
use claudius_notifications::fixture::{DEMO_NOW, FixtureNotificationsData, row};
use claudius_notifications::os::{DeliverGate, NotifyState, OsNotifier};
use claudius_notifications::state::Jump;
use claudius_notifications::types::NotificationRow;
use claudius_notifications::{CenterEvent, Host, NotificationCenter, NotificationsData};
use gpui::{
    AppContext as _, Entity, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, TestAppContext,
    TestDispatcher, VisualTestContext, WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;

struct Os;

impl OsNotifier for Os {
    fn notify(&self, _: &NotificationRow, _: DeliverGate) {}
    fn test(&self, _: &str, _: &str) -> bool {
        true
    }
}

struct Ui {
    center: Entity<NotificationCenter>,
    events: Arc<Mutex<Vec<CenterEvent>>>,
    cx: VisualTestContext,
}

fn open(app: &mut TestAppContext) -> Ui {
    open_with(app, FixtureNotificationsData::demo())
}

fn open_with(app: &mut TestAppContext, data: FixtureNotificationsData) -> Ui {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    probe::enable();
    let d: Arc<dyn NotificationsData> = Arc::new(data);
    let o: Arc<dyn OsNotifier> = Arc::new(Os);
    let (handle, center) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|cx| {
                    let mut c = NotificationCenter::new(d, o, cx);
                    c.set_now(Some(DEMO_NOW));
                    c.set_host(
                        Host {
                            active_workspace: Some("wks_demo".into()),
                            theme: ThemeName::Dark,
                            ..Host::default()
                        },
                        cx,
                    );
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
    let mut ui = Ui { center, events, cx };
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

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.settle();
    }

    /// A key's press and release (GPUI clicks on the release).
    fn press(&mut self, key: &'static str) {
        let keystroke = Keystroke::parse(key).unwrap();
        self.cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        self.cx.simulate_event(KeyUpEvent { keystroke });
        self.settle();
    }

    fn click(&mut self, s: &str) {
        let b = self
            .cx
            .debug_bounds(sel(s))
            .unwrap_or_else(|| panic!("{s} isn't drawn"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn find(&mut self, id: &str) -> probe::Snapshot {
        self.cx
            .update(|window, _| probe::find(window, id))
            .unwrap_or_else(|| panic!("{id} wasn't drawn"))
    }

    fn is_open(&mut self) -> bool {
        self.cx.read(|cx| self.center.read(cx).drawer().open)
    }

    fn jumps(&self) -> Vec<CenterEvent> {
        self.events.lock().unwrap().clone()
    }

    /// Opens the drawer with the trigger (the panel takes the focus).
    fn open_drawer(&mut self) {
        self.click("notifications-drawer-trigger");
        assert!(self.is_open());
    }
}

#[test]
fn the_trigger_is_a_named_button_that_says_whether_the_drawer_is_open() {
    let mut app = app();
    let mut ui = open(&mut app);
    let t = ui.find("notifications-drawer-trigger");
    assert_eq!(t.role(), Some(Role::Button));
    assert_eq!(t.name(), Some("Notifications"));
    assert_eq!(t.description(), Some("4 unread notifications"));
    assert_eq!(t.expanded(), Some(false));
    assert!(t.focusable() && t.clickable());
    ui.open_drawer();
    assert_eq!(
        ui.find("notifications-drawer-trigger").expanded(),
        Some(true)
    );
}

#[test]
fn the_drawer_s_controls_are_named_buttons() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.open_drawer();
    let all = ui.find("notifications-mark-all");
    assert_eq!(
        (all.role(), all.name()),
        (Some(Role::Button), Some("Mark all read"))
    );
    let rows = ui.cx.read(|cx| ui.center.read(cx).rows());
    for r in &rows {
        let row = ui.find(&format!("notification-row-{}", r.id));
        assert_eq!(row.role(), Some(Role::Button), "{}", r.id);
        assert_eq!(row.name(), Some(r.primary.as_str()));
        assert_eq!(row.description(), r.secondary.as_deref());
        assert!(row.focusable() && row.clickable());
        let mark = ui.find(&format!("notification-mark-read-{}", r.id));
        assert_eq!(
            (mark.role(), mark.name()),
            (Some(Role::Button), Some("Mark read"))
        );
    }
    let peek = ui.find("notification-peek-expand-n2");
    assert_eq!(peek.role(), Some(Role::Button));
    assert_eq!(peek.name(), Some("Show full message"));
    assert_eq!(peek.expanded(), Some(false));
    ui.click("notification-peek-expand-n2");
    let peek = ui.find("notification-peek-expand-n2");
    assert_eq!(peek.name(), Some("Show less"));
    assert_eq!(peek.expanded(), Some(true));
}

#[test]
fn enter_on_a_tabbed_to_row_opens_it() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.open_drawer();
    // From the panel: "Mark all read", then the first row.
    ui.keys("tab");
    ui.keys("tab");
    ui.press("enter");
    assert!(!ui.is_open(), "the row closed the drawer");
    assert_eq!(
        ui.jumps(),
        vec![CenterEvent::Jump(Jump::Session("s1".into()))]
    );
}

#[test]
fn space_on_a_tabbed_to_row_opens_it_and_a_tabbed_to_mark_all_reads_all() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.open_drawer();
    ui.keys("tab");
    ui.keys("tab");
    ui.press("space");
    assert!(!ui.is_open());
    assert_eq!(
        ui.jumps(),
        vec![CenterEvent::Jump(Jump::Session("s1".into()))]
    );
    ui.open_drawer();
    ui.keys("tab");
    ui.press("enter");
    assert!(ui.is_open(), "Mark all read keeps the drawer");
    assert!(
        ui.cx
            .read(|cx| ui.center.read(cx).drawer().items.is_empty()),
        "the list empties"
    );
    assert_eq!(ui.jumps().len(), 1, "no jump");
}

#[test]
fn turn_on_is_a_named_button_the_keyboard_presses() {
    let mut app = app();
    let mut ui = open(&mut app);
    let center = ui.center.clone();
    center.update(&mut ui.cx, |c, cx| {
        c.set_host(
            Host {
                active_workspace: Some("wks_demo".into()),
                theme: ThemeName::Dark,
                permission: NotifyState::Default,
                ..Host::default()
            },
            cx,
        )
    });
    ui.settle();
    ui.open_drawer();
    let on = ui.find("notifications-turn-on");
    assert_eq!(on.role(), Some(Role::Button));
    assert_eq!(on.name(), Some("Turn on"));
    assert!(on.focusable() && on.clickable());
    // From the panel: "Mark all read", then the banner's "Turn on".
    ui.keys("tab");
    ui.keys("tab");
    ui.press("enter");
    assert_eq!(ui.jumps(), vec![CenterEvent::RequestPermission]);
}

/// NotificationDrawer.tsx's list (`max-h-96 overflow-y-auto`): the last
/// notification, below the fold, comes into view by its end when Tab
/// reaches it, and is the one Enter then opens. Opened again, the list
/// starts at its top.
#[test]
fn tab_scrolls_the_focused_row_into_the_list() {
    let mut app = app();
    let rows = (0..12)
        .map(|n| {
            row(
                &format!("m{n:02}"),
                "wks_demo",
                Some(&format!("s{n:02}")),
                "permission_request",
                "Permission needed: Bash",
                Some("ls"),
                DEMO_NOW - 60_000. * f64::from(n + 1),
            )
        })
        .collect();
    let mut ui = open_with(&mut app, FixtureNotificationsData::new(rows));
    ui.open_drawer();
    let area = ui.find("notifications-list").bounds.unwrap();
    let last = |ui: &mut Ui| ui.find("notification-row-m11").bounds.unwrap();
    let first = |ui: &mut Ui| ui.find("notification-row-m00").bounds.unwrap();
    assert!(last(&mut ui).top() > area.bottom(), "below the fold");
    assert_eq!(first(&mut ui).top(), area.top());
    let mut steps = 0;
    while last(&mut ui).bottom() != area.bottom() {
        assert!(last(&mut ui).bottom() > area.bottom(), "step {steps}");
        assert!(steps < 80, "never came into view");
        ui.press("tab");
        steps += 1;
    }
    assert!(steps > 0);
    assert!(first(&mut ui).bottom() < area.top(), "the list scrolled");
    ui.press("enter");
    assert!(!ui.is_open());
    assert_eq!(
        ui.jumps(),
        vec![CenterEvent::Jump(Jump::Session("s11".into()))],
        "the row Tab focused"
    );
    ui.open_drawer();
    let area = ui.find("notifications-list").bounds.unwrap();
    assert_eq!(first(&mut ui).top(), area.top(), "a new drawer, at its top");
}
