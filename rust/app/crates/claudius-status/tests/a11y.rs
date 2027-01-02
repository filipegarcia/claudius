//! Accessibility probe and keyboard tests for `claudius-status` (U22l):
//! status line popover triggers (`aria-expanded`, keyboard Enter/Space open
//! & close), mode menu items, model picker options, effort chips, and switch
//! toggles. macOS (CoreText).

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Duration;

use claudius_a11y::probe::{self, Snapshot};
use claudius_a11y::{Live, Role, Toggled};
use claudius_gpui_theme::ThemeName;
use claudius_status::picker;
use claudius_status::seams::Focus;
use claudius_status::view::MODE_LIVE_ID;
use claudius_status::{FixtureStatus, StatusEvent, StatusHost, StatusLineView, StatusTarget};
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

fn gone(cx: &mut VisualTestContext, id: &str) -> bool {
    cx.update(|window, _| probe::find(window, id)).is_none()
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

#[test]
fn mode_live_region_announces_picker_and_shift_tab_changes() {
    let chat = FixtureStatus::new("s1");
    let mut app = app();
    let (view, mut cx) = open(&mut app, &chat, StatusHost::default());

    // The region exists from the first render and stays empty until the
    // mode changes: the mount is no change (ModeSelector.tsx:91-93,
    // :120-127, U22g3).
    assert_eq!(MODE_LIVE_ID, "mode-selector-announcement");
    let live = node(&mut cx, MODE_LIVE_ID);
    assert_eq!(live.role(), Some(Role::Status));
    assert_eq!(live.live(), Some(Live::Polite));
    assert_eq!(live.value(), None);
    assert!(live.in_tree());
    assert!(!live.focusable());
    let b = live.bounds.expect("drawn");
    assert_eq!((b.size.width, b.size.height), (px(1.), px(1.)));

    // A session that hasn't said its mode is in `default`: `default` again
    // is no change.
    chat.event(json!({ "type": "mode_changed", "mode": "default" }));
    settle(&mut cx);
    assert_eq!(node(&mut cx, MODE_LIVE_ID).value(), None);

    // Picking a mode from the mode picker announces it once the session
    // updates.
    let trigger = cx.debug_bounds("mode-selector-trigger").unwrap();
    cx.simulate_click(trigger.center(), Modifiers::none());
    settle(&mut cx);
    let plan = cx.debug_bounds("mode-selector-option-plan").unwrap();
    cx.simulate_click(plan.center(), Modifiers::none());
    settle(&mut cx);
    chat.event(json!({ "type": "mode_changed", "mode": "plan" }));
    settle(&mut cx);
    assert_eq!(
        node(&mut cx, MODE_LIVE_ID).value(),
        Some(
            "Permission mode: Plan \u{2014} Plan first \u{2014} file edits wait, but shell commands can still run and change files"
        )
    );
    assert_eq!(
        cx.update(|_, cx| view.read(cx).mode_announcement().to_owned()),
        "Permission mode: Plan \u{2014} Plan first \u{2014} file edits wait, but shell commands can still run and change files"
    );

    // Shift+Tab's cycle (`cycle_mode`) moves `plan` -> `dontAsk`, and the
    // live region announces the new mode; the text stays (no timer).
    view.update(&mut cx, |v, cx| assert!(v.cycle_mode(cx)));
    chat.event(json!({ "type": "mode_changed", "mode": "dontAsk" }));
    settle(&mut cx);
    cx.executor().advance_clock(Duration::from_secs(60));
    settle(&mut cx);
    assert_eq!(
        node(&mut cx, MODE_LIVE_ID).value(),
        Some(
            "Permission mode: Don't ask \u{2014} Never prompt \u{2014} auto-deny anything not pre-approved"
        )
    );
}

#[test]
fn mode_live_region_unmounts_in_zen_and_starts_silent_on_remount() {
    let chat = FixtureStatus::new("s1");
    chat.update(|s| s.permission_mode = Some(json!("plan")));
    let mut app = app();
    let (view, mut cx) = open(&mut app, &chat, StatusHost::default());

    // Mounted in `plan`: silent.
    assert_eq!(node(&mut cx, MODE_LIVE_ID).value(), None);

    chat.event(json!({ "type": "mode_changed", "mode": "auto" }));
    settle(&mut cx);
    assert_eq!(
        node(&mut cx, MODE_LIVE_ID).value(),
        Some("Permission mode: Auto \u{2014} Auto-approve with background safety checks")
    );

    // Zen unmounts ModeSelector (StatusLine.tsx:533): no region, and a
    // change meanwhile is not said when it comes back.
    view.update(&mut cx, |v, cx| {
        v.set_host(
            StatusHost {
                focus: Focus::Zen,
                ..StatusHost::default()
            },
            cx,
        );
    });
    settle(&mut cx);
    assert!(gone(&mut cx, MODE_LIVE_ID));
    assert_eq!(
        cx.update(|_, cx| view.read(cx).mode_announcement().to_owned()),
        ""
    );

    chat.event(json!({ "type": "mode_changed", "mode": "default" }));
    settle(&mut cx);
    chat.event(json!({ "type": "mode_changed", "mode": "acceptEdits" }));
    settle(&mut cx);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).mode_announcement().to_owned()),
        "",
        "nothing is said while unmounted in zen"
    );

    // Leaving zen remounts ModeSelector silently in `acceptEdits`.
    view.update(&mut cx, |v, cx| v.set_host(StatusHost::default(), cx));
    settle(&mut cx);
    assert_eq!(node(&mut cx, MODE_LIVE_ID).value(), None, "a new mount");

    chat.event(json!({ "type": "mode_changed", "mode": "plan" }));
    settle(&mut cx);
    assert_eq!(
        node(&mut cx, MODE_LIVE_ID).value(),
        Some(
            "Permission mode: Plan \u{2014} Plan first \u{2014} file edits wait, but shell commands can still run and change files"
        )
    );
}

