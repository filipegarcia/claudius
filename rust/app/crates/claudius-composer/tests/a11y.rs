//! The composer's accessibility (U22g), headless under gpui-kit's `Root`
//! (its Tab / Shift-Tab, as the app's windows) with claudius-a11y's probe:
//! the frame's controls are named Buttons reached by Tab and pressed by
//! Enter or Space, a mouse press on one leaves the focus in the box, the
//! queue strip's rows, the suggestion chips, the footer's hints and
//! notices, the pickers as ListBoxes of options with their selection,
//! position and set size, the sudo card as a modal Dialog, and the live
//! regions ("Message queued.", toast). The names are the TS
//! markup's (PromptInput.tsx, QueueIndicator.tsx, the pickers). macOS (the
//! CoreText text system).
//!
//! The probe sees each element's own node, not the tree (U22c): what
//! VoiceOver says, and which node it reports as focused, are U22b's.

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Duration;

use claudius_a11y::probe::{self, Snapshot};
use claudius_a11y::{Live, Role};
use claudius_chat::fixture::FixtureTranscripts;
use claudius_composer::fixture::FixtureComposer;
use claudius_composer::model::Menu;
use claudius_composer::view::{
    ATTACH_TITLE, INTERRUPT_TITLE, QUEUE_LIVE_ID, QUEUE_TITLE, SEND_ALL_TITLE, SEND_TITLE,
    SUDO_LABEL,
};
use claudius_composer::{ComposerTarget, ComposerView, SessionCall, rules};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Entity, FocusHandle, Focusable as _, KeyDownEvent, KeyUpEvent, Keystroke,
    Modifiers, MouseButton, TestAppContext, TestDispatcher, VisualTestContext, WindowOptions, px,
    size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

const S1: &str = "a11y-s1";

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

fn fixture() -> Arc<FixtureComposer> {
    FixtureComposer::new(Arc::new(FixtureTranscripts::new()), None)
}

/// The composer under gpui-kit's `Root`, bound to `S1`, its box focused.
fn open(
    app: &mut TestAppContext,
    target: Arc<dyn ComposerTarget>,
) -> (Entity<ComposerView>, VisualTestContext) {
    probe::enable();
    let (handle, view) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| ComposerView::new(target, ThemeName::Dark, window, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(900.), px(700.)));
    view.update_in(&mut cx, |v, window, cx| v.set_session(Some(S1), window, cx));
    settle(&mut cx);
    assert!(in_box(&view, &mut cx), "the box takes the focus");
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

fn keys(cx: &mut VisualTestContext, k: &str) {
    cx.simulate_keystrokes(k);
    settle(cx);
}

/// A key's press and release (GPUI clicks a focused control on the
/// release).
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

fn typed(cx: &mut VisualTestContext, text: &str) {
    cx.simulate_input(text);
    settle(cx);
}

fn send(cx: &mut VisualTestContext, text: &str) {
    typed(cx, text);
    keys(cx, "enter");
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

/// A mouse press on each drawn control leaves the focus where it was
/// (the release is elsewhere, so nothing is clicked). The controls' ids.
fn presses_keep_the_focus(cx: &mut VisualTestContext) -> Vec<String> {
    let controls: Vec<(String, gpui::Point<gpui::Pixels>)> = cx.update(|window, _| {
        probe::all(window)
            .into_iter()
            .filter(|s| s.focusable())
            .filter_map(|s| {
                // With the queued row it is in.
                let row = s.path.len().saturating_sub(2);
                let from = match s.path.get(row) {
                    Some(p) if p.starts_with("queue-item-") => row,
                    _ => s.path.len() - 1,
                };
                Some((s.path[from..].join("/"), s.bounds?.center()))
            })
            .collect()
    });
    let before = cx.update(|window, cx| window.focused(cx));
    assert!(before.is_some(), "something has the focus");
    let mut ids = Vec::new();
    for (id, at) in controls {
        cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
        settle(cx);
        let now = cx.update(|window, cx| window.focused(cx));
        assert!(now == before, "{id}: a press moved the focus");
        cx.simulate_mouse_up(
            gpui::point(px(1.), px(1.)),
            MouseButton::Left,
            Modifiers::default(),
        );
        settle(cx);
        ids.push(id);
    }
    ids.sort();
    ids.dedup();
    ids
}

/// The drawn node with the element id `id`; `<id>-<n>` for the one in the
/// n-th queued row, whose ids are its message's.
fn node(cx: &mut VisualTestContext, id: &str) -> Snapshot {
    let in_row = id
        .rsplit_once('-')
        .filter(|(name, _)| name.starts_with("queue-"))
        .and_then(|(name, n)| Some((name, n.parse::<usize>().ok()?)));
    let found = cx.update(|window, _| match in_row {
        Some((name, n)) => {
            let mut rows = probe::find_all(window, name);
            rows.sort_by_key(|s| s.bounds.map(|b| b.top()));
            rows.into_iter().nth(n)
        }
        None => probe::find(window, id),
    });
    found.unwrap_or_else(|| panic!("{id} is probed"))
}

fn gone(cx: &mut VisualTestContext, id: &str) -> bool {
    cx.update(|window, _| probe::find(window, id)).is_none()
}

/// A control Tab reaches and Enter / Space / VoiceOver press.
#[track_caller]
fn is_button(n: &Snapshot, name: &str) {
    assert_eq!(n.role(), Some(Role::Button), "{name}");
    assert_eq!(n.name(), Some(name));
    assert!(n.in_tree(), "{name}: in the tree");
    assert!(n.focusable(), "{name}: focusable");
    assert!(n.clickable(), "{name}: clickable");
    assert!(!n.disabled(), "{name}: enabled");
}

/// A `disabled` button: named, in the tree, but no focus and no press.
#[track_caller]
fn is_disabled_button(n: &Snapshot, name: &str) {
    assert_eq!(n.role(), Some(Role::Button), "{name}");
    assert_eq!(n.name(), Some(name));
    assert!(n.disabled(), "{name}: disabled");
    assert!(!n.focusable(), "{name}: no focus");
    assert!(!n.clickable(), "{name}: no press");
}

fn in_box(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| view.read(cx).focus_handle(cx).is_focused(window))
}

fn editor_text(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| view.read(cx).editor().read(cx).value().to_string())
}

fn queued(fx: &FixtureComposer) -> Vec<String> {
    let mut out = Vec::new();
    fx.read(S1, &mut |s| {
        out = s
            .queue
            .iter()
            .map(|q| q["text"].as_str().unwrap_or("").to_owned())
            .collect();
    });
    out
}

