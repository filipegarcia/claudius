//! The cards on screen, headless: every decision a click (or a key) makes,
//! read back as the POST the chat's machine sends (the fixture's effects).
//! A host view stands in for the chat route: the banner, a transcript, the
//! live ask below it, the modal layer over it, and the window's keys
//! forwarded as the shell forwards them. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Duration;

use claudius_a11y::{Role, probe};
use claudius_client::effect::FetchOutcome;
use claudius_gpui_theme::ThemeName;
use claudius_prompts::ask::{AskAnswer, AskKey, format_ask_as_prompt, questions_of};
use claudius_prompts::target::samples;
use claudius_prompts::view::TOAST_MS;
use claudius_prompts::{ChatPrompts, FixturePrompts, PromptTarget};
use gpui::{
    Context, Entity, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, Keystroke,
    Modifiers, ParentElement as _, Render, Styled as _, TestAppContext, TestDispatcher,
    VisualTestContext, Window, div, px, size,
};
use gpui_apple::AppleTextSystem;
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
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

/// Past the arm window, so a key counts.
fn arm(cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_millis(500));
    settle(cx);
}

fn keys(cx: &mut VisualTestContext, keystrokes: &str) {
    cx.simulate_keystrokes(keystrokes);
    settle(cx);
}

fn prompts(host: &Entity<Host>, cx: &mut VisualTestContext) -> ChatPrompts {
    cx.read(|cx| host.read(cx).prompts.clone())
}

fn toast(host: &Entity<Host>, cx: &mut VisualTestContext) -> Option<String> {
    let p = prompts(host, cx);
    cx.read(|cx| p.overlays.read(cx).toast().map(str::to_owned))
}

/// The posts, as `(path after the session, body JSON)`.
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

fn permission_fixture(extra: &[Value]) -> Arc<FixturePrompts> {
    let t = FixturePrompts::new("s1");
    t.event(samples::permission_bash("p1"));
    for e in extra {
        t.event(e.clone());
    }
    t
}

// ---- The permission card -------------------------------------------------

#[test]
fn allow_once_and_allow_always_post_their_decisions() {
    let t = permission_fixture(&[samples::permission_edit("p2")]);
    let mut app = app();
    let (_, cx) = open(&mut app, t.clone());
    assert!(drawn(cx, "permission-modal"));
    assert!(drawn(cx, "permission-always-rule"));
    click(cx, "permission-allow-once");
    assert_eq!(
        posts(&t),
        [(
            "permission".into(),
            json!({ "requestId": "p1", "decision": { "kind": "allow_once" } })
        )]
    );
    // The next queued request comes up fresh.
    arm(cx);
    assert!(drawn(cx, "permission-modal"));
    assert!(drawn(cx, "permission-agent-badge"));
    t.clear_effects();
    click(cx, "permission-allow-session");
    assert_eq!(
        posts(&t),
        [(
            "permission".into(),
            json!({ "requestId": "p2", "decision": { "kind": "allow_always_session" } })
        )]
    );
    assert!(!drawn(cx, "permission-modal"));
}

#[test]
fn always_project_and_user_save_to_their_settings() {
    for (button, dest) in [
        ("permission-allow-project", "projectSettings"),
        ("permission-allow-user", "userSettings"),
    ] {
        let t = permission_fixture(&[]);
        let mut app = app();
        let (_, cx) = open(&mut app, t.clone());
        let b = cx.debug_bounds(button).expect("drawn");
        cx.simulate_click(b.center(), Modifiers::none());
        settle(cx);
        assert_eq!(
            posts(&t),
            [(
                "permission".into(),
                json!({ "requestId": "p1", "decision": { "kind": "allow_always_save", "destination": dest } })
            )]
        );
    }
}

#[test]
fn deny_with_feedback_sends_the_typed_message() {
    let t = permission_fixture(&[]);
    let mut app = app();
    let (_, cx) = open(&mut app, t.clone());
    assert!(!drawn(cx, "permission-deny-panel"));
    click(cx, "permission-deny-toggle");
    assert!(drawn(cx, "permission-deny-panel"));
    // The feedback box took focus (`autoFocus`).
    cx.simulate_input("use a PR");
    settle(cx);
    click(cx, "permission-deny-with-feedback");
    assert_eq!(
        posts(&t),
        [(
            "permission".into(),
            json!({ "requestId": "p1", "decision": { "kind": "deny", "message": "use a PR" } })
        )]
    );
}

#[test]
fn deny_with_empty_feedback_and_deny_without_feedback_send_no_message() {
    for button in ["permission-deny-with-feedback", "permission-deny-plain"] {
        let t = permission_fixture(&[]);
        let mut app = app();
        let (_, cx) = open(&mut app, t.clone());
        click(cx, "permission-deny-toggle");
        let b = cx.debug_bounds(button).expect("drawn");
        cx.simulate_click(b.center(), Modifiers::none());
        settle(cx);
        assert_eq!(
            posts(&t),
            [(
                "permission".into(),
                json!({ "requestId": "p1", "decision": { "kind": "deny" } })
            )]
        );
    }
}

