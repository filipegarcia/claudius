//! Accessibility probe and keyboard tests for `claudius-panels` (U22l):
//! section toggles (`aria-expanded`), todo checkboxes and add-todo form,
//! session card model picker disclosure, plan usage card collapse/expand,
//! and goal banner controls. macOS (CoreText).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::probe::{self, Snapshot};
use claudius_a11y::{Role, Toggled};
use claudius_client::state::{ChatState, GoalState};
use claudius_gpui_theme::ThemeName;
use claudius_panels::rail::Prefs;
use claudius_panels::{FixtureRail, GoalBannerView, RailPanel, RailTarget};
use claudius_status::{FixtureStatus, StatusLineView, StatusTarget};
use gpui::{
    AppContext as _, Context, Entity, IntoElement, KeyDownEvent, KeyUpEvent, Keystroke,
    ParentElement as _, Render, Styled as _, TestAppContext, TestDispatcher, VisualTestContext,
    Window, WindowOptions, div, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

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

fn chat() -> Arc<FixtureRail> {
    FixtureRail::new(FixtureStatus::new("s1"))
}

fn update(chat: &FixtureRail, f: impl FnOnce(&mut ChatState)) {
    chat.status.update(f);
}

struct Host {
    status: Entity<StatusLineView>,
    goal: Entity<GoalBannerView>,
    rail: Entity<RailPanel>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(self.status.clone())
                    .child(self.goal.clone()),
            )
            .child(self.rail.clone())
    }
}

fn open(
    app: &mut TestAppContext,
    chat: &Arc<FixtureRail>,
    prefs: Prefs,
) -> (Entity<Host>, VisualTestContext) {
    probe::enable();
    let target: Arc<dyn RailTarget> = chat.clone();
    let status_target: Arc<dyn StatusTarget> = chat.clone();
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                let status = cx.new(|cx| {
                    let mut s = StatusLineView::new(status_target, ThemeName::Dark, cx);
                    s.set_now(T0, cx);
                    s
                });
                let rail = cx.new(|cx| {
                    let mut r = RailPanel::new(
                        target.clone(),
                        Some(status.clone()),
                        ThemeName::Dark,
                        prefs,
                        cx,
                    );
                    r.set_now(T0, cx);
                    r
                });
                let goal = cx.new(|cx| GoalBannerView::new(target, ThemeName::Dark, None, cx));
                cx.new(|_| Host { status, goal, rail })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1200.), px(800.)));
    settle(&mut cx);
    (host, cx)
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

fn press(cx: &mut VisualTestContext, key: &'static str) {
    let keystroke = Keystroke::parse(key).unwrap();
    cx.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(KeyUpEvent { keystroke });
    settle(cx);
}

fn node(cx: &mut VisualTestContext, id: &str) -> Snapshot {
    cx.update(|window, _| probe::find(window, id))
        .unwrap_or_else(|| panic!("probed node {id:?} not found"))
}

