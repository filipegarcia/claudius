//! The rail and its Tools list hold their place while the chat goes on
//! (GF633): once scrolled, a new to-do, tool call or permission notice
//! above leaves the row under the pointer there, so a click acts on the row
//! the user saw. Each change is drawn by the app alone (no forced frame).
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_client::state::{ChatState, Prompt};
use claudius_gpui_theme::ThemeName;
use claudius_panels::rail::Prefs;
use claudius_panels::{FixtureRail, RailPanel, RailTarget};
use claudius_status::FixtureStatus;
use gpui::{
    Entity, Modifiers, MouseButton, Pixels, Point, ScrollDelta, ScrollEvent, TestAppContext,
    TestDispatcher, VisualTestContext, point, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

/// The fixture's clock.
const T0: f64 = 1_795_683_600_000.0;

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

macro_rules! from {
    ($v:expr) => {
        serde_json::from_value($v).unwrap()
    };
}

fn tool(i: usize) -> Value {
    json!({ "toolUseId": format!("t{i}"), "toolName": "Read", "startedAt": T0, "done": true })
}

struct Ui<'a> {
    rail: Entity<RailPanel>,
    chat: Arc<FixtureRail>,
    cx: &'a mut VisualTestContext,
}

/// The rail over a chat with four to-dos, `tools` calls and ten loops.
fn open(app: &mut TestAppContext, tools: usize) -> Ui<'_> {
    let chat = FixtureRail::new(FixtureStatus::new("s1"));
    chat.status.update(|s| {
        for i in 0..4 {
            todo(s, i);
        }
        s.tool_history = (0..tools).map(|i| from!(tool(i))).collect();
        for i in 1..=10 {
            cron(s, i);
        }
    });
    let target: Arc<dyn RailTarget> = chat.clone();
    let (rail, cx) = app.add_window_view(move |_, cx| {
        let mut r = RailPanel::new(target, None, ThemeName::Dark, Prefs::new(), cx);
        r.follow_target(cx);
        r.set_now(T0, cx);
        r
    });
    cx.simulate_resize(size(px(1280.), px(500.)));
    cx.run_until_parked();
    Ui { rail, chat, cx }
}

/// The loop `c<i>`, armed `i` ms before `c0` (the newest is first).
fn cron(s: &mut ChatState, i: usize) {
    let id = format!("c{i}");
    s.scheduled_loops.insert(
        id.clone(),
        from!(json!({
            "kind": "cron", "id": id, "toolUseId": format!("tu_{id}"),
            "cron": "*/5 * * * *", "humanSchedule": "Every 5 minutes",
            "delaySeconds": null, "prompt": "check the build", "recurring": true,
            "durable": false, "startedAt": T0 - 120_000.0 - i as f64,
        })),
    );
}

fn todo(s: &mut ChatState, i: usize) {
    s.latest_todos.push(from!(json!({
        "id": format!("todo-{i}"), "content": format!("Step {i}"), "status": "pending"
    })));
}

impl Ui<'_> {
    fn at(&mut self, selector: &str) -> Point<Pixels> {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't drawn"))
            .center()
    }

    fn wheel(&mut self, over: &str, y: f32) {
        let position = self.at(over);
        self.cx.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(-y))),
            ..Default::default()
        });
        self.cx.run_until_parked();
    }

    fn update(&mut self, f: impl FnOnce(&mut ChatState)) {
        self.chat.status.update(f);
        self.cx.run_until_parked();
    }

    /// With the rail scrolled down to the loops, `change` leaves a loop
    /// where it is, and a click there cancels that one.
    fn a_loop_stays_through(mut self, change: impl FnOnce(&mut ChatState)) {
        let max = 2_000.;
        self.wheel("rail-scroll", max);
        self.wheel("rail-scroll", -60.);
        let aimed = self.at("scheduled-loop-cancel-c7");
        let view = self.at("rail-scroll");
        assert!((aimed.y - view.y).abs() < px(200.), "on screen: {aimed:?}");
        self.update(change);
        assert_eq!(self.at("scheduled-loop-cancel-c7"), aimed);
        self.cx.simulate_click(aimed, Modifiers::none());
        self.cx.run_until_parked();
        assert_eq!(self.cancelling(), ["c7"]);
    }

    /// The loops whose × was clicked.
    fn cancelling(&mut self) -> Vec<String> {
        self.rail
            .read_with(self.cx, |r, _| r.cancelling().iter().cloned().collect())
    }
}

#[test]
fn a_new_to_do_leaves_the_rail_s_rows() {
    let mut app = app();
    open(&mut app, 3).a_loop_stays_through(|s| todo(s, 4));
}

#[test]
fn a_new_tool_call_leaves_the_rail_s_rows() {
    let mut app = app();
    open(&mut app, 3).a_loop_stays_through(|s| {
        s.tool_history.insert(0, from!(tool(90)));
    });
}

#[test]
fn a_permission_notice_leaves_the_rail_s_rows() {
    let mut app = app();
    open(&mut app, 3).a_loop_stays_through(|s| {
        s.pending_permissions = vec![Prompt(json!({ "requestId": "r1", "toolName": "Bash" }))];
    });
}

