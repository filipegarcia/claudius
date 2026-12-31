//! The drawer's list holds its place when a notification comes in (GF633):
//! once scrolled, the row under the pointer stays there and a click acts on
//! it; at the very top the new row shows first, as in the browser. Each
//! change is drawn by the app alone (no forced frame). macOS.

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use claudius_notifications::fixture::{Call, DEMO_NOW, FixtureNotificationsData, row};
use claudius_notifications::os::{DeliverGate, OsNotifier};
use claudius_notifications::types::NotificationRow;
use claudius_notifications::{Host, NotificationCenter};
use gpui::{
    AppContext as _, Modifiers, MouseButton, Pixels, Point, ScrollDelta, ScrollEvent,
    TestAppContext, TestDispatcher, VisualTestContext, WindowOptions, point, px, size,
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
    data: FixtureNotificationsData,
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

fn finished(id: &str, minutes_ago: f64) -> NotificationRow {
    row(
        id,
        "wks_demo",
        Some("s1"),
        "session_idle",
        "Claude finished a turn",
        Some("Refactor the settings page"),
        DEMO_NOW - minutes_ago * 60_000.,
    )
}

/// The drawer open over 30 rows, `n0` the newest.
fn open(app: &mut TestAppContext) -> Ui {
    let rows = (0..30)
        .map(|i| finished(&format!("n{i}"), f64::from(i + 1)))
        .collect();
    let data = FixtureNotificationsData::new(rows);
    let d = Arc::new(data.clone());
    let (handle, _) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|cx| {
                    let mut c = NotificationCenter::new(d, Arc::new(Os), cx);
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
    let cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(700.), px(700.)));
    cx.run_until_parked();
    let mut ui = Ui { data, cx };
    let trigger = ui.at("notifications-drawer-trigger");
    ui.click(trigger);
    ui
}

impl Ui {
    fn at(&mut self, selector: &str) -> Point<Pixels> {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't drawn"))
            .center()
    }

    /// The rows marked read.
    fn read(&self) -> Vec<String> {
        self.data
            .calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::MarkRead { id, .. } => Some(id),
                _ => None,
            })
            .collect()
    }

    fn click(&mut self, at: Point<Pixels>) {
        self.cx.simulate_click(at, Modifiers::none());
        self.cx.run_until_parked();
    }
}

#[test]
fn a_new_notification_leaves_the_rows_and_a_click_acts_on_the_one_seen() {
    let mut app = app();
    let mut ui = open(&mut app);
    let over = ui.at("notification-row-n2");
    ui.cx.simulate_event(ScrollEvent {
        position: over,
        delta: ScrollDelta::Pixels(point(px(0.), px(-500.))),
        ..Default::default()
    });
    ui.cx.run_until_parked();
    let ids: Vec<String> = (0..30).map(|i| format!("n{i}")).collect();
    let panel = ui.cx.debug_bounds("notifications-drawer-panel").unwrap();
    let seen = ids
        .iter()
        .find(|id| ui.at(&format!("notification-row-{id}")).y > panel.center().y)
        .unwrap()
        .clone();
    let mark = format!("notification-mark-read-{seen}");
    let aimed = ui.at(&mark);
    ui.data.push(finished("live", 0.));
    ui.cx.run_until_parked();
    ui.at("notification-row-live");
    assert_eq!(ui.at(&mark), aimed, "the same row in the same place");
    ui.click(aimed);
    assert_eq!(ui.read(), [seen]);
}

#[test]
fn at_the_very_top_the_new_notification_shows_first() {
    let mut app = app();
    let mut ui = open(&mut app);
    let first = ui.at("notification-row-n0");
    ui.data.push(finished("live", 0.));
    ui.cx.run_until_parked();
    assert_eq!(ui.at("notification-row-live"), first);
}

#[test]
fn a_press_on_one_row_released_on_another_marks_nothing() {
    let mut app = app();
    let mut ui = open(&mut app);
    // At the top, where the rows do move.
    let aimed = ui.at("notification-mark-read-n3");
    ui.cx
        .simulate_mouse_down(aimed, MouseButton::Left, Modifiers::none());
    ui.data.push(finished("live", 0.));
    ui.cx.run_until_parked();
    assert_eq!(
        ui.at("notification-mark-read-n2"),
        aimed,
        "another is there"
    );
    ui.cx
        .simulate_mouse_up(aimed, MouseButton::Left, Modifiers::none());
    ui.cx.run_until_parked();
    assert_eq!(ui.read(), Vec::<String>::new());
}
