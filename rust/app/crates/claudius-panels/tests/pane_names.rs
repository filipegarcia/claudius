//! The right rail's `data-pane-name`s (U32, BackgroundTasksPanel.tsx:
//! 599-1075) in a headless GPUI window over a [`FixtureRail`] with every
//! card up: the plan usage, the notifications drawer, the session card, the
//! context bar, the token meter, the to-dos, the tasks, Claude Code's own
//! tasks, the tools, the earlier subagents, the recent edits and the recent
//! tasks each report their bounds to `claudius_a11y::pane`, in paint
//! order, and a card the rail stops drawing reports nothing. The rail's
//! own region (`right-rail`) is its host's (claudius-app). macOS (the
//! CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::pane::{self, PaneRect};
use claudius_client::state::ChatState;
use claudius_gpui_theme::ThemeName;
use claudius_panels::rail::Prefs;
use claudius_panels::{FixtureRail, RailPanel, RailTarget};
use claudius_status::FixtureStatus;
use gpui::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    TestAppContext, TestDispatcher, VisualTestContext, Window, div, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

const T0: f64 = 1_795_683_600_000.0;

/// The notifications drawer the host hands the rail.
struct Drawer;

impl Render for Drawer {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().h(px(40.)).w_full()
    }
}

/// The chat column, the rail, and a collector drawn after them.
struct Host {
    rail: Entity<RailPanel>,
    seen: Arc<Mutex<Vec<PaneRect>>>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let seen = self.seen.clone();
        div()
            .size_full()
            .flex()
            .child(div().flex_1())
            .child(self.rail.clone())
            .child(pane::collect(move |panes, _, _, _| {
                *seen.lock().unwrap() = panes;
                div().into_any_element()
            }))
    }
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

fn task(id: &str, status: &str, extra: Value) -> claudius_client::task_status::TaskInfo {
    let mut v = json!({ "taskId": id, "description": format!("desc {id}"), "status": status });
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    serde_json::from_value(v).unwrap()
}

/// Every card's content: the plan, a to-do, a running subagent, a running
/// system task, a tool call, a finished subagent, an edit and an ended task.
fn everything(s: &mut ChatState) {
    s.model = json!("claude-opus-4-5");
    s.plan_usage = json!({
        "subscriptionType": "max",
        "rateLimitsAvailable": true,
        "rateLimits": {
            "fiveHour": { "utilization": 12, "resetsAt": "2026-11-27T10:00:00.000Z" },
            "sevenDay": { "utilization": 81, "resetsAt": "2026-11-30T09:00:00.000Z" }
        }
    });
    s.latest_todos = claudius_client::blocks::coerce_todos(&[
        json!({ "content": "Box the panes", "status": "in_progress", "activeForm": "Boxing the panes" }),
    ]);
    s.tasks.insert(
        "a1".into(),
        task(
            "a1",
            "running",
            json!({ "taskType": "local_agent", "startedAt": T0 - 5000.0, "toolUseId": "tu_a1" }),
        ),
    );
    s.tasks.insert(
        "s1".into(),
        task(
            "s1",
            "running",
            json!({ "taskType": "local_agent", "skipTranscript": true, "startedAt": T0 - 2000.0 }),
        ),
    );
    s.tasks.insert(
        "e1".into(),
        task(
            "e1",
            "completed",
            json!({ "taskType": "local_agent", "startedAt": T0 - 90_000.0, "endedAt": T0 - 60_000.0 }),
        ),
    );
    s.tasks.insert(
        "r1".into(),
        task("r1", "completed", json!({ "taskType": "local_bash" })),
    );
    s.tool_history = serde_json::from_value(json!([
        { "toolUseId": "t1", "toolName": "Read", "primaryArg": "/tmp/a.rs", "startedAt": T0 - 4000.0,
          "endedAt": T0 - 3000.0, "done": true },
    ]))
    .unwrap();
    s.recent_edits = serde_json::from_value(json!([
        { "toolUseId": "t2", "toolName": "Edit", "filePath": "/tmp/a.rs", "startedAt": T0 - 3500.0,
          "done": true },
    ]))
    .unwrap();
}

