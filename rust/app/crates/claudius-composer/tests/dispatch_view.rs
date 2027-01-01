//! The composer's slash dispatch (U07d, U10c) in a headless GPUI window,
//! over a target whose session has a pending ask or a running turn: a send
//! declines the ask first; "Message queued." is announced (100 ms later,
//! for 5 s) while a turn runs; an SDK command goes out flagged as a slash
//! command; `/color red` recolours the prompt and saves it; `/clear` makes
//! a new session and remembers the old one; `/help compact` asks the host
//! for the help overlay on `compact`; an unknown command toasts and sends
//! nothing; a path goes out as text. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_chat::source::TranscriptChange;
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::state::{ChatState, Prompt};
use claudius_composer::dispatch::Host;
use claudius_composer::{ComposerEvent, ComposerTarget, ComposerView, SessionCall};
use claudius_gpui_theme::ThemeName;
use claudius_theme::prompt::PromptColor;
use futures::channel::{mpsc, oneshot};
use gpui::{Entity, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

const S1: &str = "dispatch-s1";

/// The spec's `/api/plugins/reload` answers (:86-107): with `force=1`, the
/// reload applied; without, held, with one MCP server it would add.
const RELOAD_APPLIED: &str = r#"{"plugins":[],"mcpServers":[],"error_count":0,"held":false}"#;
const RELOAD_HELD: &str = r#"{"plugins":[],"mcpServers":[],"error_count":0,"held":true,"cache_impact":{"mcp_servers_added":["docs-server"],"mcp_servers_removed":[],"lsp_tool_change":null}}"#;

/// A session the test shapes, and everything the composer asked of it.
struct Target {
    state: Mutex<ChatState>,
    calls: Mutex<Vec<SessionCall>>,
    fetches: Mutex<Vec<FetchRequest>>,
    feed: Mutex<Vec<mpsc::UnboundedSender<TranscriptChange>>>,
}

impl Target {
    fn new(f: impl FnOnce(&mut ChatState)) -> Arc<Target> {
        let mut s = ChatState::new("tab");
        s.session_id = Some(S1.into());
        s.ready = true;
        s.slash_commands = vec!["compact".into(), "clear".into()];
        f(&mut s);
        Arc::new(Target {
            state: Mutex::new(s),
            calls: Mutex::new(Vec::new()),
            fetches: Mutex::new(Vec::new()),
            feed: Mutex::new(Vec::new()),
        })
    }

    fn calls(&self) -> Vec<SessionCall> {
        self.calls.lock().unwrap().clone()
    }

    fn fetched(&self, method: &str, url: &str) -> Option<Option<String>> {
        self.fetches
            .lock()
            .unwrap()
            .iter()
            .find(|r| r.method == method && r.url == url)
            .map(|r| r.body.clone())
    }
}

impl ComposerTarget for Target {
    fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        let s = self.state.lock().unwrap();
        if s.session_id.as_deref() != Some(session_id) {
            return false;
        }
        f(&s);
        true
    }

    fn subscribe(&self) -> mpsc::UnboundedReceiver<TranscriptChange> {
        let (tx, rx) = mpsc::unbounded();
        self.feed.lock().unwrap().push(tx);
        rx
    }

    fn call(&self, _session_id: &str, call: SessionCall) -> oneshot::Receiver<Value> {
        self.calls.lock().unwrap().push(call.clone());
        let (tx, rx) = oneshot::channel();
        let v = match call {
            SessionCall::Send { .. } => json!({"ok": true}),
            SessionCall::CreateNewSession => json!("dispatch-s2"),
            SessionCall::RenameTitle { .. }
            | SessionCall::SetGoal { .. }
            | SessionCall::EnterPlan => json!({"ok": true}),
            _ => return rx,
        };
        let _ = tx.send(v);
        rx
    }

    fn fetch(&self, req: FetchRequest) -> oneshot::Receiver<FetchOutcome> {
        let body = if req.url.ends_with("/prompt-color") && req.method == "GET" {
            "{\"color\":null}"
        } else if req.url.ends_with("/commands") {
            "{\"commands\":[]}"
        } else if req.url.starts_with("/api/plugins/reload") {
            // sdk-update-0.3.268-reload-plugins-hold.spec.ts:83-108: held
            // unless `force=1`.
            if req.url.contains("force=1") {
                RELOAD_APPLIED
            } else {
                RELOAD_HELD
            }
        } else {
            "{}"
        };
        self.fetches.lock().unwrap().push(req);
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(FetchOutcome::Response {
            status: 200,
            body: body.into(),
        });
        rx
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

/// The composer over `target`, bound to its session, and the host events
/// it emits.
fn open<'a>(
    app: &'a mut TestAppContext,
    target: &Arc<Target>,
) -> (
    Entity<ComposerView>,
    Arc<Mutex<Vec<Host>>>,
    &'a mut VisualTestContext,
) {
    let t: Arc<dyn ComposerTarget> = target.clone();
    let (view, cx) =
        app.add_window_view(|window, cx| ComposerView::new(t, ThemeName::Dark, window, cx));
    cx.simulate_resize(size(px(900.), px(600.)));
    let hosts = Arc::new(Mutex::new(Vec::new()));
    let h = hosts.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, e: &ComposerEvent, _| {
            let ComposerEvent::Host(host) = e else {
                return;
            };
            h.lock().unwrap().push(host.clone());
        })
        .detach();
    });
    view.update_in(cx, |v, window, cx| v.set_session(Some(S1), window, cx));
    settle(cx);
    (view, hosts, cx)
}