#[test]
fn the_queue_count_shows_one_of_n_and_counts_down() {
    let t = permission_fixture(&[
        samples::permission_edit("p2"),
        samples::permission_bash("p3"),
    ]);
    let mut app = app();
    let (host, cx) = open(&mut app, t.clone());
    let label = |host: &Entity<Host>, cx: &mut VisualTestContext| {
        let p = prompts(host, cx);
        cx.read(|cx| {
            p.overlays
                .read(cx)
                .permission()
                .and_then(|v| v.read(cx).card().queue_label.clone())
        })
    };
    assert!(drawn(cx, "permission-queue-count"));
    assert_eq!(label(&host, cx).as_deref(), Some("1 of 3"));
    click(cx, "permission-allow-once");
    assert_eq!(label(&host, cx).as_deref(), Some("1 of 2"));
    arm(cx);
    click(cx, "permission-allow-once");
    assert_eq!(label(&host, cx), None);
    assert!(!drawn(cx, "permission-queue-count"));
}

#[test]
fn a_second_click_doesnt_answer_the_next_request() {
    let t = permission_fixture(&[samples::permission_bash("p2")]);
    let mut app = app();
    let (_, cx) = open(&mut app, t.clone());
    click(cx, "permission-allow-once");
    click(cx, "permission-allow-once");
    assert_eq!(posts(&t).len(), 1);
    arm(cx);
    click(cx, "permission-allow-once");
    assert_eq!(posts(&t)[1].1["requestId"], "p2");

    // One that comes up under a click.
    let transcript = cx.debug_bounds("transcript").unwrap().center();
    cx.simulate_click(transcript, Modifiers::none());
    t.event(samples::permission_bash("p3"));
    settle(cx);
    click(cx, "permission-allow-once");
    assert_eq!(posts(&t).len(), 2);
    arm(cx);
    click(cx, "permission-allow-once");
    assert_eq!(posts(&t).len(), 3);
}

#[test]
fn the_auto_mode_tip_switches_to_auto_and_allows_once() {
    let t = permission_fixture(&[]);
    let mut app = app();
    let (_, cx) = open(&mut app, t.clone());
    assert!(drawn(cx, "permission-auto-mode-tip"));
    click(cx, "permission-auto-mode-switch");
    // The card closes; the answer goes once the mode has settled.
    assert!(!drawn(cx, "permission-modal"));
    let mode = || {
        (
            "mode".to_owned(),
            json!({ "mode": "auto", "ifPending": "p1" }),
        )
    };
    assert_eq!(posts(&t), [mode()]);
    t.settle_last(FetchOutcome::Failed("Failed to fetch".into()));
    settle(cx);
    assert_eq!(
        posts(&t),
        [
            mode(),
            (
                "permission".into(),
                json!({ "requestId": "p1", "decision": { "kind": "allow_once" } })
            ),
        ]
    );
}

#[test]
fn the_auto_mode_tip_hides_in_auto_mode_and_when_disabled() {
    let t = permission_fixture(&[]);
    t.update(|s| s.permission_mode = Some(json!("auto")));
    let mut app = app();
    let (_, cx) = open(&mut app, t);
    assert!(drawn(cx, "permission-modal"));
    assert!(!drawn(cx, "permission-auto-mode-tip"));

    let t = FixturePrompts::with("s1", true, None);
    t.event(samples::permission_bash("p1"));
    let mut app2 = self::app();
    let (_, cx) = open(&mut app2, t);
    assert!(!drawn(cx, "permission-auto-mode-tip"));
}

#[test]
fn the_auto_mode_tip_follows_a_settings_answer_under_the_card() {
    // `useDisableAutoMode` answers after the card is up (U08f): the card
    // re-renders with the new `autoModeAvailable`.
    let t = permission_fixture(&[]);
    let mut app = app();
    let (_, cx) = open(&mut app, t.clone());
    assert!(drawn(cx, "permission-auto-mode-tip"));
    t.set_auto_mode_disabled(true);
    settle(cx);
    assert!(!drawn(cx, "permission-auto-mode-tip"));
    t.set_auto_mode_disabled(false);
    settle(cx);
    assert!(drawn(cx, "permission-auto-mode-tip"));
}

#[test]
fn escape_denies_once_armed_but_not_a_held_key() {
    let t = permission_fixture(&[samples::permission_edit("p2")]);
    let mut app = app();
    let (_, cx) = open(&mut app, t.clone());
    // A held Escape (auto-repeat) never denies.
    cx.simulate_event(KeyDownEvent {
        keystroke: Keystroke::parse("escape").unwrap(),
        is_held: true,
        prefer_character_input: false,
    });
    settle(cx);
    assert!(posts(&t).is_empty());
    // CC 2.1.327: a deliberate Esc denies a newly appeared prompt immediately
    // when the user wasn't typing in a field.
    keys(cx, "escape");
    assert_eq!(
        posts(&t),
        [(
            "permission".into(),
            json!({ "requestId": "p1", "decision": { "kind": "deny" } })
        )]
    );
    // And a quick second Esc denies the queued next prompt too.
    keys(cx, "escape");
    assert_eq!(posts(&t).len(), 2);
}