#[test]
fn status_line_cost_chip_is_accessible_and_emits_open_cost() {
    let chat = FixtureStatus::new("s1");
    chat.update(|s| s.usage = json!({ "totalCostUsd": 0.1234, "outputTokens": 12_345 }));
    let mut app = app();
    let (view, mut cx) = open(&mut app, &chat, StatusHost::default());

    let chip = node(&mut cx, "status-line-cost");
    assert_eq!(chip.role(), Some(Role::Button));
    assert_eq!(chip.name(), Some("Session cost: $0.123 12.3K tok"));
    assert!(chip.focusable());
    assert!(chip.clickable());

    let events = Arc::new(std::sync::Mutex::new(Vec::new()));
    let ev = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, e: &StatusEvent, _| {
            ev.lock().unwrap().push(e.clone());
        })
        .detach();
    });

    let b = cx
        .debug_bounds("status-line-cost")
        .expect("status-line-cost bounds");
    cx.simulate_click(b.center(), Modifiers::none());
    settle(&mut cx);
    assert_eq!(*events.lock().unwrap(), vec![StatusEvent::OpenCost]);
}

/// GF276: the context chip is a button that opens `/context`, by a click and
/// by Enter.
#[test]
fn the_context_chip_is_a_button_that_opens_the_context() {
    let chat = FixtureStatus::new("s1");
    chat.reply(&picker::context_url("s1"), 200, json!({ "percentage": 62 }));
    let mut app = app();
    let (view, mut cx) = open(&mut app, &chat, StatusHost::default());
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(
            picker::CONTEXT_FIRST_POLL_MS,
        ));
    settle(&mut cx);

    let chip = node(&mut cx, "status-line-context");
    assert_eq!(chip.role(), Some(Role::Button));
    assert!(chip.focusable() && chip.clickable());

    let events = Arc::new(std::sync::Mutex::new(Vec::new()));
    let ev = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, e: &StatusEvent, _| {
            ev.lock().unwrap().push(e.clone());
        })
        .detach();
    });
    let b = cx
        .debug_bounds("status-line-context")
        .expect("the context chip");
    cx.simulate_click(b.center(), Modifiers::none());
    settle(&mut cx);
    assert_eq!(*events.lock().unwrap(), vec![StatusEvent::OpenContext]);

    // The click left the focus on it: Enter does the same.
    press(&mut cx, "enter");
    settle(&mut cx);
    assert_eq!(
        *events.lock().unwrap(),
        vec![StatusEvent::OpenContext, StatusEvent::OpenContext]
    );
}

// ---- U21p: cc-parity-2.1.321-fast-mode-label, over the spec's data -----------

const FAST_SID: &str = "aaaaaaaa-bbbb-cccc-dddd-00000321fast";

