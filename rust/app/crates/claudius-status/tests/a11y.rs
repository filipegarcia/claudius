//! Accessibility probe and keyboard tests for `claudius-status` (U22l):
//! status line popover triggers (`aria-expanded`, keyboard Enter/Space open
//! & close), mode menu items, model picker options, effort chips, and switch
//! toggles. macOS (CoreText).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::probe::{self, Snapshot};
use claudius_a11y::{Role, Toggled};
use claudius_gpui_theme::ThemeName;
use claudius_status::picker;
use claudius_status::{FixtureStatus, StatusHost, StatusLineView, StatusTarget};
use gpui::{
    AppContext as _, Entity, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, TestAppContext,
    TestDispatcher, VisualTestContext, WindowOptions, px, size,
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

fn open(
    app: &mut TestAppContext,
    chat: &Arc<FixtureStatus>,
    host: StatusHost,
) -> (Entity<StatusLineView>, VisualTestContext) {
    probe::enable();
    let target: Arc<dyn StatusTarget> = chat.clone();
    let (handle, view) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|cx| {
                    let mut v = StatusLineView::new(target, ThemeName::Dark, cx);
                    v.set_now(T0, cx);
                    v.set_host(host, cx);
                    v
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1200.), px(720.)));
    settle(&mut cx);
    (view, cx)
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
fn status_line_triggers_and_mode_popover_are_accessible() {
    let chat = FixtureStatus::new("s1");
    chat.update(|s| {
        s.model = json!("claude-sonnet-4-6");
        s.permission_mode = Some(json!("default"));
    });
    let mut app = app();
    let (_view, mut cx) = open(&mut app, &chat, StatusHost::default());

    for id in [
        "session-picker-button",
        "status-line-model",
        "status-line-agent",
        "status-line-copy",
        "verbose-selector",
        "mode-selector-trigger",
    ] {
        let s = node(&mut cx, id);
        assert_eq!(s.role(), Some(Role::Button), "{id}");
        assert!(s.focusable(), "{id}");
        assert!(s.clickable(), "{id}");
    }

    assert_eq!(
        node(&mut cx, "mode-selector-trigger").expanded(),
        Some(false)
    );
    assert_eq!(node(&mut cx, "status-line-model").expanded(), Some(false));
    assert_eq!(node(&mut cx, "verbose-selector").expanded(), Some(false));

    // Open mode popover via click, verify aria-expanded=true and MenuItem roles.
    let b = cx.debug_bounds("mode-selector-trigger").unwrap();
    cx.simulate_click(b.center(), Modifiers::none());
    settle(&mut cx);

    assert_eq!(
        node(&mut cx, "mode-selector-trigger").expanded(),
        Some(true)
    );
    let def = node(&mut cx, "mode-selector-option-default");
    assert_eq!(def.role(), Some(Role::MenuItem));
    assert_eq!(def.selected(), Some(true));
    assert!(def.focusable());
    assert!(def.clickable());

    let plan = node(&mut cx, "mode-selector-option-plan");
    assert_eq!(plan.role(), Some(Role::MenuItem));
    assert_eq!(plan.selected(), Some(false));

    // Close mode popover via Escape, verify aria-expanded returns to false.
    press(&mut cx, "escape");
    assert_eq!(
        node(&mut cx, "mode-selector-trigger").expanded(),
        Some(false)
    );

    // Reopen via keyboard Enter on the focused trigger!
    press(&mut cx, "enter");
    assert_eq!(
        node(&mut cx, "mode-selector-trigger").expanded(),
        Some(true)
    );
}

#[test]
fn model_picker_popover_exposes_menu_items_more_toggle_and_effort_chips() {
    let chat = FixtureStatus::new("s1");
    chat.update(|s| s.model = json!("claude-opus-4-6"));
    chat.reply(
        &picker::models_url(Some("s1")).unwrap(),
        200,
        json!({
            "models": [
                {
                    "value": "claude-opus-4-6",
                    "displayName": "Claude Opus 4.6",
                    "description": "Most capable",
                    "supportsEffort": true,
                    "supportedEffortLevels": ["low", "medium", "high"],
                    "supportsFastMode": true
                },
                {
                    "value": "claude-sonnet-4-6",
                    "displayName": "Claude Sonnet 4.6",
                    "description": "Balanced"
                }
            ]
        }),
    );
    let mut app = app();
    let (_view, mut cx) = open(&mut app, &chat, StatusHost::default());

    let b = cx.debug_bounds("status-line-model").unwrap();
    cx.simulate_click(b.center(), Modifiers::none());
    settle(&mut cx);

    assert_eq!(node(&mut cx, "status-line-model").expanded(), Some(true));

    let opus = node(&mut cx, "model-picker-option-claude-opus-4-6");
    assert_eq!(opus.role(), Some(Role::MenuItem));
    assert_eq!(opus.name(), Some("Claude Opus 4.6"));
    assert_eq!(opus.selected(), Some(true));

    let sonnet = node(&mut cx, "model-picker-option-claude-sonnet-4-6");
    assert_eq!(sonnet.role(), Some(Role::MenuItem));
    assert_eq!(sonnet.selected(), Some(false));

    let more = node(&mut cx, "model-picker-more");
    assert_eq!(more.role(), Some(Role::Button));
    assert_eq!(more.name(), Some("More models"));
    assert_eq!(more.expanded(), Some(false));

    let low = node(&mut cx, "model-picker-effort-low");
    assert_eq!(low.role(), Some(Role::Button));
    assert!(low.focusable());
    assert!(low.clickable());

    let fast = node(&mut cx, "model-picker-fast");
    assert_eq!(fast.role(), Some(Role::Switch));
    assert_eq!(fast.toggled(), Some(Toggled::False));
}