#[test]
fn default_to_no_opens_on_the_decline_and_focuses_it() {
    let t = FixturePrompts::new("s1");
    let mut req = samples::permission_bash("p1");
    req["defaultToNo"] = json!(true);
    t.event(req);
    let mut app = app();
    let (host, cx) = open(&mut app, t);
    assert!(drawn(cx, "permission-deny-panel"));
    assert!(!drawn(cx, "permission-auto-mode-tip"));
    let p = prompts(&host, cx);
    let focused = cx.update(|window, cx| {
        let v = p.overlays.read(cx).permission().cloned().expect("shown");
        v.read(cx).decline_handle().is_focused(window)
    });
    assert!(focused);
}

/// GF188: a card whose answer didn't get through is back, and says so until
/// an answer is taken.
#[test]
fn a_card_whose_answer_failed_comes_back_and_says_so() {
    let answer = |t: &FixturePrompts, kind: &str| {
        let kind = kind.to_owned();
        t.act(Box::new(move |s, env| match kind.as_str() {
            "permission_request" => {
                s.resolve_permission("r1", &json!({ "kind": "allow_once" }), env)
            }
            "ask_user_question" => s.submit_ask_answer("r1", &json!([]), env),
            "plan_approval_request" => s.resolve_plan(&json!({ "kind": "accept" }), env),
            _ => s.resolve_elicitation("r1", &json!({ "action": "cancel" }), env),
        }));
    };
    let mut docked = samples::permission_bash("r1");
    docked["nonBlocking"] = json!(true);
    for event in [
        samples::permission_bash("r1"),
        docked,
        samples::ask_two("r1"),
        samples::elicitation_form("r1"),
        samples::plan("r1"),
    ] {
        let kind = event["type"].as_str().unwrap().to_owned();
        let t = FixturePrompts::new("s1");
        t.event(event);
        let mut app = app();
        let (_, cx) = open(&mut app, t.clone());
        assert!(!drawn(cx, "prompt-answer-failed"), "{kind}");
        for (status, failed) in [(500, true), (200, false)] {
            t.clear_effects();
            answer(&t, &kind);
            settle(cx);
            assert!(!drawn(cx, "prompt-answer-failed"), "{kind}");
            t.settle_last(FetchOutcome::Response {
                status,
                body: "{}".into(),
            });
            settle(cx);
            assert_eq!(drawn(cx, "prompt-answer-failed"), failed, "{kind}");
        }
    }
}

// ---- The plan ---------------------------------------------------------------

fn plan_fixture() -> Arc<FixturePrompts> {
    let t = FixturePrompts::new("s1");
    t.update(|s| s.permission_mode = Some(json!("plan")));
    t.event(samples::plan("plan-1"));
    t
}

#[test]
fn accepting_the_plan_posts_accept_and_toasts() {
    let t = plan_fixture();
    let mut app = app();
    let (host, cx) = open(&mut app, t.clone());
    assert!(drawn(cx, "plan-overlay"));
    assert!(drawn(cx, "plan-mode-banner"));
    click(cx, "plan-overlay-accept");
    assert_eq!(
        posts(&t),
        [(
            "plan".into(),
            json!({ "requestId": "plan-1", "decision": { "kind": "accept" } })
        )]
    );
    assert!(!drawn(cx, "plan-overlay"));
    assert_eq!(
        toast(&host, cx).as_deref(),
        Some("Plan accepted \u{2014} switched to acceptEdits")
    );
    assert!(drawn(cx, "chat-toast"));
    cx.executor().advance_clock(Duration::from_millis(TOAST_MS));
    settle(cx);
    assert_eq!(toast(&host, cx), None);
}

/// GF790: a subagent's plan names it, and offers no mode for the chat.
#[test]
fn a_subagents_plan_says_whose_it_is() {
    let t = plan_fixture();
    let mut app = app();
    let (host, cx) = open(&mut app, t.clone());
    assert!(drawn(cx, "plan-overlay-accept-auto"));
    assert!(!drawn(cx, "plan-overlay-agent-badge"));
    click(cx, "plan-overlay-accept");
    let mut plan = samples::plan("plan-2");
    plan["agentId"] = json!("a-7");
    t.event(plan);
    settle(cx);
    assert!(drawn(cx, "plan-overlay-agent-badge"));
    assert!(!drawn(cx, "plan-overlay-accept-auto"));
    arm(cx);
    click(cx, "plan-overlay-accept");
    let said = toast(&host, cx).unwrap_or_default();
    assert!(said.contains("mode stays as it is"), "{said}");
}

#[test]
fn the_next_plan_starts_with_its_own_text() {
    let t = plan_fixture();
    let mut app = app();
    let (host, cx) = open(&mut app, t.clone());
    click(cx, "plan-overlay-edit");
    cx.simulate_input("\n4. Only for the first.");
    settle(cx);
    let mut second = samples::plan("plan-2");
    second["plan"] = json!("# The second plan");
    t.event(second);
    settle(cx);
    let p = prompts(&host, cx);
    let (id, draft, editing) = cx.read(|cx| {
        let v = p.overlays.read(cx).plan().cloned().expect("shown");
        let v = v.read(cx);
        let f = v.form();
        (
            v.plan().request_id.clone(),
            f.draft.clone(),
            f.editing || !f.feedback.is_empty(),
        )
    });
    assert_eq!(
        (id.as_str(), draft.as_str(), editing),
        ("plan-2", "# The second plan", false)
    );
    // A click meant for the first one.
    click(cx, "plan-overlay-accept");
    assert!(posts(&t).is_empty());
    arm(cx);
    click(cx, "plan-overlay-accept");
    assert_eq!(
        posts(&t),
        [(
            "plan".into(),
            json!({ "requestId": "plan-2", "decision": { "kind": "accept" } })
        )]
    );
}

