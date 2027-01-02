//! Accessibility probe and keyboard tests for `claudius-prompts` (U22l):
//! permission card (Tab to Allow once, Enter activates; Deny panel disclosure),
//! plan approval overlay and minimized pill, MCP elicitation checkboxes &
//! buttons, and live inline AskUserQuestion navigation via Tab + Enter/Space.
//! macOS (CoreText).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::probe::{self, Snapshot};
use claudius_a11y::{Role, Toggled, Tree};
use claudius_gpui_theme::ThemeName;
use claudius_prompts::permission::{PermissionCard, docked_hidden_chars_text, hidden_chars_text};
use claudius_prompts::target::samples;
use claudius_prompts::{ChatPrompts, FixturePrompts, PromptTarget};
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, TestAppContext, TestDispatcher,
    VisualTestContext, Window, WindowOptions, div, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::accesskit::{Action, ActionRequest, TreeId};
use gpui_kit::prelude::FluentBuilder as _;
use serde_json::{Value, json};

struct Host {
    prompts: ChatPrompts,
    focus: FocusHandle,
    /// Stops before and after the prompts (the transcript's last control
    /// and the composer), when given.
    around: Option<(FocusHandle, FocusHandle)>,
}

/// A stop the host draws around the prompts.
fn stop(id: &'static str, handle: &FocusHandle) -> impl IntoElement {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .w(px(40.))
        .h(px(20.))
        .track_focus(&handle.clone().tab_stop(true))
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
            .children(
                self.around
                    .as_ref()
                    .map(|(before, _)| stop("before", before)),
            )
            .child(self.prompts.banner.clone())
            .child(div().flex_1().debug_selector(|| "transcript".into()))
            .child(self.prompts.inline.clone())
            .child(self.prompts.docked_permission.clone())
            .children(self.around.as_ref().map(|(_, after)| stop("after", after)))
            .child(self.prompts.overlays.clone())
    }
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

fn open(
    app: &mut TestAppContext,
    fixture: Arc<FixturePrompts>,
) -> (Entity<Host>, VisualTestContext) {
    open_host(app, fixture, false)
}

fn open_host(
    app: &mut TestAppContext,
    fixture: Arc<FixturePrompts>,
    around: bool,
) -> (Entity<Host>, VisualTestContext) {
    probe::enable();
    let target: Arc<dyn PromptTarget> = fixture;
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    let focus = cx.focus_handle();
                    window.focus(&focus, cx);
                    Host {
                        prompts: ChatPrompts::new(target, ThemeName::Dark, cx),
                        focus,
                        around: around.then(|| (cx.focus_handle(), cx.focus_handle())),
                    }
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1280.), px(800.)));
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