fn sends(fx: &FixtureComposer) -> Vec<String> {
    fx.calls()
        .into_iter()
        .filter_map(|(_, c)| match c {
            SessionCall::Send { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

fn pending(fx: &FixtureComposer) -> bool {
    let mut p = false;
    fx.read(S1, &mut |s| p = s.pending);
    p
}

// ------------------------------------------------------------ the frame

#[test]
fn the_frames_controls_are_named_buttons() {
    let mut app = app();
    let fx = fixture();
    let (_view, mut cx) = open(&mut app, fx.clone());
    let cx = &mut cx;
    // The paperclip: an icon button named by its `title`
    // (PromptInput.tsx:2095-2097).
    is_button(&node(cx, "composer-attach"), ATTACH_TITLE);
    assert!(ATTACH_TITLE.starts_with("Attach file \u{2014} images embed inline"));
    // Send with an empty box is `disabled` (PromptInput.tsx:2315).
    is_disabled_button(&node(cx, "composer-send"), SEND_TITLE);
    assert_eq!(SEND_TITLE, "Send");
    assert!(gone(cx, "composer-interrupt"));
    assert!(gone(cx, "composer-queue"));
    typed(cx, "hi");
    is_button(&node(cx, "composer-send"), "Send");
    // A turn running: Stop, and Queue (`disabled` while the box is empty).
    keys(cx, "enter");
    assert!(pending(&fx));
    assert!(gone(cx, "composer-send"));
    is_button(&node(cx, "composer-interrupt"), INTERRUPT_TITLE);
    assert_eq!(INTERRUPT_TITLE, "Interrupt");
    let queue = node(cx, "composer-queue");
    is_disabled_button(&queue, "Queue");
    assert_eq!(queue.description(), Some(QUEUE_TITLE));
    assert_eq!(QUEUE_TITLE, "Queue \u{2014} sends after current response");
    typed(cx, "next");
    let queue = node(cx, "composer-queue");
    is_button(&queue, "Queue");
    assert_eq!(queue.description(), Some(QUEUE_TITLE));
}

#[test]
fn tab_reaches_send_and_enter_presses_it() {
    let mut app = app();
    let fx = fixture();
    let (view, mut cx) = open(&mut app, fx.clone());
    let cx = &mut cx;
    typed(cx, "by keyboard");
    // Tab leaves the box (PromptInput lets the browser move the focus) for
    // the next control: Send.
    keys(cx, "tab");
    assert!(!in_box(&view, cx));
    assert_eq!(editor_text(&view, cx), "by keyboard", "no tab typed");
    press(cx, "enter");
    assert_eq!(sends(&fx), ["by keyboard"]);
    // A send gives the focus back to the box (U07f).
    assert!(in_box(&view, cx));
    // Shift-Tab from the box is the paperclip; Tab comes back.
    fx.finish(S1);
    settle(cx);
    typed(cx, "x");
    keys(cx, "shift-tab");
    assert!(!in_box(&view, cx));
    keys(cx, "tab");
    assert!(in_box(&view, cx));
    // Space presses too: Tab to Send, Space.
    keys(cx, "tab");
    press(cx, "space");
    assert_eq!(sends(&fx), ["by keyboard", "x"]);
}

#[test]
fn tab_skips_a_disabled_send() {
    let mut app = app();
    let fx = fixture();
    let (view, mut cx) = open(&mut app, fx.clone());
    let cx = &mut cx;
    // An empty box: Send is disabled, so Tab from the box wraps to the
    // first control, the resize handle (U21c2l: `tabIndex={0}`, over the
    // frame, PromptInput.tsx:2028), then the paperclip, and one more Tab
    // is the box again.
    let on_handle = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| view.read(cx).resize_focus().is_focused(window))
    };
    keys(cx, "tab");
    assert!(!in_box(&view, cx));
    assert!(on_handle(cx), "the handle is the first stop");
    press(cx, "enter");
    assert_eq!(sends(&fx), Vec::<String>::new(), "nothing to press");
    keys(cx, "tab");
    assert!(!in_box(&view, cx) && !on_handle(cx), "the paperclip");
    press(cx, "enter");
    assert_eq!(sends(&fx), Vec::<String>::new(), "nothing to press");
    keys(cx, "tab");
    assert!(
        in_box(&view, cx),
        "the handle, attach, then the box: Send was skipped"
    );
}

#[test]
fn queue_and_stop_are_pressed_from_the_keyboard() {
    let mut app = app();
    let fx = fixture();
    let (view, mut cx) = open(&mut app, fx.clone());
    let cx = &mut cx;
    send(cx, "running");
    typed(cx, "later");
    // Tab: Queue. Space queues the draft.
    keys(cx, "tab");
    press(cx, "space");
    assert_eq!(queued(&fx), ["later"]);
    assert!(in_box(&view, cx), "a queued send focuses the box");
    // Queue is disabled again (an empty box), so Tab is Stop.
    keys(cx, "tab");
    press(cx, "enter");
    assert!(
        fx.calls()
            .iter()
            .any(|(_, c)| matches!(c, SessionCall::Interrupt)),
        "Stop was pressed"
    );
}

#[test]
fn a_mouse_press_on_a_control_leaves_the_focus_in_the_box() {
    let mut app = app();
    let fx = fixture();
    let (view, mut cx) = open(&mut app, fx.clone());
    let cx = &mut cx;
    send(cx, "running");
    send(cx, "alpha");
    send(cx, "beta");
    // The press alone, on every control drawn: the frame's, the strip's
    // and the footer's hint.
    typed(cx, "a draft");
    let calls = fx.calls().len();
    let ids = presses_keep_the_focus(cx);
    // 15 buttons and the resize handle (U21c2l: its press is
    // `preventDefault`ed too, PromptInput.tsx:858).
    assert_eq!(ids.len(), 16, "{ids:?}");
    assert!(ids.contains(&"composer-resize-handle".to_owned()));
    // On the handle, that press and its release elsewhere were a drag:
    // undo its pin.
    view.update_in(cx, |v, _, cx| v.reset_max_height(cx));
    settle(cx);
    assert_eq!(queued(&fx), ["alpha", "beta"]);
    assert_eq!(fx.calls().len(), calls, "nothing was clicked");
    assert_eq!(editor_text(&view, cx), "a draft");
    keys(cx, "cmd-a");
    keys(cx, "backspace");
    for (selector, after) in [
        ("queue-down-0", vec!["beta", "alpha"]),
        ("queue-up-1", vec!["alpha", "beta"]),
        ("queue-remove-0", vec!["beta"]),
    ] {
        click(cx, selector);
        assert_eq!(queued(&fx), after, "{selector}");
        assert!(in_box(&view, cx), "{selector}: the box keeps the focus");
    }
    // The keys still go to the box.
    typed(cx, "typed after the clicks");
    assert_eq!(editor_text(&view, cx), "typed after the clicks");
}

// -------------------------------------------------------- the queue strip

fn focused(cx: &mut VisualTestContext) -> Option<FocusHandle> {
    cx.update(|window, cx| window.focused(cx))
}

/// The focus a middle-button press on `selector` leaves: GPUI focuses a
/// focusable element on any button's press, only a left one clicks, and
/// the composer's controls keep the focus off a left press only.
fn press_focus(cx: &mut VisualTestContext, selector: &'static str) -> Option<FocusHandle> {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_mouse_down(b.center(), MouseButton::Middle, Modifiers::none());
    cx.simulate_mouse_up(b.center(), MouseButton::Middle, Modifiers::none());
    settle(cx);
    focused(cx)
}

/// Shift-Tab (what gpui-kit's `Root` binds it to) from `from`.
fn back_tab_from(cx: &mut VisualTestContext, from: &FocusHandle) -> Option<FocusHandle> {
    cx.update(|window, cx| {
        window.focus(from, cx);
        window.focus_prev(cx);
    });
    settle(cx);
    focused(cx)
}

/// Down on the last row is `disabled` (QueueIndicator.tsx:114): out of the
/// Tab order, and a stop again once a row is queued after it (T07b2d6a).
/// When the row after the focused Down goes (here Remove's click, which
/// leaves the focus where it was), that Down goes disabled under the
/// focus: Chromium blurs it and Tab goes on after it; natively it keeps
/// its place, so the Tab key still works and reaches the row's Send now.
#[test]
fn a_disabled_down_leaves_the_tab_order_and_keeps_its_place() {
    let mut app = app();
    let fx = fixture();
    let (view, mut cx) = open(&mut app, fx.clone());
    let cx = &mut cx;
    send(cx, "running");
    send(cx, "alpha");
    send(cx, "beta");
    send(cx, "gamma");
    assert_eq!(queued(&fx), ["alpha", "beta", "gamma"]);
    let down = press_focus(cx, "queue-down-1").expect("Down is focusable");
    let now = press_focus(cx, "queue-send-now-1").expect("Send now is focusable");
    assert_ne!(down, now);
    assert_eq!(back_tab_from(cx, &now), Some(down.clone()));

    cx.update(|window, cx| window.focus(&down, cx));
    settle(cx);
    click(cx, "queue-remove-2");
    assert_eq!(queued(&fx), ["alpha", "beta"]);
    is_disabled_button(&node(cx, "queue-down-1"), "Down");
    assert_eq!(focused(cx), Some(down.clone()), "its place kept");
    press(cx, "enter");
    assert_eq!(queued(&fx), ["alpha", "beta"], "nothing to press");
    keys(cx, "tab");
    assert_eq!(focused(cx), Some(now.clone()), "Tab goes on after it");
    let before = back_tab_from(cx, &now);
    assert!(
        before.is_some() && before != Some(down.clone()),
        "Shift-Tab passes it by"
    );

    // A row after it again: a stop, with the handle it had.
    cx.update(|window, cx| {
        let f = view.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    send(cx, "delta");
    assert_eq!(queued(&fx), ["alpha", "beta", "delta"]);
    is_button(&node(cx, "queue-down-1"), "Down");
    assert_eq!(back_tab_from(cx, &now), Some(down));
}

#[test]
fn the_queue_rows_are_named_buttons_with_their_titles() {
    let mut app = app();
    let fx = fixture();
    let (_view, mut cx) = open(&mut app, fx.clone());
    let cx = &mut cx;
    send(cx, "running");
    send(cx, "alpha");
    send(cx, "beta");
    assert_eq!(queued(&fx), ["alpha", "beta"]);
    // "Send all now" (QueueIndicator.tsx:74-82).
    let all = node(cx, "queue-send-all-now");
    is_button(&all, "Send all now");
    assert_eq!(all.description(), Some(SEND_ALL_TITLE));
    assert_eq!(
        SEND_ALL_TITLE,
        "Send all queued messages now (Ctrl+Enter) \u{2014} running tools move to the background"
    );
    for (i, text) in ["alpha", "beta"].into_iter().enumerate() {
        // The message itself is a button (QueueIndicator.tsx:93-100).
        let row = node(cx, &format!("queue-text-{i}"));
        is_button(&row, text);
        assert_eq!(
            row.description(),
            Some("Edit (move text back into the prompt)")
        );
        for (id, name, title) in [
            (
                "queue-now",
                "Send now",
                "Send now \u{2014} skip the queue and run as the very next turn",
            ),
            (
                "queue-edit",
                "Edit",
                "Edit \u{2014} pull the text back into the composer",
            ),
            ("queue-remove", "Remove", "Remove from the queue"),
        ] {
            let n = node(cx, &format!("{id}-{i}"));
            is_button(&n, name);
            assert_eq!(n.description(), Some(title), "{id}-{i}");
        }
    }
    // Up on the first row and Down on the last are `disabled`
    // (QueueIndicator.tsx:105, :114).
    let up0 = node(cx, "queue-up-0");
    is_disabled_button(&up0, "Up");
    assert_eq!(up0.description(), Some("Move up in the queue"));
    let down0 = node(cx, "queue-down-0");
    is_button(&down0, "Down");
    assert_eq!(down0.description(), Some("Move down in the queue"));
    is_button(&node(cx, "queue-up-1"), "Up");
    is_disabled_button(&node(cx, "queue-down-1"), "Down");
    // The titles are the constants the view uses.
    assert_eq!(
        rules::QUEUE_TEXT_TITLE,
        "Edit (move text back into the prompt)"
    );
    assert_eq!(rules::QUEUE_UP_TITLE, "Move up in the queue");
    assert_eq!(rules::QUEUE_DOWN_TITLE, "Move down in the queue");
}

#[test]
fn shift_tab_walks_back_into_the_queue_and_the_keys_press_its_buttons() {
    let mut app = app();
    let fx = fixture();
    let (view, mut cx) = open(&mut app, fx.clone());
    let cx = &mut cx;
    send(cx, "running");
    send(cx, "alpha");
    send(cx, "beta");
    // From the box, backwards: the paperclip, the resize handle (U21c2l),
    // the last row's Remove, its Edit. Enter lifts the message into the
    // box and focuses it.
    keys(cx, "shift-tab");
    keys(cx, "shift-tab");
    keys(cx, "shift-tab");
    keys(cx, "shift-tab");
    assert!(!in_box(&view, cx));
    press(cx, "enter");
    assert_eq!(queued(&fx), ["alpha"]);
    assert_eq!(editor_text(&view, cx), "beta");
    assert!(in_box(&view, cx), "a lift focuses the box");
    // The paperclip, the handle, then the remaining row's Remove: Space
    // removes it.
    keys(cx, "shift-tab");
    keys(cx, "shift-tab");
    keys(cx, "shift-tab");
    press(cx, "space");
    assert_eq!(queued(&fx), Vec::<String>::new());
    assert_eq!(editor_text(&view, cx), "beta", "the draft is untouched");
    // The pressed button went with its row, and the focus with it (the
    // DOM's goes to `<body>`).
    assert!(!in_box(&view, cx));
}

// ------------------------------------------------- suggestions and footer

#[test]
fn a_suggestion_chip_is_a_button_named_by_its_text() {
    let mut app = app();
    let fx = fixture();
    let (_view, mut cx) = open(&mut app, fx.clone());
    let cx = &mut cx;
    send(cx, "hi");
    fx.finish(S1);
    settle(cx);
    let chip = node(cx, "suggestion-0");
    is_button(&chip, "What does Ctrl+Enter do?");
    assert!(presses_keep_the_focus(cx).contains(&"suggestion-0".to_owned()));
}

#[test]
fn the_keyword_hints_are_buttons_and_the_send_now_hint_too() {
    let mut app = app();
    let fx = fixture();
    let (view, mut cx) = open(&mut app, fx.clone());
    let cx = &mut cx;
    typed(cx, "run a workflow");
    // PromptInput.tsx:2413-2423.
    let hint = node(cx, "composer-hint");
    is_button(
        &hint,
        "Dynamic workflow requested for this turn \u{b7} ignore",
    );
    assert_eq!(hint.description(), Some("Dismiss this hint"));
    assert!(presses_keep_the_focus(cx).contains(&"composer-hint".to_owned()));
    // By keyboard: the hint is the last control, so Tab from the box goes
    // Send, then the hint.
    keys(cx, "tab");
    keys(cx, "tab");
    press(cx, "enter");
    // :2424-2440.
    let hint = node(cx, "composer-hint");
    is_button(
        &hint,
        "Workflow keyword ignored for this prompt \u{b7} undo",
    );
    assert_eq!(hint.description(), Some("Restore this hint"));
    press(cx, "space");
    assert_eq!(
        node(cx, "composer-hint").name(),
        Some("Dynamic workflow requested for this turn \u{b7} ignore")
    );
    assert_eq!(editor_text(&view, cx), "run a workflow");
    // The footer's "send now" link while a turn runs with a queue
    // (PromptInput.tsx:2453-2466).
    cx.update(|window, cx| {
        let f = view.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    keys(cx, "cmd-a");
    keys(cx, "backspace");
    send(cx, "running");
    send(cx, "queued");
    let link = node(cx, "composer-send-now-hint");
    is_button(&link, "\u{b7} Ctrl+Enter to send now");
    assert_eq!(link.description(), Some(SEND_ALL_TITLE));
}

/// Rests the pointer on `selector`'s center past the tooltip delay.
fn hover(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_mouse_move(b.center(), None, Modifiers::default());
    settle(cx);
    cx.executor().advance_clock(Duration::from_millis(600));
    settle(cx);
}

/// Whether the tooltip saying `text` is drawn (`view::tip`'s selector).
fn tooltip_shown(cx: &mut VisualTestContext, text: &str) -> bool {
    let sel: &'static str = Box::leak(format!("tooltip: {text}").into_boxed_str());
    cx.debug_bounds(sel).is_some()
}

#[test]
fn the_send_now_hint_shows_its_title_on_hover() {
    // PromptInput.tsx:2457-2461: the hint's `title`, which names the key
    // (cc-parity-2.1.312-queue-send-now-hint.spec.ts:126,
    // `toHaveAttribute("title", /\(Ctrl\+Enter\)/)`).
    let mut app = app();
    let fx = fixture();
    let (_view, mut cx) = open(&mut app, fx.clone());
    let cx = &mut cx;
    send(cx, "running");
    send(cx, "queued");
    assert_eq!(
        SEND_ALL_TITLE,
        "Send all queued messages now (Ctrl+Enter) \u{2014} running tools move to the background"
    );
    assert!(!tooltip_shown(cx, SEND_ALL_TITLE), "no hover yet");
    hover(cx, "composer-queue-send-now-hint");
    assert!(tooltip_shown(cx, SEND_ALL_TITLE), "the hint's tooltip");
    // The paperclip's own tooltip takes its place.
    hover(cx, "composer-attach");
    assert!(!tooltip_shown(cx, SEND_ALL_TITLE));
    assert!(tooltip_shown(cx, ATTACH_TITLE));
}

#[test]
fn the_send_failed_notice_is_a_polite_status() {
    // `role="status"` (PromptInput.tsx:2375).
    let mut app = app();
    let fx = fixture();
    let target: Arc<dyn ComposerTarget> = fx.clone();
    probe::enable();
    let (view, cx) =
        app.add_window_view(|window, cx| ComposerView::new(target, ThemeName::Dark, window, cx));
    cx.simulate_resize(size(px(900.), px(700.)));
    settle(cx);
    assert!(gone(cx, "composer-send-failed-notice"));
    // No session bound: the send comes back to the box.
    view.update_in(cx, |v, window, cx| {
        v.inject("nowhere to go", window, cx);
        v.submit(window, cx);
    });
    settle(cx);
    let notice = node(cx, "composer-send-failed-notice");
    assert_eq!(notice.role(), Some(Role::Status));
    assert_eq!(notice.live(), Some(Live::Polite));
    assert_eq!(
        notice.value(),
        Some("Message not sent \u{2014} it's back in the box.")
    );
    assert!(!notice.focusable());
}

// ------------------------------------------------------------ the pickers

/// A picker row's node, with its place in the set.
#[track_caller]
fn is_option(n: &Snapshot, name: &str, selected: bool, position: usize, size: usize) {
    assert_eq!(n.role(), Some(Role::ListBoxOption), "{name}");
    assert_eq!(n.name(), Some(name));
    assert_eq!(n.selected(), Some(selected), "{name}: selected");
    assert_eq!(n.node().position_in_set(), Some(position), "{name}");
    assert_eq!(n.node().size_of_set(), Some(size), "{name}");
    // A screen reader's press picks it; it takes no focus (the editor
    // keeps it).
    assert!(n.clickable(), "{name}: a press picks");
    assert!(!n.focusable(), "{name}: no focus");
}

#[test]
fn the_slash_picker_is_a_listbox_whose_highlight_is_the_selected_option() {
    let mut app = app();
    let fx = fixture();
    let (view, mut cx) = open(&mut app, fx.clone());
    let cx = &mut cx;
    assert!(gone(cx, "composer-slash-picker"));
    typed(cx, "/");
    let list = node(cx, "composer-slash-picker");
    assert_eq!(list.role(), Some(Role::ListBox));
    assert_eq!(list.name(), Some(claudius_composer::slash::HEADER));
    assert!(!list.focusable());
    let Some(Menu::Slash(m)) = cx.update(|_, cx| view.read(cx).model().menu()) else {
        panic!("the slash picker")
    };
    let n = m.rows.len();
    assert_eq!(n, 16);
    for (i, row) in m.rows.iter().enumerate() {
        let opt = node(cx, &format!("slash-row-{i}"));
        is_option(&opt, &format!("/{}", row.suggestion.name), i == 0, i + 1, n);
        assert_eq!(opt.description(), Some(row.suggestion.description.as_str()));
    }
    assert_eq!(node(cx, "slash-row-0").name(), Some("/clear"));
    // The highlight moves: the selection follows, the focus stays.
    keys(cx, "down");
    assert_eq!(node(cx, "slash-row-0").selected(), Some(false));
    assert_eq!(node(cx, "slash-row-1").selected(), Some(true));
    assert!(in_box(&view, cx), "the editor keeps the focus");
    keys(cx, "up");
    assert_eq!(node(cx, "slash-row-0").selected(), Some(true));
    // Filtering renumbers the set.
    typed(cx, "dep");
    let Some(Menu::Slash(m)) = cx.update(|_, cx| view.read(cx).model().menu()) else {
        panic!("the slash picker")
    };
    let first = node(cx, "slash-row-0");
    is_option(&first, "/deploy", true, 1, m.rows.len());
    assert!(gone(cx, &format!("slash-row-{}", m.rows.len())));
    // Escape closes it: the list and its options leave the tree.
    keys(cx, "escape");
    assert!(gone(cx, "composer-slash-picker"));
    assert!(gone(cx, "slash-row-0"));
}

#[test]
fn the_at_picker_lists_options_and_a_failed_search_is_an_alert() {
    let mut app = app();
    let fx = fixture();
    let (view, mut cx) = open(&mut app, fx.clone());
    let cx = &mut cx;
    typed(cx, "@agent-");
    let list = node(cx, "composer-at-picker");
    assert_eq!(list.role(), Some(Role::ListBox));
    assert_eq!(list.name(), Some(claudius_composer::mention::HEADER));
    let Some(Menu::At(m)) = cx.update(|_, cx| view.read(cx).model().menu()) else {
        panic!("the @ picker")
    };
    assert_eq!(m.rows.len(), 4);
    for (i, item) in m.rows.iter().enumerate() {
        let opt = node(cx, &format!("at-row-{i}"));
        is_option(&opt, item.label(), i == m.hi, i + 1, 4);
        // An agent's aside (its model, else its description).
        assert_eq!(opt.description(), item.aside());
    }
    assert_eq!(node(cx, "at-row-0").name(), Some("code-reviewer"));
    assert!(
        m.rows.iter().any(|r| r.aside().is_some()),
        "the fixture's agents have asides"
    );
    assert!(gone(cx, "composer-at-search-error"));
    assert!(in_box(&view, cx));
    // `role="alert"` (AtMentionPicker.tsx:204).
    keys(cx, "escape");
    keys(cx, "cmd-a");
    keys(cx, "backspace");
    fx.fail_file_search(Some((
        403,
        "Search failed: permission denied \u{2014} can't read this folder (EACCES)",
    )));
    typed(cx, "@src");
    let alert = node(cx, "composer-at-search-error");
    assert_eq!(alert.role(), Some(Role::Alert));
    assert_eq!(alert.live(), Some(Live::Assertive));
    assert!(alert.value().unwrap().contains("EACCES"));
}

#[test]
fn the_emoji_picker_names_each_option_by_its_glyph_and_shortcode() {
    let mut app = app();
    let fx = fixture();
    let (view, mut cx) = open(&mut app, fx.clone());
    let cx = &mut cx;
    typed(cx, ":smi");
    let list = node(cx, "composer-emoji-picker");
    assert_eq!(list.role(), Some(Role::ListBox));
    assert_eq!(list.name(), Some(claudius_composer::emoji::HEADER));
    let Some(Menu::Emoji(m)) = cx.update(|_, cx| view.read(cx).model().menu()) else {
        panic!("the emoji picker")
    };
    assert!(m.rows.len() > 1);
    for (i, (name, glyph)) in m.rows.iter().enumerate() {
        let opt = node(cx, &format!("emoji-row-{i}"));
        is_option(
            &opt,
            &format!("{glyph} :{name}:"),
            i == m.hi,
            i + 1,
            m.rows.len(),
        );
    }
    assert!(in_box(&view, cx));
}

/// Rests the pointer on the middle of the probed element `id` past the
/// tooltip delay.
fn hover_node(cx: &mut VisualTestContext, id: &str) {
    let b = node(cx, id).bounds.expect("drawn");
    cx.simulate_mouse_move(b.center(), None, Modifiers::default());
    settle(cx);
    cx.executor().advance_clock(Duration::from_millis(600));
    settle(cx);
}

/// Takes the pointer off every control.
fn hover_nothing(cx: &mut VisualTestContext) {
    cx.simulate_mouse_move(gpui::point(px(1.), px(1.)), None, Modifiers::default());
    settle(cx);
    cx.executor().advance_clock(Duration::from_millis(600));
    settle(cx);
}

/// U21fx1: each queue strip button's `title` (QueueIndicator.tsx:78-147)
/// and the two keyword hints' (PromptInput.tsx:2418, :2436) is a hover
/// tooltip, not only the accessible description.
#[test]
fn the_queue_strip_s_buttons_and_the_keyword_hints_show_their_titles_on_hover() {
    let mut app = app();
    let fx = fixture();
    let (_view, mut cx) = open(&mut app, fx.clone());
    let cx = &mut cx;
    send(cx, "running");
    send(cx, "alpha");
    send(cx, "beta");
    assert_eq!(queued(&fx), ["alpha", "beta"]);
    let titles = [
        SEND_ALL_TITLE,
        rules::QUEUE_TEXT_TITLE,
        rules::QUEUE_UP_TITLE,
        rules::QUEUE_DOWN_TITLE,
        rules::QUEUE_SEND_NOW_TITLE,
        rules::QUEUE_EDIT_TITLE,
        rules::QUEUE_REMOVE_TITLE,
    ];
    // The TS strings.
    assert_eq!(
        titles,
        [
            "Send all queued messages now (Ctrl+Enter) \u{2014} running tools move to the background",
            "Edit (move text back into the prompt)",
            "Move up in the queue",
            "Move down in the queue",
            "Send now \u{2014} skip the queue and run as the very next turn",
            "Edit \u{2014} pull the text back into the composer",
            "Remove from the queue",
        ]
    );
    let shown = |cx: &mut VisualTestContext| -> Vec<&'static str> {
        titles
            .into_iter()
            .filter(|t| tooltip_shown(cx, t))
            .collect()
    };
    assert_eq!(shown(cx), Vec::<&str>::new(), "no hover yet");
    // Every button of both rows, the disabled Up and Down too (a disabled
    // `<button>` still shows its `title`).
    let mut cases = vec![("queue-send-all-now".to_owned(), SEND_ALL_TITLE)];
    for i in 0..2 {
        for (id, title) in [
            ("queue-text", rules::QUEUE_TEXT_TITLE),
            ("queue-up", rules::QUEUE_UP_TITLE),
            ("queue-down", rules::QUEUE_DOWN_TITLE),
            ("queue-now", rules::QUEUE_SEND_NOW_TITLE),
            ("queue-edit", rules::QUEUE_EDIT_TITLE),
            ("queue-remove", rules::QUEUE_REMOVE_TITLE),
        ] {
            cases.push((format!("{id}-{i}"), title));
        }
    }
    assert_eq!(cases.len(), 13);
    for (id, title) in cases {
        hover_node(cx, &id);
        assert_eq!(shown(cx), [title], "{id}");
        hover_nothing(cx);
        assert_eq!(shown(cx), Vec::<&str>::new(), "{id}: gone with the pointer");
    }
    assert!(node(cx, "queue-up-0").disabled() && node(cx, "queue-down-1").disabled());
    // A hover pressed nothing.
    assert_eq!(queued(&fx), ["alpha", "beta"]);
    // The keyword hints.
    assert_eq!(rules::HINT_DISMISS_TITLE, "Dismiss this hint");
    assert_eq!(rules::HINT_RESTORE_TITLE, "Restore this hint");
    typed(cx, "run a workflow");
    assert!(!tooltip_shown(cx, rules::HINT_DISMISS_TITLE));
    hover_node(cx, "composer-hint");
    assert!(tooltip_shown(cx, rules::HINT_DISMISS_TITLE));
    assert!(!tooltip_shown(cx, rules::HINT_RESTORE_TITLE));
    hover_nothing(cx);
    assert!(!tooltip_shown(cx, rules::HINT_DISMISS_TITLE));
    click(cx, "composer-keyword-hint-active");
    hover_nothing(cx);
    assert!(!tooltip_shown(cx, rules::HINT_RESTORE_TITLE));
    hover_node(cx, "composer-hint");
    assert!(tooltip_shown(cx, rules::HINT_RESTORE_TITLE));
    assert!(!tooltip_shown(cx, rules::HINT_DISMISS_TITLE));
}

/// U21fx1a: Queue (PromptInput.tsx:2294), Stop (:2308), Send (:2322), and the
/// SDK-queued row (QueueIndicator.tsx:158) show their TS `title`s on hover,
/// including when Send or Queue is disabled.
#[test]
fn queue_stop_send_and_sdk_queued_row_show_their_titles_on_hover() {
    let mut app = app();
    let fx = fixture();
    let (_view, mut cx) = open(&mut app, fx.clone());
    let cx = &mut cx;

    assert_eq!(SEND_TITLE, "Send");
    assert_eq!(INTERRUPT_TITLE, "Interrupt");
    assert_eq!(QUEUE_TITLE, "Queue \u{2014} sends after current response");
    assert_eq!(
        rules::SDK_QUEUED_TURNS_TITLE,
        "Already handed to the agent \u{2014} these run without further input and can't be edited or withdrawn from here."
    );

    // Idle with empty box: Send is disabled and still shows its tooltip.
    assert!(node(cx, "composer-send").disabled());
    assert!(!tooltip_shown(cx, SEND_TITLE));
    hover(cx, "composer-send");
    assert!(tooltip_shown(cx, SEND_TITLE));
    hover_nothing(cx);
    assert!(!tooltip_shown(cx, SEND_TITLE));

    // Idle with text: enabled Send shows its tooltip.
    typed(cx, "hello");
    assert!(!node(cx, "composer-send").disabled());
    hover(cx, "composer-send");
    assert!(tooltip_shown(cx, SEND_TITLE));
    hover_nothing(cx);
    assert!(!tooltip_shown(cx, SEND_TITLE));

    // Pending with empty box: Stop (Interrupt) and disabled Queue both show
    // their tooltips.
    keys(cx, "enter");
    assert!(pending(&fx));
    assert!(node(cx, "composer-queue").disabled());
    hover(cx, "composer-queue");
    assert!(tooltip_shown(cx, QUEUE_TITLE));
    assert!(!tooltip_shown(cx, INTERRUPT_TITLE));
    hover(cx, "composer-interrupt");
    assert!(tooltip_shown(cx, INTERRUPT_TITLE));
    assert!(!tooltip_shown(cx, QUEUE_TITLE));
    hover_nothing(cx);
    assert!(!tooltip_shown(cx, INTERRUPT_TITLE));

    // Pending with text: enabled Queue shows its tooltip.
    typed(cx, "follow up");
    assert!(!node(cx, "composer-queue").disabled());
    hover(cx, "composer-queue");
    assert!(tooltip_shown(cx, QUEUE_TITLE));
    hover_nothing(cx);
    assert!(!tooltip_shown(cx, QUEUE_TITLE));
    // Hovering did not interrupt or submit.
    assert!(pending(&fx));
    assert!(queued(&fx).is_empty());

    // SDK-queued row (QueueIndicator.tsx:158): shows its tooltip on hover.
    let mut s = claudius_chat::script::Script::new(S1, 2_000.0);
    s.user("running").running(true).event(json!({
        "type": "queue:updated",
        "queue": [],
        "sdkQueuedTurns": 2
    }));
    fx.transcripts().insert(S1, &s.lines());
    settle(cx);
    assert!(!tooltip_shown(cx, rules::SDK_QUEUED_TURNS_TITLE));
    hover(cx, "sdk-queued-turns");
    assert!(tooltip_shown(cx, rules::SDK_QUEUED_TURNS_TITLE));
    hover_nothing(cx);
    assert!(!tooltip_shown(cx, rules::SDK_QUEUED_TURNS_TITLE));
}

/// The box and the sudo field are named by their placeholders, as the
/// TS's label-less `<textarea>` and `<input>` are (PromptInput.tsx:2551):
/// read from the editors gpui-component draws (U22h5's probe; U22g could
/// not see them).
#[test]
fn the_box_and_the_sudo_field_are_named_by_their_placeholders() {
    let mut app = app();
    let fx = fixture();
    let (_view, mut cx) = open(&mut app, fx.clone());
    let cx = &mut cx;
    let fields = |cx: &mut VisualTestContext| {
        cx.update(|window, _| {
            probe::fields(window)
                .iter()
                .map(|f| (f.role(), f.name().unwrap_or_default().to_owned()))
                .collect::<Vec<_>>()
        })
    };
    let the_box = (
        Some(Role::MultilineTextInput),
        "Message Claudius \u{2014} / for commands, @ for files/agents, drop or paste images, ! for shell"
            .to_owned(),
    );
    assert_eq!(fields(cx), std::slice::from_ref(&the_box));
    send(cx, "!sudo whoami");
    let all = fields(cx);
    assert_eq!(all.len(), 2, "the box and the card's field: {all:?}");
    assert!(all.contains(&the_box));
    assert!(
        all.contains(&(Some(Role::PasswordInput), "Password".to_owned())),
        "{all:?}"
    );
}

// --------------------------------------------------------- the sudo card

#[test]
fn the_sudo_card_is_a_modal_dialog_with_named_buttons() {
    let mut app = app();
    let fx = fixture();
    let (view, mut cx) = open(&mut app, fx.clone());
    let cx = &mut cx;
    assert!(gone(cx, "composer-sudo-modal"));
    send(cx, "!sudo whoami");
    // PromptInput.tsx:2512-2514.
    let dialog = node(cx, "composer-sudo-modal");
    assert_eq!(dialog.role(), Some(Role::Dialog));
    assert_eq!(dialog.name(), Some(SUDO_LABEL));
    assert_eq!(SUDO_LABEL, "Enter sudo password");
    assert!(dialog.modal());
    assert!(dialog.in_tree());
    is_button(&node(cx, "composer-sudo-cancel"), "Cancel");
    is_button(&node(cx, "composer-sudo-run"), "Run");
    // The field has the focus (its mount); Tab is Cancel, then Run.
    let sudo = cx.update(|_, cx| view.read(cx).sudo_input().clone());
    assert!(cx.update(|window, cx| sudo.read(cx).focus_handle(cx).is_focused(window)));
    typed(cx, "hunter2");
    keys(cx, "tab");
    keys(cx, "tab");
    press(cx, "enter");
    let post = fx
        .requests()
        .into_iter()
        .find(|(m, _, _)| m == "POST")
        .expect("Run was pressed: the bash POST");
    assert_eq!(
        post.2.as_deref(),
        Some(r#"{"command":"sudo whoami","sudoPassword":"hunter2"}"#)
    );
    assert!(gone(cx, "composer-sudo-modal"));
}

#[test]
fn cancel_on_the_sudo_card_is_pressed_from_the_keyboard() {
    let mut app = app();
    let fx = fixture();
    let (_view, mut cx) = open(&mut app, fx.clone());
    let cx = &mut cx;
    send(cx, "!sudo whoami");
    typed(cx, "secret");
    keys(cx, "tab");
    press(cx, "space");
    assert!(gone(cx, "composer-sudo-modal"), "Cancel closes the card");
    assert!(fx.requests().iter().all(|(m, _, _)| m != "POST"));
}

#[test]
fn escape_cancels_the_sudo_card_from_field_and_buttons() {
    // PromptInput.tsx:2555-2557 (U22g4a): Escape in the sudo field or on a
    // button inside the card cancels and clears the password without sending.
    let mut app = app();
    let fx = fixture();
    let (view, mut cx) = open(&mut app, fx.clone());
    let cx = &mut cx;
    let sudo = cx.update(|_, cx| view.read(cx).sudo_input().clone());
    let reopen = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            let f = view.read(cx).focus_handle(cx);
            window.focus(&f, cx);
        });
        keys(cx, "enter");
        assert!(!gone(cx, "composer-sudo-modal"));
    };

    // 1. Escape in the sudo password field.
    send(cx, "!sudo whoami");
    assert!(cx.update(|window, cx| sudo.read(cx).focus_handle(cx).is_focused(window)));
    typed(cx, "secret");
    keys(cx, "escape");
    assert!(
        gone(cx, "composer-sudo-modal"),
        "Escape in field closes card"
    );
    assert_eq!(cx.update(|_, cx| sudo.read(cx).value().to_string()), "");
    assert_eq!(
        cx.update(|_, cx| view.read(cx).editor().read(cx).value().to_string()),
        "!sudo whoami"
    );
    assert!(fx.requests().iter().all(|(m, _, _)| m != "POST"));

    // 2. Escape when Cancel has focus.
    reopen(cx);
    typed(cx, "secret2");
    keys(cx, "tab");
    keys(cx, "escape");
    assert!(
        gone(cx, "composer-sudo-modal"),
        "Escape on Cancel closes card"
    );
    assert_eq!(cx.update(|_, cx| sudo.read(cx).value().to_string()), "");
    assert!(fx.requests().iter().all(|(m, _, _)| m != "POST"));

    // 3. Escape when Run has focus.
    reopen(cx);
    keys(cx, "tab");
    keys(cx, "tab");
    keys(cx, "escape");
    assert!(gone(cx, "composer-sudo-modal"), "Escape on Run closes card");
    assert!(fx.requests().iter().all(|(m, _, _)| m != "POST"));
}

#[test]
fn clicking_outside_the_sudo_card_cancels_it_and_inside_does_not() {
    // PromptInput.tsx:2517-2520 (U22g4a): click-outside cancels, clicking
    // inside the card does not.
    let mut app = app();
    let fx = fixture();
    let (view, mut cx) = open(&mut app, fx.clone());
    let cx = &mut cx;
    let sudo = cx.update(|_, cx| view.read(cx).sudo_input().clone());

    send(cx, "!sudo whoami");
    typed(cx, "secret");
    let modal = cx
        .debug_bounds("composer-sudo-modal")
        .expect("sudo backdrop is drawn");
    let card = cx
        .debug_bounds("composer-sudo-card")
        .expect("sudo card is drawn");

    // Click inside the card's body/padding: must NOT cancel.
    let inside = gpui::point(card.origin.x + px(8.), card.origin.y + px(8.));
    assert!(card.contains(&inside));
    cx.simulate_click(inside, Modifiers::default());
    settle(cx);
    assert!(
        !gone(cx, "composer-sudo-modal"),
        "clicking inside the card keeps it open"
    );
    assert_eq!(
        cx.update(|_, cx| sudo.read(cx).value().to_string()),
        "secret"
    );
    assert!(fx.requests().iter().all(|(m, _, _)| m != "POST"));

    // Click outside the card on the backdrop: cancels and clears the password.
    let outside = gpui::point(modal.origin.x + px(8.), modal.origin.y + px(8.));
    assert!(!card.contains(&outside));
    cx.simulate_click(outside, Modifiers::default());
    settle(cx);
    assert!(
        gone(cx, "composer-sudo-modal"),
        "clicking outside the card closes it"
    );
    assert_eq!(cx.update(|_, cx| sudo.read(cx).value().to_string()), "");
    assert_eq!(
        cx.update(|_, cx| view.read(cx).editor().read(cx).value().to_string()),
        "!sudo whoami"
    );
    assert!(fx.requests().iter().all(|(m, _, _)| m != "POST"));
}

// -------------------------------------------------------- the live regions

#[test]
fn message_queued_is_said_by_a_polite_live_region() {
    let mut app = app();
    let fx = fixture();
    let (_view, mut cx) = open(&mut app, fx.clone());
    let cx = &mut cx;
    // The region is there from the first frame, silent
    // (ChatSurface.tsx:2318).
    let live = node(cx, QUEUE_LIVE_ID);
    assert_eq!(QUEUE_LIVE_ID, "chat-live-announcer");
    assert_eq!(live.role(), Some(Role::Status));
    assert_eq!(live.live(), Some(Live::Polite));
    assert_eq!(live.value(), None);
    assert!(live.in_tree());
    assert!(!live.focusable());
    // `sr-only`: 1 px, nothing to see.
    let b = live.bounds.expect("drawn");
    assert_eq!((b.size.width, b.size.height), (px(1.), px(1.)));
    // An idle send says nothing.
    send(cx, "first");
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx);
    assert_eq!(node(cx, QUEUE_LIVE_ID).value(), None);
    // A send while the turn runs: emptied, said 100 ms later, emptied
    // again 5 s after that (ChatSurface.tsx:1924-1931).
    send(cx, "second");
    assert_eq!(queued(&fx), ["second"]);
    assert_eq!(node(cx, QUEUE_LIVE_ID).value(), None);
    cx.executor().advance_clock(Duration::from_millis(100));
    settle(cx);
    let live = node(cx, QUEUE_LIVE_ID);
    assert_eq!(live.value(), Some("Message queued."));
    assert_eq!(live.live(), Some(Live::Polite));
    cx.executor().advance_clock(Duration::from_millis(4900));
    settle(cx);
    assert_eq!(node(cx, QUEUE_LIVE_ID).value(), Some("Message queued."));
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx);
    assert_eq!(node(cx, QUEUE_LIVE_ID).value(), None);
}

#[test]
fn the_composer_toast_is_a_polite_status_live_region() {
    let mut app = app();
    let (view, mut cx) = open(&mut app, fixture());
    let cx = &mut cx;
    assert!(gone(cx, "composer-toast"));
    view.update(cx, |v, cx| v.show_toast("Copied to clipboard.", cx));
    settle(cx);
    let toast = node(cx, "composer-toast");
    assert_eq!(toast.role(), Some(Role::Status));
    assert_eq!(toast.live(), Some(Live::Polite));
    assert_eq!(toast.value(), Some("Copied to clipboard."));
    assert!(!toast.focusable());
}

/// `sdk-update-0.3.245-queued-turn-count.spec.ts`'s three cases, in one
/// stream: `SDK_QUEUE_ONLY` (:104-110) draws the strip with only the SDK
/// row, no header above it and no Remove / Send now / Edit button in it
/// (:141-172); `BOTH_QUEUES` (:113-125) keeps our row, its header and one
/// Remove above the singular SDK row (:174-192); `DRAINED` (:128-134)
/// takes the strip away (:194-201). The row's text is a plain div: the
/// count it is built from, and the label that count gives, are checked.
#[test]
fn the_strip_shows_sdk_queued_turns_beside_our_own_rows_until_both_drain() {
    let mut app = app();
    let fx = fixture();
    let (view, mut cx) = open(&mut app, fx.clone());
    let cx = &mut cx;
    let sdk_label = |view: &Entity<ComposerView>, cx: &mut VisualTestContext| {
        cx.update(|_, cx| rules::sdk_queued_turns_label(view.read(cx).session().sdk_queued_turns))
    };
    // The strip's Buttons, by name.
    let strip_buttons = |cx: &mut VisualTestContext| {
        let strip = cx
            .debug_bounds("queue-indicator")
            .expect("the strip is drawn");
        cx.update(|window, _| {
            probe::all(window)
                .into_iter()
                .filter(|s| s.role() == Some(Role::Button))
                .filter(|s| s.bounds.is_some_and(|b| strip.contains(&b.center())))
                .map(|s| s.name().unwrap_or_default().to_owned())
                .collect::<Vec<_>>()
        })
    };
    let at = 2_000.0;
    let mut s = claudius_chat::script::Script::new(S1, at);
    s.ready()
        .event(json!({
            "type": "sdk",
            "message": { "type": "system", "subtype": "init", "uuid": "sys-init-0", "model": "claude-sonnet-4-6" },
        }))
        .replay_done()
        .event(json!({
            "type": "queue:updated", "at": at, "sessionId": S1, "queue": [], "sdkQueuedTurns": 2,
        }));
    let history = s.take();
    s.event(json!({
        "type": "queue:updated", "at": at + 100.0, "sessionId": S1,
        "queue": [{ "uuid": "q-1", "text": "and then update the changelog", "createdAtMs": at }],
        "sdkQueuedTurns": 1,
    }))
    .event(json!({
        "type": "queue:updated", "at": at + 200.0, "sessionId": S1, "queue": [], "sdkQueuedTurns": 0,
    }));
    fx.transcripts().insert_streaming(S1, &history, s.lines());
    settle(cx);

    // SDK_QUEUE_ONLY.
    let strip = cx.debug_bounds("queue-indicator").expect("the strip");
    let sdk = cx.debug_bounds("sdk-queued-turns").expect("the SDK row");
    assert!(strip.contains(&sdk.center()), "{sdk:?} in {strip:?}");
    // No header: the SDK row is the strip's first child.
    assert_eq!(sdk.origin.y, strip.origin.y);
    assert!(cx.debug_bounds("queue-item-0").is_none());
    assert_eq!(
        sdk_label(&view, cx),
        "2 more turns sent \u{b7} runs automatically"
    );
    let names = strip_buttons(cx);
    for n in ["Remove", "Send now", "Edit"] {
        assert!(!names.iter().any(|b| b.contains(n)), "{n}: {names:?}");
    }

    // BOTH_QUEUES.
    assert!(fx.transcripts().advance(S1));
    settle(cx);
    assert_eq!(queued(&fx), ["and then update the changelog"]);
    let strip = cx.debug_bounds("queue-indicator").expect("the strip");
    let row = cx.debug_bounds("queue-item-0").expect("our row");
    let sdk = cx.debug_bounds("sdk-queued-turns").expect("the SDK row");
    // The header sits above our row, and the SDK row below it.
    assert!(row.origin.y > strip.origin.y, "{row:?} {strip:?}");
    assert!(
        sdk.origin.y >= row.origin.y + row.size.height,
        "{sdk:?} {row:?}"
    );
    assert!(strip.contains(&sdk.center()));
    let names = strip_buttons(cx);
    assert!(
        names.iter().any(|b| b == "and then update the changelog"),
        "{names:?}"
    );
    assert_eq!(
        names.iter().filter(|b| b.contains("Remove")).count(),
        1,
        "{names:?}"
    );
    assert_eq!(
        sdk_label(&view, cx),
        "1 more turn sent \u{b7} runs automatically"
    );

    // DRAINED.
    assert!(fx.transcripts().advance(S1));
    settle(cx);
    assert!(cx.debug_bounds("sdk-queued-turns").is_none());
    assert!(cx.debug_bounds("queue-indicator").is_none());
    assert!(
        cx.debug_bounds("composer-send").is_some(),
        "the composer is up"
    );
}

/// GF563: a queued row's buttons are its message's: when a row above goes,
/// the focus stays with the message, so Enter never acts on another one.
#[test]
fn a_rows_focus_follows_its_message() {
    let mut app = app();
    let fx = fixture();
    let (_view, mut cx) = open(&mut app, fx.clone());
    let cx = &mut cx;
    for text in ["running", "alpha", "beta", "gamma"] {
        send(cx, text);
    }
    let remove = press_focus(cx, "queue-remove-1").expect("Remove is focusable");
    click(cx, "queue-remove-0");
    assert_eq!(queued(&fx), ["beta", "gamma"]);
    assert_eq!(press_focus(cx, "queue-remove-0"), Some(remove.clone()));
    cx.update(|window, cx| window.focus(&remove, cx));
    settle(cx);
    press(cx, "enter");
    assert_eq!(queued(&fx), ["gamma"], "beta's own button");
    press(cx, "enter");
    assert_eq!(queued(&fx), ["gamma"], "its row is gone");
}

/// GF282: the bash chip, the slash picker's badge and the sudo card's command
/// have the web's `title`s.
#[test]
fn the_bash_chip_the_built_in_badge_and_the_sudo_command_explain_themselves() {
    let mut app = app();
    let fx = fixture();
    fx.set_sdk_commands(serde_json::json!([
        { "name": "zz-built", "description": "d", "builtin": true }
    ]));
    let (view, mut cx) = open(&mut app, fx.clone());
    let cx = &mut cx;
    // Queued rows push the box down: the picker opens above it.
    for text in ["running", "q1", "q2", "q3"] {
        send(cx, text);
    }
    typed(cx, "/zz-built");
    hover(cx, "composer-slash-builtin-badge");
    assert!(tooltip_shown(cx, "Built into Claude Code"));
    view.update_in(cx, |v, window, cx| v.inject("!ls", window, cx));
    settle(cx);
    hover(cx, "composer-bash-chip");
    assert!(tooltip_shown(
        cx,
        "Bash mode \u{2014} Enter runs locally, not as a prompt"
    ));
    view.update_in(cx, |v, window, cx| {
        v.inject("!sudo whoami", window, cx);
        v.submit(window, cx);
    });
    settle(cx);
    hover(cx, "composer-sudo-command");
    assert!(tooltip_shown(cx, "Command to run with sudo"));
}