#[test]
fn a_plan_answered_in_another_window_closes() {
    let t = plan_fixture();
    let mut app = app();
    let (_, cx) = open(&mut app, t.clone());
    assert!(drawn(cx, "plan-overlay"));
    t.event(json!({ "type": "prompt_settled", "kind": "plan", "requestId": "plan-1" }));
    settle(cx);
    assert!(!drawn(cx, "plan-overlay"));
    assert!(posts(&t).is_empty());
}

#[test]
fn accepting_an_edited_plan_sends_the_edit() {
    let t = plan_fixture();
    let mut app = app();
    let (host, cx) = open(&mut app, t.clone());
    click(cx, "plan-overlay-edit");
    assert!(drawn(cx, "plan-overlay-editor"));
    assert!(drawn(cx, "plan-overlay-discard"));
    cx.simulate_input("\n4. Ship it.");
    settle(cx);
    let p = prompts(&host, cx);
    let label = cx.read(|cx| {
        let v = p.overlays.read(cx).plan().cloned().expect("shown");
        let v = v.read(cx);
        v.form().accept_label(&v.plan().plan)
    });
    assert_eq!(label, "Accept edited plan");
    click(cx, "plan-overlay-accept");
    let sent = posts(&t);
    assert_eq!(sent.len(), 1);
    let decision = &sent[0].1["decision"];
    assert_eq!(decision["kind"], "accept");
    assert!(
        decision["editedPlan"]
            .as_str()
            .unwrap()
            .contains("4. Ship it."),
        "{decision}"
    );
    assert_eq!(
        toast(&host, cx).as_deref(),
        Some("Edited plan accepted \u{2014} switched to acceptEdits")
    );
}

#[test]
fn discarding_the_edits_accepts_the_original() {
    let t = plan_fixture();
    let mut app = app();
    let (_, cx) = open(&mut app, t.clone());
    click(cx, "plan-overlay-edit");
    cx.simulate_input("scratch");
    settle(cx);
    click(cx, "plan-overlay-discard");
    assert!(drawn(cx, "plan-overlay-preview"));
    click(cx, "plan-overlay-accept");
    assert_eq!(
        posts(&t),
        [(
            "plan".into(),
            json!({ "requestId": "plan-1", "decision": { "kind": "accept" } })
        )]
    );
}

#[test]
fn rejecting_and_dismissing_the_plan_post_their_rejects() {
    for (button, decision, msg) in [
        (
            "plan-overlay-reject",
            json!({ "kind": "reject" }),
            "Plan rejected \u{2014} keep iterating",
        ),
        (
            "plan-overlay-close",
            json!({ "kind": "reject", "message": "User dismissed the plan." }),
            "Plan dismissed \u{2014} still in plan mode",
        ),
    ] {
        let t = plan_fixture();
        let mut app = app();
        let (host, cx) = open(&mut app, t.clone());
        let b = cx.debug_bounds(button).expect("drawn");
        cx.simulate_click(b.center(), Modifiers::none());
        settle(cx);
        assert_eq!(
            posts(&t),
            [(
                "plan".into(),
                json!({ "requestId": "plan-1", "decision": decision })
            )]
        );
        assert_eq!(toast(&host, cx).as_deref(), Some(msg));
    }
}

#[test]
fn the_plan_minimizes_to_a_pill_and_ignores_escape() {
    let t = plan_fixture();
    let mut app = app();
    let (_, cx) = open(&mut app, t.clone());
    arm(cx);
    keys(cx, "escape");
    assert!(drawn(cx, "plan-overlay"));
    click(cx, "plan-overlay-minimize");
    assert!(!drawn(cx, "plan-overlay"));
    click(cx, "plan-overlay-restore");
    assert!(drawn(cx, "plan-overlay"));
    assert!(posts(&t).is_empty());
}

#[test]
fn the_banner_exits_plan_mode() {
    let t = FixturePrompts::new("s1");
    t.update(|s| s.permission_mode = Some(json!("plan")));
    let mut app = app();
    let (_, cx) = open(&mut app, t.clone());
    assert!(drawn(cx, "plan-mode-banner"));
    click(cx, "plan-mode-exit");
    assert_eq!(posts(&t), [("mode".into(), json!({ "mode": "default" }))]);
    assert!(!drawn(cx, "plan-mode-banner"));
}

// ---- The elicitation ------------------------------------------------------

fn type_into(cx: &mut VisualTestContext, selector: &'static str, text: &str) {
    click(cx, selector);
    cx.simulate_input(text);
    settle(cx);
}