fn keys(cx: &mut VisualTestContext, k: &str) {
    cx.simulate_keystrokes(k);
    settle(cx);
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

fn posts(t: &FixturePrompts) -> Vec<(String, Value)> {
    t.posts()
        .into_iter()
        .map(|(url, body)| {
            let path = url
                .strip_prefix("/api/sessions/s1/")
                .unwrap_or(&url)
                .to_owned();
            (path, serde_json::from_str(&body).unwrap_or(Value::Null))
        })
        .collect()
}

#[test]
fn permission_card_tab_to_allow_and_enter_approves() {
    let t = FixturePrompts::new("s1");
    t.event(samples::permission_bash("r1"));
    let mut app = app();
    let (_host, mut cx) = open(&mut app, t.clone());

    let toggle = node(&mut cx, "permission-input-toggle");
    assert_eq!(toggle.role(), Some(Role::Button));
    assert_eq!(toggle.expanded(), Some(false));
    assert!(toggle.focusable());
    assert!(toggle.clickable());

    let allow = node(&mut cx, "permission-allow-once");
    assert_eq!(allow.role(), Some(Role::Button));
    assert_eq!(allow.name(), Some("Allow once"));
    assert!(allow.focusable());
    assert!(allow.clickable());

    let deny = node(&mut cx, "permission-deny-toggle");
    assert_eq!(deny.role(), Some(Role::Button));
    assert_eq!(deny.expanded(), Some(false));

    // Tab 1: permission-input-toggle; Tab 2: permission-auto-mode-switch;
    // Tab 3: permission-allow-once.
    keys(&mut cx, "tab");
    keys(&mut cx, "tab");
    keys(&mut cx, "tab");
    press(&mut cx, "enter");

    let posted = posts(&t);
    assert_eq!(
        posted,
        [(
            "permission".into(),
            json!({ "requestId": "r1", "decision": { "kind": "allow_once" } })
        )]
    );
}

/// GF10: why it asks, and what waits, explained as the TS's `title`s do.
#[test]
fn permission_card_explains_its_notes() {
    let t = FixturePrompts::new("s1");
    let mut request = samples::permission_bash("r1");
    let card = request.as_object_mut().unwrap();
    card.insert("hookAsk".into(), json!({ "reason": "policy" }));
    card.insert("safetyReason".into(), json!("it looks odd"));
    card.insert("worktreeRemoval".into(), json!({ "reason": "2 files" }));
    card.insert("autoModeUnchecked".into(), json!(true));
    t.event(request);
    t.event(samples::permission_bash("r2"));
    t.event(samples::permission_bash("r3"));
    let mut app = app();
    let (_host, mut cx) = open(&mut app, t.clone());
    for (id, title) in [
        ("permission-queue-count", "2 more waiting after this one"),
        ("permission-hook-reason", "A PreToolUse hook answered"),
        ("permission-safety-reason", "One of Claude Code's safety"),
        ("permission-worktree-removal", "Removing a worktree deletes"),
        ("permission-auto-mode-unchecked", "Auto mode could not run"),
    ] {
        let said = node(&mut cx, id);
        let description = said.description().unwrap_or_default();
        assert!(description.starts_with(title), "{id}: {description}");
    }
}

#[test]
fn permission_card_deny_panel_exposes_disclosure_and_buttons() {
    let t = FixturePrompts::new("s1");
    t.event(samples::permission_bash("r2"));
    let mut app = app();
    let (_host, mut cx) = open(&mut app, t.clone());

    let b = cx.debug_bounds("permission-deny-toggle").unwrap();
    cx.simulate_click(b.center(), Modifiers::none());
    settle(&mut cx);

    assert_eq!(
        node(&mut cx, "permission-deny-toggle").expanded(),
        Some(true)
    );
    let plain = node(&mut cx, "permission-deny-plain");
    assert_eq!(plain.role(), Some(Role::Button));
    assert_eq!(plain.name(), Some("Deny without feedback"));
    assert!(plain.focusable());
    assert!(plain.clickable());

    let with_fb = node(&mut cx, "permission-deny-with-feedback");
    assert_eq!(with_fb.role(), Some(Role::Button));
    assert_eq!(with_fb.name(), Some("Deny with feedback"));
    assert!(with_fb.focusable());
    assert!(with_fb.clickable());
}

#[test]
fn plan_overlay_and_minimized_pill_expose_buttons() {
    let t = FixturePrompts::new("s1");
    t.event(samples::plan("tu-plan"));
    let mut app = app();
    let (_host, mut cx) = open(&mut app, t.clone());

    for (id, expected_name) in [
        ("plan-overlay-minimize", "Minimize"),
        ("plan-overlay-close", "Close"),
        ("plan-overlay-edit", "Edit"),
        ("plan-overlay-reject", "Reject & iterate"),
    ] {
        let s = node(&mut cx, id);
        assert_eq!(s.role(), Some(Role::Button), "{id}");
        assert_eq!(s.name(), Some(expected_name), "{id}");
        assert!(s.focusable(), "{id}");
        assert!(s.clickable(), "{id}");
    }
    let accept = node(&mut cx, "plan-overlay-accept");
    assert_eq!(accept.role(), Some(Role::Button));
    assert!(accept.focusable());
    assert!(accept.clickable());

    // Minimize -> restore pill is an accessible Button.
    let mb = cx.debug_bounds("plan-overlay-minimize").unwrap();
    cx.simulate_click(mb.center(), Modifiers::none());
    settle(&mut cx);

    let restore = node(&mut cx, "plan-overlay-restore");
    assert_eq!(restore.role(), Some(Role::Button));
    assert_eq!(restore.name(), Some("Plan ready for review"));
    assert!(restore.focusable());
    assert!(restore.clickable());
}

/// GF613: in a small window Tab scrolls a text field of the form into view.
#[test]
fn tab_shows_the_mcp_forms_text_field_in_a_small_window() {
    let t = FixturePrompts::new("s1");
    t.event(samples::elicitation_form("e1"));
    let mut app = app();
    let (_host, mut cx) = open(&mut app, t.clone());
    cx.simulate_resize(size(px(617.), px(300.)));
    settle(&mut cx);
    let inside = |cx: &mut VisualTestContext| {
        let body = cx.debug_bounds("mcp-elicitation-body").unwrap();
        let field = cx.debug_bounds("mcp-elicitation-field-estimate").unwrap();
        field.top() >= body.top() && field.bottom() <= body.bottom()
    };
    assert!(!inside(&mut cx));
    let shown = (0..12).any(|_| {
        let keystroke = Keystroke::parse("tab").unwrap();
        cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        settle(&mut cx);
        cx.simulate_event(KeyUpEvent { keystroke });
        settle(&mut cx);
        inside(&mut cx)
    });
    assert!(shown);
}

#[test]
fn elicitation_card_checkboxes_and_buttons_are_accessible() {
    let t = FixturePrompts::new("s1");
    t.event(samples::elicitation_form("e1"));
    let mut app = app();
    let (_host, mut cx) = open(&mut app, t.clone());

    let notify = node(&mut cx, "mcp-elicitation-field-notify");
    assert_eq!(notify.role(), Some(Role::CheckBox));
    assert_eq!(notify.name(), Some("Notify the team"));
    assert_eq!(notify.toggled(), Some(Toggled::True));
    assert!(notify.focusable());
    assert!(notify.clickable());

    // GF128: what the boxes belong to.
    let labels = node(&mut cx, "mcp-elicitation-group-labels");
    assert_eq!(labels.role(), Some(Role::Group));
    assert!(labels.name().is_some_and(|n| !n.is_empty()));

    let opt0 = node(&mut cx, "mcp-elicitation-option-labels-0");
    assert_eq!(opt0.role(), Some(Role::CheckBox));
    assert_eq!(opt0.name(), Some("bug"));
    assert_eq!(opt0.toggled(), Some(Toggled::False));

    let submit = node(&mut cx, "mcp-elicitation-submit");
    assert_eq!(submit.role(), Some(Role::Button));
    assert!(submit.focusable());
    assert!(submit.clickable());

    let decline = node(&mut cx, "mcp-elicitation-decline");
    assert_eq!(decline.role(), Some(Role::Button));
    assert_eq!(decline.name(), Some("Decline"));
}

#[test]
fn live_inline_ask_user_question_answers_via_tab_and_enter() {
    let t = FixturePrompts::new("s1");
    t.event(samples::ask_two("a1"));
    let mut app = app();
    let (_host, mut cx) = open(&mut app, t.clone());

    let tab0 = node(&mut cx, "ask-tab-0");
    assert_eq!(tab0.role(), Some(Role::Tab));
    assert_eq!(tab0.selected(), Some(true));

    let opt0 = node(&mut cx, "ask-option-0");
    assert_eq!(opt0.role(), Some(Role::RadioButton));
    assert_eq!(opt0.toggled(), Some(Toggled::False));
    assert!(opt0.focusable());
    assert!(opt0.clickable());

    let next = node(&mut cx, "ask-next");
    assert_eq!(next.role(), Some(Role::Button));
    assert!(
        next.disabled(),
        "Next is disabled until an option is chosen"
    );

    // Tab order: ask-tab-0, ask-tab-1, ask-cancel, ask-option-0.
    keys(&mut cx, "tab");
    keys(&mut cx, "tab");
    keys(&mut cx, "tab");
    keys(&mut cx, "tab");
    press(&mut cx, "enter");

    assert_eq!(node(&mut cx, "ask-option-0").toggled(), Some(Toggled::True));
    assert!(!node(&mut cx, "ask-next").disabled());

    // Tab from ask-option-0 across remaining options + Other to ask-next:
    // ask-option-1, ask-option-other, ask-next.
    keys(&mut cx, "tab");
    keys(&mut cx, "tab");
    keys(&mut cx, "tab");
    press(&mut cx, "enter");

    // Now on question 2 (multi-select): ask-option-0 is a CheckBox.
    let q2_opt0 = node(&mut cx, "ask-option-0");
    assert_eq!(q2_opt0.role(), Some(Role::CheckBox));
    assert_eq!(q2_opt0.toggled(), Some(Toggled::False));
}

/// The focus a middle-button press on `selector` leaves: GPUI focuses a
/// focusable element on any button's press and only a left press clicks.
fn press_focus(cx: &mut VisualTestContext, selector: &'static str) -> Option<FocusHandle> {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_mouse_down(b.center(), MouseButton::Middle, Modifiers::none());
    cx.simulate_mouse_up(b.center(), MouseButton::Middle, Modifiers::none());
    settle(cx);
    cx.update(|window, cx| window.focused(cx))
}

/// Tab or Shift-Tab (what gpui-kit's `Root` binds them to) from `from`.
fn step_from(cx: &mut VisualTestContext, from: &FocusHandle, back: bool) -> Option<FocusHandle> {
    cx.update(|window, cx| {
        window.focus(from, cx);
        if back {
            window.focus_prev(cx);
        } else {
            window.focus_next(cx);
        }
    });
    settle(cx);
    cx.update(|window, cx| window.focused(cx))
}

/// `<button disabled={!isReady(active)}>` (AskUserQuestionPrompt.tsx:820)
/// is no Tab stop (T07b2d6): until an option is chosen Tab passes Next by
/// (`style::button` no longer makes every button pressable), and stops on
/// it once one is.
#[test]
fn a_disabled_next_is_out_of_the_tab_order_until_an_option_is_chosen() {
    let t = FixturePrompts::new("s1");
    t.event(samples::ask_two("a1"));
    let mut app = app();
    let (_host, mut cx) = open(&mut app, t.clone());
    let next = node(&mut cx, "ask-next");
    assert!(next.disabled() && !next.focusable() && !next.clickable());
    // A press gives the disabled button its place (Chromium's starting
    // point), not a stop: the stops around it.
    let next = press_focus(&mut cx, "ask-next").expect("Next keeps its place");
    let before = step_from(&mut cx, &next, true).expect("a stop before Next");
    assert_ne!(before, next);
    let after = step_from(&mut cx, &before, false).expect("a stop after it");
    assert_ne!(after, next, "Tab passes the disabled Next by");
    assert_eq!(step_from(&mut cx, &after, true), Some(before.clone()));

    let opt = cx.debug_bounds("ask-option-0").expect("an option");
    cx.simulate_click(opt.center(), Modifiers::none());
    settle(&mut cx);
    let n = node(&mut cx, "ask-next");
    assert!(!n.disabled() && n.focusable() && n.clickable());
    assert_eq!(step_from(&mut cx, &before, false), Some(next), "a stop now");
}

/// T07b2d6b: AskUserQuestion's footer as Chromium runs it
/// (`rust/scripts/removed-focus.test.mjs`, the real component inline
/// between a button before and one after). React keeps Next's `<button>`
/// for Submit, so a focus on Next stays on the button: on a disabled
/// Submit (Chromium blurs it, its starting point on it) Tab goes on to the
/// stop after the card and Shift-Tab to Back; on an enabled one the focus
/// shows there. Back, on the last question, goes when it is pressed: its
/// place stays, so Tab goes to Next and Shift-Tab to the Other row. With
/// the real Tab key under gpui-kit's `Root`.
#[test]
fn next_is_submit_s_button_and_back_leaves_its_place() {
    let opened = || {
        let t = FixturePrompts::new("s1");
        t.event(samples::ask_two("a1"));
        let mut app = app();
        let (host, mut cx) = open_host(&mut app, t, true);
        let (_, after) = cx.update(|_, cx| host.read(cx).around.clone().unwrap());
        (app, host, cx, after)
    };
    let click = |cx: &mut VisualTestContext, id: &'static str| {
        let b = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("{id} is drawn"));
        cx.simulate_click(b.center(), Modifiers::none());
        settle(cx);
    };
    let focused = |cx: &mut VisualTestContext| cx.update(|window, cx| window.focused(cx));

    // Next with the last question unanswered: Submit is disabled.
    for back in [false, true] {
        let (_app, _host, mut cx, after) = opened();
        click(&mut cx, "ask-option-0");
        let button = press_focus(&mut cx, "ask-next").expect("Next takes the focus");
        press(&mut cx, "enter");
        assert!(
            node(&mut cx, "ask-submit").disabled(),
            "the last question is open"
        );
        assert_eq!(
            focused(&mut cx),
            Some(button.clone()),
            "Submit is Next's button"
        );
        keys(&mut cx, if back { "shift-tab" } else { "tab" });
        let got = focused(&mut cx);
        if back {
            assert_eq!(got, press_focus(&mut cx, "ask-prev"), "Shift-Tab: Back");
        } else {
            assert_eq!(got, Some(after), "Tab: past the card");
        }
    }

    // The last question answered first: Submit is enabled, and the focus
    // is on it.
    let (_app, _host, mut cx, after) = opened();
    click(&mut cx, "ask-tab-1");
    click(&mut cx, "ask-option-1");
    click(&mut cx, "ask-prev");
    click(&mut cx, "ask-option-0");
    let button = press_focus(&mut cx, "ask-next").expect("Next takes the focus");
    press(&mut cx, "enter");
    assert!(!node(&mut cx, "ask-submit").disabled());
    assert_eq!(focused(&mut cx), Some(button.clone()));
    keys(&mut cx, "tab");
    assert_eq!(focused(&mut cx), Some(after));
    keys(&mut cx, "shift-tab");
    assert_eq!(focused(&mut cx), Some(button));
    keys(&mut cx, "shift-tab");
    let got = focused(&mut cx);
    assert_eq!(got, press_focus(&mut cx, "ask-prev"));

    // Back pressed on the last question goes with the focus.
    for back in [false, true] {
        let (_app, _host, mut cx, _) = opened();
        click(&mut cx, "ask-option-0");
        click(&mut cx, "ask-next");
        let _ = press_focus(&mut cx, "ask-prev").expect("Back takes the focus");
        press(&mut cx, "enter");
        assert!(cx.debug_bounds("ask-prev").is_none(), "Back went");
        keys(&mut cx, if back { "shift-tab" } else { "tab" });
        let got = focused(&mut cx);
        let want = press_focus(&mut cx, if back { "ask-option-other" } else { "ask-next" });
        assert_eq!(got, want, "back: {back}");
    }
}