fn open<'a>(
    app: &'a mut TestAppContext,
    chat: &Arc<FixtureRail>,
) -> (
    Entity<RailPanel>,
    Arc<Mutex<Vec<PaneRect>>>,
    &'a mut VisualTestContext,
) {
    let target: Arc<dyn RailTarget> = chat.clone();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    let (host, cx) = app.add_window_view(move |_, cx| {
        let rail = cx.new(|cx| {
            let mut r = RailPanel::new(target, None, ThemeName::Dark, Prefs::new(), cx);
            r.set_now(T0, cx);
            let drawer = cx.new(|_| Drawer);
            r.set_notifications(Some(drawer.into()), cx);
            r
        });
        Host { rail, seen: s }
    });
    cx.simulate_resize(size(px(1280.), px(1400.)));
    settle(cx);
    let rail = host.read_with(cx, |h, _| h.rail.clone());
    (rail, seen, cx)
}

fn names(seen: &Mutex<Vec<PaneRect>>) -> Vec<String> {
    seen.lock()
        .unwrap()
        .iter()
        .map(|r| r.name.to_string())
        .collect()
}

fn rect(seen: &Mutex<Vec<PaneRect>>, name: &str) -> PaneRect {
    seen.lock()
        .unwrap()
        .iter()
        .find(|r| r.name == name)
        .cloned()
        .unwrap_or_else(|| panic!("no {name}"))
}

#[test]
fn every_card_reports_its_region_in_paint_order() {
    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    let chat = FixtureRail::new(FixtureStatus::new("s1"));
    chat.status.update(everything);
    let (_, seen, cx) = open(&mut app, &chat);
    assert_eq!(
        names(&seen),
        [
            "plan-usage",
            "notifications",
            "session-card",
            "context",
            "token-meter",
            "todos",
            "tasks",
            "system-tasks",
            "tools",
            "earlier-subagents",
            "recent-edits",
            "recent",
        ]
    );
    // Each region is the element the rail draws there.
    for (name, sel) in [
        ("plan-usage", "plan-usage-card"),
        ("notifications", "rail-notifications"),
        ("session-card", "session-card"),
    ] {
        let b = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel}"));
        assert_eq!(rect(&seen, name).bounds, b, "{name}");
    }
    // All inside the rail, one under the other.
    let rail = cx.debug_bounds("right-rail").unwrap();
    let rects = seen.lock().unwrap().clone();
    for r in &rects {
        assert!(
            r.bounds.left() >= rail.left() && r.bounds.right() <= rail.right(),
            "{} in the rail",
            r.name
        );
    }
    for w in rects.windows(2) {
        assert!(
            w[0].bounds.top() < w[1].bounds.top(),
            "{} above {}",
            w[0].name,
            w[1].name
        );
    }
}

#[test]
fn a_card_the_rail_stops_drawing_reports_nothing() {
    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    let chat = FixtureRail::new(FixtureStatus::new("s1"));
    chat.status.update(everything);
    let (rail, seen, cx) = open(&mut app, &chat);
    assert!(names(&seen).iter().any(|n| n == "tasks"));
    chat.status.update(|s| {
        s.tasks.clear();
        s.recent_edits.clear();
        s.plan_usage = Value::Null;
    });
    rail.update(cx, |_, cx| cx.notify());
    settle(cx);
    assert_eq!(
        names(&seen),
        [
            "notifications",
            "session-card",
            "context",
            "token-meter",
            "todos",
            "tools",
        ]
    );
    rail.update(cx, |r, cx| r.set_notifications(None, cx));
    settle(cx);
    assert!(!names(&seen).iter().any(|n| n == "notifications"));
}