#[test]
fn the_elicitation_form_validates_then_submits() {
    let t = FixturePrompts::new("s1");
    t.event(samples::elicitation_form("e1"));
    let mut app = app();
    let (host, cx) = open(&mut app, t.clone());
    assert!(drawn(cx, "mcp-elicitation-modal"));
    assert!(drawn(cx, "mcp-elicitation-server"));
    // Required fields empty: the errors show, nothing is sent.
    click(cx, "mcp-elicitation-submit");
    assert!(posts(&t).is_empty());
    assert!(drawn(cx, "mcp-elicitation-error-title"));
    assert!(drawn(cx, "mcp-elicitation-error-priority"));
    // Typing clears that field's error.
    type_into(cx, "mcp-elicitation-field-title", "Port");
    assert!(!drawn(cx, "mcp-elicitation-error-title"));
    click(cx, "mcp-elicitation-field-priority");
    click(cx, "mcp-elicitation-option-priority-3");
    click(cx, "mcp-elicitation-option-labels-2");
    type_into(cx, "mcp-elicitation-field-estimate", "5");
    let p = prompts(&host, cx);
    let errors = cx.read(|cx| {
        p.overlays
            .read(cx)
            .elicitation()
            .map(|v| v.read(cx).form().errors.clone())
    });
    assert_eq!(errors, Some(Vec::new()));
    click(cx, "mcp-elicitation-submit");
    assert_eq!(
        posts(&t),
        [(
            "elicitation".into(),
            json!({
                "requestId": "e1",
                "decision": {
                    "action": "accept",
                    "content": { "title": "Port", "priority": "high", "estimate": 5, "labels": ["port"], "notify": true }
                }
            })
        )]
    );
    assert!(!drawn(cx, "mcp-elicitation-modal"));
}

#[test]
fn a_bad_number_and_a_short_title_block_the_submit() {
    let t = FixturePrompts::new("s1");
    t.event(samples::elicitation_form("e1"));
    let mut app = app();
    let (_, cx) = open(&mut app, t.clone());
    type_into(cx, "mcp-elicitation-field-title", "ab");
    click(cx, "mcp-elicitation-field-priority");
    click(cx, "mcp-elicitation-option-priority-1");
    type_into(cx, "mcp-elicitation-field-estimate", "99");
    click(cx, "mcp-elicitation-submit");
    assert!(posts(&t).is_empty());
    assert!(drawn(cx, "mcp-elicitation-error-title"));
    assert!(drawn(cx, "mcp-elicitation-error-estimate"));
    assert!(!drawn(cx, "mcp-elicitation-error-priority"));
}

#[test]
fn declining_and_escape_answer_the_elicitation() {
    let t = FixturePrompts::new("s1");
    t.event(samples::elicitation_form("e1"));
    t.event(samples::elicitation_form("e2"));
    let mut app = app();
    let (_, cx) = open(&mut app, t.clone());
    assert!(drawn(cx, "mcp-elicitation-queue-count"));
    click(cx, "mcp-elicitation-decline");
    assert_eq!(
        posts(&t),
        [(
            "elicitation".into(),
            json!({ "requestId": "e1", "decision": { "action": "decline" } })
        )]
    );
    t.clear_effects();
    // CC 2.1.327: deliberate Esc on the newly appeared queued elicitation cancels immediately.
    keys(cx, "escape");
    assert_eq!(
        posts(&t),
        [(
            "elicitation".into(),
            json!({ "requestId": "e2", "decision": { "action": "cancel" } })
        )]
    );
}

#[test]
fn the_url_variant_opens_the_link_and_accepts() {
    let t = FixturePrompts::new("s1");
    t.event(samples::elicitation_url("e1", Some("el-1")));
    let mut app = app();
    let (_, cx) = open(&mut app, t.clone());
    assert!(drawn(cx, "mcp-elicitation-host"));
    click(cx, "mcp-elicitation-open");
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://github.com/login/oauth/authorize?client_id=abc")
    );
    assert_eq!(
        posts(&t),
        [(
            "elicitation".into(),
            json!({ "requestId": "e1", "decision": { "action": "accept" } })
        )]
    );
}

#[test]
fn a_url_without_an_elicitation_id_waits_for_done() {
    let t = FixturePrompts::new("s1");
    t.event(samples::elicitation_url("e1", None));
    let mut app = app();
    let (_, cx) = open(&mut app, t.clone());
    click(cx, "mcp-elicitation-open");
    assert!(cx.opened_url().is_some());
    assert!(posts(&t).is_empty());
    assert!(drawn(cx, "mcp-elicitation-done"));
    click(cx, "mcp-elicitation-done");
    assert_eq!(
        posts(&t),
        [(
            "elicitation".into(),
            json!({ "requestId": "e1", "decision": { "action": "accept" } })
        )]
    );
}

#[test]
fn an_unsafe_link_is_not_offered() {
    let t = FixturePrompts::new("s1");
    let mut req = samples::elicitation_url("e1", Some("el-1"));
    req["url"] = json!("javascript:alert(1)");
    t.event(req);
    let mut app = app();
    let (_, cx) = open(&mut app, t.clone());
    assert!(drawn(cx, "mcp-elicitation-unsafe-url"));
    click(cx, "mcp-elicitation-open");
    assert!(cx.opened_url().is_none());
    assert!(posts(&t).is_empty());
}