#[test]
fn command_and_plan_are_keyboard_stops_only_on_overflow() {
    for long in [false, true] {
        let mut command = samples::permission_bash("p");
        command["nonBlocking"] = json!(true);
        if long {
            command["input"]["command"] = json!("echo test\n".repeat(50));
        }
        let plan = if long {
            samples::plan_long("p")
        } else {
            samples::plan("p")
        };
        for (event, id) in [
            (command, "permission-nonblocking-command"),
            (plan, "plan-overlay-preview"),
        ] {
            let t = FixturePrompts::new("s1");
            t.event(event);
            let mut app = app();
            let (_host, mut cx) = open(&mut app, t);
            assert_eq!(node(&mut cx, id).focusable(), long, "{id}");
        }
    }
}

/// A permission request with every row a card can show.
fn full_permission(id: &str, non_blocking: bool) -> Value {
    let mut event = samples::permission_bash(id);
    event["title"] = json!("Claude wants to run a command");
    event["description"] = json!("Pushes the branch");
    event["input"]["command"] = json!("cat no\u{200B}tes.txt");
    event["safetyReason"] = json!("Writes outside the folder");
    event["worktreeRemoval"] = json!({ "reason": "It has changes" });
    event["symlink"] =
        json!({ "target": "/etc/hosts", "outsideWorkingDirs": true, "operation": "modify" });
    event["hookAsk"] = json!({ "reason": "a rule" });
    event["agentId"] = json!("explorer-2");
    event["nonBlocking"] = json!(non_blocking);
    event
}