/// The spec's `GET /model` (:28-56).
fn fast_models() -> serde_json::Value {
    json!({ "models": [
        {
            "value": "claude-fable-5-2",
            "displayName": "Fable 5.2",
            "description": "Most capable for your hardest and longest-running tasks.",
            "supportsEffort": true,
            "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
            "supportsAdaptiveThinking": true,
            "supportsFastMode": true
        },
        {
            "value": "opus",
            "resolvedModel": "claude-opus-5-5",
            "displayName": "Opus 5.5",
            "description": "Best for everyday, complex tasks.",
            "supportsEffort": true,
            "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
            "supportsAdaptiveThinking": true,
            "supportsFastMode": true
        },
        {
            "value": "sonnet",
            "resolvedModel": "claude-sonnet-5-5",
            "displayName": "Sonnet 5.5",
            "description": "Efficient for routine tasks.",
            "supportsEffort": true,
            "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"]
        }
    ] })
}

/// The spec's stream (:67-75): its init (`model: claude-fable-5-2`, plus
/// `init_extra`) and the user's prompt, through the SSE handler.
fn fast_chat(init_extra: serde_json::Value) -> Arc<FixtureStatus> {
    let chat = FixtureStatus::new(FAST_SID);
    chat.reply(
        &picker::models_url(Some(FAST_SID)).unwrap(),
        200,
        fast_models(),
    );
    let mut init = json!({
        "type": "system", "subtype": "init", "uuid": "sys-init-321f", "model": "claude-fable-5-2",
    });
    if let (Some(init), Some(extra)) = (init.as_object_mut(), init_extra.as_object()) {
        init.extend(extra.clone());
    }
    for ev in [
        json!({ "type": "ready", "sessionId": FAST_SID }),
        json!({ "type": "sdk", "message": init }),
        json!({ "type": "sdk", "message": { "type": "user", "uuid": "u-1",
            "message": { "role": "user", "content": [{ "type": "text", "text": "Profile the slow import path." }] } } }),
        json!({ "type": "replay_done", "hasMoreAbove": false }),
    ] {
        chat.event(ev);
    }
    chat
}

fn click_at(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} isn't drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

/// Scrolls the open picker to its end, where the fast row sits.
fn picker_to_end(cx: &mut VisualTestContext) {
    let b = cx
        .debug_bounds("model-picker-panel")
        .expect("the picker is open");
    cx.simulate_event(gpui::ScrollEvent {
        position: b.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-2000.))),
        ..Default::default()
    });
    settle(cx);
}

/// The rows' `(value, fast chip, credits note)` from the open picker's
/// own inputs, as the view draws them (view.rs `picker::picker(list,
/// &self.picker_inputs())`).
fn fast_rows(
    view: &Entity<StatusLineView>,
    cx: &mut VisualTestContext,
) -> Vec<(String, bool, bool)> {
    cx.update(|_, cx| {
        let v = view.read(cx);
        let picker::ModelList::Loaded(list) = v.models() else {
            panic!("the list loaded: {:?}", v.models())
        };
        picker::picker(list, &v.picker_inputs())
            .rows
            .into_iter()
            .map(|r| (r.value, r.fast_tag, r.credits))
            .collect()
    })
}

/// A picker row's drawn height: the credits note is a line of its own.
fn row_h(cx: &mut VisualTestContext, value: &str) -> f32 {
    let name: &'static str = Box::leak(format!("model-picker-option-{value}").into_boxed_str());
    f32::from(
        cx.debug_bounds(name)
            .unwrap_or_else(|| panic!("{name} isn't drawn"))
            .size
            .height,
    )
}