#[test]
fn the_elicitation_waits_while_a_permission_card_is_up() {
    let t = FixturePrompts::new("s1");
    t.event(samples::elicitation_form("e1"));
    t.event(samples::permission_bash("p1"));
    let mut app = app();
    let (_, cx) = open(&mut app, t.clone());
    assert!(drawn(cx, "permission-modal"));
    assert!(!drawn(cx, "mcp-elicitation-modal"));
    click(cx, "permission-allow-once");
    assert!(drawn(cx, "mcp-elicitation-modal"));
}

#[test]
fn the_elicitation_select_is_a_named_combobox_and_listbox() {
    probe::enable();
    let t = FixturePrompts::new("s1");
    t.event(samples::elicitation_form("e1"));
    let mut app = app();
    let (_, cx) = open(&mut app, t.clone());

    let trigger = cx
        .update(|window, _| probe::find(window, "mcp-elicitation-field-priority"))
        .expect("priority trigger");
    assert_eq!(trigger.role(), Some(Role::ComboBox));
    assert_eq!(trigger.name(), Some("Priority"));
    assert_eq!(trigger.value(), Some("Choose\u{2026}"));
    assert_eq!(trigger.expanded(), Some(false));
    assert!(
        cx.update(|window, _| probe::find(window, "mcp-elicitation-field-priority-list"))
            .is_none(),
        "closed: no listbox"
    );

    click(cx, "mcp-elicitation-field-priority");
    let trigger = cx
        .update(|window, _| probe::find(window, "mcp-elicitation-field-priority"))
        .expect("priority trigger");
    assert_eq!(trigger.expanded(), Some(true));
    let list = cx
        .update(|window, _| probe::find(window, "mcp-elicitation-field-priority-list"))
        .expect("priority listbox");
    assert_eq!(list.role(), Some(Role::ListBox));
    assert_eq!(list.name(), Some("Priority"));

    for (i, label) in ["Choose\u{2026}", "Low", "Medium", "High"]
        .into_iter()
        .enumerate()
    {
        let id = format!("mcp-elicitation-option-priority-{i}");
        let opt = cx
            .update(|window, _| probe::find(window, &id))
            .unwrap_or_else(|| panic!("{id} drawn"));
        assert_eq!(opt.role(), Some(Role::ListBoxOption));
        assert_eq!(opt.name(), Some(label));
    }

    click(cx, "mcp-elicitation-option-priority-2");
    assert!(
        cx.update(|window, _| probe::find(window, "mcp-elicitation-field-priority-list"))
            .is_none(),
        "picking closes the listbox"
    );
    let trigger = cx
        .update(|window, _| probe::find(window, "mcp-elicitation-field-priority"))
        .expect("priority trigger");
    assert_eq!(trigger.value(), Some("Medium"));
    assert_eq!(trigger.expanded(), Some(false));
}

#[test]
fn the_elicitation_select_supports_keyboard_navigation_and_submits() {
    probe::enable();
    let t = FixturePrompts::new("s1");
    t.event(samples::elicitation_form("e1"));
    let mut app = app();
    let (host, cx) = open(&mut app, t.clone());

    type_into(cx, "mcp-elicitation-field-title", "Port");

    // Focus the Priority select trigger and open it with Down.
    let p = prompts(&host, cx);
    cx.update(|window, cx| {
        let v = p.overlays.read(cx).elicitation().cloned().expect("shown");
        let handle = v
            .read(cx)
            .select("priority")
            .expect("priority select")
            .focus_handle()
            .clone();
        window.focus(&handle, cx);
    });
    settle(cx);

    // Down opens the list (active on 0 = "Choose…"); Down, Down moves to 2 = "Medium".
    keys(cx, "down down down");
    assert!(drawn(cx, "mcp-elicitation-field-priority-list"));

    // Escape closes the open select without cancelling the elicitation modal.
    arm(cx);
    keys(cx, "escape");
    assert!(!drawn(cx, "mcp-elicitation-field-priority-list"));
    assert!(drawn(cx, "mcp-elicitation-modal"));
    assert!(posts(&t).is_empty());

    // Open again with Space, move to "Medium" (index 2) and pick with Enter.
    keys(cx, "space down down enter");
    assert!(!drawn(cx, "mcp-elicitation-field-priority-list"));
    let trigger = cx
        .update(|window, _| probe::find(window, "mcp-elicitation-field-priority"))
        .expect("priority trigger");
    assert_eq!(trigger.value(), Some("Medium"));

    click(cx, "mcp-elicitation-submit");
    assert_eq!(
        posts(&t),
        [(
            "elicitation".into(),
            json!({
                "requestId": "e1",
                "decision": {
                    "action": "accept",
                    "content": { "title": "Port", "priority": "medium", "notify": true }
                }
            })
        )]
    );
}

#[test]
fn choosing_the_empty_placeholder_clears_an_enum_field() {
    let t = FixturePrompts::new("s1");
    t.event(samples::elicitation_form("e1"));
    let mut app = app();
    let (_, cx) = open(&mut app, t.clone());

    type_into(cx, "mcp-elicitation-field-title", "Port");
    click(cx, "mcp-elicitation-field-priority");
    click(cx, "mcp-elicitation-option-priority-1");
    // Re-open and pick "Choose…" (option 0) to clear it again.
    click(cx, "mcp-elicitation-field-priority");
    click(cx, "mcp-elicitation-option-priority-0");
    click(cx, "mcp-elicitation-submit");
    assert!(posts(&t).is_empty());
    assert!(drawn(cx, "mcp-elicitation-error-priority"));
}