/// The card's static texts and its buttons' names, in reading order, and
/// `Allow once`'s description. No draw is forced.
fn read_card(cx: &mut VisualTestContext) -> (Vec<String>, String) {
    cx.run_until_parked();
    let tree = cx.update(|window, _| Tree::of(window)).expect("a tree");
    let read = tree
        .find_all(|n| matches!(n.role(), Role::Label | Role::Button))
        .into_iter()
        .filter_map(|id| {
            let n = tree.node(id)?;
            n.value().or(n.label()).map(str::to_owned)
        })
        .collect();
    let allow = tree.find(Role::Button, "Allow once").expect("the button");
    let about = tree.node(allow).unwrap().description();
    (read, about.unwrap_or_default().to_owned())
}

#[test]
fn a_permission_cards_texts_are_read_once_and_before_its_buttons() {
    for non_blocking in [false, true] {
        let t = FixturePrompts::new("s1");
        t.event(full_permission("r1", non_blocking));
        let card = PermissionCard::new(&full_permission("r1", non_blocking), Some(1), true);
        let mut app = app();
        let (_host, mut cx) = open(&mut app, t.clone());
        assert!(cx.simulate_a11y_activation());
        if !non_blocking {
            let toggle = cx.debug_bounds("permission-input-toggle").unwrap();
            cx.simulate_click(toggle.center(), Modifiers::none());
        }
        let (read, about) = read_card(&mut cx);

        let mut texts = vec![
            card.summary.clone(),
            card.description.clone().unwrap(),
            card.agent_badge.clone().unwrap(),
            card.hook_text().unwrap(),
            card.safety_reason_text().unwrap(),
            card.worktree_removal_text().unwrap(),
        ];
        let symlink = card.symlink.as_ref().unwrap();
        if non_blocking {
            texts.push(card.command.clone().unwrap());
            texts.push(symlink.docked_text());
            texts.push(docked_hidden_chars_text(card.hidden_char_count));
        } else {
            texts.push(card.input_text.clone());
            texts.push(symlink.text());
            texts.push(hidden_chars_text(card.hidden_char_count));
        }
        let button = read.iter().position(|r| r == "Allow once").unwrap();
        for text in &texts {
            let at: Vec<usize> = (0..read.len()).filter(|i| read[*i] == *text).collect();
            assert_eq!(at.len(), 1, "{text:?} in {read:#?}");
            assert!(at[0] < button, "{text:?} in {read:#?}");
        }
        // As drawn: hidden characters are spelled out.
        assert!(read.iter().all(|r| !r.contains('\u{200B}')), "{read:#?}");

        // The button's description has the warnings, then the summary.
        assert!(about.ends_with(&card.summary), "{about}");
        for text in &texts[4..6] {
            assert!(about.contains(text), "{text:?} in {about}");
        }
    }
}

