//! The Schedule page's side list holds its place while the loops are read
//! again (GF633): once scrolled, a new loop above leaves the row under the
//! pointer there, so a click acts on the loop the user saw. Each refresh is
//! drawn by the app alone (no forced frame). macOS.

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Duration;

use claudius_gpui_theme::ThemeName;
use claudius_schedule::fixture::{Call, DEMO_NOW, DEMO_WORKSPACE, FixtureScheduleData};
use claudius_schedule::view::ScheduleScreen;
use gpui::{
    AppContext as _, Entity, Modifiers, MouseButton, Pixels, Point, ScrollDelta, ScrollEvent,
    TestAppContext, TestDispatcher, VisualTestContext, WindowOptions, point, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

struct Ui {
    screen: Entity<ScheduleScreen>,
    data: FixtureScheduleData,
    cx: VisualTestContext,
}

fn a_loop(id: usize) -> Value {
    json!({
        "kind": "cron", "id": format!("c{id}"), "toolUseId": format!("toolu_{id}"),
        "cron": "*/10 * * * *", "humanSchedule": "Every 10 minutes", "delaySeconds": null,
        "prompt": "Check CI", "recurring": true, "durable": false,
        "startedAt": DEMO_NOW - 60_000. * id as f64, "cancelled": false,
        "sessionId": format!("s{id}"), "sessionTitle": "Fix the flaky e2e"
    })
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

/// The page over the loops `c1` to `c20` and the demo's jobs.
fn open(app: &mut TestAppContext) -> Ui {
    let data = FixtureScheduleData::demo();
    data.set_loops((1..=20).map(a_loop).collect());
    let d = Arc::new(data.clone());
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|cx| {
                    let mut s = ScheduleScreen::new(d, cx);
                    s.set_clock(Arc::new(|| DEMO_NOW));
                    s
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1400.), px(600.)));
    cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.sync(Some(DEMO_WORKSPACE), ThemeName::Dark, cx)
        });
    });
    cx.run_until_parked();
    Ui { screen, data, cx }
}

impl Ui {
    fn at(&mut self, selector: &str) -> Point<Pixels> {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't drawn"))
            .center()
    }

    fn wheel(&mut self, y: f32) {
        let position = self.at("schedule-aside");
        self.cx.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(-y))),
            ..Default::default()
        });
        self.cx.run_until_parked();
    }

    /// The page's own timer reads the loops again: `loops`.
    fn poll(&mut self, loops: Vec<Value>) {
        self.data.set_loops(loops);
        self.cx.executor().advance_clock(Duration::from_secs(5));
        self.cx.run_until_parked();
    }

    /// The loop at or under the aside's middle.
    fn middle(&mut self) -> usize {
        let y = self.at("schedule-aside").y;
        (1..=20)
            .find(|i| self.at(&format!("schedule-loop-cancel-s{i}:c{i}")).y > y)
            .unwrap()
    }
}

#[test]
fn a_new_loop_leaves_the_rows_and_a_click_acts_on_the_one_seen() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.wheel(500.);
    let seen = ui.middle();
    let cancel = format!("schedule-loop-cancel-s{seen}:c{seen}");
    let aimed = ui.at(&cancel);
    ui.poll((0..=20).map(a_loop).collect());
    ui.at("schedule-loop-s0:c0");
    assert_eq!(ui.at(&cancel), aimed, "the same row in the same place");
    ui.cx.simulate_click(aimed, Modifiers::none());
    ui.cx.run_until_parked();
    assert!(ui.data.calls().contains(&Call::CancelLoop {
        session_id: format!("s{seen}"),
        loop_id: format!("c{seen}"),
    }));
}

#[test]
fn a_loop_gone_above_leaves_the_jobs_and_their_pinned_header() {
    let mut app = app();
    let mut ui = open(&mut app);
    // Past the loops: the jobs, their header pinned over them.
    ui.cx.simulate_resize(size(px(1400.), px(200.)));
    ui.cx.run_until_parked();
    ui.wheel(1_560.);
    let job = ui.at("schedule-job-job-deps");
    let header = ui.at("schedule-jobs-header");
    ui.at("schedule-jobs-header-slot");
    ui.poll((2..=20).map(a_loop).collect());
    assert_eq!(ui.at("schedule-job-job-deps"), job);
    assert_eq!(ui.at("schedule-jobs-header"), header);
}

#[test]
fn at_the_very_top_the_new_loop_shows_first() {
    let mut app = app();
    let mut ui = open(&mut app);
    let first = ui.at("schedule-loop-s1:c1");
    ui.poll((0..=20).map(a_loop).collect());
    assert_eq!(ui.at("schedule-loop-s0:c0"), first);
    let top = ui
        .cx
        .read(|cx| ui.screen.read(cx).aside_scroll().offset().y);
    assert_eq!(top, px(0.));
}

#[test]
fn a_press_on_one_loop_released_on_another_cancels_nothing() {
    let mut app = app();
    let mut ui = open(&mut app);
    // At the top, where the rows do move.
    let aimed = ui.at("schedule-loop-cancel-s3:c3");
    ui.cx
        .simulate_mouse_down(aimed, MouseButton::Left, Modifiers::none());
    ui.poll((0..=20).map(a_loop).collect());
    assert_eq!(
        ui.at("schedule-loop-cancel-s2:c2"),
        aimed,
        "another is there"
    );
    ui.cx
        .simulate_mouse_up(aimed, MouseButton::Left, Modifiers::none());
    ui.cx.run_until_parked();
    let calls = ui.data.calls();
    assert!(!calls.iter().any(|c| matches!(c, Call::CancelLoop { .. })));
}

/// GF917: a wheel step past the end doesn't pin a header that is in view.
#[test]
fn a_step_past_the_end_leaves_the_jobs_header_in_its_place() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.cx.simulate_resize(size(px(1400.), px(900.)));
    ui.cx.run_until_parked();
    ui.wheel(20_000.);
    assert!(
        ui.at("schedule-jobs-header").y
            > ui.cx.debug_bounds("schedule-aside").unwrap().top() + px(60.),
        "the header is in view at the end"
    );
    assert!(ui.cx.debug_bounds("schedule-jobs-header-slot").is_none());
}