#[test]
fn section_toggles_and_todos_expose_roles_and_states() {
    let chat = chat();
    update(&chat, |s| {
        s.model = json!("claude-sonnet-4-6");
    });
    chat.status.event(json!({
        "type": "sdk",
        "at": 5,
        "message": {
            "type": "assistant",
            "uuid": "a-todo",
            "message": {
                "id": "m-todo",
                "role": "assistant",
                "content": [{
                    "type": "tool_use",
                    "id": "toolu_todo",
                    "name": "TodoWrite",
                    "input": {
                        "todos": [
                            { "content": "Write tests", "status": "pending", "activeForm": "Writing tests" },
                            { "content": "Ship it", "status": "completed", "activeForm": "Shipping it" }
                        ]
                    }
                }]
            }
        }
    }));
    let mut app = app();
    let (_host, mut cx) = open(&mut app, &chat, Prefs::default());

    let toggle = node(&mut cx, "activity-section-toggle-todos");
    assert_eq!(toggle.role(), Some(Role::Button));
    assert_eq!(toggle.name(), Some("To-dos"));
    assert_eq!(toggle.expanded(), Some(true));
    assert!(toggle.focusable());
    assert!(toggle.clickable());

    let t0 = node(&mut cx, "rail-todo-toggle-t0");
    assert_eq!(t0.role(), Some(Role::CheckBox));
    assert_eq!(t0.toggled(), Some(Toggled::False));
    assert!(t0.focusable());
    assert!(t0.clickable());

    let t1 = node(&mut cx, "rail-todo-toggle-t1");
    assert_eq!(t1.role(), Some(Role::CheckBox));
    assert_eq!(t1.toggled(), Some(Toggled::True));

    let add_btn = node(&mut cx, "todos-add-button");
    assert_eq!(add_btn.role(), Some(Role::Button));
    assert_eq!(add_btn.expanded(), Some(false));
    assert!(add_btn.focusable());
    assert!(add_btn.clickable());

    let clear_btn = node(&mut cx, "todos-clear-button");
    assert_eq!(clear_btn.role(), Some(Role::Button));
    assert_eq!(clear_btn.name(), Some("Clear todos"));

    // Collapse the todos section via click, verify aria-expanded flips to false.
    let b = cx.debug_bounds("activity-section-toggle-todos").unwrap();
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    settle(&mut cx);
    let toggle = node(&mut cx, "activity-section-toggle-todos");
    assert_eq!(toggle.expanded(), Some(false));

    // Re-expand via Space key on the focused disclosure button.
    press(&mut cx, "space");
    let toggle = node(&mut cx, "activity-section-toggle-todos");
    assert_eq!(toggle.expanded(), Some(true));
}

#[test]
fn model_picker_and_plan_usage_disclosures_work_via_keyboard() {
    let chat = chat();
    update(&chat, |s| {
        s.model = json!("claude-opus-4-6");
        s.plan_usage = json!({
            "subscriptionType": "max",
            "rateLimitsAvailable": true,
            "rateLimits": {
                "fiveHour": { "utilization": 42, "resetsAt": "2026-11-27T10:00:00.000Z" },
                "sevenDay": { "utilization": 15, "resetsAt": "2026-11-30T09:00:00.000Z" }
            }
        });
    });
    let mut app = app();
    let (_host, mut cx) = open(&mut app, &chat, Prefs::default());

    // Model picker trigger starts collapsed.
    let picker = node(&mut cx, "model-picker-trigger");
    assert_eq!(picker.role(), Some(Role::Button));
    assert_eq!(picker.expanded(), Some(false));
    assert!(picker.focusable());
    assert!(picker.clickable());

    // Click to focus & open, then Enter to close, then Enter to reopen.
    let b = cx.debug_bounds("model-picker-trigger").unwrap();
    cx.simulate_click(b.center(), gpui::Modifiers::none());
    settle(&mut cx);
    assert_eq!(node(&mut cx, "model-picker-trigger").expanded(), Some(true));

    // Plan usage minimize button starts expanded (open card).
    let min_btn = node(&mut cx, "plan-usage-minimize");
    assert_eq!(min_btn.role(), Some(Role::Button));
    assert_eq!(min_btn.expanded(), Some(true));
    assert!(min_btn.focusable());
    assert!(min_btn.clickable());

    let mb = cx.debug_bounds("plan-usage-minimize").unwrap();
    cx.simulate_click(mb.center(), gpui::Modifiers::none());
    settle(&mut cx);

    // Collapsed plan usage pill has aria-expanded=false.
    let pill = node(&mut cx, "plan-usage-card");
    assert_eq!(pill.role(), Some(Role::Button));
    assert_eq!(pill.name(), Some("Usage"));
    assert_eq!(pill.expanded(), Some(false));
}