/// Spec :105-145: the Fast toggle names the current model (and its alias's
/// resolved model), the credits note shows only once fast mode is on, and
/// a model without fast mode has no toggle.
#[test]
fn cc_2_1_321_the_fast_toggle_names_the_current_model() {
    let chat = fast_chat(json!({}));
    let mut app = app();
    let (view, mut cx) = open(&mut app, &chat, StatusHost::default());
    let cx = &mut cx;
    // :109-110.
    assert_eq!(
        node(cx, "status-line-model").name(),
        Some("Model: Fable 5.2")
    );
    click_at(cx, "status-line-model");
    assert!(cx.debug_bounds("model-picker-panel").is_some());

    // :115-116.
    let fast = node(cx, "model-picker-fast");
    assert_eq!(fast.role(), Some(Role::Switch));
    assert_eq!(fast.name(), Some("Fast mode (Fable 5.2)"));
    assert_eq!(fast.toggled(), Some(Toggled::False));
    // :124-126: the Fable row keeps its `fast` chip; no row has the
    // credits note while fast mode is off.
    let off = vec![
        ("claude-fable-5-2".to_owned(), true, false),
        ("opus".to_owned(), true, false),
        ("sonnet".to_owned(), false, false),
    ];
    assert_eq!(fast_rows(&view, cx), off);
    let (fable_off, sonnet_off) = (row_h(cx, "claude-fable-5-2"), row_h(cx, "sonnet"));

    // :128-129: turning fast on closes the picker.
    picker_to_end(cx);
    click_at(cx, "model-picker-fast-off");
    assert!(cx.debug_bounds("model-picker-panel").is_none());
    let fast_posts: Vec<_> = chat
        .posts()
        .into_iter()
        .filter(|(u, _)| *u == format!("POST /api/sessions/{FAST_SID}/fast"))
        .map(|(_, b)| serde_json::from_str::<serde_json::Value>(&b.unwrap()).unwrap())
        .collect();
    assert_eq!(fast_posts, [json!({ "enabled": true })]);

    // :130-132: reopened, the toggle is pressed and the Fable row has the
    // note: drawn one line taller, Sonnet's row unchanged.
    click_at(cx, "status-line-model");
    assert_eq!(node(cx, "model-picker-fast").toggled(), Some(Toggled::True));
    assert_eq!(
        fast_rows(&view, cx),
        vec![
            ("claude-fable-5-2".to_owned(), true, true),
            ("opus".to_owned(), true, true),
            ("sonnet".to_owned(), false, false),
        ]
    );
    let fable_on = row_h(cx, "claude-fable-5-2");
    assert!(fable_on >= fable_off + 10., "{fable_off} -> {fable_on}");
    assert_eq!(row_h(cx, "sonnet"), sonnet_off);

    // :135-140: the opus alias, picked, is the selected row and relabels
    // the toggle with its resolved model.
    click_at(cx, "model-picker-option-opus");
    assert_eq!(node(cx, "model-picker-option-opus").selected(), Some(true));
    assert_eq!(
        node(cx, "model-picker-option-claude-fable-5-2").selected(),
        Some(false)
    );
    assert_eq!(
        node(cx, "model-picker-fast").name(),
        Some("Fast mode (Opus 5.5)")
    );

    // :143-144: a model without fast mode has no toggle at all.
    click_at(cx, "model-picker-option-sonnet");
    assert!(gone(cx, "model-picker-fast"));
    assert!(cx.debug_bounds("model-picker-fast-on").is_none());
    assert!(cx.debug_bounds("model-picker-fast-off").is_none());
}

/// Spec :147-161: with fast mode already on as the engine reports it (the
/// init's `fast_mode_state`, e.g. after a reload, the picker's own toggle
/// reset), the Fable row shows the credits note and Sonnet's never does.
#[test]
fn cc_2_1_321_fast_mode_on_from_the_sdk_shows_the_credits_note() {
    let chat = fast_chat(json!({ "fast_mode_state": "on" }));
    let mut app = app();
    let (view, mut cx) = open(&mut app, &chat, StatusHost::default());
    let cx = &mut cx;
    click_at(cx, "status-line-model");
    // CC 2.1.341: with no toggle since, the toggle shows the engine's
    // state too (`effectiveFastMode`), and the note follows the engine.
    assert_eq!(node(cx, "model-picker-fast").toggled(), Some(Toggled::True));
    assert_eq!(
        fast_rows(&view, cx),
        vec![
            ("claude-fable-5-2".to_owned(), true, true),
            ("opus".to_owned(), true, true),
            ("sonnet".to_owned(), false, false),
        ]
    );
    let (fable_on, sonnet_on) = (row_h(cx, "claude-fable-5-2"), row_h(cx, "sonnet"));

    // The engine reports it off: the note goes, a line shorter.
    chat.event(json!({ "type": "sdk", "message": {
        "type": "system", "subtype": "init", "uuid": "sys-init-321g",
        "model": "claude-fable-5-2", "fast_mode_state": "off",
    } }));
    settle(cx);
    assert!(fast_rows(&view, cx).iter().all(|r| !r.2));
    let fable_off = row_h(cx, "claude-fable-5-2");
    assert!(fable_on >= fable_off + 10., "{fable_off} -> {fable_on}");
    assert_eq!(row_h(cx, "sonnet"), sonnet_on);
}