fn send(cx: &mut VisualTestContext, text: &str) {
    cx.simulate_input(text);
    settle(cx);
    cx.simulate_keystrokes("enter");
    settle(cx);
}

/// A one-word command: the slash picker's Enter takes the confident
/// match (`/clear ` in the box), the next Enter sends it.
fn send_word(cx: &mut VisualTestContext, text: &str) {
    send(cx, text);
    cx.simulate_keystrokes("enter");
    settle(cx);
}

/// The Send button (no picker keys in the way).
fn send_button(view: &Entity<ComposerView>, cx: &mut VisualTestContext, text: &str) {
    cx.simulate_input(text);
    settle(cx);
    view.update_in(cx, |v, window, cx| v.submit(window, cx));
    settle(cx);
}

fn sends(t: &Target) -> Vec<(String, claudius_client::queue::SendOpts)> {
    t.calls()
        .into_iter()
        .filter_map(|c| match c {
            SessionCall::Send { text, opts, .. } => Some((text, opts)),
            _ => None,
        })
        .collect()
}

fn toast(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, cx| view.read(cx).toast().map(str::to_owned))
}

fn box_text(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| view.read(cx).model().value().to_owned())
}

#[test]
fn a_pending_ask_is_declined_on_send() {
    let t = Target::new(|s| s.pending_asks.push(Prompt(json!({"requestId": "ask-1"}))));
    let mut app = app();
    let (_view, _, cx) = open(&mut app, &t);
    send(cx, "move on");
    let calls = t.calls();
    assert_eq!(
        calls[0],
        SessionCall::SubmitAskAnswer {
            request_id: "ask-1".into(),
            answers: json!([])
        }
    );
    assert!(matches!(&calls[1], SessionCall::Send { text, .. } if text == "move on"));
}

/// The Send button reads the session's facts too (no Enter before it).
#[test]
fn the_send_button_declines_a_pending_ask_too() {
    let t = Target::new(|s| s.pending_asks.push(Prompt(json!({"requestId": "ask-2"}))));
    let mut app = app();
    let (view, _, cx) = open(&mut app, &t);
    send_button(&view, cx, "moving on");
    let calls = t.calls();
    assert_eq!(
        calls[0],
        SessionCall::SubmitAskAnswer {
            request_id: "ask-2".into(),
            answers: json!([])
        }
    );
    assert!(matches!(&calls[1], SessionCall::Send { text, .. } if text == "moving on"));
}

#[test]
fn message_queued_is_announced_while_a_turn_runs() {
    let t = Target::new(|s| s.pending = true);
    let mut app = app();
    let (view, _, cx) = open(&mut app, &t);
    let said = |view: &Entity<ComposerView>, cx: &mut VisualTestContext| {
        cx.update(|_, cx| view.read(cx).model().announcement().to_owned())
    };
    send(cx, "after this");
    assert_eq!(sends(&t)[0].0, "after this");
    // Emptied first, spoken 100 ms later, emptied again after 5 s.
    assert_eq!(said(&view, cx), "");
    cx.executor().advance_clock(Duration::from_millis(100));
    settle(cx);
    assert_eq!(said(&view, cx), "Message queued.");
    cx.executor().advance_clock(Duration::from_millis(4900));
    settle(cx);
    assert_eq!(said(&view, cx), "Message queued.");
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx);
    assert_eq!(said(&view, cx), "");
}

#[test]
fn an_idle_send_announces_nothing() {
    let t = Target::new(|_| {});
    let mut app = app();
    let (view, _, cx) = open(&mut app, &t);
    send(cx, "hello");
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).model().announcement().to_owned()),
        ""
    );
}