/// The accessibility press of the node named `name`.
fn a11y_press(cx: &mut VisualTestContext, name: &str) {
    cx.run_until_parked();
    let tree = cx.update(|window, _| Tree::of(window)).expect("a tree");
    let target_node = tree.find(Role::Button, name).expect("the button");
    cx.simulate_a11y_action(ActionRequest {
        action: Action::Click,
        target_tree: TreeId::ROOT,
        target_node,
        data: None,
    });
    cx.run_until_parked();
}

/// Two buttons in one place, the first drawn under the second.
struct Stacked {
    hidden: bool,
    pressed: Vec<&'static str>,
}

impl Render for Stacked {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hidden = self.hidden;
        let button = |name: &'static str, cx: &mut Context<Self>| {
            div()
                .id(name)
                .role(Role::Button)
                .aria_label(name)
                .absolute()
                .top_0()
                .left_0()
                .size(px(100.))
                .occlude()
                .on_click(cx.listener(move |this, _, _, _| this.pressed.push(name)))
        };
        div()
            .size_full()
            .relative()
            .child(button("under", cx))
            .child(button("over", cx).when(hidden, |d| d.invisible()))
    }
}

#[test]
fn a_press_runs_the_buttons_own_click() {
    for hidden in [false, true] {
        let mut app = app();
        let (view, cx) = app.add_window_view(|_, _| Stacked {
            hidden,
            pressed: Vec::new(),
        });
        assert!(cx.simulate_a11y_activation());
        a11y_press(cx, "under");
        a11y_press(cx, "over");
        let want: &[&str] = if hidden {
            &["under"]
        } else {
            &["under", "over"]
        };
        assert_eq!(view.read_with(cx, |v, _| v.pressed.clone()), want);
    }
}