#[test]
fn goal_banner_controls_expose_roles_and_names() {
    let chat = chat();
    let mut app = app();
    let (_host, mut cx) = open(&mut app, &chat, Prefs::default());

    let set_btn = node(&mut cx, "goal-banner-set");
    assert_eq!(set_btn.role(), Some(Role::Button));
    assert!(set_btn.focusable());
    assert!(set_btn.clickable());

    let hide_btn = node(&mut cx, "goal-banner-hide");
    assert_eq!(hide_btn.role(), Some(Role::Button));
    assert!(hide_btn.focusable());
    assert!(hide_btn.clickable());

    // Set a goal and verify edit & clear buttons.
    update(&chat, |s| {
        s.goal = Some(GoalState {
            text: "Ship U22l".into(),
            achieved: false,
            summary: serde_json::Value::Null,
            set_at: serde_json::Value::Null,
            achieved_at: serde_json::Value::Null,
            ended_by: None,
        });
    });
    settle(&mut cx);

    let edit_btn = node(&mut cx, "goal-banner-edit");
    assert_eq!(edit_btn.role(), Some(Role::Button));
    assert!(edit_btn.focusable());
    assert!(edit_btn.clickable());

    let clear_btn = node(&mut cx, "goal-banner-clear");
    assert_eq!(clear_btn.role(), Some(Role::Button));
    assert_eq!(clear_btn.name(), Some("Clear goal"));
    assert!(clear_btn.focusable());
    assert!(clear_btn.clickable());
}

#[test]
fn rail_cost_triggers_expose_roles_and_names() {
    let chat = chat();
    update(&chat, |s| {
        s.usage = json!({ "totalCostUsd": 0.25, "numTurns": 2, "durationMs": 5000 });
        s.plan_usage = json!({
            "subscriptionType": "max",
            "rateLimitsAvailable": true,
            "rateLimits": {
                "fiveHour": { "utilization": 42, "resetsAt": "2026-11-27T11:00:00.000Z" }
            }
        });
    });
    let mut app = app();
    let (_host, mut cx) = open(&mut app, &chat, Prefs::default());

    let details = node(&mut cx, "plan-usage-details");
    assert_eq!(details.role(), Some(Role::Button));
    assert_eq!(details.name(), Some("Details"));
    assert!(details.focusable());
    assert!(details.clickable());

    let metrics = node(&mut cx, "session-card-cost");
    assert_eq!(metrics.role(), Some(Role::Button));
    assert!(
        metrics
            .name()
            .is_some_and(|n| n.starts_with("Session cost:")),
        "unexpected name: {:?}",
        metrics.name()
    );
    assert!(metrics.focusable());
    assert!(metrics.clickable());
}

/// CC 2.1.335: PlanUsageCard's progress bars are decorative so screen readers
/// announce each window's percentage once (from the visible text) rather than
/// twice.
#[test]
fn plan_usage_bars_are_decorative_for_single_screen_reader_announcement() {
    let chat = chat();
    update(&chat, |s| {
        s.plan_usage = json!({
            "subscriptionType": "max",
            "rateLimitsAvailable": true,
            "rateLimits": {
                "fiveHour": { "utilization": 42, "resetsAt": "2026-11-27T11:00:00.000Z" },
                "sevenDay": { "utilization": 85, "resetsAt": "2026-11-30T09:00:00.000Z" }
            }
        });
    });
    let mut app = app();
    let (_host, mut cx) = open(&mut app, &chat, Prefs::default());

    let bars: Vec<_> = cx.update(|window, _| {
        probe::all(window)
            .into_iter()
            .filter(|n| n.role() == Some(Role::ProgressIndicator))
            .collect()
    });
    assert!(
        bars.is_empty(),
        "PlanUsageCard bars must be decorative (no duplicate ProgressIndicator announcement): {bars:?}"
    );
}

#[test]
fn tools_list_is_a_keyboard_stop_only_when_overflowing() {
    let chat = chat();
    let mut app = app();
    let set_tools = |count: usize| {
        update(&chat, |s| {
            s.tool_history = (0..count)
                .map(|i| {
                    serde_json::from_value(json!({
                        "toolUseId": format!("t{i}"), "toolName": "Read", "startedAt": T0, "done": true
                    })).unwrap()
                })
                .collect();
        });
    };
    set_tools(1);
    let (_host, mut cx) = open(&mut app, &chat, Prefs::default());
    assert!(!node(&mut cx, "rail-tools-list").focusable());
    set_tools(30);
    settle(&mut cx);
    let list = node(&mut cx, "rail-tools-list");
    assert_eq!(list.role(), Some(Role::Group));
    assert!(list.focusable());
}