#[test]
fn an_sdk_command_goes_out_flagged_as_a_slash_command() {
    let t = Target::new(|_| {});
    let mut app = app();
    let (view, _, cx) = open(&mut app, &t);
    send(cx, "/compact keep the tests");
    let s = sends(&t);
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].0, "/compact keep the tests");
    assert!(s[0].1.as_slash_command && s[0].1.reports_failure_inline);
    assert_eq!(box_text(&view, cx), "");
}

#[test]
fn color_red_recolours_the_prompt() {
    let t = Target::new(|_| {});
    let mut app = app();
    let (view, _, cx) = open(&mut app, &t);
    send(cx, "/color red");
    assert_eq!(
        cx.update(|_, cx| view.read(cx).model().prompt_color()),
        Some(PromptColor::Red)
    );
    assert_eq!(
        t.fetched("POST", &format!("/api/sessions/{S1}/prompt-color")),
        Some(Some("{\"color\":\"red\"}".into()))
    );
    assert_eq!(
        toast(&view, cx).as_deref(),
        Some("Session color set to: red")
    );
    assert!(sends(&t).is_empty());
    send(cx, "/color default");
    assert_eq!(
        cx.update(|_, cx| view.read(cx).model().prompt_color()),
        None
    );
    assert_eq!(toast(&view, cx).as_deref(), Some("Session color cleared"));
}

#[test]
fn clear_makes_a_new_session_and_remembers_the_old_one() {
    let t = Target::new(|_| {});
    let mut app = app();
    let (view, _, cx) = open(&mut app, &t);
    send_word(cx, "/clear");
    assert_eq!(t.calls(), [SessionCall::CreateNewSession]);
    assert_eq!(
        toast(&view, cx).as_deref(),
        Some("New session \u{2014} /rewind to return")
    );
    assert_eq!(box_text(&view, cx), "");
    assert_eq!(
        cx.update(|_, cx| view.read(cx).model().cleared_from("dispatch-s2")),
        Some(S1.to_owned())
    );
}

#[test]
fn help_compact_asks_the_host_for_the_help_overlay() {
    let t = Target::new(|_| {});
    let mut app = app();
    let (view, hosts, cx) = open(&mut app, &t);
    send(cx, "/help compact");
    send(cx, "/clear --help");
    send_word(cx, "/settings");
    assert_eq!(
        *hosts.lock().unwrap(),
        [
            Host::Help {
                topic: Some("compact".into())
            },
            Host::Help {
                topic: Some("clear".into())
            },
            Host::Navigate("/settings".into()),
        ]
    );
    assert!(t.calls().is_empty(), "nothing reached the session");
    assert_eq!(box_text(&view, cx), "");
}

#[test]
fn an_unknown_command_toasts_and_sends_nothing() {
    let t = Target::new(|_| {});
    let mut app = app();
    let (view, _, cx) = open(&mut app, &t);
    send_button(&view, cx, "/foo");
    assert!(t.calls().is_empty());
    assert_eq!(
        toast(&view, cx).as_deref(),
        Some("Unknown command: /foo \u{2014} type / to see what's available")
    );
    // GF1076: it is still there to correct.
    assert_eq!(box_text(&view, cx), "/foo");
}

#[test]
fn a_path_goes_out_as_text() {
    let t = Target::new(|_| {});
    let mut app = app();
    let (_view, _, cx) = open(&mut app, &t);
    send(cx, "/usr/bin/env ls");
    let s = sends(&t);
    assert_eq!(s[0].0, "/usr/bin/env ls");
    assert!(!s[0].1.as_slash_command);
}

/// The reload POSTs the composer made, in order.
fn reloads(t: &Target) -> Vec<String> {
    t.fetches
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r.method == "POST" && r.url.starts_with("/api/plugins/reload"))
        .map(|r| r.url.clone())
        .collect()
}