// ---- AskUserQuestion ------------------------------------------------------

#[test]
fn the_live_ask_answers_two_questions_inline() {
    let t = FixturePrompts::with("s1", false, Some("Port the shell"));
    t.event(samples::ask_two("a1"));
    let mut app = app();
    let (_, cx) = open(&mut app, t.clone());
    assert!(drawn(cx, "ask-user-question-inline"));
    assert!(drawn(cx, "ask-session-label"));
    assert!(drawn(cx, "ask-tab-0") && drawn(cx, "ask-tab-1"));
    assert!(!drawn(cx, "ask-minimize"));
    // Q1, single-select: "Other" with text (its field takes focus).
    click(cx, "ask-option-other");
    assert!(drawn(cx, "ask-other-input"));
    cx.simulate_input("  Redis  ");
    settle(cx);
    click(cx, "ask-next");
    // Q2, multi-select: two picks.
    assert!(drawn(cx, "ask-multiselect-badge"));
    click(cx, "ask-option-0");
    click(cx, "ask-option-2");
    click(cx, "ask-submit");
    assert_eq!(
        posts(&t),
        [(
            "ask-answer".into(),
            json!({ "requestId": "a1", "answers": [{ "label": null, "custom": "Redis" }, { "selected": ["Chat", "Files"] }] })
        )]
    );
    assert!(!drawn(cx, "ask-user-question-inline"));
}

#[test]
fn the_live_ask_takes_no_keys_and_cancels_with_empty_answers() {
    let t = FixturePrompts::new("s1");
    t.event(samples::ask_two("a1"));
    let mut app = app();
    let (host, cx) = open(&mut app, t.clone());
    arm(cx);
    keys(cx, "1 enter escape");
    assert!(posts(&t).is_empty());
    assert!(drawn(cx, "ask-user-question-inline"));
    // The card itself ignores the modal's keys inline.
    let p = prompts(&host, cx);
    let taken = cx.update(|_, cx| {
        let v = p.inline.read(cx).view().cloned().expect("shown");
        v.update(cx, |v, cx| v.key(AskKey::Digit(1), false, cx))
    });
    assert!(!taken);
    click(cx, "ask-cancel");
    assert_eq!(
        posts(&t),
        [(
            "ask-answer".into(),
            json!({ "requestId": "a1", "answers": [] })
        )]
    );
}

#[test]
fn a_resurrected_ask_sends_its_answers_as_a_prompt() {
    let t = FixturePrompts::new("s1");
    let mut app = app();
    let (host, cx) = open(&mut app, t.clone());
    let input = json!({ "questions": samples::ask_two("old")["questions"].clone() });
    let p = prompts(&host, cx);
    let live = cx.update(|_, cx| p.reopen_ask("toolu_old", &input, cx));
    assert!(!live);
    settle(cx);
    assert!(drawn(cx, "ask-backdrop"));
    assert!(drawn(cx, "ask-minimize"));
    // The modal's keys: 1 picks, Enter goes on, then submits.
    keys(cx, "1 enter 2 3 enter");
    let questions = questions_of(input.get("questions"));
    let answers = [
        AskAnswer {
            label: Some(Some("SQLite".into())),
            ..Default::default()
        },
        AskAnswer {
            selected: Some(vec!["Git".into(), "Files".into()]),
            ..Default::default()
        },
    ];
    let text = format_ask_as_prompt(&questions, &answers);
    let sent = posts(&t);
    assert!(!sent.is_empty());
    assert!(
        sent.iter().any(|(_, body)| body
            .as_object()
            .is_some_and(|m| m.values().any(|v| *v == json!(text)))),
        "{sent:?} carries {text:?}"
    );
    assert!(sent.iter().all(|(path, _)| path != "ask-answer"));
    assert!(!drawn(cx, "ask-backdrop"));
}

#[test]
fn escape_and_the_backdrop_close_the_resurrected_ask() {
    let t = FixturePrompts::new("s1");
    let mut app = app();
    let (host, cx) = open(&mut app, t.clone());
    let input = json!({ "questions": samples::ask_two("old")["questions"].clone() });
    let p = prompts(&host, cx);
    cx.update(|_, cx| p.reopen_ask("toolu_old", &input, cx));
    settle(cx);
    keys(cx, "escape");
    assert!(!drawn(cx, "ask-backdrop"));
    cx.update(|_, cx| p.reopen_ask("toolu_old", &input, cx));
    settle(cx);
    let b = cx.debug_bounds("ask-backdrop").expect("drawn");
    cx.simulate_click(
        gpui::point(b.origin.x + px(4.), b.origin.y + px(4.)),
        Modifiers::none(),
    );
    settle(cx);
    assert!(!drawn(cx, "ask-backdrop"));
    assert!(posts(&t).is_empty());
}