/// Every text a card shows is read once, in a control's name or by itself, and
/// every field has a name (GF924).
#[test]
fn every_text_of_a_card_is_read_and_every_field_has_a_name() {
    let cards = [
        ("question", samples::ask_preview("q")),
        ("questions", samples::ask_two("q")),
        ("plan", samples::plan("q")),
        ("mcp form", samples::elicitation_form("q")),
        ("mcp link", samples::elicitation_url("q", None)),
        ("modal", full_permission("q", false)),
        ("docked", full_permission("q", true)),
    ];
    for (name, event) in cards {
        let t = FixturePrompts::new("s1");
        t.event(event);
        let mut app = app();
        let (_host, cx) = open(&mut app, t);
        assert!(cx.simulate_a11y_activation());
        cx.run_until_parked();
        let (tree, unread) = cx.clone().update(|window, _| {
            (
                Tree::of(window).expect("a tree"),
                window.a11y_unread_texts().to_vec(),
            )
        });
        assert_eq!(unread, [], "{name}");
        // And once: no two texts say the same (each required field has its `*`).
        let mut said: Vec<_> = tree
            .find_all(|n| n.role() == Role::Label)
            .into_iter()
            .filter_map(|id| tree.node(id)?.value())
            .filter(|text| *text != "*")
            .collect();
        said.sort_unstable();
        let twice: Vec<_> = said.windows(2).filter(|w| w[0] == w[1]).collect();
        assert!(twice.is_empty(), "{name}: {twice:?}");
        for id in tree.find_all(|n| {
            matches!(
                n.role(),
                Role::TextInput | Role::MultilineTextInput | Role::NumberInput
            )
        }) {
            assert!(tree.node(id).unwrap().label().is_some(), "{name}: {id:?}");
        }
    }
}