/// sdk-update-0.3.268-reload-plugins-hold, "'/reload-plugins' holds and
/// summarizes the impact; 'force' applies it" (:116-154), with the Send
/// button (`prompt-send`): the held answer's toast names the impact and
/// the forced command; `/reload-plugins force` sends `force=1`, and the
/// toast says it reloaded. The toast as drawn is the composer's polite
/// status (`composer-toast`), read from its node.
#[test]
fn reload_plugins_holds_then_force_applies_it() {
    let t = Target::new(|_| {});
    let mut app = app();
    claudius_a11y::probe::enable();
    let (view, _, cx) = open(&mut app, &t);
    let drawn_toast = |cx: &mut VisualTestContext| {
        cx.update(|window, _| claudius_a11y::probe::find(window, "composer-toast"))
            .and_then(|n| n.value().map(str::to_owned))
    };
    // :125-129: no `force` on the first reload.
    send_button(&view, cx, "/reload-plugins");
    assert_eq!(reloads(&t), [format!("/api/plugins/reload?sessionId={S1}")]);
    // :131-135.
    let held = drawn_toast(cx).expect("the toast");
    assert!(held.contains("Reload held"), "{held}");
    assert!(held.contains("+1 MCP server"), "{held}");
    assert!(held.contains("/reload-plugins force"), "{held}");
    assert_eq!(toast(&view, cx).as_deref(), Some(&*held));
    assert!(sends(&t).is_empty(), "nothing goes to the session");
    // :145-151: `force=1`.
    send_button(&view, cx, "/reload-plugins force");
    assert_eq!(
        reloads(&t),
        [
            format!("/api/plugins/reload?sessionId={S1}"),
            format!("/api/plugins/reload?sessionId={S1}&force=1"),
        ]
    );
    // :153.
    assert_eq!(drawn_toast(cx).as_deref(), Some("Plugins reloaded"));
    assert!(sends(&t).is_empty());
}

/// CC 2.1.345 (`tests/e2e/cc-parity-2.1.345-changelog.spec.ts`):
/// typing `/changelog` completes in the picker on the first Enter and
/// navigates to `/release-notes` on the second; the old `/release-notes`
/// name completes to `/changelog ` in the picker and runs directly when
/// typed past the picker; `/powerup` toasts the Changelog copy.
#[test]
fn changelog_and_release_notes_alias_complete_and_navigate() {
    let t = Target::new(|_| {});
    let mut app = app();
    let (view, hosts, cx) = open(&mut app, &t);

    // `/changelog`: first Enter completes to `/changelog `, second runs it.
    send(cx, "/changelog");
    assert_eq!(box_text(&view, cx), "/changelog ");
    assert!(hosts.lock().unwrap().is_empty());
    cx.simulate_keystrokes("enter");
    settle(cx);
    assert_eq!(
        *hosts.lock().unwrap(),
        [Host::Navigate("/release-notes".into())]
    );
    assert_eq!(box_text(&view, cx), "");

    // `/release-notes`: picker completes the old alias to `/changelog `.
    hosts.lock().unwrap().clear();
    send(cx, "/release-notes");
    assert_eq!(box_text(&view, cx), "/changelog ");
    assert!(hosts.lock().unwrap().is_empty());

    // Clear and type `/release-notes ` past the picker to run it directly.
    cx.simulate_keystrokes("cmd-a");
    settle(cx);
    cx.simulate_keystrokes("backspace");
    settle(cx);
    send(cx, "/release-notes ");
    assert_eq!(
        *hosts.lock().unwrap(),
        [Host::Navigate("/release-notes".into())]
    );
    assert_eq!(box_text(&view, cx), "");

    // `/powerup` opens `/release-notes` with the updated Changelog toast.
    hosts.lock().unwrap().clear();
    send_word(cx, "/powerup");
    assert_eq!(
        *hosts.lock().unwrap(),
        [Host::Navigate("/release-notes".into())]
    );
    assert_eq!(
        toast(&view, cx).as_deref(),
        Some("Feature tour lives on the Changelog page")
    );
    assert!(t.calls().is_empty(), "nothing reached the session");
}

/// cc-parity-2.1.347-logout-help, "`/logout` toasts the CLI sign-out and
/// points at Accounts for a Claudius profile" (:65-97): sending `/logout`
/// shows the toast mentioning `claude auth logout` and `Usage → Accounts`,
/// navigates to `/usage`, and sends nothing to the session.
#[test]
fn logout_toasts_cli_sign_out_and_navigates_to_usage() {
    let t = Target::new(|_| {});
    let mut app = app();
    claudius_a11y::probe::enable();
    let (view, hosts, cx) = open(&mut app, &t);
    send_button(&view, cx, "/logout");
    let shown = cx
        .update(|window, _| claudius_a11y::probe::find(window, "composer-toast"))
        .and_then(|n| n.value().map(str::to_owned))
        .expect("the logout toast");
    assert!(shown.contains("claude auth logout"), "{shown}");
    assert!(
        shown.contains("Claudius account profile in Usage \u{2192} Accounts"),
        "{shown}"
    );
    assert_eq!(toast(&view, cx).as_deref(), Some(&*shown));
    assert_eq!(*hosts.lock().unwrap(), [Host::Navigate("/usage".into())]);
    assert!(sends(&t).is_empty(), "nothing goes to the session");
}