#[test]
fn the_resurrected_ask_waits_for_the_live_one_and_reopen_finds_the_live_one() {
    let t = FixturePrompts::new("s1");
    t.event(samples::ask_two("a1"));
    let mut app = app();
    let (host, cx) = open(&mut app, t.clone());
    let p = prompts(&host, cx);
    let input = json!({ "questions": samples::ask_two("old")["questions"].clone() });
    // The live ask's own row: it's already inline.
    assert!(cx.update(|_, cx| p.reopen_ask("toolu_a1", &input, cx)));
    // Another: kept, but not shown while the live one is up.
    assert!(!cx.update(|_, cx| p.reopen_ask("toolu_old", &input, cx)));
    settle(cx);
    assert!(!drawn(cx, "ask-backdrop"));
    click(cx, "ask-cancel");
    assert!(drawn(cx, "ask-backdrop"));
    // An input that isn't a question set: a toast.
    assert!(!cx.update(|_, cx| p.reopen_ask("toolu_x", &json!({ "nope": 1 }), cx)));
    assert_eq!(
        toast(&host, cx).as_deref(),
        Some("Couldn't recover the question \u{2014} input shape unknown")
    );
}

#[test]
fn the_preview_pane_follows_the_picked_option() {
    let t = FixturePrompts::new("s1");
    t.event(json!({
        "type": "ask_user_question",
        "requestId": "a1",
        "toolUseId": "toolu_a1",
        "questions": [{
            "question": "Which layout?",
            "header": "Layout",
            "options": [
                { "label": "Cards", "description": "", "preview": "<div class=\"grid\">cards</div>" },
                { "label": "List", "description": "", "preview": "+------+\n| row  |\n+------+" },
                { "label": "Bare", "description": "" }
            ],
            "multiSelect": false
        }]
    }));
    let mut app = app();
    let (host, cx) = open(&mut app, t.clone());
    let focused = |host: &Entity<Host>, cx: &mut VisualTestContext| {
        let p = prompts(host, cx);
        cx.read(|cx| {
            p.inline
                .read(cx)
                .view()
                .map(|v| v.read(cx).form().focused_option)
        })
    };
    assert!(drawn(cx, "ask-preview"));
    // The HTML preview's canvas (U08b; `ask_preview_view.rs` reads it).
    assert!(drawn(cx, "ask-preview-html"));
    click(cx, "ask-option-1");
    assert_eq!(focused(&host, cx), Some(1));
    assert!(drawn(cx, "ask-preview-text"));
    assert!(!drawn(cx, "ask-preview-html"));
    // An option without a preview falls back to the first one's.
    click(cx, "ask-option-2");
    assert_eq!(focused(&host, cx), Some(2));
    assert!(drawn(cx, "ask-preview-html"));
    click(cx, "ask-submit");
    assert_eq!(
        posts(&t),
        [(
            "ask-answer".into(),
            json!({ "requestId": "a1", "answers": [{ "label": "Bare" }] })
        )]
    );
}

/// GF144: "Open link" goes through the app's routing for link clicks
/// (Settings > Link target), once, and the prompt still answers or waits.
#[test]
fn open_link_goes_through_the_apps_link_routing() {
    for (id, posted) in [(Some("el-1"), 1), (None, 0)] {
        let t = FixturePrompts::new("s1");
        t.event(samples::elicitation_url("e1", id));
        let mut app = app();
        let (_, cx) = open(&mut app, t.clone());
        let routed: std::rc::Rc<std::cell::RefCell<Vec<String>>> = Default::default();
        let log = routed.clone();
        cx.update(|_, cx| {
            claudius_context_menu::set_click_opener(
                Some(std::rc::Rc::new(move |url: &str, _: &mut gpui::App| {
                    log.borrow_mut().push(url.to_owned())
                })),
                cx,
            )
        });
        click(cx, "mcp-elicitation-open");
        assert_eq!(
            *routed.borrow(),
            ["https://github.com/login/oauth/authorize?client_id=abc"]
        );
        assert_eq!(cx.opened_url(), None);
        assert_eq!(posts(&t).len(), posted);
        assert_eq!(drawn(cx, "mcp-elicitation-done"), id.is_none());
    }
}

/// GF282: the question card's small parts have the web's `title`s.
#[test]
fn the_question_card_explains_its_parts() {
    fn says(cx: &mut VisualTestContext, selector: &'static str, title: &str) {
        let at = cx.debug_bounds(selector).expect(selector).center();
        cx.simulate_mouse_move(at, None, Modifiers::default());
        settle(cx);
        cx.executor().advance_clock(Duration::from_millis(600));
        settle(cx);
        let tooltip: &'static str = format!("tooltip: {title}").leak();
        assert!(drawn(cx, tooltip), "{selector}");
    }
    let t = FixturePrompts::with("s1", false, Some("Port the shell"));
    t.event(samples::ask_two("a1"));
    let mut app = app();
    let (_, cx) = open(&mut app, t.clone());
    says(cx, "ask-session-label", "From session: Port the shell");
    says(cx, "ask-cancel", "Cancel \u{2014} declines the question");
    click(cx, "ask-tab-1");
    says(
        cx,
        "ask-multiselect-badge",
        "This question accepts multiple answers",
    );
}