/// Folding a section from its own header leaves the header under the
/// pointer, though the rows that were on screen are gone.
#[test]
fn a_section_folded_from_its_header_keeps_the_header_there() {
    let mut app = app();
    let mut ui = open(&mut app, 3);
    ui.wheel("rail-scroll", 40.);
    let header = ui.at("activity-section-toggle-todos");
    ui.cx.simulate_click(header, Modifiers::none());
    ui.cx.run_until_parked();
    let rows = "rail-todo-pending-todo-0";
    assert!(ui.cx.debug_bounds(rows).is_none(), "folded");
    assert_eq!(ui.at("activity-section-toggle-todos"), header);
}

#[test]
fn at_the_very_top_the_rail_stays_at_the_top() {
    let mut app = app();
    let mut ui = open(&mut app, 3);
    let card = ui.at("activity-section-todos");
    ui.update(|s| {
        s.pending_permissions = vec![Prompt(json!({ "requestId": "r1", "toolName": "Bash" }))];
    });
    assert!(ui.at("activity-section-todos").y > card.y, "pushed down");
}

#[test]
fn a_new_call_leaves_the_rows_of_a_scrolled_tools_list() {
    let mut app = app();
    let mut ui = open(&mut app, 30);
    // The whole Tools list on screen, then the pointer over it.
    ui.cx.simulate_resize(size(px(1280.), px(1_100.)));
    ui.cx.run_until_parked();
    let list = ui.at("activity-section-tools");
    let before = ui.at("tool-row-t15");
    ui.cx.simulate_event(ScrollEvent {
        position: list,
        delta: ScrollDelta::Pixels(point(px(0.), px(-500.))),
        ..Default::default()
    });
    ui.cx.run_until_parked();
    let seen = ui.at("tool-row-t15");
    assert!(seen.y < before.y - px(400.), "the list scrolled");
    let section = ui.at("activity-section-toggle-tools");
    ui.update(|s| s.tool_history.insert(0, from!(tool(90))));
    assert_eq!(ui.at("activity-section-toggle-tools"), section);
    assert_eq!(ui.at("tool-row-t15"), seen);
}

#[test]
fn a_tools_list_at_the_top_shows_the_new_call_first() {
    let mut app = app();
    let mut ui = open(&mut app, 30);
    let first = ui.at("tool-row-t0");
    ui.update(|s| s.tool_history.insert(0, from!(tool(90))));
    assert_eq!(ui.at("tool-row-t90"), first);
}

/// The next chat's rows don't move the rail: only its own refreshes do.
#[test]
fn another_chat_leaves_the_rail_s_offset() {
    let mut app = app();
    let mut ui = open(&mut app, 3);
    ui.wheel("rail-scroll", 300.);
    let card = ui.at("session-card");
    ui.update(|s| {
        s.session_id = Some("s2".into());
        todo(s, 4);
    });
    assert_eq!(ui.at("session-card"), card);
}

#[test]
fn a_press_on_one_loop_released_on_another_cancels_nothing() {
    let mut app = app();
    let mut ui = open(&mut app, 3);
    ui.cx.simulate_resize(size(px(1280.), px(1_100.)));
    ui.cx.run_until_parked();
    // At the top, where the rows do move.
    let aimed = ui.at("scheduled-loop-cancel-c4");
    ui.cx
        .simulate_mouse_down(aimed, MouseButton::Left, Modifiers::none());
    ui.update(|s| cron(s, 0));
    assert_eq!(ui.at("scheduled-loop-cancel-c3"), aimed, "another is there");
    ui.cx
        .simulate_mouse_up(aimed, MouseButton::Left, Modifiers::none());
    ui.cx.run_until_parked();
    assert_eq!(ui.cancelling(), Vec::<String>::new());
}

/// Two subagents trade places as they report progress (the longest is
/// first), with the first one cut by the rail's top edge.
#[test]
fn two_tasks_trading_places_leave_the_rows_under_them() {
    let mut app = app();
    let mut ui = open(&mut app, 3);
    let duration = |s: &mut ChatState, id: &str, ms: f64| {
        s.tasks.insert(
            id.into(),
            from!(json!({
                "taskId": id, "description": format!("desc {id}"), "status": "running",
                "taskType": "local_agent", "startedAt": T0 - 5_000.0, "durationMs": ms,
            })),
        );
    };
    ui.update(|s| {
        duration(s, "a1", 2_000.);
        duration(s, "a2", 1_000.);
    });
    let top = ui.cx.debug_bounds("rail-scroll").unwrap().top();
    let first = ui.cx.debug_bounds("task-row-a1").unwrap();
    ui.wheel("rail-scroll", f32::from(first.top() - top) + 10.);
    let first = ui.cx.debug_bounds("task-row-a1").unwrap();
    assert!(first.top() < top && first.bottom() > top, "cut: {first:?}");
    let aimed = ui.at("scheduled-loop-cancel-c1");
    ui.update(|s| duration(s, "a2", 3_000.));
    assert!(
        ui.at("task-row-a2").y < ui.at("task-row-a1").y,
        "they swapped"
    );
    assert_eq!(ui.at("scheduled-loop-cancel-c1"), aimed);
}
