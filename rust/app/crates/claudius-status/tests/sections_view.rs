//! The status line's U09d / U09h / U09j pieces in a headless GPUI window
//! over a [`FixtureStatus`]: the model picker's advisor and "More models"
//! sections draw and send what the TS sends, Escape closes each popover, a
//! press on an open trigger closes it, an open picker refetches when the
//! session switches, and the Compact button runs the page's `/compact`
//! with `startCompaction`'s latch. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use claudius_gpui_theme::ThemeName;
use claudius_status::picker::{self, ModelList};
use claudius_status::view::Popup;
use claudius_status::{FixtureStatus, StatusHost, StatusLineView, StatusTarget};
use claudius_status::{compact, more};
use gpui::{
    Entity, FocusHandle, Modifiers, MouseButton, TestAppContext, TestDispatcher, VisualTestContext,
    px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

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

fn open<'a>(
    app: &'a mut TestAppContext,
    chat: &Arc<FixtureStatus>,
    width: f32,
) -> (Entity<StatusLineView>, &'a mut VisualTestContext) {
    let target: Arc<dyn StatusTarget> = chat.clone();
    let (view, cx) = app.add_window_view(|_, cx| {
        let mut v = StatusLineView::new(target, ThemeName::Dark, cx);
        v.set_now(T0, cx);
        v
    });
    cx.simulate_resize(size(px(width), px(1000.)));
    settle(cx);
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

fn drawn(cx: &mut VisualTestContext, selector: &str) -> bool {
    let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    cx.debug_bounds(s).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    let b = cx
        .debug_bounds(s)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

fn escape(cx: &mut VisualTestContext) {
    cx.simulate_keystrokes("escape");
    settle(cx);
}

fn open_popup(view: &Entity<StatusLineView>, cx: &mut VisualTestContext) -> Option<Popup> {
    view.read_with(cx, |v, _| v.open())
}

fn body(b: &Option<String>) -> Value {
    serde_json::from_str(b.as_deref().expect("a body")).unwrap()
}

/// The POSTs to `/api/sessions/s1/<what>`, their bodies.
fn posted(chat: &FixtureStatus, what: &str) -> Vec<Value> {
    let url = format!("POST /api/sessions/s1/{what}");
    chat.posts()
        .iter()
        .filter(|(u, _)| *u == url)
        .map(|(_, b)| body(b))
        .collect()
}

fn count(chat: &FixtureStatus, url: &str) -> usize {
    chat.fetched().iter().filter(|u| *u == url).count()
}

fn models(list: Value) -> Value {
    json!({ "models": list })
}

fn s1_url() -> String {
    picker::models_url(Some("s1")).unwrap()
}

/// A chat on `model` whose picker lists `list`.
fn chat_on(model: &str, list: Value) -> Arc<FixtureStatus> {
    let chat = FixtureStatus::new("s1");
    chat.update(|s| s.model = json!(model));
    chat.reply(&s1_url(), 200, models(list));
    chat
}

// ------------------------------------------------------------ advisor

#[gpui::test]
fn the_advisor_section_draws_its_rows_and_a_pick_posts_it() {
    // ModelPicker.tsx:749: the product-blessed rows, "No advisor" checked
    // with nothing set; a pick is `setAdvisorModel(choice)` (`POST
    // /api/sessions/<id>/advisor {model}`) and the picker stays open.
    let mut app = app();
    let chat = chat_on("opus", json!([{ "value": "opus", "displayName": "Opus" }]));
    let (view, cx) = open(&mut app, &chat, 1200.);
    click(cx, "status-line-model");
    assert!(drawn(cx, "model-picker-advisor-section"));
    for row in ["claude-opus-5-5", "claude-opus-4-8", "claude-sonnet-5"] {
        assert!(drawn(cx, &format!("model-picker-advisor-{row}")), "{row}");
    }
    assert!(drawn(cx, "model-picker-advisor-none-current"));
    assert!(
        !drawn(cx, "model-picker-advisor-claude-fable-5"),
        "no Fable in the list: no Fable row"
    );
    assert!(!drawn(cx, "model-picker-advisor-custom"));
    assert!(!drawn(cx, "model-picker-advisor-rejected"));

    click(cx, "model-picker-advisor-claude-opus-4-8");
    assert_eq!(
        posted(&chat, "advisor"),
        vec![json!({ "model": "claude-opus-4-8" })]
    );
    assert_eq!(open_popup(&view, cx), Some(Popup::Model), "it stays open");
    assert!(drawn(cx, "model-picker-advisor-claude-opus-4-8-current"));
    assert!(drawn(cx, "model-picker-advisor-none"));

    // "No advisor" sends `null`.
    click(cx, "model-picker-advisor-none");
    assert_eq!(
        posted(&chat, "advisor"),
        vec![
            json!({ "model": "claude-opus-4-8" }),
            json!({ "model": null })
        ]
    );
    assert!(drawn(cx, "model-picker-advisor-none-current"));

    // "Learn more" opens the post in the browser.
    click(cx, "model-picker-advisor-learn-more");
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://claude.com/blog/the-advisor-strategy")
    );
}

#[gpui::test]
fn a_refused_pairing_is_flagged_and_a_custom_advisor_shows_read_only() {
    // CC 2.1.287's pairing check (ModelPicker.tsx:772) on the resolved main
    // model: Sonnet 5.5 refuses Opus 4.8 and Sonnet 5.
    let mut app = app();
    let chat = chat_on(
        "sonnet",
        json!([
            { "value": "sonnet", "displayName": "Sonnet", "resolvedModel": "claude-sonnet-5-5" },
            { "value": "fable", "displayName": "Fable", "resolvedModel": "claude-fable-5" },
        ]),
    );
    chat.update(|s| s.advisor_model = Some("claude-sonnet-5".into()));
    let (view, cx) = open(&mut app, &chat, 1200.);
    click(cx, "status-line-model");
    let section = view.read_with(cx, |v, _| v.advisor_section());
    let rejected: Vec<_> = section
        .rows
        .iter()
        .filter(|r| r.title.is_some())
        .map(|r| r.value)
        .collect();
    assert_eq!(
        rejected,
        vec![Some("claude-opus-4-8"), Some("claude-sonnet-5")]
    );
    assert!(drawn(cx, "model-picker-advisor-rejected"));
    assert!(drawn(cx, "model-picker-advisor-claude-sonnet-5-current"));
    assert!(
        drawn(cx, "model-picker-advisor-claude-fable-5"),
        "the list has Fable: its row"
    );
    assert!(drawn(cx, "model-picker-advisor-pairing-warning"));
    assert_eq!(
        section.warning.as_deref(),
        Some(
            "The API won't accept Sonnet 5 as an advisor for Sonnet 5.5 \u{2014} the advisor must be at least as capable as the main model. Pick another advisor, or turn it off."
        )
    );

    // A refused row still picks (the TS keeps it clickable).
    view.update(cx, |v, cx| v.pick_advisor(Some("claude-opus-4-8"), cx));
    settle(cx);
    assert_eq!(
        posted(&chat, "advisor"),
        vec![json!({ "model": "claude-opus-4-8" })]
    );

    // A Haiku advisor: no row checked, the read-only custom row.
    chat.update(|s| s.advisor_model = Some("haiku".into()));
    settle(cx);
    assert!(drawn(cx, "model-picker-advisor-custom"));
    assert!(drawn(cx, "model-picker-advisor-none"), "not checked");
    assert!(!drawn(cx, "model-picker-advisor-none-current"));
    assert!(!drawn(cx, "model-picker-advisor-pairing-warning"));
}

#[gpui::test]
fn the_advisor_section_shows_while_the_list_loads_and_after_it_fails() {
    // The section doesn't wait for the list (it reads `models` as is).
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    chat.update(|s| s.model = json!("opus"));
    let (_view, cx) = open(&mut app, &chat, 1200.);
    click(cx, "status-line-model");
    assert!(
        drawn(cx, "model-picker-error"),
        "no reply: the fetch failed"
    );
    assert!(drawn(cx, "model-picker-advisor-section"));
    assert!(drawn(cx, "model-picker-more-collapsed"));
}

// ------------------------------------------------------------ More models

fn probe_reply() -> Value {
    json!({ "results": [
        { "value": "opus", "displayName": "Opus", "description": "", "ok": true },
        { "value": "claude-opus-4-8", "displayName": "Opus 4.8", "description": "", "ok": true },
        { "value": "claude-haiku-4-5", "displayName": "Haiku 4.5", "description": "", "ok": false, "error": "not on your plan" },
    ] })
}

#[gpui::test]
fn more_models_probes_on_the_first_expand_and_picks_an_answered_row() {
    let mut app = app();
    let chat = chat_on("opus", json!([{ "value": "opus", "displayName": "Opus" }]));
    chat.reply(more::PROBE_URL, 200, probe_reply());
    let (view, cx) = open(&mut app, &chat, 1200.);
    click(cx, "status-line-model");
    assert!(drawn(cx, "model-picker-more-collapsed"));
    assert_eq!(count(&chat, more::PROBE_URL), 0, "nothing until expanded");

    click(cx, "model-picker-more-collapsed");
    assert_eq!(count(&chat, more::PROBE_URL), 1);
    assert!(drawn(cx, "model-picker-more-expanded"));
    assert!(
        !drawn(cx, "model-picker-more-option-opus"),
        "the main list has it"
    );
    assert!(drawn(cx, "model-picker-more-option-claude-opus-4-8"));
    assert!(drawn(cx, "model-picker-more-option-claude-haiku-4-5"));
    assert!(!drawn(cx, "model-picker-more-spinner"));

    // A failed row is disabled (and isn't picked another way either).
    click(cx, "model-picker-more-option-claude-haiku-4-5");
    view.update(cx, |v, cx| {
        v.pick_probed("claude-haiku-4-5", cx);
        v.pick_probed("claude-unknown", cx);
    });
    assert!(posted(&chat, "model").is_empty());
    // An answered one picks it; the picker stays open.
    click(cx, "model-picker-more-option-claude-opus-4-8");
    assert_eq!(
        posted(&chat, "model"),
        vec![json!({ "model": "claude-opus-4-8", "source": "picker" })]
    );
    assert_eq!(open_popup(&view, cx), Some(Popup::Model));

    // Collapsed and expanded again: the answer is kept.
    click(cx, "model-picker-more-expanded");
    click(cx, "model-picker-more-collapsed");
    assert_eq!(count(&chat, more::PROBE_URL), 1);
    assert!(drawn(cx, "model-picker-more-option-claude-haiku-4-5"));

    // A new picker probes afresh, collapsed.
    escape(cx);
    click(cx, "status-line-model");
    assert!(drawn(cx, "model-picker-more-collapsed"));
    click(cx, "model-picker-more-collapsed");
    assert_eq!(count(&chat, more::PROBE_URL), 2);
}

#[gpui::test]
fn collapsing_more_models_mid_probe_drops_it() {
    // The effect's cleanup aborts the fetch: expanded again, it probes
    // again.
    let mut app = app();
    let chat = chat_on("opus", json!([{ "value": "opus", "displayName": "Opus" }]));
    chat.reply(more::PROBE_URL, 200, probe_reply());
    let (view, cx) = open(&mut app, &chat, 1200.);
    click(cx, "status-line-model");
    view.update(cx, |v, cx| {
        v.toggle_more(cx);
        v.toggle_more(cx);
    });
    settle(cx);
    assert_eq!(view.read_with(cx, |v, _| v.probe().results.clone()), None);
    view.update(cx, |v, cx| v.toggle_more(cx));
    settle(cx);
    assert_eq!(count(&chat, more::PROBE_URL), 2);
    assert!(drawn(cx, "model-picker-more-option-claude-opus-4-8"));
}

#[gpui::test]
fn more_models_spins_while_probing_and_shows_a_failed_probe() {
    let mut app = app();
    let chat = chat_on("opus", json!([{ "value": "opus", "displayName": "Opus" }]));
    let (view, cx) = open(&mut app, &chat, 1200.);
    // Before the reply lands, the probe runs.
    click(cx, "status-line-model");
    view.update(cx, |v, cx| {
        v.toggle_more(cx);
    });
    assert!(view.read_with(cx, |v, _| v.probe().probing()));
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    assert!(drawn(cx, "model-picker-more-spinner"));
    assert!(drawn(cx, "model-picker-more-probing"));
    assert!(drawn(cx, "model-picker-more-spin"));
    // The fetch fails (`.catch`: the error's message).
    settle(cx);
    assert!(!view.read_with(cx, |v, _| v.probe().probing()));
    assert!(drawn(cx, "model-picker-more-error"));
    assert_eq!(
        view.read_with(cx, |v, _| v.probe().error.clone()),
        Some("Failed to fetch".into())
    );

    // The server refuses.
    chat.reply(more::PROBE_URL, 500, json!({ "error": "probe failed" }));
    escape(cx);
    click(cx, "status-line-model");
    click(cx, "model-picker-more-collapsed");
    assert!(drawn(cx, "model-picker-more-error"));
    assert!(!drawn(cx, "model-picker-more-spinner"));
    assert_eq!(
        view.read_with(cx, |v, _| v.probe().error.clone()),
        Some("probe failed".into())
    );
}

#[gpui::test]
fn more_models_hides_once_the_probe_finds_nothing_new() {
    let mut app = app();
    let chat = chat_on(
        "opus",
        json!([
            { "value": "opus", "displayName": "Opus" },
            { "value": "claude-opus-4-8", "displayName": "Opus 4.8" },
        ]),
    );
    chat.reply(
        more::PROBE_URL,
        200,
        json!({ "results": [{ "value": "claude-opus-4-8", "displayName": "Opus 4.8", "ok": true }] }),
    );
    let (view, cx) = open(&mut app, &chat, 1200.);
    click(cx, "status-line-model");
    click(cx, "model-picker-more-collapsed");
    assert!(!drawn(cx, "model-picker-more-expanded"));
    assert!(!drawn(cx, "model-picker-more-collapsed"));
    assert_eq!(view.read_with(cx, |v, _| v.more_section()), None);
}

// ------------------------------------------------------------ Escape

#[gpui::test]
fn escape_closes_each_popover() {
    // Each popover's window `keydown` listener (ModeSelector.tsx,
    // ModelPicker.tsx, StatusLine's menus): Escape closes it.
    let mut app = app();
    let chat = chat_on("opus", json!([{ "value": "opus", "displayName": "Opus" }]));
    let (view, cx) = open(&mut app, &chat, 1400.);
    for p in [
        Popup::Mode,
        Popup::Model,
        Popup::Workspace,
        Popup::Session,
        Popup::Agent,
        Popup::Notify,
        Popup::Verbose,
    ] {
        view.update(cx, |v, cx| v.toggle(p, cx));
        settle(cx);
        assert_eq!(open_popup(&view, cx), Some(p));
        escape(cx);
        assert_eq!(open_popup(&view, cx), None, "{p:?}");
    }
    // Through the triggers, with the drawn menus gone.
    click(cx, "mode-selector-trigger");
    assert!(drawn(cx, "mode-selector-menu"));
    escape(cx);
    assert!(!drawn(cx, "mode-selector-menu"));
    click(cx, "status-line-model");
    assert!(drawn(cx, "model-picker-panel"));
    escape(cx);
    assert!(!drawn(cx, "model-picker-panel"));
    // Nothing open: Escape does nothing here.
    escape(cx);
    assert_eq!(open_popup(&view, cx), None);
    // Another key leaves it open.
    click(cx, "mode-selector-trigger");
    cx.simulate_keystrokes("a");
    settle(cx);
    assert_eq!(open_popup(&view, cx), Some(Popup::Mode));
}

// ------------------------------------------------------------ triggers (U09j)

#[gpui::test]
fn a_press_on_an_open_trigger_closes_it() {
    // `setOpen((o) => !o)` on the trigger: the outside-press that closes
    // the menu doesn't reopen it.
    let mut app = app();
    let chat = chat_on("opus", json!([{ "value": "opus", "displayName": "Opus" }]));
    let (view, cx) = open(&mut app, &chat, 1200.);
    click(cx, "mode-selector-trigger");
    assert_eq!(open_popup(&view, cx), Some(Popup::Mode));
    click(cx, "mode-selector-trigger");
    assert_eq!(open_popup(&view, cx), None);
    assert!(!drawn(cx, "mode-selector-menu"));
    click(cx, "mode-selector-trigger");
    assert_eq!(open_popup(&view, cx), Some(Popup::Mode), "and opens again");

    // The model picker's trigger: the same; the mode menu's trigger
    // swaps one for the other.
    click(cx, "status-line-model");
    assert_eq!(open_popup(&view, cx), Some(Popup::Model));
    click(cx, "status-line-model");
    assert_eq!(open_popup(&view, cx), None);
    assert!(!drawn(cx, "model-picker-panel"));
    click(cx, "status-line-model");
    assert_eq!(open_popup(&view, cx), Some(Popup::Model));
    click(cx, "mode-selector-trigger");
    assert_eq!(open_popup(&view, cx), Some(Popup::Mode));
    // A press outside closes it.
    click(cx, "status-line-text");
    assert_eq!(open_popup(&view, cx), None);
}

// ------------------------------------------------------------ refetch (U09j)

#[gpui::test]
fn a_session_switch_with_the_picker_open_refetches() {
    // ModelPicker's `fetchUrl` effect follows the session.
    let mut app = app();
    let chat = chat_on("opus", json!([{ "value": "opus", "displayName": "Opus" }]));
    let s2 = picker::models_url(Some("s2")).unwrap();
    chat.reply(
        &s2,
        200,
        models(json!([{ "value": "sonnet", "displayName": "Sonnet" }])),
    );
    let (view, cx) = open(&mut app, &chat, 1200.);
    click(cx, "status-line-model");
    assert!(drawn(cx, "model-picker-option-opus"));
    chat.update(|s| s.session_id = Some("s2".into()));
    settle(cx);
    assert_eq!(count(&chat, &s2), 1);
    assert!(drawn(cx, "model-picker-option-sonnet"));
    assert!(!drawn(cx, "model-picker-option-opus"));
    assert!(
        matches!(view.read_with(cx, |v, _| v.models().clone()), ModelList::Loaded(l) if l[0].value == "sonnet")
    );
    // Another change on the same session doesn't.
    chat.update(|s| s.model = json!("sonnet"));
    settle(cx);
    assert_eq!(count(&chat, &s2), 1);
    // Closed, a switch fetches nothing.
    escape(cx);
    chat.update(|s| s.session_id = Some("s1".into()));
    settle(cx);
    assert_eq!(count(&chat, &s1_url()), 1);
    // With no session the picker says so.
    click(cx, "status-line-model");
    chat.update(|s| s.session_id = None);
    settle(cx);
    assert_eq!(
        view.read_with(cx, |v, _| v.models().clone()),
        picker::no_session()
    );
}

// ------------------------------------------------------------ Compact (U09h)

fn on_compact(view: &Entity<StatusLineView>, cx: &mut VisualTestContext) -> Rc<Cell<usize>> {
    let n = Rc::new(Cell::new(0));
    let m = n.clone();
    view.update(cx, |v, cx| {
        v.set_on_compact(move |_, _| m.set(m.get() + 1), cx)
    });
    settle(cx);
    n
}

fn turn(chat: &FixtureStatus, status: &str) {
    chat.event(json!({ "type": "turn_status", "status": status }));
}

fn compacting(view: &Entity<StatusLineView>, cx: &mut VisualTestContext) -> bool {
    view.read_with(cx, |v, _| v.compacting())
}

fn boundary(chat: &FixtureStatus, n: usize) {
    chat.update(|s| {
        s.system_entries.push(
            serde_json::from_value(json!({
                "uuid": format!("cb-{n}"),
                "afterMessageUuid": "m1",
                "kind": "compact_boundary",
                "label": "Compacted",
            }))
            .unwrap(),
        )
    });
}

#[gpui::test]
fn the_compact_button_shows_with_the_page_s_handler_before_clear() {
    // `{onCompact && <button …>}` (StatusLine.tsx:602).
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    let (view, cx) = open(&mut app, &chat, 1200.);
    assert!(!drawn(cx, "status-line-compact"));
    let n = on_compact(&view, cx);
    view.update(cx, |v, cx| v.set_on_clear(|_, _| {}, cx));
    settle(cx);
    assert!(drawn(cx, "status-line-compact"));
    assert!(drawn(cx, "status-line-compact-label"));
    let compact = cx.debug_bounds("status-line-compact").unwrap();
    let clear = cx.debug_bounds("status-line-clear").unwrap();
    assert!(compact.right() <= clear.left(), "{compact:?} {clear:?}");
    // A narrow row: the icon alone.
    cx.simulate_resize(size(px(600.), px(1000.)));
    settle(cx);
    assert!(drawn(cx, "status-line-compact"));
    assert!(!drawn(cx, "status-line-compact-label"));
    click(cx, "status-line-compact");
    assert_eq!(n.get(), 1);
    assert!(chat.posts().is_empty(), "the page sends it, not the line");
    // Zen hides it with the rest of the right cluster.
    view.update(cx, |v, cx| {
        v.set_host(
            StatusHost {
                focus: claudius_status::seams::Focus::Zen,
                ..StatusHost::default()
            },
            cx,
        )
    });
    settle(cx);
    assert!(!drawn(cx, "status-line-compact"));
}

#[gpui::test]
fn compact_is_disabled_until_ready_and_while_a_turn_runs() {
    // `disabled={!ready || pending === true}` (StatusLine.tsx:605).
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    chat.update(|s| s.ready = false);
    let (view, cx) = open(&mut app, &chat, 1200.);
    let n = on_compact(&view, cx);
    assert!(drawn(cx, "status-line-compact-disabled"));
    click(cx, "status-line-compact-disabled");
    view.update_in(cx, |v, window, cx| assert!(!v.compact(window, cx)));
    assert_eq!(n.get(), 0);
    chat.update(|s| s.ready = true);
    turn(&chat, "running");
    settle(cx);
    assert!(drawn(cx, "status-line-compact-disabled"));
    click(cx, "status-line-compact-disabled");
    view.update_in(cx, |v, window, cx| assert!(!v.compact(window, cx)));
    assert_eq!(n.get(), 0);
    turn(&chat, "idle");
    settle(cx);
    assert!(drawn(cx, "status-line-compact"));
}

/// The focus a middle-button press on `selector` leaves: GPUI focuses a
/// focusable element on any button's press and only a left press clicks,
/// so this names a pressable's own focus handle without running it.
fn press_focus(cx: &mut VisualTestContext, selector: &'static str) -> Option<FocusHandle> {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_mouse_down(b.center(), MouseButton::Middle, Modifiers::none());
    cx.simulate_mouse_up(b.center(), MouseButton::Middle, Modifiers::none());
    settle(cx);
    cx.update(|window, cx| window.focused(cx))
}

/// Shift-Tab (what gpui-kit's `Root` binds it to) from `from`.
fn back_tab_from(cx: &mut VisualTestContext, from: &FocusHandle) -> Option<FocusHandle> {
    cx.update(|window, cx| {
        window.focus(from, cx);
        window.focus_prev(cx);
    });
    settle(cx);
    cx.update(|window, cx| window.focused(cx))
}

#[gpui::test]
fn a_disabled_compact_leaves_the_tab_order_until_enabled() {
    // `<button disabled={!ready || pending === true}>` (StatusLine.tsx:625)
    // is no Tab stop (T07b2d6): Shift-Tab from Clear, right after it,
    // passes it by while a turn runs and stops on it again once idle.
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    let (view, cx) = open(&mut app, &chat, 1200.);
    let n = on_compact(&view, cx);
    view.update(cx, |v, cx| v.set_on_clear(|_, _| {}, cx));
    settle(cx);
    let compact = press_focus(cx, "status-line-compact").expect("Compact is focusable");
    let clear = press_focus(cx, "status-line-clear").expect("Clear is focusable");
    assert_ne!(compact, clear);
    assert_eq!(back_tab_from(cx, &clear), Some(compact.clone()));

    turn(&chat, "running");
    settle(cx);
    assert!(drawn(cx, "status-line-compact-disabled"));
    let before = back_tab_from(cx, &clear);
    assert!(
        before.is_some() && before != Some(compact.clone()),
        "Shift-Tab skips the disabled Compact"
    );
    cx.update(|window, cx| window.focus_next(cx));
    settle(cx);
    assert_eq!(
        cx.update(|window, cx| window.focused(cx)),
        Some(clear.clone()),
        "and Tab from before it lands on Clear"
    );
    // A focus it holds (here a press's) keeps its place: Tab goes on to
    // Clear, as from Chromium's starting point; Enter does nothing.
    assert_eq!(
        press_focus(cx, "status-line-compact-disabled"),
        Some(compact.clone())
    );
    cx.simulate_keystrokes("enter");
    settle(cx);
    assert_eq!(n.get(), 0);
    cx.update(|window, cx| window.focus_next(cx));
    settle(cx);
    assert_eq!(
        cx.update(|window, cx| window.focused(cx)),
        Some(clear.clone())
    );

    turn(&chat, "idle");
    settle(cx);
    assert!(drawn(cx, "status-line-compact"));
    assert_eq!(back_tab_from(cx, &clear), Some(compact));
}

#[gpui::test]
fn compacting_latches_until_a_boundary_lands() {
    // `startCompaction` (ChatSurface.tsx:2150) and its completion effect.
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    boundary(&chat, 0);
    let (view, cx) = open(&mut app, &chat, 1200.);
    let n = on_compact(&view, cx);
    click(cx, "status-line-compact");
    assert_eq!(n.get(), 1);
    assert!(compacting(&view, cx));
    // Latched: another press sends nothing.
    view.update_in(cx, |v, window, cx| assert!(!v.compact(window, cx)));
    assert_eq!(n.get(), 1);
    // The old boundary doesn't count; a new one finishes it.
    chat.update(|s| s.model = json!("opus"));
    settle(cx);
    assert!(compacting(&view, cx));
    boundary(&chat, 1);
    settle(cx);
    assert!(!compacting(&view, cx));
    click(cx, "status-line-compact");
    assert_eq!(n.get(), 2);
}

#[gpui::test]
fn compacting_ends_with_a_turn_that_ran_or_after_two_minutes() {
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    let (view, cx) = open(&mut app, &chat, 1200.);
    let n = on_compact(&view, cx);
    click(cx, "status-line-compact");
    assert!(compacting(&view, cx));
    // The turn runs and ends with no boundary (an error, a no-op).
    turn(&chat, "running");
    settle(cx);
    assert!(compacting(&view, cx));
    turn(&chat, "idle");
    settle(cx);
    assert!(!compacting(&view, cx));

    // A turn that started and ended between two reads (the line reads
    // the latest snapshot): `lastTurnCompletedAt` moved.
    click(cx, "status-line-compact");
    assert!(compacting(&view, cx));
    chat.update(|s| s.last_turn_completed_at = Some(T0 + 5_000.));
    settle(cx);
    assert!(!compacting(&view, cx));
    assert_eq!(n.get(), 2);

    // No turn ever: the safety net lets go at 120 s.
    click(cx, "status-line-compact");
    assert_eq!(n.get(), 3);
    cx.executor().advance_clock(Duration::from_millis(119_000));
    settle(cx);
    assert!(compacting(&view, cx));
    cx.executor().advance_clock(Duration::from_millis(1_000));
    settle(cx);
    assert!(!compacting(&view, cx));
    // A finished compaction's timer doesn't end the next one early.
    click(cx, "status-line-compact");
    turn(&chat, "running");
    settle(cx);
    turn(&chat, "idle");
    settle(cx);
    click(cx, "status-line-compact");
    assert_eq!(n.get(), 5);
    cx.executor().advance_clock(Duration::from_millis(60_000));
    settle(cx);
    assert!(compacting(&view, cx));
}

// -------------------------------------------- the post-compact settle (U09n)

fn settling(view: &Entity<StatusLineView>, cx: &mut VisualTestContext) -> bool {
    view.read_with(cx, |v, _| v.settling())
}

fn context(view: &Entity<StatusLineView>, cx: &mut VisualTestContext) -> Option<f64> {
    view.read_with(cx, |v, _| v.context_percent())
}

#[gpui::test]
fn a_finished_compaction_settles_until_a_fresh_reading() {
    // The completion effect's tail (ChatSurface.tsx:2171): the reading it
    // finished on is the baseline; the watcher re-polls 1.5 s in
    // (`setCtxRefreshSignal`), and the settle ends when that lands.
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    chat.reply(&picker::context_url("s1"), 200, json!({ "percentage": 91 }));
    let (view, cx) = open(&mut app, &chat, 1200.);
    cx.executor()
        .advance_clock(Duration::from_millis(picker::CONTEXT_FIRST_POLL_MS));
    settle(cx);
    assert_eq!(context(&view, cx), Some(91.));
    on_compact(&view, cx);
    click(cx, "status-line-compact");
    assert!(compacting(&view, cx) && !settling(&view, cx));
    // The same percent again still counts: each poll is a new reading.
    boundary(&chat, 1);
    settle(cx);
    assert!(!compacting(&view, cx));
    assert!(settling(&view, cx));
    cx.executor().advance_clock(Duration::from_millis(1_400));
    settle(cx);
    assert!(settling(&view, cx));
    cx.executor().advance_clock(Duration::from_millis(100));
    settle(cx);
    assert!(!settling(&view, cx));
    assert_eq!(context(&view, cx), Some(91.));
}

#[gpui::test]
fn the_settle_lets_go_after_4_s_without_a_reading_and_the_safety_net_never_settles() {
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    chat.reply(&picker::context_url("s1"), 200, json!({ "percentage": 91 }));
    let (view, cx) = open(&mut app, &chat, 1200.);
    cx.executor()
        .advance_clock(Duration::from_millis(picker::CONTEXT_FIRST_POLL_MS));
    settle(cx);
    on_compact(&view, cx);
    click(cx, "status-line-compact");
    // The re-poll fails: the old reading stays, so the cap ends it.
    chat.reply(&picker::context_url("s1"), 500, json!({}));
    boundary(&chat, 1);
    settle(cx);
    assert!(settling(&view, cx));
    cx.executor().advance_clock(Duration::from_millis(3_999));
    settle(cx);
    assert!(settling(&view, cx));
    cx.executor().advance_clock(Duration::from_millis(1));
    settle(cx);
    assert!(!settling(&view, cx));
    assert_eq!(compact::SETTLE_CAP_MS, 4_000);
    // `setTimeout(() => setCompacting(false), 120_000)` only drops the
    // latch (:2181): no settle, no re-poll.
    click(cx, "status-line-compact");
    assert!(compacting(&view, cx));
    cx.executor().advance_clock(Duration::from_millis(120_000));
    settle(cx);
    assert!(!compacting(&view, cx));
    assert!(!settling(&view, cx));
}

#[gpui::test]
fn a_session_switch_ends_the_settle() {
    // `ctxSummary` reads null for the new session (`stored.sid ===
    // sessionId`), which isn't the baseline.
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    chat.reply(&picker::context_url("s1"), 200, json!({ "percentage": 91 }));
    let (view, cx) = open(&mut app, &chat, 1200.);
    cx.executor()
        .advance_clock(Duration::from_millis(picker::CONTEXT_FIRST_POLL_MS));
    settle(cx);
    on_compact(&view, cx);
    click(cx, "status-line-compact");
    boundary(&chat, 1);
    settle(cx);
    assert!(settling(&view, cx));
    chat.update(|s| s.session_id = Some("s2".into()));
    settle(cx);
    assert!(!settling(&view, cx));
    assert_eq!(context(&view, cx), None);
}

#[test]
fn the_advisor_section_goes_once_it_is_turned_off() {
    let mut app = app();
    let chat = chat_on("claude-sonnet-5-5", json!([]));
    let (_view, cx) = open(&mut app, &chat, 1200.);
    click(cx, "status-line-model");
    settle(cx);
    assert!(drawn(cx, "model-picker-advisor-section"));
    chat.update(|s| s.advisor_available = Some(false));
    settle(cx);
    assert!(!drawn(cx, "model-picker-advisor-section"));
}
