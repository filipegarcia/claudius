//! U43 parity tests (CC 2.1.327–2.1.347):
//! - Docked non-blocking auto-mode permission card above the composer
//! - Permission modal: autoModeUnchecked, safetyReason, managedRulesOnly,
//!   short-window scroll keeping Deny/reply visible, Esc after field typing vs
//!   deliberate Esc on newly appeared prompt
//! - Plan approval: "Accept & use auto mode" unless disableAutoMode, inline
//!   feedback field (hidden while editing, typing on footer button starts
//!   feedback, closing sends typed feedback, Accept warning)
//! - Question modal: Enter picks highlighted option, arrows leave Other,
//!   Escape in inline Other leaves field without wiping draft, typing on
//!   keyboard-focused option starts Other (never on digit or pointer-clicked
//!   row), Ctrl/Alt+digit ignored, backdrop drag does not close modal
//! - A11y: waiting-prompt screen-reader announcement on arrival and on return.

#![cfg(target_os = "macos")]

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use claudius_a11y::announce::SETTLE;
use claudius_gpui_theme::ThemeName;
use claudius_prompts::target::samples;
use claudius_prompts::{ChatPrompts, FixturePrompts, PromptTarget};
use gpui::{
    Context, Entity, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, Modifiers,
    MouseButton, ParentElement as _, Render, Styled as _, TestAppContext, TestDispatcher,
    VisualTestContext, Window, div, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::Focusable as _;
use serde_json::{Value, json};

struct Host {
    prompts: ChatPrompts,
    focus: FocusHandle,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .on_key_down(
                cx.listener(|this: &mut Host, e: &KeyDownEvent, window, cx| {
                    if this.prompts.key_down(e, window, cx) {
                        cx.stop_propagation();
                    }
                }),
            )
            .child(self.prompts.banner.clone())
            .child(div().flex_1().debug_selector(|| "transcript".into()))
            .child(self.prompts.inline.clone())
            .child(self.prompts.docked_permission.clone())
            .child(self.prompts.overlays.clone())
    }
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

fn open(
    app: &mut TestAppContext,
    fixture: Arc<FixturePrompts>,
) -> (Entity<Host>, &mut VisualTestContext) {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    let target: Arc<dyn PromptTarget> = fixture;
    let (host, cx) = app.add_window_view(|window, cx| {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Host {
            prompts: ChatPrompts::new(target, ThemeName::Dark, cx),
            focus,
        }
    });
    cx.simulate_resize(size(px(1280.), px(800.)));
    settle(cx);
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

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("no element {selector}"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

fn keys(cx: &mut VisualTestContext, seq: &str) {
    cx.simulate_keystrokes(seq);
    settle(cx);
}

fn posts(t: &FixturePrompts) -> Vec<(String, Value)> {
    t.posts()
        .into_iter()
        .map(|(url, body)| {
            let tail = url.rsplit('/').next().unwrap_or(&url).to_owned();
            (tail, serde_json::from_str(&body).unwrap_or(Value::Null))
        })
        .collect()
}

#[test]
fn non_blocking_permission_docks_above_composer_ignores_esc_and_does_not_block_elicitation() {
    let t = FixturePrompts::new("s1");
    let mut nb = samples::permission_edit("nb1");
    nb["nonBlocking"] = json!(true);
    nb["safetyReason"] = json!("Modifies config file");
    t.event(nb);
    t.event(samples::elicitation_form("e1"));

    let mut app = app();
    let (_, cx) = open(&mut app, t.clone());

    // Docked card renders without the modal; elicitation is NOT blocked by it.
    assert!(drawn(cx, "permission-nonblocking"));
    assert!(!drawn(cx, "permission-modal"));
    assert!(drawn(cx, "mcp-elicitation-modal"));
    assert!(drawn(cx, "permission-nonblocking-safety-reason"));
    // No command -> input disclosure is offered.
    assert!(drawn(cx, "permission-nonblocking-input-toggle"));

    // Escape cancels the elicitation modal, NOT the docked non-blocking card.
    keys(cx, "escape");
    assert_eq!(
        posts(&t),
        [(
            "elicitation".into(),
            json!({ "requestId": "e1", "decision": { "action": "cancel" } })
        )]
    );
    assert!(drawn(cx, "permission-nonblocking"));

    // Now that the modal is gone, clicking the docked input toggle expands it.
    click(cx, "permission-nonblocking-input-toggle");
    assert!(drawn(cx, "permission-nonblocking-input"));

    // Escape again with only the docked card up does nothing.
    t.clear_effects();
    keys(cx, "escape");
    assert!(posts(&t).is_empty());

    // Clicking "Allow once" resolves the docked card.
    click(cx, "permission-nonblocking-allow-once");
    assert_eq!(
        posts(&t),
        [(
            "permission".into(),
            json!({ "requestId": "nb1", "decision": { "kind": "allow_once" } })
        )]
    );
    assert!(!drawn(cx, "permission-nonblocking"));
}

#[test]
fn cc_2_1_353_the_docked_card_shows_claude_s_description_of_the_command() {
    let t = FixturePrompts::new("s1");
    let mut nb = samples::permission_bash("nb1");
    nb["nonBlocking"] = json!(true);
    nb["description"] = json!("Auto mode blocked a force push");
    t.event(nb);
    let mut app = app();
    let (_, cx) = open(&mut app, t.clone());

    assert!(drawn(cx, "permission-nonblocking"));
    let subtitle = cx
        .debug_bounds("permission-nonblocking-description")
        .expect("the subtitle");
    let claude = cx
        .debug_bounds("permission-nonblocking-claude-description")
        .expect("Claude's description");
    let command = cx
        .debug_bounds("permission-nonblocking-command")
        .expect("the command");
    // `mt-1 text-xs`: a 16 px line 4 px under the subtitle, 4 px over the
    // command's `<pre>`.
    assert_eq!(claude.top() - subtitle.bottom(), px(4.));
    assert_eq!(claude.size.height, px(16.));
    assert_eq!(command.top() - claude.bottom(), px(4.));
    assert_eq!(claude.left(), command.left());
}

#[test]
fn cc_2_1_353_a_description_repeating_the_subtitle_is_not_shown_twice() {
    let t = FixturePrompts::new("s1");
    let mut nb = samples::permission_bash("nb1");
    nb["nonBlocking"] = json!(true);
    nb["description"] = json!(" Push the branch ");
    t.event(nb);
    let mut app = app();
    let (_, cx) = open(&mut app, t.clone());
    assert!(drawn(cx, "permission-nonblocking-description"));
    assert!(!drawn(cx, "permission-nonblocking-claude-description"));
}

#[test]
fn permission_modal_shows_safety_reason_unchecked_managed_only_and_fits_short_windows() {
    let t = FixturePrompts::new("s1");
    let mut req = samples::permission_bash("p1");
    req["description"] = json!("Long description ".repeat(40));
    req["safetyReason"] = json!("Touches system directory");
    req["autoModeUnchecked"] = json!(true);
    req["managedRulesOnly"] = json!(true);
    req["defaultToNo"] = json!(true);
    t.event(req);

    let mut app = app();
    let (_, cx) = open(&mut app, t.clone());
    // Short window: card must fit inside viewport height and keep Deny/reply visible.
    cx.simulate_resize(size(px(1280.), px(360.)));
    settle(cx);

    assert!(drawn(cx, "permission-modal"));
    assert!(drawn(cx, "permission-scroll"));
    assert!(drawn(cx, "permission-auto-mode-unchecked"));
    assert!(drawn(cx, "permission-safety-reason"));
    // managedRulesOnly / autoModeUnchecked hide Always buttons & auto-mode tip.
    assert!(!drawn(cx, "permission-allow-session"));
    assert!(!drawn(cx, "permission-auto-mode-tip"));
    assert!(!drawn(cx, "permission-always-rule"));

    let card = cx.debug_bounds("permission-modal").unwrap();
    let deny = cx.debug_bounds("permission-deny-panel").unwrap();
    assert!(card.size.height <= px(360. - 32. + 0.5), "{card:?}");
    assert!(deny.bottom() <= px(360.), "deny panel visible: {deny:?}");
}

#[test]
fn escape_after_recent_field_typing_is_held_back_within_grace_window() {
    let t = FixturePrompts::new("s1");
    let mut app = app();
    let (host, cx) = open(&mut app, t.clone());

    // Simulate a host text field having focus when a key is pressed.
    cx.update(|_, cx| {
        let overlays = host.read(cx).prompts.overlays.clone();
        overlays.update(cx, |o, _| {
            o.set_field_probe(Rc::new(|_, _| Some("draft".to_owned())));
        });
    });
    keys(cx, "a");

    // Prompt arrives right after typing in the field.
    t.event(samples::permission_bash("p1"));
    settle(cx);
    assert!(drawn(cx, "permission-modal"));

    // Escape within 400ms of arming is ignored because the user was typing.
    keys(cx, "escape");
    assert!(posts(&t).is_empty());

    // Past 400ms grace window, Escape denies.
    cx.executor().advance_clock(Duration::from_millis(450));
    settle(cx);
    keys(cx, "escape");
    assert_eq!(posts(&t).len(), 1);
}

/// GF400: a card comes up when its session does, and the typing just before
/// counts whichever tab it was in.
#[test]
fn a_session_shown_again_holds_back_escape_like_a_new_card() {
    let t = FixturePrompts::new("s1");
    let mut app = app();
    let (host, cx) = open(&mut app, t.clone());
    let probe: claudius_prompts::view::FieldProbe = Rc::new(|_, _| Some("draft".to_owned()));
    let b = FixturePrompts::new("s2");
    b.event(samples::permission_bash("p2"));
    let a = cx.update(|_, cx| {
        let a = host.read(cx).prompts.clone();
        a.overlays
            .update(cx, |o, _| o.set_field_probe(probe.clone()));
        a
    });
    let shown = |prompts: &ChatPrompts, cx: &mut VisualTestContext| {
        let prompts = prompts.clone();
        cx.update(|_, cx| {
            let old = host.read(cx).prompts.clone();
            old.set_visible(false, cx);
            prompts.set_visible(true, cx);
            host.update(cx, |h, cx| {
                h.prompts = prompts;
                cx.notify();
            });
        });
        settle(cx);
    };
    let escape_waits = |t: &FixturePrompts, cx: &mut VisualTestContext| {
        assert!(drawn(cx, "permission-modal"));
        keys(cx, "escape");
        assert!(posts(t).is_empty());
        cx.executor().advance_clock(Duration::from_millis(450));
        keys(cx, "escape");
        assert_eq!(posts(t).len(), 1);
        t.clear_effects();
    };

    // A session shown for the first time.
    keys(cx, "a");
    let second = cx.update(|_, cx| {
        let p = ChatPrompts::new(b.clone(), ThemeName::Dark, cx);
        p.overlays.update(cx, |o, _| o.set_field_probe(probe));
        p
    });
    shown(&second, cx);
    escape_waits(&b, cx);

    // One whose card came while the other was shown.
    t.event(samples::permission_bash("p1"));
    settle(cx);
    cx.executor().advance_clock(Duration::from_secs(5));
    keys(cx, "b");
    shown(&a, cx);
    escape_waits(&t, cx);

    // Without typing, a quick Escape answers.
    b.event(samples::permission_bash("p3"));
    settle(cx);
    cx.executor().advance_clock(Duration::from_secs(5));
    shown(&second, cx);
    keys(cx, "escape");
    assert_eq!(posts(&b).len(), 1);
}

#[test]
fn plan_overlay_auto_mode_and_inline_feedback_behaviors() {
    let t = FixturePrompts::new("s1");
    t.event(samples::plan("t1"));
    let mut app = app();
    let (host, cx) = open(&mut app, t.clone());

    // Auto mode available -> "Accept & use auto mode" is shown.
    assert!(drawn(cx, "plan-overlay-accept-auto"));
    assert!(drawn(cx, "plan-feedback-row"));
    assert!(!drawn(cx, "plan-feedback-accept-hint"));

    // disableAutoMode hides "Accept & use auto mode".
    t.set_auto_mode_disabled(true);
    settle(cx);
    assert!(!drawn(cx, "plan-overlay-accept-auto"));
    t.set_auto_mode_disabled(false);
    settle(cx);
    assert!(drawn(cx, "plan-overlay-accept-auto"));

    // Feedback row hides while editing the plan.
    click(cx, "plan-overlay-edit");
    assert!(!drawn(cx, "plan-feedback-row"));
    click(cx, "plan-overlay-discard");
    assert!(drawn(cx, "plan-feedback-row"));

    // Typing in feedback shows the Accept warning and closing sends typed feedback.
    let fb = cx
        .read(|cx| {
            host.read(cx)
                .prompts
                .overlays
                .read(cx)
                .plan()
                .cloned()
                .unwrap()
                .read(cx)
                .feedback_input()
        })
        .expect("feedback input");
    cx.update(|window, cx| {
        let h = fb.focus_handle(cx);
        window.focus(&h, cx);
    });
    keys(cx, "k e e p");
    assert!(drawn(cx, "plan-feedback-accept-hint"));

    // Closing (X) sends the typed feedback instead of dropping it.
    click(cx, "plan-overlay-close");
    assert_eq!(
        posts(&t),
        [(
            "plan".into(),
            json!({ "requestId": "t1", "decision": { "kind": "reject", "message": "keep" } })
        )]
    );
    assert_eq!(
        cx.read(|cx| host
            .read(cx)
            .prompts
            .overlays
            .read(cx)
            .toast()
            .map(str::to_owned)),
        Some("Plan closed \u{2014} feedback sent, still in plan mode".into())
    );
}

#[test]
fn plan_accept_auto_mode_posts_mode_auto() {
    let t = FixturePrompts::new("s1");
    t.event(samples::plan("t1"));
    let mut app = app();
    let (host, cx) = open(&mut app, t.clone());

    click(cx, "plan-overlay-accept-auto");
    assert_eq!(
        posts(&t),
        [(
            "plan".into(),
            json!({ "requestId": "t1", "decision": { "kind": "accept", "mode": "auto" } })
        )]
    );
    assert_eq!(
        cx.read(|cx| host
            .read(cx)
            .prompts
            .overlays
            .read(cx)
            .toast()
            .map(str::to_owned)),
        Some("Plan accepted \u{2014} auto mode requested".into())
    );
}

#[test]
fn ask_modal_backdrop_drag_stays_open_and_keyboard_rules_work() {
    let t = FixturePrompts::new("s1");
    let mut app = app();
    let (host, cx) = open(&mut app, t.clone());

    let input = json!({
        "questions": [{
            "question": "Which DB?",
            "header": "DB",
            "options": [
                { "label": "Postgres", "description": "SQL" },
                { "label": "SQLite", "description": "Embedded" }
            ],
            "multiSelect": false
        }]
    });
    assert!(!cx.update(|_, cx| {
        let p = host.read(cx).prompts.clone();
        p.reopen_ask("t1", &input, cx)
    }));
    settle(cx);
    assert!(drawn(cx, "ask-backdrop"));

    // Ctrl+1 and Alt+1 are ignored (CC 2.1.331).
    keys(cx, "ctrl-1");
    keys(cx, "alt-1");
    let selected = cx.read(|cx| {
        host.read(cx)
            .prompts
            .overlays
            .read(cx)
            .resurrected()
            .unwrap()
            .read(cx)
            .form()
            .working()
            .selected_labels
    });
    assert!(selected.is_empty());

    // Drag from inside the modal out onto the backdrop does NOT close it (CC 2.1.330).
    let card_pt = cx.debug_bounds("ask-option-0").unwrap().center();
    let edge_pt = gpui::point(px(4.), px(4.));
    cx.simulate_mouse_down(card_pt, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(edge_pt, Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(edge_pt, MouseButton::Left, Modifiers::none());
    settle(cx);
    assert!(drawn(cx, "ask-backdrop"));

    // ArrowDown to SQLite, then Enter picks SQLite and submits (CC 2.1.330).
    keys(cx, "down");
    keys(cx, "enter");
    assert!(!drawn(cx, "ask-backdrop"));
    assert_eq!(posts(&t).len(), 1);
    assert!(posts(&t)[0].1.to_string().contains("SQLite"));
}

/// GF134: the "Other" field is a `<textarea dir="auto">`.
#[test]
fn the_other_field_starts_at_the_side_its_text_reads_from() {
    let t = FixturePrompts::new("s1");
    t.event(json!({
        "type": "ask_user_question",
        "requestId": "a1",
        "toolUseId": "tu_a1",
        "questions": [{
            "question": "Pick one",
            "header": "Choice",
            "options": [{ "label": "Alpha", "description": "First" }],
            "multiSelect": false
        }]
    }));
    let mut app = app();
    let (host, cx) = open(&mut app, t);
    let view = cx
        .read(|cx| host.read(cx).prompts.inline.read(cx).view().cloned())
        .expect("inline ask");
    click(cx, "ask-option-other");
    let mut margins = |text: &str| {
        let input = cx
            .read(|cx| view.read(cx).other_input())
            .expect("the field");
        input.update_in(cx, |s, window, cx| s.focus(window, cx));
        keys(cx, "cmd-a backspace");
        cx.simulate_input(text);
        settle(cx);
        cx.read(|cx| {
            let s = input.read(cx);
            let (area, drawn) = (
                s.text_bounds().expect("laid out"),
                s.range_to_bounds(&(0..text.len())).expect("drawn"),
            );
            (drawn.left() - area.left(), area.right() - drawn.right())
        })
    };
    let (left, right) = margins("\u{5e9}\u{5dc}\u{5d5}\u{5dd}");
    assert!(right < px(4.) && left > px(40.), "{left} {right}");
    let (left, right) = margins("hello");
    assert!(left < px(4.) && right > px(40.), "{left} {right}");
}

#[test]
fn ask_inline_escape_leaves_other_and_typing_on_keyboard_focused_option_starts_other() {
    let t = FixturePrompts::new("s1");
    t.event(json!({
        "type": "ask_user_question",
        "requestId": "a1",
        "toolUseId": "tu_a1",
        "questions": [{
            "question": "Pick one",
            "header": "Choice",
            "options": [
                { "label": "Alpha", "description": "First" },
                { "label": "Beta", "description": "Second" }
            ],
            "multiSelect": false
        }]
    }));
    let mut app = app();
    let (host, cx) = open(&mut app, t.clone());

    let view = cx
        .read(|cx| host.read(cx).prompts.inline.read(cx).view().cloned())
        .expect("inline ask");

    // Focus option 0 via keyboard (no pointer_row) and type 'h' -> opens Other with "h".
    cx.update(|window, cx| {
        let h = view.read(cx).option_handle(0).unwrap().clone();
        window.focus(&h, cx);
    });
    keys(cx, "h");
    assert!(cx.read(|cx| view.read(cx).form().working().show_other));
    assert_eq!(cx.read(|cx| view.read(cx).form().working().custom), "h");

    // Inline Escape in Other leaves the field for the Other row without wiping "h" (CC 2.1.337).
    keys(cx, "escape");
    assert!(cx.read(|cx| view.read(cx).form().working().show_other));
    assert_eq!(cx.read(|cx| view.read(cx).form().working().custom), "h");
    assert!(cx.update(|window, cx| view.read(cx).other_button_handle().is_focused(window)));

    // Activating Other resumes the field instead of toggling it off!
    click(cx, "ask-option-other");
    assert!(cx.read(|cx| view.read(cx).form().working().show_other));
    assert_eq!(cx.read(|cx| view.read(cx).form().working().custom), "h");
    assert!(cx.update(|window, cx| view.read(cx).other_focused(window, cx)));
}

#[test]
fn waiting_prompt_announces_on_arrival_and_on_return() {
    let t = FixturePrompts::new("s1");
    let mut app = app();
    let (host, cx) = open(&mut app, t.clone());

    t.event(samples::permission_bash("p1"));
    settle(cx);
    cx.executor().advance_clock(SETTLE);
    settle(cx);

    let announcer = cx.read(|cx| host.read(cx).prompts.overlays.read(cx).announcer().clone());
    assert_eq!(
        cx.read(|cx| announcer.read(cx).message().to_owned()),
        "Claude is waiting for your permission to use Bash."
    );

    // Wait for auto-clear, then return to session -> announces again!
    cx.executor().advance_clock(Duration::from_secs(6));
    settle(cx);
    assert_eq!(cx.read(|cx| announcer.read(cx).message().to_owned()), "");

    cx.update(|_, cx| {
        let p = host.read(cx).prompts.clone();
        p.set_visible(false, cx);
    });
    // One that arrives while nobody looks waits for the return (GA02).
    t.event(samples::permission_bash("p2"));
    settle(cx);
    cx.executor().advance_clock(SETTLE);
    settle(cx);
    assert_eq!(cx.read(|cx| announcer.read(cx).message().to_owned()), "");
    cx.update(|_, cx| host.read(cx).prompts.clone().set_visible(true, cx));
    settle(cx);
    cx.executor().advance_clock(SETTLE);
    settle(cx);
    assert_eq!(
        cx.read(|cx| announcer.read(cx).message().to_owned()),
        "Claude is waiting for your permission to use Bash."
    );
}

/// GF87: a long description on the docked card scrolls to its end.
#[test]
fn a_long_docked_description_scrolls_to_its_end() {
    let t = FixturePrompts::new("s1");
    let mut nb = samples::permission_bash("nb1");
    nb["nonBlocking"] = json!(true);
    let lines: Vec<String> = (1..=20).map(|i| format!("line {i}")).collect();
    nb["description"] = json!(lines.join("\n"));
    t.event(nb);
    let mut app = app();
    let (_, cx) = open(&mut app, t.clone());
    let frame = cx
        .debug_bounds("permission-nonblocking-description")
        .expect("the description");
    assert_eq!(frame.size.height, px(64.));
    let text = |cx: &mut VisualTestContext| {
        cx.debug_bounds("permission-nonblocking-description-text")
            .expect("its text")
    };
    assert!(text(cx).bottom() > frame.bottom());
    cx.simulate_event(gpui::ScrollEvent {
        position: frame.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-2000.))),
        ..Default::default()
    });
    settle(cx);
    assert_eq!(text(cx).bottom(), frame.bottom());
}
