//! Several chats on screen at once (GF35 to GF42, GF46, GF105, GF393,
//! GF520): the split pane's and a pop-out's commands, buttons, keys, caps
//! and claims are their own chat's, and a session's text goes with it from
//! one pane to another. The whole shell over a held server. macOS (the
//! CoreText text system).

#![cfg(target_os = "macos")]

#[path = "support/resting_shell.rs"]
mod resting_shell;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use claudius_a11y::probe;
use claudius_app::chat_banners;
use claudius_app::data::TabStatus;
use claudius_app::nav::FocusLevel;
use claudius_app::pane::PaneId;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::Shell;
use claudius_app::split_view::{SplitPaneId, split_session_key};
use claudius_app::status::PICK_NOT_SENT;
use claudius_app::store::LocalStore;
use claudius_chat::verbose::Verbose;
use claudius_chat::view::{CardAction, PillAction, RowAction};
use claudius_client::AgentTodo;
use claudius_client::event::{JsObject, ServerEvent};
use claudius_client::state::{ChatState, RecapStatus, SessionRecap};
use claudius_composer::ComposerView;
use claudius_composer::model::Incoming;
use claudius_composer::view::FakeAudio;
use claudius_git::data::TransportGitData;
use claudius_notifications::fixture::{FixtureNotificationsData, row as note};
use claudius_overlays::{OverlaySources, TransportOverlayData};
use claudius_panels::goal::Banner;
use claudius_prompts::target::samples;
use claudius_settings::TransportSettingsData;
use claudius_status::picker::Pick;
use claudius_status::view::Popup;
use gpui::{
    Entity, ExternalPaths, FileDropEvent, Focusable as _, TestAppContext, VisualTestContext,
    WindowVisibility,
};
use resting_shell::gate::{Gated, Seen};
use resting_shell::*;
use serde_json::{Value, json};

/// Adds `events` to `session`'s stream.
fn stream(server: &Gated, session: &str, events: Value) {
    let path = format!("/api/sessions/{session}/stream");
    server.answer(move |r| {
        let at = r.url.split('?').next();
        (at == Some(path.as_str())).then(|| (200, events.clone()))
    });
}

fn overlays(shell: &Entity<Shell>, cx: &mut VisualTestContext, data: &Data) {
    let (server, rt) = (Arc::new(data.server.clone()), data.rt.handle().clone());
    let sources = OverlaySources {
        data: Arc::new(TransportOverlayData::new(server.clone(), rt.clone())),
        git: Arc::new(TransportGitData::new(server, rt)),
    };
    shell.update(cx, |s, cx| s.set_overlay_data(sources, cx));
}

fn composer(shell: &Entity<Shell>, cx: &mut VisualTestContext, at: PaneId) -> Entity<ComposerView> {
    cx.read(|cx| shell.read(cx).pane(at, cx).unwrap().composer)
        .expect("the pane's composer")
}

fn session(shell: &Entity<Shell>, cx: &mut VisualTestContext, at: PaneId) -> Option<String> {
    cx.read(|cx| shell.read(cx).pane(at, cx).unwrap().session(cx))
}

/// The pane's session once its chat is awake on it, its box bound to it.
fn live(shell: &Entity<Shell>, cx: &mut VisualTestContext, at: PaneId) -> Option<String> {
    cx.read(|cx| {
        let pane = shell.read(cx).pane(at, cx)?;
        let snap = pane.chat.as_ref()?.snapshot();
        let id = snap.state.session_id.clone().filter(|_| snap.state.ready)?;
        let bound = pane.composer?.read(cx).model().session_id() == Some(id.as_str());
        (snap.resting.is_none() && !snap.is_waking() && bound).then_some(id)
    })
}

fn text(shell: &Entity<Shell>, cx: &mut VisualTestContext, at: PaneId) -> String {
    let c = composer(shell, cx, at);
    cx.read(|cx| c.read(cx).model().value().to_owned())
}

fn toast(shell: &Entity<Shell>, cx: &mut VisualTestContext, at: PaneId) -> Option<String> {
    let c = composer(shell, cx, at);
    cx.read(|cx| c.read(cx).toast().map(str::to_owned))
}

fn focused(shell: &Entity<Shell>, cx: &mut VisualTestContext, at: PaneId) -> bool {
    let c = composer(shell, cx, at);
    cx.update(|window, cx| c.focus_handle(cx).contains_focused(window, cx))
}

/// Types `text` into `at`'s box (`cx` is its window's).
fn write(shell: &Entity<Shell>, cx: &mut VisualTestContext, at: PaneId, text: &str) {
    let c = composer(shell, cx, at);
    cx.update(|window, cx| {
        let f = c.focus_handle(cx);
        window.focus(&f, cx);
    });
    settle(cx);
    cx.simulate_input(text);
    settle(cx);
}

/// Sends `text` from `at`'s box.
fn say(shell: &Entity<Shell>, cx: &mut VisualTestContext, at: PaneId, text: &str) {
    let c = composer(shell, cx, at);
    c.update_in(cx, |c, window, cx| {
        c.append(text, window, cx);
        c.submit(window, cx);
    });
    settle(cx);
}

/// A message wakes the pane's tab.
fn wake(shell: &Entity<Shell>, cx: &mut VisualTestContext, at: PaneId, id: &str) {
    wait(cx, "the pane's box", |cx| {
        let pane = cx.read(|cx| shell.read(cx).pane(at, cx).unwrap());
        cx.read(|cx| {
            pane.composer
                .is_some_and(|c| c.read(cx).model().session_id() == Some(id))
        })
    });
    if live(shell, cx, at).is_none() {
        say(shell, cx, at, "hello");
    }
    wait(cx, "the pane awake", |cx| {
        live(shell, cx, at).as_deref() == Some(id)
    });
}

/// A in the main pane and B in the split one, both awake.
fn split<'a>(
    app: &'a mut TestAppContext,
    server: &Gated,
) -> (Arc<Data>, Entity<Shell>, &'a mut VisualTestContext) {
    let data = Data::new(server);
    let (shell, cx) = open(app, data.clone());
    overlays(&shell, cx, &data);
    wake(&shell, cx, PaneId::Main, A);
    shell.update(cx, |s, cx| s.open_in_split(B, cx));
    wake(&shell, cx, PaneId::Split, B);
    (data, shell, cx)
}

/// `id` in a window of its own.
fn pop_out(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    id: &str,
) -> (PaneId, VisualTestContext) {
    cx.update(|window, cx| {
        shell.update(cx, |s, cx| assert!(s.pop_out_session(id, window, cx)));
    });
    settle(cx);
    let window = cx.read(|cx| shell.read(cx).detached_window(id).unwrap().window);
    let mut own = VisualTestContext::from_window(window, cx);
    settle(&mut own);
    (PaneId::Window(window.window_id()), own)
}

/// The requests that change or start something, since `from`.
fn writes(server: &Gated, from: usize) -> Vec<Seen> {
    let log = server.log().into_iter().skip(from);
    log.filter(|r| r.method != "GET" && !r.url.ends_with("/prompt-draft"))
        .collect()
}

fn mode_posts(server: &Gated, id: &str) -> usize {
    server
        .seen("POST", &format!("/api/sessions/{id}/mode"))
        .len()
}

/// Every host acts on B in `at` and leaves A in the main pane alone. `cx`
/// is `at`'s window's.
fn hosts_act_on_their_pane(
    server: &Gated,
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    at: PaneId,
) {
    let from = server.log().len();
    // The hosts resolve their own pane.
    let ids = cx.read(|cx| {
        let s = shell.read(cx);
        [PaneId::Main, at].map(|p| s.pane(p, cx).unwrap().tab)
    });
    assert_eq!(ids, [Some(A.into()), Some(B.into())]);

    // An overlay.
    say(shell, cx, at, "/context");
    wait(cx, "the overlay", |cx| {
        cx.read(|cx| shell.read(cx).overlay_kind()).is_some()
    });
    assert_eq!(cx.read(|cx| shell.read(cx).overlay_pane()), at);
    wait(cx, "the overlay's read", |_| {
        !server
            .seen("GET", &format!("/api/sessions/{B}/context"))
            .is_empty()
    });
    shell.update_in(cx, |s, window, cx| s.close_overlay(window, cx));
    settle(cx);

    // What needs a rail says so in the split pane, which has none; a
    // pop-out's own rail opens its picker (GF44).
    say(shell, cx, at, "/advisor");
    if at == PaneId::Split {
        wait(cx, "the toast", |cx| toast(shell, cx, at).is_some());
        let what = "In the split pane, use /advisor <model> or /advisor off";
        assert_eq!(toast(shell, cx, at).as_deref(), Some(what));
    } else {
        wait(cx, "the picker", |cx| {
            cx.debug_bounds("model-picker-panel").is_some()
        });
        cx.simulate_keystrokes("escape");
        settle(cx);
        assert!(cx.debug_bounds("model-picker-panel").is_none());
    }
    assert_eq!(toast(shell, cx, PaneId::Main), None);

    // Shift+Tab.
    let before = (mode_posts(server, A), mode_posts(server, B));
    write(shell, cx, at, "");
    cx.simulate_keystrokes("shift-tab");
    settle(cx);
    wait(cx, "the mode", |_| mode_posts(server, B) == before.1 + 1);
    assert_eq!(mode_posts(server, A), before.0);

    // A transcript button's command, then its link.
    row(shell, cx, at, RowAction::RunCommand("/compact".into()));
    wait(cx, "the button's command", |_| {
        server.inputs(B).iter().any(|t| t == "/compact")
    });
    row(shell, cx, at, RowAction::Toast("copied".into()));
    assert_eq!(toast(shell, cx, at).as_deref(), Some("copied"));
    // A pill's, and a card's.
    let view = cx.read(|cx| shell.read(cx).pane_transcript(at, cx).unwrap());
    view.update_in(cx, |v, window, cx| {
        v.pill_act(PillAction::StepEffortDown, window, cx)
    });
    wait(cx, "the effort", |_| {
        !server
            .seen("POST", &format!("/api/sessions/{B}/effort"))
            .is_empty()
    });
    let ask = CardAction::ReopenAsk {
        tool_use_id: "t1".into(),
    };
    view.update_in(cx, |v, window, cx| v.act(ask, window, cx));
    settle(cx);
    let asks = cx.read(|cx| {
        [PaneId::Main, at].map(|p| {
            let prompts = shell.read(cx).pane(p, cx).unwrap().prompts;
            prompts.is_some_and(|p| p.overlays.read(cx).resurrected().is_some())
        })
    });
    assert_eq!(asks, [false, true]);
    let prompts = cx.read(|cx| shell.read(cx).pane(at, cx).unwrap().prompts.unwrap());
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert!(cx.read(|cx| prompts.overlays.read(cx).resurrected().is_none()));
    row(
        shell,
        cx,
        at,
        RowAction::Navigate("/?session=forked".into()),
    );
    wait(cx, "the fork in the pane", |cx| {
        live(shell, cx, at).as_deref() == Some("forked")
    });

    // `/clear`: a new chat, which the next message goes to.
    say(shell, cx, at, "/clear");
    wait(cx, "the new chat", |cx| {
        live(shell, cx, at).is_some_and(|id| id.starts_with("fresh-"))
    });
    let fresh = session(shell, cx, at).unwrap();
    say(shell, cx, at, "to the new one");
    wait(cx, "the message", |_| {
        server.inputs(&fresh).iter().any(|t| t == "to the new one")
    });

    assert_eq!(session(shell, cx, PaneId::Main).as_deref(), Some(A));
    let to_a = writes(server, from);
    let to_a: Vec<_> = to_a.iter().filter(|r| r.url.contains(A)).collect();
    assert!(to_a.is_empty(), "A was touched: {to_a:?}");
}

fn row(shell: &Entity<Shell>, cx: &mut VisualTestContext, at: PaneId, action: RowAction) {
    let view = cx.read(|cx| shell.read(cx).pane_transcript(at, cx));
    view.expect("the pane's transcript")
        .update_in(cx, |v, window, cx| v.row_action(action, Some(window), cx));
    settle(cx);
}

fn with_modes() -> Gated {
    let server = Gated::new();
    let ask = json!({"questions": samples::ask_two("old")["questions"].clone()});
    let message = json!({
        "type": "assistant", "uuid": "m1",
        "message": {"id": "msg_1", "role": "assistant", "model": "claude-opus-5-6", "content": [
            {"type": "tool_use", "id": "t1", "name": "AskUserQuestion", "input": ask},
        ]},
    });
    for id in [A, B] {
        stream(
            &server,
            id,
            json!([
                {"type": "mode_changed", "mode": "default"},
                {"type": "sdk", "message": message},
            ]),
        );
    }
    server
}

/// The server's list names A alone, live.
fn lists_a(server: &Gated) {
    server.answer(|r| {
        let list = r.method == "GET" && r.url.split('?').next() == Some("/api/sessions");
        list.then(|| (200, json!([{"id": A, "status": "idle"}])))
    });
}

/// GF35, GF36, GF37, GF38.
#[test]
fn the_split_pane_acts_on_its_own_chat() {
    let server = with_modes();
    let mut app = app();
    let (_data, shell, cx) = split(&mut app, &server);
    hosts_act_on_their_pane(&server, &shell, cx, PaneId::Split);
}

/// GF39, GF40.
#[test]
fn a_pop_out_acts_on_its_own_chat_and_docks_the_one_it_shows() {
    let server = with_modes();
    lists_a(&server);
    let mut app = app();
    let data = Data::new(&server);
    let (shell, cx) = open(&mut app, data.clone());
    overlays(&shell, cx, &data);
    wake(&shell, cx, PaneId::Main, A);
    let (at, mut own) = pop_out(&shell, cx, B);
    wake(&shell, &mut own, at, B);
    hosts_act_on_their_pane(&server, &shell, &mut own, at);

    // A page opens in the main window; the pop-out keeps its chat.
    let kept = session(&shell, &mut own, at).unwrap();
    say(&shell, &mut own, at, "/usage");
    wait(cx, "the page", |cx| {
        !cx.read(|cx| shell.read(cx).state().on_chat())
    });
    assert_eq!(
        session(&shell, &mut own, at).as_deref(),
        Some(kept.as_str())
    );

    let key = cx.read(|cx| shell.read(cx).detached_windows().session_ids());
    assert_eq!(key, [kept.as_str()]);
    go(&shell, cx, chat_page(HERE));
    let view = cx.read(|cx| shell.read(cx).detached_window(&kept).unwrap().view.clone());
    view.update_in(&mut own, |v, window, cx| v.dock_back(window, cx));
    wait(cx, "the new chat docked", |cx| {
        live(&shell, cx, PaneId::Main).as_deref() == Some(kept.as_str())
    });
    assert!(cx.read(|cx| shell.read(cx).detached_windows().is_empty()));
}

/// GF38: Escape in one window leaves the other's menu open.
#[test]
fn escape_closes_a_menu_of_its_own_window() {
    let server = Gated::new();
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    let (_, mut own) = pop_out(&shell, cx, B);
    let status = cx.read(|cx| shell.read(cx).status_view()).unwrap();
    status.update(cx, |v, cx| v.toggle(Popup::Model, cx));
    settle(cx);
    own.simulate_keystrokes("escape");
    settle(&mut own);
    assert_eq!(cx.read(|cx| status.read(cx).open()), Some(Popup::Model));
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(cx.read(|cx| status.read(cx).open()), None);
}

/// The cost cap: 0.5 for every project, overrides kept.
fn capped(server: &Gated, spender: &str) {
    stream(
        server,
        spender,
        json!([
            {"type": "usage_snapshot", "usage": {"totalCostUsd": 0.75}},
        ]),
    );
    let spender = spender.to_owned();
    server.answer(move |r| {
        let wake = r.url == "/api/sessions" && r.body["resume"] == spender;
        wake.then(|| (200, json!({"id": spender, "cwd": "/work"})))
    });
    let overrides = std::sync::Mutex::new(serde_json::Map::new());
    server.answer(move |r| {
        if !r.url.starts_with("/api/limits") {
            return None;
        }
        let mut kept = overrides.lock().unwrap();
        if r.body["action"] == "override" {
            let day = claudius_core::limits_store::today_key();
            let id = r.body["sessionId"].as_str().unwrap();
            kept.insert(format!("session:{id}:{day}"), json!(true));
        }
        let state = json!({"limits": {"sessionUsd": 0.5}, "overrides": *kept, "audit": []});
        Some((200, state))
    });
}

fn audits(server: &Gated, kind: &str) -> usize {
    let log = server.log().into_iter();
    log.filter(|r| r.body["event"]["kind"] == kind).count()
}

/// Past the cap `at`'s box sends nothing until the override.
fn cap_holds(server: &Gated, shell: &Entity<Shell>, cx: &mut VisualTestContext, at: PaneId) {
    wait(cx, "the cap", |cx| {
        cx.debug_bounds("cap-breach-banner").is_some()
    });
    let c = composer(shell, cx, at);
    assert!(cx.read(|cx| c.read(cx).send_disabled()));
    let sent = server.inputs(B);
    say(shell, cx, at, "over the cap");
    a_moment(cx);
    assert_eq!(server.inputs(B), sent);
    assert_eq!(audits(server, "breach"), 1);
    click(cx, "cap-breach-override");
    wait(cx, "the cap lifted", |cx| {
        cx.debug_bounds("cap-breach-banner").is_none()
    });
    c.update_in(cx, |c, window, cx| c.submit(window, cx));
    wait(cx, "the message", |_| {
        server.inputs(B).len() == sent.len() + 1
    });
    wait(cx, "the override's audit", |_| {
        audits(server, "override") == 1
    });
}

/// GF42.
#[test]
fn the_cap_holds_in_the_split_pane() {
    let server = Gated::new();
    capped(&server, B);
    let mut app = app();
    let (_data, shell, cx) = split(&mut app, &server);
    cap_holds(&server, &shell, cx, PaneId::Split);
    let main = composer(&shell, cx, PaneId::Main);
    assert!(!cx.read(|cx| main.read(cx).send_disabled()));
}

/// GF42.
#[test]
fn the_cap_holds_in_a_pop_out() {
    let server = Gated::new();
    capped(&server, B);
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    let (at, mut own) = pop_out(&shell, cx, B);
    wake(&shell, &mut own, at, B);
    cap_holds(&server, &shell, &mut own, at);
}

fn held_by_another(server: &Gated, id: &str) {
    stream(
        server,
        id,
        json!([{"type": "holder_changed", "holderId": "another-tab"}]),
    );
}

fn claims(server: &Gated, id: &str) -> usize {
    server
        .seen("PATCH", &format!("/api/sessions/{id}/holder"))
        .len()
}

/// GF41: the user's own open claims, once; the banner is there until the
/// server says so.
#[test]
fn a_session_opened_in_the_split_pane_is_claimed_once() {
    let server = Gated::new();
    held_by_another(&server, B);
    let mut app = app();
    let (_data, shell, cx) = split(&mut app, &server);
    wait(cx, "the claim", |_| claims(&server, B) == 1);
    a_moment(cx);
    assert_eq!(claims(&server, B), 1);
    assert_eq!(claims(&server, A), 0);
    click(cx, "tab-claim-take-over");
    wait(cx, "the button's", |_| claims(&server, B) == 2);
    click(cx, "tab-claim-open-new");
    wait(cx, "a chat of its own", |cx| {
        live(&shell, cx, PaneId::Split).is_some_and(|id| id != B)
    });
    assert_eq!(session(&shell, cx, PaneId::Main).as_deref(), Some(A));
}

/// GF41: a split pane restored at the start takes nothing by itself.
#[test]
fn a_restored_split_pane_claims_nothing() {
    let server = Gated::new();
    held_by_another(&server, B);
    let mut store = LocalStore::in_memory();
    store.set(&split_session_key(HERE), B);
    let mut app = app();
    let (shell, cx) = open_stored(&mut app, Data::new(&server), store);
    wake(&shell, cx, PaneId::Split, B);
    wait(cx, "the banner", |cx| {
        cx.debug_bounds("tab-claim-banner").is_some()
    });
    a_moment(cx);
    assert_eq!(claims(&server, B), 0);
}

/// GF41: "Move to main window" takes the claim along.
#[test]
fn a_docked_session_is_claimed() {
    let server = Gated::new();
    held_by_another(&server, B);
    lists_a(&server);
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    wake(&shell, cx, PaneId::Main, A);
    let (_, mut own) = pop_out(&shell, cx, B);
    wait(&mut own, "the window's claim", |_| claims(&server, B) == 1);
    let view = cx.read(|cx| shell.read(cx).detached_window(B).unwrap().view.clone());
    view.update_in(&mut own, |v, window, cx| v.dock_back(window, cx));
    wait(cx, "the main pane's", |_| claims(&server, B) == 2);
}

/// GF43: "Restart" in a pop-out loads its chat again, which keeps the
/// session. GF683: once the server has restarted it; while it works, the
/// notice stays.
#[test]
fn a_restarted_pop_out_keeps_its_session() {
    let server = Gated::new();
    held_by_another(&server, B);
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    let (own, mut own_cx) = pop_out(&shell, cx, B);
    wait(&mut own_cx, "the window's claim", |_| {
        claims(&server, B) == 1
    });
    own_cx.executor().advance_clock(Duration::from_secs(11));
    let chat = |cx: &mut VisualTestContext| {
        cx.read(|cx| shell.read(cx).pane(own, cx).unwrap().chat.unwrap())
    };
    let before = chat(&mut own_cx);
    before.act(|s, _| {
        s.long_context_credits_nudge = obj(json!({"reason": "billing"}));
        Vec::new()
    });
    wait(&mut own_cx, "the notice", |cx| {
        cx.debug_bounds("long-context-restart").is_some()
    });
    let restarts = |server: &Gated| {
        let url = format!("/api/sessions/{B}/restart");
        server.seen("POST", &url).len()
    };
    let working = Arc::new(AtomicBool::new(true));
    let busy = working.clone();
    server.answer(move |r| {
        (r.url.ends_with("/restart") && busy.load(Ordering::SeqCst))
            .then(|| (409, json!({"error": "This chat is still working."})))
    });
    let composer = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            let composer = shell.read(cx).pane(own, cx)?.composer?;
            composer.read(cx).toast().map(str::to_owned)
        })
    };
    click(&mut own_cx, "long-context-restart");
    wait(&mut own_cx, "the refusal", |cx| {
        composer(cx).as_deref() == Some("Couldn't restart the chat: This chat is still working.")
    });
    assert_eq!(restarts(&server), 1);
    assert!(own_cx.debug_bounds("long-context-restart").is_some());
    assert!(chat(&mut own_cx).ptr_eq(&before));

    working.store(false, Ordering::SeqCst);
    click(&mut own_cx, "long-context-restart");
    wait(&mut own_cx, "claimed again", |_| claims(&server, B) == 2);
    assert_eq!(restarts(&server), 2);
    assert!(!chat(&mut own_cx).ptr_eq(&before));
}

/// GF41: too late, or another process's: only the button.
#[test]
fn no_late_claim_and_none_from_another_process() {
    let server = Gated::new();
    held_by_another(&server, B);
    let gate = server.hold(|r| r.url.contains(&format!("{B}/stream")));
    let mut first = app();
    let (shell, cx) = open(&mut first, Data::new(&server));
    shell.update(cx, |s, cx| s.open_in_split(B, cx));
    settle(cx);
    cx.executor().advance_clock(Duration::from_secs(11));
    gate.open();
    wait(cx, "the banner", |cx| {
        cx.debug_bounds("tab-claim-banner").is_some()
    });
    a_moment(cx);
    assert_eq!(claims(&server, B), 0);

    let server = Gated::new();
    server.answer(|r| {
        let wake = r.url == "/api/sessions" && r.body["resume"] == B;
        let owner = json!({"pid": 7, "host": "elsewhere", "takenAt": 1});
        wake.then(|| (409, json!({"error": "owned", "owner": owner})))
    });
    let mut second = app();
    let (shell, cx) = open(&mut second, Data::new(&server));
    shell.update(cx, |s, cx| s.open_in_split(B, cx));
    wait(cx, "the owner", |cx| {
        cx.debug_bounds("tab-claim-banner").is_some()
    });
    a_moment(cx);
    let starts = server.seen("POST", "/api/sessions");
    assert!(starts.iter().all(|r| r.body["takeover"] != true));
    assert_eq!(claims(&server, B), 0);
}

/// GF105.
#[test]
fn the_caret_and_the_active_pane_agree() {
    let server = Gated::new();
    let mut app = app();
    let (_data, shell, cx) = split(&mut app, &server);
    let active = |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).focused_pane());
    // A click on the tab in the other pane.
    for (tab, at, pane) in [
        ("tab-0", PaneId::Main, SplitPaneId::Primary),
        ("tab-1", PaneId::Split, SplitPaneId::Split),
        ("tab-0", PaneId::Main, SplitPaneId::Primary),
    ] {
        click(cx, tab);
        wait(cx, "the caret", |cx| focused(&shell, cx, at));
        assert_eq!(active(cx), pane, "{tab}");
    }
    // The focus reaching the split pane's box, with no press.
    let c = composer(&shell, cx, PaneId::Split);
    cx.update(|window, cx| {
        window.activate_window();
        let f = c.focus_handle(cx);
        window.focus(&f, cx);
    });
    settle(cx);
    assert_eq!(active(cx), SplitPaneId::Split);
    // Closing it.
    shell.update(cx, |s, cx| s.close_split(cx));
    wait(cx, "the caret back", |cx| focused(&shell, cx, PaneId::Main));
}

/// GF393.
#[test]
fn a_reopened_split_pane_has_only_the_saved_draft() {
    for leave in [false, true] {
        let server = Gated::new();
        let mut app = app();
        let (_data, shell, cx) = split(&mut app, &server);
        write(&shell, cx, PaneId::Split, "old text");
        row(&shell, cx, PaneId::Split, RowAction::Toast("copied".into()));
        if leave {
            go(&shell, cx, chat_page(THERE));
        } else {
            shell.update(cx, |s, cx| s.close_split(cx));
        }
        settle(cx);
        wait(cx, "the draft saved", |_| {
            server.draft(B)["text"] == "old text"
        });
        // Sent, or changed, elsewhere since.
        server.answer(|r| {
            let draft = r.method == "GET" && r.url.ends_with(&format!("{B}/prompt-draft"));
            draft.then(|| (200, json!({"text": "newer"})))
        });
        if leave {
            go(&shell, cx, chat_page(HERE));
        } else {
            shell.update(cx, |s, cx| s.open_in_split(B, cx));
        }
        wait(cx, "the saved draft", |cx| {
            text(&shell, cx, PaneId::Split) == "newer"
        });
        assert_eq!(toast(&shell, cx, PaneId::Split), None, "{leave}");
    }
}

/// A message refused after its pane closed is in the session's draft, not
/// in the box that is gone (GF393).
#[test]
fn a_message_refused_after_the_split_pane_closed_is_in_the_draft() {
    let server = Gated::new();
    let mut app = app();
    let (_data, shell, cx) = split(&mut app, &server);
    let gate = server.hold(|r| r.url.ends_with(&format!("{B}/input")));
    server.answer(|r| {
        let input = r.url.ends_with(&format!("{B}/input"));
        input.then(|| (500, json!({"error": "no"})))
    });
    say(&shell, cx, PaneId::Split, "refused");
    shell.update(cx, |s, cx| s.close_split(cx));
    settle(cx);
    gate.open();
    wait(cx, "the message in the draft", |_| {
        server.draft(B)["text"] == "refused"
    });
    assert_eq!(text(&shell, cx, PaneId::Split), "");
}

fn draft_put(id: &'static str) -> impl Fn(&Seen) -> bool + Send + Sync + 'static {
    move |r| r.method == "PUT" && r.url.ends_with(&format!("{id}/prompt-draft"))
}

/// Types in `at`'s box, a picture too: the text it then holds.
fn write_with_image(shell: &Entity<Shell>, cx: &mut VisualTestContext, at: PaneId) -> String {
    write(shell, cx, at, "every word ");
    composer(shell, cx, at).update_in(cx, |c, window, cx| {
        let image = Incoming::Image {
            path: None,
            name: "a.png".into(),
            media_type: "image/png".into(),
            size: 3,
            data: Some("AAAA".into()),
        };
        c.ingest(vec![image], window, cx);
    });
    settle(cx);
    let text = text(shell, cx, at);
    assert!(text.starts_with("every word"), "{text}");
    text
}

/// GF520: `to` shows `id` with all that was typed, the draft's save held
/// back while it moved.
fn arrives(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    to: PaneId,
    id: &str,
    gate: resting_shell::gate::Gate,
    whole: &str,
) {
    wait(cx, "the box on the session", |cx| {
        let c = composer(shell, cx, to);
        cx.read(|cx| c.read(cx).model().session_id() == Some(id))
    });
    a_moment(cx);
    gate.open();
    wait(cx, "the text and the picture", |cx| {
        let c = composer(shell, cx, to);
        cx.read(|cx| {
            let m = c.read(cx).model();
            m.value() == whole && m.images().len() == 1
        })
    });
}

/// GF520.
#[test]
fn text_moves_with_its_chat_to_a_pop_out_and_back() {
    let server = Gated::new();
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    let gate = server.hold(draft_put(A));
    let whole = write_with_image(&shell, cx, PaneId::Main);
    let (at, mut own) = pop_out(&shell, cx, A);
    arrives(&shell, &mut own, at, A, gate, &whole);

    let c = composer(&shell, &mut own, at);
    c.update_in(&mut own, |c, window, cx| c.append(" more", window, cx));
    let whole = text(&shell, &mut own, at);
    assert!(whole.contains("every word") && whole.contains("more"));
    let gate = server.hold(draft_put(A));
    let view = cx.read(|cx| shell.read(cx).detached_window(A).unwrap().view.clone());
    view.update_in(&mut own, |v, window, cx| v.dock_back(window, cx));
    settle(cx);
    arrives(&shell, cx, PaneId::Main, A, gate, &whole);
}

/// GF520.
#[test]
fn text_moves_with_its_chat_between_the_panes() {
    // Promoted: the main pane's tab closed.
    let server = Gated::new();
    let mut first = app();
    let (_data, shell, cx) = split(&mut first, &server);
    let gate = server.hold(draft_put(B));
    let whole = write_with_image(&shell, cx, PaneId::Split);
    shell.update(cx, |s, cx| s.close_tab_routed(A, cx));
    settle(cx);
    arrives(&shell, cx, PaneId::Main, B, gate, &whole);

    // Swapped: the main pane's session opened in the split one.
    let server = Gated::new();
    let mut second = app();
    let (_data, shell, cx) = split(&mut second, &server);
    let gate = server.hold(draft_put(A));
    let whole = write_with_image(&shell, cx, PaneId::Main);
    shell.update(cx, |s, cx| s.open_in_split(A, cx));
    settle(cx);
    arrives(&shell, cx, PaneId::Split, A, gate, &whole);
}

/// GF46: a card that opens on its "No" field leaves the focus in a pop-out's
/// box while something is typed there.
#[test]
fn a_card_leaves_the_focus_in_a_pop_outs_box() {
    let server = Gated::new();
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    let (at, mut own) = pop_out(&shell, cx, B);
    wake(&shell, &mut own, at, B);
    write(&shell, &mut own, at, "half a thought");
    let chat = own.read(|cx| shell.read(cx).pane(at, cx).unwrap().chat.unwrap());
    let mut request = samples::permission_bash("p1");
    request["defaultToNo"] = json!(true);
    chat.observe(move |s, env| s.apply(ServerEvent::from_value(request), env));
    wait(&mut own, "the card", |cx| {
        cx.debug_bounds("permission-caps").is_some()
    });
    own.executor().advance_clock(Duration::from_millis(500));
    settle(&mut own);
    assert!(focused(&shell, &mut own, at));
    assert_eq!(text(&shell, &mut own, at), "half a thought");
}

/// GF48: the Workflow card's Resume fills the box of its own pane, which
/// takes the caret, and sends nothing.
#[test]
fn a_workflows_resume_fills_its_own_panes_box() {
    let resume = |shell: &Entity<Shell>, cx: &mut VisualTestContext, at: PaneId| {
        let view = cx.read(|cx| shell.read(cx).pane_transcript(at, cx).unwrap());
        view.update_in(cx, |v, window, cx| {
            v.inject_draft("resume run_1".into(), window, cx)
        });
        settle(cx);
        assert_eq!(text(shell, cx, at), "resume run_1");
        assert!(focused(shell, cx, at));
    };
    let server = Gated::new();
    let mut app = app();
    let (_data, shell, cx) = split(&mut app, &server);
    let sent = server.inputs(A).len() + server.inputs(B).len();
    resume(&shell, cx, PaneId::Split);
    assert_eq!(text(&shell, cx, PaneId::Main), "");
    shell.update(cx, |s, cx| s.focus_pane(SplitPaneId::Primary, cx));
    settle(cx);
    resume(&shell, cx, PaneId::Main);
    write(&shell, cx, PaneId::Split, "");
    let (own, mut cx) = pop_out(&shell, cx, B);
    wake(&shell, &mut cx, own, B);
    resume(&shell, &mut cx, own);
    assert_eq!(server.inputs(A).len() + server.inputs(B).len(), sent);
}

/// GF45: a display setting reaches every pane's transcript, live.
#[test]
fn the_display_settings_reach_every_pane() {
    let server = Gated::new();
    server.answer(|r| {
        let settings = json!({"settings": {
            "showMessageTimestamps": false, "autoContinueAtUsageLimit": true,
        }});
        (r.method == "GET" && r.url.starts_with("/api/settings?")).then_some((200, settings))
    });
    let mut app = app();
    let mut store = LocalStore::in_memory();
    store.set("claudius.chatTextPx", "18");
    let data = Data::new(&server);
    let (shell, cx) = open_stored(&mut app, data.clone(), store);
    wake(&shell, cx, PaneId::Main, A);
    shell.update(cx, |s, cx| s.open_in_split(B, cx));
    wake(&shell, cx, PaneId::Split, B);
    let check = |cx: &mut VisualTestContext, at: PaneId, level: Verbose| {
        let chat = cx.read(|cx| shell.read(cx).pane(at, cx).unwrap().chat.unwrap());
        chat.act(|s, _| {
            s.model = json!("claude-opus-5-6");
            Vec::new()
        });
        wait(cx, "the pane's settings", |cx| {
            cx.read(|cx| {
                let s = shell.read(cx);
                let main = s.pane_transcript(PaneId::Main, cx).unwrap();
                let v = s.pane_transcript(at, cx).unwrap().read(cx);
                let (stamps, auto, levers) = v.pill_options();
                !stamps
                    && auto
                    && levers.model.as_deref() == Some("claude-opus-5-6")
                    && v.verbose() == level
                    && v.chat_size() == main.read(cx).chat_size()
                    && v.has_preview_server()
            })
        });
    };
    let settings = TransportSettingsData::new(Arc::new(server.clone()), data.rt.handle().clone());
    shell.update(cx, |s, cx| s.set_pill_settings(Arc::new(settings), cx));
    let focus = |cx: &mut VisualTestContext, level| {
        shell.update(cx, |s, cx| {
            s.update_state(cx, |st| {
                st.set_focus(level);
                Vec::new()
            })
        });
        settle(cx);
    };
    focus(cx, FocusLevel::Focus);
    check(cx, PaneId::Split, Verbose::UltraCompact);
    focus(cx, FocusLevel::Off);
    let plain = cx.read(|cx| {
        let main = shell.read(cx).pane_transcript(PaneId::Main, cx).unwrap();
        main.read(cx).verbose()
    });
    assert_ne!(plain, Verbose::UltraCompact);
    check(cx, PaneId::Split, plain);
    let (own, mut own_cx) = pop_out(&shell, cx, B);
    wake(&shell, &mut own_cx, own, B);
    check(&mut own_cx, own, plain);
    focus(cx, FocusLevel::Focus);
    check(cx, own, Verbose::UltraCompact);
}

/// GF50: the split pane's tab shows what that pane's chat does.
#[test]
fn the_split_panes_tab_follows_its_chat() {
    let server = Gated::new();
    let mut app = app();
    let (_data, shell, cx) = split(&mut app, &server);
    let chat = cx.read(|cx| {
        shell
            .read(cx)
            .pane(PaneId::Split, cx)
            .unwrap()
            .chat
            .unwrap()
    });
    chat.act(|s, _| {
        s.pending = true;
        s.session_title = json!("Renamed here");
        Vec::new()
    });
    wait(cx, "the tab's dot and name", |cx| {
        let views = cx.read(|cx| shell.read(cx).tab_views());
        let tab = views.iter().find(|t| t.id == B).unwrap();
        tab.status == TabStatus::Running && tab.label == "Renamed here"
    });
}

/// GF50: what happens in the pop-out the user is in is read; its system
/// title follows the chat's, and its chat knows when it is hidden.
#[test]
fn a_pop_outs_session_is_kept_in_step() {
    let server = Gated::new();
    let mut app = app();
    let (_data, shell, cx) = split(&mut app, &server);
    let center = FixtureNotificationsData::new(vec![]);
    let source = Arc::new(center.clone());
    shell.update(cx, |s, cx| s.set_notifications_data(source, cx));
    let (own, mut own_cx) = pop_out(&shell, cx, B);
    wake(&shell, &mut own_cx, own, B);
    let unread = |id: &str| {
        let rows = center.rows();
        rows.iter().find(|r| r.id == id).unwrap().unread()
    };
    let turn = |id: &str| center.push(note(id, HERE, Some(B), "result", "Done", None, 1.));
    let activate = |cx: &mut VisualTestContext| {
        cx.update(|window, _| window.activate_window());
        settle(cx);
    };
    activate(&mut own_cx);
    turn("seen");
    wait(&mut own_cx, "the watched turn read", |_| !unread("seen"));
    activate(cx);
    turn("away");
    a_moment(cx);
    assert!(unread("away"), "nobody saw it");
    activate(&mut own_cx);
    wait(&mut own_cx, "read on the way back", |_| !unread("away"));

    let chat = cx.read(|cx| shell.read(cx).pane(own, cx).unwrap().chat.unwrap());
    for (seen, hidden) in [
        (WindowVisibility::Hidden, true),
        (WindowVisibility::Visible, false),
    ] {
        own_cx.simulate_visibility_change(seen);
        wait(&mut own_cx, "the chat told", |_| {
            chat.state().hidden == hidden
        });
    }
    chat.act(|s, _| {
        s.session_title = json!("Renamed here");
        Vec::new()
    });
    wait(&mut own_cx, "the window's title", |cx| {
        cx.window_title().as_deref() == Some("Renamed here \u{b7} Claudius")
    });
}

fn older_pages(server: &Gated) {
    server.answer(|r| {
        let path = format!("/api/sessions/{B}");
        let rest = r.url.strip_prefix(&path)?;
        if rest.starts_with("/search?q=quokka") {
            return Some((200, json!({"hits": [{"messageUuid": "old-1"}]})));
        }
        let user = |uuid: String, text: &str| {
            json!({"type": "user", "uuid": uuid, "timestamp": "2026-10-01T10:00:00.000Z",
                "message": {"role": "user", "content": text}})
        };
        // The list asks for the first page itself, being at its top. Its
        // rows then fill the pane, and only the search asks for the next.
        let page = if rest.starts_with("/transcript?before=page-0") {
            json!({"messages": [user("old-1".into(), "the quokka lives up here")],
                "hasMore": false})
        } else {
            let rows: Vec<Value> = (0..40)
                .map(|i| user(format!("page-{i}"), "a line"))
                .collect();
            json!({"messages": rows, "hasMore": true})
        };
        rest.starts_with("/transcript?").then_some((200, page))
    });
}

/// Finds "quokka" in `at`, whose only one is on an older page.
fn finds_an_older_match(shell: &Entity<Shell>, cx: &mut VisualTestContext, at: PaneId) {
    let chat = cx.read(|cx| shell.read(cx).pane(at, cx).unwrap().chat.unwrap());
    wait(cx, "the chat read", |_| {
        let s = chat.state();
        s.ready && !s.replaying && !s.pending
    });
    write(shell, cx, at, "");
    let has = |uuid: &str| chat.state().messages.iter().any(|m| m.uuid == uuid);
    wait(cx, "the first older page", |_| {
        let more = chat.state().has_more_above == Some(json!(true));
        let read = has("page-0");
        // The end of a replay clears it, and one may still be on its way.
        if !more && !read {
            chat.act(|s, _| {
                s.has_more_above = Some(json!(true));
                Vec::new()
            });
        }
        more && read
    });
    assert!(!has("old-1"));
    cx.simulate_keystrokes("cmd-f");
    settle(cx);
    assert_eq!(cx.read(|cx| shell.read(cx).transcript_search_pane()), at);
    cx.simulate_input("quokka");
    wait(cx, "the older match", |cx| {
        cx.read(|cx| {
            let find = shell.read(cx).transcript_search_view().unwrap();
            find.read(cx).model().count() == 1
        })
    });
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert!(!cx.read(|cx| shell.read(cx).transcript_search_open()));
    assert!(focused(shell, cx, at), "the box has the caret back");
}

/// GF47: the find bar of the split pane reads that pane's older messages.
#[test]
fn find_in_the_split_pane_reaches_its_older_messages() {
    let server = Gated::new();
    older_pages(&server);
    let mut app = app();
    let (_data, shell, cx) = split(&mut app, &server);
    finds_an_older_match(&shell, cx, PaneId::Split);
}

/// GF47: a pop-out has its own find bar, and the focus-mode chord.
#[test]
fn a_pop_out_finds_and_cycles_the_focus_mode() {
    let server = Gated::new();
    older_pages(&server);
    let mut app = app();
    let (_data, shell, cx) = split(&mut app, &server);
    let (own, mut own_cx) = pop_out(&shell, cx, B);
    wake(&shell, &mut own_cx, own, B);
    finds_an_older_match(&shell, &mut own_cx, own);

    // One bar over all the windows.
    write(&shell, cx, PaneId::Main, "");
    cx.simulate_keystrokes("cmd-f");
    settle(cx);
    own_cx.simulate_keystrokes("cmd-f");
    settle(&mut own_cx);
    assert_eq!(cx.read(|cx| shell.read(cx).transcript_search_pane()), own);
    assert!(own_cx.debug_bounds("transcript-find-close").is_some());

    let level = |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).state().focus());
    assert_eq!(level(cx), FocusLevel::Off);
    own_cx.simulate_keystrokes("cmd-.");
    settle(&mut own_cx);
    assert_eq!(level(cx), FocusLevel::Focus);
    // Its window goes, and the bar with it.
    own_cx.update(|window, _| window.remove_window());
    settle(cx);
    assert!(!cx.read(|cx| shell.read(cx).transcript_search_open()));
}

type Put = fn(&mut ChatState);

fn obj(v: Value) -> Option<JsObject> {
    serde_json::from_value(v).unwrap()
}

fn in_two_days() -> f64 {
    let now = std::time::UNIX_EPOCH.elapsed().unwrap();
    (now + Duration::from_secs(48 * 3600)).as_millis() as f64
}

/// GF43: each notice, its ×, and what brings it up. `None`: it has none.
const NOTICES: [(&str, Option<&str>, Put); 12] = [
    (
        "todos-auto-cleared-toast",
        Some("todos-auto-cleared-dismiss"),
        |s| s.todos_auto_cleared = json!({"id": 7, "reason": "stale", "count": 2}),
    ),
    ("opus-overload-nudge", Some("opus-overload-dismiss"), |s| {
        s.opus_overload_nudge = obj(json!({"model": "claude-opus-4-6"}))
    }),
    ("long-context-credits", Some("long-context-dismiss"), |s| {
        s.long_context_credits_nudge = obj(json!({"reason": "billing"}))
    }),
    ("auth-failed", Some("auth-failed-dismiss"), |s| {
        s.auth_failed_nudge = obj(json!({"reason": "invalid"}))
    }),
    (
        "token-expiring-panel",
        Some("token-expiring-dismiss"),
        |s| s.token_expiring_nudge = obj(json!({"expiresAt": in_two_days(), "kind": "sign_in"})),
    ),
    (
        "auto-mode-off-notice",
        Some("auto-mode-off-notice-dismiss"),
        |s| s.auto_mode_off_notice = json!({"uuid": "n", "model": "Haiku 4.5"}),
    ),
    (
        "mode-change-refused-notice",
        Some("mode-change-refused-notice-dismiss"),
        |s| {
            s.mode_change_refused_notice =
                json!({"uuid": "n", "requested": "auto", "mode": "default", "reason": "no"})
        },
    ),
    ("session-recap-banner", Some("session-recap-dismiss"), |s| {
        s.session_recap = SessionRecap {
            status: RecapStatus::Ready,
            text: Some(json!("Where it stands.")),
            ..SessionRecap::idle()
        }
    }),
    ("todos-banner", None, |s| {
        s.latest_todos = vec![AgentTodo {
            id: "t1".into(),
            content: "Ship it".into(),
            status: "in_progress".into(),
            active_form: None,
        }]
    }),
    ("loading-bar-indicator", None, |s| s.pending = true),
    ("session-error", None, |s| {
        s.errors = vec![json!("Couldn't send: the network is down")]
    }),
    ("session-ended-hint", None, |s| s.process_exited = true),
];

/// B in `at` shows its own notices, and their buttons act on it alone.
fn shows_its_own_notices(
    server: &Gated,
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    at: PaneId,
) {
    let chat = cx.read(|cx| shell.read(cx).pane(at, cx).unwrap().chat.unwrap());
    wait(cx, "the chat read", |_| {
        let s = chat.state();
        s.ready && !s.replaying && !s.pending
    });
    // Where the pane starts: its box is the last in its window.
    let host = match at {
        PaneId::Split => "split-composer-host",
        _ => "chat-window-composer",
    };
    for (name, close, f) in NOTICES {
        assert!(cx.debug_bounds(name).is_none(), "{name} before");
        chat.act(move |s, _| {
            f(s);
            Vec::new()
        });
        wait(cx, name, |cx| cx.debug_bounds(name).is_some());
        let left = cx.debug_bounds(host).unwrap().left();
        assert!(cx.debug_bounds(name).unwrap().left() >= left, "{name}");
        if let Some(close) = close {
            click(cx, close);
            wait(cx, close, |cx| cx.debug_bounds(name).is_none());
        }
    }
    // The to-dos' own buttons.
    assert!(cx.debug_bounds("todos-banner-list").is_some());
    click(cx, "todos-banner-chevron");
    wait(cx, "the list folded", |cx| {
        cx.debug_bounds("todos-banner-list").is_none()
    });
    click(cx, "todos-banner-clear");
    let cleared = |id: &str| {
        let url = format!("/api/sessions/{id}/clear-todos");
        !server.seen("POST", &url).is_empty()
    };
    wait(cx, "the to-dos cleared", |_| cleared(B));
    assert!(!cleared(A));
    // The survey (GF1125): answered from here, for this session.
    chat.act(|s, _| {
        s.feedback_survey = obj(json!({"id": "f1"}));
        Vec::new()
    });
    wait(cx, "the survey", |cx| {
        cx.debug_bounds("feedback-banner").is_some()
    });
    click(cx, "feedback-comment-input");
    cx.simulate_input("good");
    click(cx, "feedback-thumbs-up");
    click(cx, "feedback-send");
    wait(cx, "the survey's answer", |cx| {
        cx.debug_bounds("feedback-open-issue").is_some()
    });
    let sent = server.seen("POST", "/api/feedback");
    assert_eq!(sent.len(), 1);
    let body = &sent[0].body;
    assert_eq!(
        (&body["sessionId"], &body["rating"]),
        (&json!(B), &json!("up"))
    );
    assert_eq!(body["comment"], "good");
    let x = cx.debug_bounds("feedback-dismiss").unwrap();
    let row = cx.debug_bounds("feedback-banner-fail").unwrap();
    assert!(x.right() <= row.right(), "{x:?} is in {row:?}");
    click(cx, "feedback-dismiss");
    wait(cx, "the survey gone", |cx| {
        cx.debug_bounds("feedback-banner-fail").is_none()
    });
    // Asked for the pane's own session, too.
    wait(cx, "the memory notice", |cx| {
        cx.debug_bounds("memory-index-limit-notice").is_some()
    });
    let left = cx.debug_bounds(host).unwrap().left();
    let notice = cx.debug_bounds("memory-index-limit-notice").unwrap();
    assert!(notice.left() >= left);
}

/// GF31: an empty transcript whose history is still on its way says so,
/// not the new session's splash.
#[test]
fn each_pane_says_it_is_catching_up() {
    let server = Gated::new();
    let mut app = app();
    let (_data, shell, cx) = split(&mut app, &server);
    for at in [PaneId::Main, PaneId::Split] {
        let chat = cx.read(|cx| shell.read(cx).pane(at, cx).unwrap().chat.unwrap());
        wait(cx, "the chat read", |_| {
            let s = chat.state();
            s.ready && !s.replaying && !s.pending
        });
        let set = |on: bool, status: &'static str| {
            chat.act(move |s, _| {
                s.messages.clear();
                s.has_more_above = None;
                s.catching_up = on;
                s.stream_status = status;
                Vec::new()
            });
        };
        let live = chat.state().stream_status;
        let (up, down) = ("catching-up", "catching-up-disconnected");
        for (on, status, shows) in [
            (true, live, [true, false]),
            (true, "reconnecting", [false, true]),
            (true, live, [true, false]),
            // The replay was empty: the splash.
            (false, live, [false, false]),
        ] {
            set(on, status);
            wait(cx, &format!("{at:?} {on} {status}"), |cx| {
                [up, down].map(|s| cx.debug_bounds(s).is_some()) == shows
            });
        }
    }
}

/// GF31: a tab whose transcript the server hasn't sent says so too.
#[test]
fn a_switch_on_its_way_says_it_is_catching_up() {
    let server = Gated::new();
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    wake(&shell, cx, PaneId::Main, A);
    let held = server.hold(|r| r.url.starts_with(&format!("/api/sessions/transcript/{B}")));
    tab(&shell, cx, 2);
    wait(cx, "the switch", |cx| {
        cx.debug_bounds("catching-up").is_some()
    });
    held.open();
    wait(cx, "B", |cx| {
        cx.debug_bounds("catching-up").is_none() && cx.debug_bounds("composer").is_some()
    });
}

fn memory_problem(server: &Gated) {
    server.answer(|r| {
        let hit = r.url.starts_with("/api/doctor/files?") && r.url.ends_with("kind=memory");
        let problem = json!({"kind": "memory", "reason": "Only the first 200 lines load."});
        hit.then(|| (200, json!({"problems": [problem]})))
    });
}

#[test]
fn the_split_pane_shows_its_own_notices() {
    let server = Gated::new();
    memory_problem(&server);
    let mut app = app();
    let (_data, shell, cx) = split(&mut app, &server);
    shows_its_own_notices(&server, &shell, cx, PaneId::Split);
}

#[test]
fn a_pop_out_shows_its_own_notices() {
    let server = Gated::new();
    memory_problem(&server);
    let mut app = app();
    let (_data, shell, cx) = split(&mut app, &server);
    let (own, mut own_cx) = pop_out(&shell, cx, B);
    wake(&shell, &mut own_cx, own, B);
    shows_its_own_notices(&server, &shell, &mut own_cx, own);
}

/// B is nearly full and A isn't.
fn nearly_full(server: &Gated) {
    server.answer(|r| {
        let b = r.url.starts_with(&format!("/api/sessions/{B}/context"));
        let full = json!({"percentage": 95.0, "totalTokens": 190_000.0, "maxTokens": 200_000});
        b.then_some((200, full))
    });
}

/// GF1125: the status line and the context warning of `at`'s own session,
/// whose Compact is sent there. `cx` is its window's.
fn warns_of_its_own_context(
    server: &Gated,
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    at: PaneId,
) {
    let host = match at {
        PaneId::Split => "split-composer-host",
        _ => "chat-window-composer",
    };
    wait(cx, "the warning", |cx| {
        cx.debug_bounds("context-warning-banner").is_some()
    });
    let left = cx.debug_bounds(host).unwrap().left();
    for name in ["context-warning-banner", "status-line"] {
        assert!(cx.debug_bounds(name).unwrap().left() >= left, "{name}");
    }
    let sent = |id: &str| server.inputs(id).iter().any(|t| t == "/compact");
    click(cx, "context-warning-compact");
    wait(cx, "the compaction", |_| sent(B));
    assert!(!sent(A));
    wait(cx, "the clock", |cx| {
        cx.debug_bounds("context-warning-banner-compacting")
            .is_some()
    });
    let main = cx.read(|cx| chat_banners::banner_inputs(shell.read(cx), cx));
    assert!(!main.expect("the main pane's status line").compacting);
}

#[test]
fn the_split_pane_warns_of_its_own_context() {
    let server = Gated::new();
    nearly_full(&server);
    let mut app = app();
    let (_data, shell, cx) = split(&mut app, &server);
    warns_of_its_own_context(&server, &shell, cx, PaneId::Split);
}

#[test]
fn a_pop_out_warns_of_its_own_context() {
    let server = Gated::new();
    nearly_full(&server);
    let mut app = app();
    let (_data, shell, cx) = split(&mut app, &server);
    let (own, mut own_cx) = pop_out(&shell, cx, B);
    wake(&shell, &mut own_cx, own, B);
    warns_of_its_own_context(&server, &shell, &mut own_cx, own);
}

/// A message of `at`'s chat, `ago` ms old, as all it holds.
fn holds_a_message(shell: &Entity<Shell>, cx: &mut VisualTestContext, at: PaneId, ago: f64) {
    let chat = cx.read(|cx| shell.read(cx).pane(at, cx).unwrap().chat.unwrap());
    wait(cx, "the chat read", |_| {
        let s = chat.state();
        s.ready && !s.replaying && !s.pending
    });
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis() as f64;
    let message = serde_json::from_value(json!({
        "uuid": "old",
        "role": "assistant",
        "blocks": [{"kind": "text", "text": "hi"}],
        "createdAt": now - ago,
    }));
    let message = Arc::new(message.unwrap());
    chat.act(move |s, _| {
        s.messages = vec![message];
        Vec::new()
    });
    settle(cx);
}

/// The split pane, and a pop-out: each with B in it.
fn each_pane(
    server: &Gated,
    f: impl Fn(&Entity<Shell>, &mut VisualTestContext, &mut VisualTestContext, PaneId),
) {
    for window in [false, true] {
        let mut app = app();
        let (_data, shell, cx) = split(&mut app, server);
        if window {
            let (own, mut own_cx) = pop_out(&shell, cx, B);
            wake(&shell, &mut own_cx, own, B);
            f(&shell, cx, &mut own_cx, own);
        } else {
            let mut own = cx.clone();
            f(&shell, cx, &mut own, PaneId::Split);
        }
    }
}

/// GF1125: an old, large session offers its summary in its own pane.
#[test]
fn each_pane_offers_its_own_summary() {
    let server = Gated::new();
    nearly_full(&server);
    each_pane(&server, |shell, _, own, at| {
        let before = server.inputs(B).iter().filter(|t| *t == "/compact").count();
        holds_a_message(shell, own, at, 3. * 3_600_000.);
        wait(own, "the offer", |cx| {
            cx.debug_bounds("resume-summary-offer").is_some()
        });
        click(own, "resume-summary-compact");
        wait(own, "the compaction", |_| {
            server.inputs(B).iter().filter(|t| *t == "/compact").count() == before + 1
        });
        assert!(own.debug_bounds("resume-summary-offer").is_none());
        assert!(!server.inputs(A).iter().any(|t| t == "/compact"));
    });
}

/// GF1125: a pane's Clear asks, then starts over in that pane alone.
#[test]
fn each_pane_clears_its_own_chat() {
    let server = Gated::new();
    each_pane(&server, |shell, cx, own, at| {
        let tabs = |cx: &mut VisualTestContext| {
            cx.read(|cx| {
                let state = shell.read(cx).state();
                let ws = state.chat_workspace().unwrap().id.clone();
                state.strip(&ws).unwrap().tabs().to_vec()
            })
        };
        holds_a_message(shell, own, at, 1000.);
        for yes in [false, true] {
            click(own, "status-line-clear");
            settle(cx);
            assert!(cx.read(|cx| shell.read(cx).confirm().is_some()), "{at:?}");
            shell.update_in(cx, |s, window, cx| s.answer_confirm(yes, window, cx));
            settle(own);
            if !yes {
                assert_eq!(session(shell, own, at).as_deref(), Some(B));
            }
        }
        wait(own, "the new chat", |cx| {
            live(shell, cx, at).is_some_and(|id| id.starts_with("fresh-"))
        });
        settle(cx);
        assert_eq!(session(shell, cx, PaneId::Main).as_deref(), Some(A));
        let tabs = tabs(cx);
        assert!(tabs.iter().any(|t| t == A), "{tabs:?}");
        if at == PaneId::Split {
            assert!(!tabs.iter().any(|t| t == B), "{tabs:?}");
        }
    });
}

/// Files dropped on `at`'s transcript, and its dictation, land in its own
/// box (GF49). `cx` is its window's.
fn takes_drops_and_speech(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    at: PaneId,
    transcript: &'static str,
    audio: &FakeAudio,
) {
    // A chat that moves to its own window takes its draft along.
    let draft = text(shell, cx, at);
    let center = cx.debug_bounds(transcript).expect("the pane").center();
    cx.simulate_event(FileDropEvent::Entered {
        position: center,
        paths: ExternalPaths(vec!["/tmp/notes.md".into()].into()),
    });
    settle(cx);
    assert!(cx.debug_bounds("prompt-wide-drop-overlay").is_some());
    cx.simulate_event(FileDropEvent::Submit { position: center });
    settle(cx);
    assert!(cx.debug_bounds("prompt-wide-drop-overlay").is_none());
    let dropped = text(shell, cx, at);
    let added = dropped.strip_prefix(&draft).expect("the draft, kept");
    assert_eq!(added.trim_start(), "@/tmp/notes.md ");

    let starts = audio.starts();
    let c = composer(shell, cx, at);
    c.update_in(cx, |c, window, cx| c.toggle_voice(window, cx));
    wait(cx, "the words", |cx| {
        let text = text(shell, cx, at);
        text.ends_with("spoken")
    });
    assert_eq!(audio.starts(), starts + 1);
    c.update_in(cx, |c, window, cx| c.toggle_voice(window, cx));
    settle(cx);
    assert_eq!(text(shell, cx, PaneId::Main), "");
}

#[test]
fn drops_and_dictation_go_to_their_own_pane() {
    let server = Gated::new();
    server.answer(|r| {
        r.url.starts_with("/api/voice/stream").then(|| {
            (
                200,
                json!([{"type": "TranscriptInterim", "data": "spoken"}]),
            )
        })
    });
    let mut app = app();
    let (_data, shell, cx) = split(&mut app, &server);
    let audio = FakeAudio::new();
    let source = Arc::new(audio.clone());
    shell.update(cx, |s, cx| s.set_audio_source(source, cx));
    settle(cx);
    takes_drops_and_speech(&shell, cx, PaneId::Split, "split-chat-session", &audio);

    let (own, mut own_cx) = pop_out(&shell, cx, B);
    wake(&shell, &mut own_cx, own, B);
    takes_drops_and_speech(&shell, &mut own_cx, own, "chat-window-body", &audio);
}

const WAITING: &str = "Claude is waiting for your permission to use Bash.";

/// How often `at` announces its waiting prompt now; then the line is empty again.
fn announced(shell: &Entity<Shell>, cx: &mut VisualTestContext, at: PaneId) -> usize {
    let (mut times, mut last) = (0, false);
    for ms in [1, 50, 100, 200, 400, 6_000] {
        cx.executor().advance_clock(Duration::from_millis(ms));
        settle(cx);
        let now = cx.read(|cx| {
            let pane = shell.read(cx).pane(at, cx)?;
            let overlays = pane.prompts?.overlays.read(cx).announcer().clone();
            Some(overlays.read(cx).message() == WAITING)
        });
        let now = now.unwrap_or(false);
        times += usize::from(now && !last);
        last = now;
    }
    times
}

#[test]
fn each_visit_announces_a_panes_waiting_prompt_once() {
    let server = Gated::new();
    let mut app = app();
    let (_data, shell, cx) = split(&mut app, &server);
    let ask = |cx: &mut VisualTestContext, at: PaneId| {
        let chat = cx.read(|cx| shell.read(cx).pane(at, cx).unwrap().chat.unwrap());
        let event = ServerEvent::from_value(samples::permission_bash("p1"));
        chat.observe(move |s, env| s.apply(event, env));
        settle(cx);
    };
    ask(cx, PaneId::Main);
    ask(cx, PaneId::Split);
    assert_eq!(announced(&shell, cx, PaneId::Main), 1);
    assert_eq!(announced(&shell, cx, PaneId::Split), 0, "read already");
    for at in [PaneId::Main, PaneId::Split] {
        cx.simulate_visibility_change(WindowVisibility::Hidden);
        assert_eq!(announced(&shell, cx, at), 0);
        cx.simulate_visibility_change(WindowVisibility::Visible);
        assert_eq!(announced(&shell, cx, at), 1);
        assert_eq!(announced(&shell, cx, at), 0);
    }
    let (own, mut own_cx) = pop_out(&shell, cx, B);
    wake(&shell, &mut own_cx, own, B);
    own_cx.simulate_visibility_change(WindowVisibility::Hidden);
    ask(&mut own_cx, own);
    assert_eq!(announced(&shell, &mut own_cx, own), 0, "nobody looks");
    own_cx.simulate_visibility_change(WindowVisibility::Visible);
    assert_eq!(announced(&shell, &mut own_cx, own), 1);
}

/// GF44: a pop-out's rail shows its own session, and focus mode hides it.
#[test]
fn a_pop_out_has_its_sessions_rail() {
    let server = Gated::new();
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    wake(&shell, cx, PaneId::Main, A);
    let (own, mut own_cx) = pop_out(&shell, cx, B);
    wake(&shell, &mut own_cx, own, B);
    let chat = own_cx.read(|cx| shell.read(cx).pane(own, cx).unwrap().chat.unwrap());
    chat.act(|s, _| {
        s.latest_todos = vec![AgentTodo {
            id: "1".into(),
            content: "Write the tests".into(),
            status: "pending".into(),
            active_form: None,
        }];
        Vec::new()
    });
    let window = own_cx.read(|cx| shell.read(cx).detached_window(B).unwrap().view.clone());
    let todos = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            let rail = window.read(cx).rail_view(cx)?;
            Some(format!("{:?}", rail.read(cx).model()?.todos))
        })
    };
    wait(&mut own_cx, "the rail's to-dos", |cx| {
        todos(cx).is_some_and(|t| t.contains("Write the tests"))
    });
    assert!(own_cx.debug_bounds("right-rail").is_some());
    let main = cx.read(|cx| {
        let rail = shell.read(cx).rail_view().unwrap();
        format!("{:?}", rail.read(cx).model().unwrap().todos)
    });
    assert!(!main.contains("Write the tests"));

    // The card's picker is the window's own.
    say(&shell, &mut own_cx, own, "/model");
    wait(&mut own_cx, "the picker", |cx| {
        cx.debug_bounds("model-picker-panel").is_some()
    });
    settle(cx);
    assert!(cx.debug_bounds("model-picker-panel").is_none());

    own_cx.simulate_keystrokes("escape");
    say(&shell, &mut own_cx, own, "/focus");
    wait(&mut own_cx, "no rail in focus mode", |cx| {
        cx.debug_bounds("right-rail").is_none()
    });
}

/// The main pane alone on A, its only tab.
fn only_a(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    shell.update(cx, |s, cx| s.update_state(cx, |st| st.close_tab(B)));
    settle(cx);
    wake(shell, cx, PaneId::Main, A);
}

fn hold_new(server: &Gated) -> resting_shell::gate::Gate {
    server.hold(|r| {
        r.method == "POST" && r.url == "/api/sessions" && r.body["resume"].as_str().is_none()
    })
}

fn made_new(server: &Gated) -> usize {
    let starts = server.seen("POST", "/api/sessions");
    let new = starts
        .iter()
        .filter(|r| r.body["resume"].as_str().is_none());
    new.count()
}

/// GF395.
#[test]
fn a_split_chat_that_never_started_is_gone_on_return() {
    for away in [Route::page(HERE, WorkspacePage::Git), chat_page(THERE)] {
        let server = Gated::new();
        let _held = hold_new(&server);
        let mut app = app();
        let (shell, cx) = open(&mut app, Data::new(&server));
        only_a(&shell, cx);
        shell.update(cx, |s, cx| s.toggle_split(cx));
        wait(cx, "the split's create", |_| made_new(&server) == 1);
        let open = |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).split_open());
        assert!(open(cx));
        // The other workspace's chat is new too.
        let other = usize::from(away == chat_page(THERE));
        go(&shell, cx, away);
        wait(cx, "the page", |_| made_new(&server) == 1 + other);
        a_moment(cx);
        assert!(!open(cx));
        assert_eq!(made_new(&server), 1 + other);
        go(&shell, cx, chat_page(HERE));
        a_moment(cx);
        assert!(!open(cx));
        assert_eq!(made_new(&server), 1 + other);
    }
}

/// GF525.
#[test]
fn back_on_the_chat_the_main_pane_is_the_active_one() {
    let server = Gated::new();
    let mut app = app();
    let (_data, shell, cx) = split(&mut app, &server);
    for away in [Route::page(HERE, WorkspacePage::Git), chat_page(THERE)] {
        shell.update(cx, |s, cx| s.focus_pane(SplitPaneId::Split, cx));
        settle(cx);
        let active = |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).focused_pane());
        assert_eq!(active(cx), SplitPaneId::Split);
        go(&shell, cx, away);
        go(&shell, cx, chat_page(HERE));
        wait(cx, "the split back", |cx| {
            cx.read(|cx| shell.read(cx).split_open())
        });
        assert_eq!(active(cx), SplitPaneId::Primary);
    }
}

/// GF521.
#[test]
fn the_only_tab_opens_in_the_split_pane() {
    let server = Gated::new();
    let held = hold_new(&server);
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    only_a(&shell, cx);
    shell.update(cx, |s, cx| s.open_in_split(A, cx));
    wait(cx, "the new chat's create", |_| made_new(&server) == 1);
    a_moment(cx);
    held.open();
    wait(cx, "A on the right", |cx| {
        session(&shell, cx, PaneId::Split).as_deref() == Some(A)
    });
    assert_eq!(
        session(&shell, cx, PaneId::Main).as_deref(),
        Some("fresh-1")
    );
}

/// GF521: no split comes up later when the new chat didn't start.
#[test]
fn a_failed_move_to_the_split_pane_is_over() {
    let server = Gated::new();
    let fails = Arc::new(AtomicBool::new(true));
    let failing = fails.clone();
    server.answer(move |r| {
        let new = r.method == "POST"
            && r.url == "/api/sessions"
            && r.body["resume"].as_str().is_none()
            && failing.load(Ordering::SeqCst);
        new.then(|| (500, json!({"error": "no claude here"})))
    });
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    only_a(&shell, cx);
    shell.update(cx, |s, cx| s.open_in_split(A, cx));
    wait(cx, "the error", |cx| {
        cx.debug_bounds("session-error").is_some()
    });
    settle(cx);
    fails.store(false, Ordering::SeqCst);
    shell.update(cx, |s, cx| s.update_state(cx, |st| st.new_tab()));
    wait(cx, "a new chat", |cx| {
        live(&shell, cx, PaneId::Main).is_some_and(|id| id != A)
    });
    a_moment(cx);
    assert!(!cx.read(|cx| shell.read(cx).split_open()));
}

/// GF526.
#[test]
fn popping_out_a_chat_that_has_a_window_leaves_the_main_one() {
    let server = Gated::new();
    held_by_another(&server, B);
    let mut app = app();
    let (shell, cx) = open(&mut app, Data::new(&server));
    wake(&shell, cx, PaneId::Main, A);
    let (_, mut own) = pop_out(&shell, cx, B);
    wait(&mut own, "the window's claim", |_| claims(&server, B) == 1);
    shell.update(cx, |s, cx| s.update_state(cx, |st| st.select_tab(B)));
    settle(cx);
    let windows = cx.cx.update(|cx| cx.windows().len());
    pop_out(&shell, cx, B);
    assert_eq!(cx.cx.update(|cx| cx.windows().len()), windows);
    let tabs = cx.read(|cx| {
        let strip = shell.read(cx).state().strip(HERE).unwrap();
        strip.tabs().to_vec()
    });
    assert_eq!(tabs, [A]);
    wait(&mut own, "the lock back", |_| claims(&server, B) == 2);
}

/// GF106: a pop-out the system doesn't open leaves the tab, the split pane
/// and the text where they are, and says so.
#[test]
fn a_pop_out_that_cannot_open_keeps_its_tab() {
    let server = Gated::new();
    let mut app = app();
    let (_data, shell, cx) = split(&mut app, &server);
    write(&shell, cx, PaneId::Split, "half a thought");
    let open = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            let s = shell.read(cx);
            let ws = s.state().chat_workspace().unwrap().id.clone();
            let tabs = s.state().strip(&ws).unwrap().tabs().to_vec();
            (tabs, s.split_session_id())
        })
    };
    let before = open(cx);
    cx.update(|_, cx| cx.set_global(claudius_app::chat_window::NoWindows));
    cx.update(|window, cx| {
        shell.update(cx, |s, cx| assert!(!s.pop_out_session(B, window, cx)));
    });
    settle(cx);
    assert_eq!(open(cx), before);
    assert_eq!(
        toast(&shell, cx, PaneId::Main).as_deref(),
        Some(claudius_app::chat_window::NO_WINDOW)
    );
    wait(cx, "the text", |cx| {
        text(&shell, cx, PaneId::Split) == "half a thought"
    });

    cx.update(|_, cx| cx.remove_global::<claudius_app::chat_window::NoWindows>());
    let (at, mut own) = pop_out(&shell, cx, B);
    assert!(!open(cx).0.contains(&B.to_owned()));
    wait(&mut own, "its text", |cx| {
        text(&shell, cx, at) == "half a thought"
    });
}

/// GF569, GF570: an overlay is its pane's: as wide as fits there, in it
/// whatever pane is clicked, beside the other's.
#[test]
fn each_pane_has_its_own_overlay() {
    let server = Gated::new();
    let mut app = app();
    let (_data, shell, cx) = split(&mut app, &server);
    say(&shell, cx, PaneId::Main, "/context");
    wait(cx, "the overlay", |cx| {
        cx.debug_bounds("context-overlay").is_some()
    });
    let inside = |cx: &mut VisualTestContext, pane: &'static str, overlay: [&'static str; 2]| {
        let p = cx.debug_bounds(pane).unwrap();
        for id in overlay {
            let b = cx.debug_bounds(id).unwrap();
            assert!(p.left() <= b.left() && b.right() <= p.right(), "{id}");
        }
    };
    let context = ["context-overlay", "context-overlay-close"];
    inside(cx, "chat-pane-primary", context);

    // A click in the other pane.
    let box_at = cx.debug_bounds("split-composer-host").unwrap().center();
    cx.simulate_click(box_at, Default::default());
    settle(cx);
    let split_at = PaneId::from(SplitPaneId::Split);
    assert_eq!(
        cx.read(|cx| shell.read(cx).focused_pane()),
        SplitPaneId::Split
    );
    inside(cx, "chat-pane-primary", context);
    assert!(focused(&shell, cx, split_at));

    say(&shell, cx, split_at, "/status");
    wait(cx, "the second overlay", |cx| {
        cx.debug_bounds("status-overlay").is_some()
    });
    let status = ["status-overlay", "status-overlay-close"];
    inside(cx, "split-pane", status);
    inside(cx, "chat-pane-primary", context);

    // At the narrowest.
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert!(cx.debug_bounds("status-overlay").is_none());
    assert!(cx.debug_bounds("context-overlay").is_some());
    let divider = cx.debug_bounds("split-divider").unwrap().center();
    cx.simulate_mouse_down(divider, gpui::MouseButton::Left, Default::default());
    cx.simulate_mouse_move(
        gpui::point(gpui::px(0.), divider.y),
        gpui::MouseButton::Left,
        Default::default(),
    );
    cx.simulate_mouse_up(
        gpui::point(gpui::px(0.), divider.y),
        gpui::MouseButton::Left,
        Default::default(),
    );
    settle(cx);
    inside(cx, "chat-pane-primary", context);

    let close = cx.debug_bounds("context-overlay-close").unwrap().center();
    cx.simulate_click(close, Default::default());
    settle(cx);
    assert!(cx.read(|cx| shell.read(cx).overlay_kind()).is_none());
}

/// GF135: a reopened question answered while a turn runs says so, in every
/// pane, once.
#[test]
fn an_answer_queued_from_any_pane_is_announced() {
    let server = Gated::new();
    let mut app = app();
    let (_data, shell, cx) = split(&mut app, &server);
    let ask = json!({ "questions": [{
        "question": "Which?", "header": "Pick", "multiSelect": false,
        "options": [{ "label": "One", "description": "" }, { "label": "Two", "description": "" }],
    }] });
    let heard = |cx: &mut VisualTestContext, at: PaneId| {
        let pane = cx.read(|cx| shell.read(cx).pane(at, cx).unwrap());
        // A turn runs.
        pane.chat.unwrap().act(|s, _| {
            s.pending = true;
            Vec::new()
        });
        settle(cx);
        let prompts = pane.prompts.unwrap();
        cx.update(|_, cx| prompts.reopen_ask("toolu_old", &ask, cx));
        settle(cx);
        cx.executor().advance_clock(Duration::from_millis(600));
        for button in ["ask-option-0", "ask-submit"] {
            click(cx, button);
        }
        let mut times = 0;
        let mut last = false;
        for _ in 0..20 {
            cx.executor().advance_clock(Duration::from_millis(50));
            settle(cx);
            let now = cx.update(|window, _| {
                probe::all(window)
                    .into_iter()
                    .any(|n| n.value() == Some("Message queued."))
            });
            times += usize::from(now && !last);
            last = now;
        }
        times
    };
    probe::enable();
    assert_eq!(heard(cx, PaneId::Main), 1);
    cx.executor().advance_clock(Duration::from_secs(6));
    settle(cx);
    assert_eq!(heard(cx, PaneId::Split), 1);
    let (own, mut own_cx) = pop_out(&shell, cx, B);
    wake(&shell, &mut own_cx, own, B);
    assert_eq!(heard(&mut own_cx, own), 1);
}

/// GF386: a pick made in the split pane or a pop-out while its session still
/// opens is said not to be set: there, or in the main window once the pane is
/// gone. Once it is open, the pick is made.
#[test]
fn a_pick_in_a_pane_whose_session_opens_is_reported() {
    for window in [false, true] {
        for way in ["typed", "picked", "closes"] {
            let closes = way == "closes";
            let server = Gated::new();
            let gate = server.hold_wake(B);
            let mut app = app();
            let (shell, cx) = open(&mut app, Data::new(&server));
            wake(&shell, cx, PaneId::Main, A);
            let (at, mut own) = if window {
                pop_out(&shell, cx, B)
            } else {
                shell.update(cx, |s, cx| s.open_in_split(B, cx));
                (PaneId::Split, cx.clone())
            };
            let what = format!("{at:?} {way}");
            wait(&mut own, "the pane's box", |cx| {
                let pane = cx.read(|cx| shell.read(cx).pane(at, cx).unwrap());
                cx.read(|cx| {
                    (pane.composer).is_some_and(|c| c.read(cx).model().session_id() == Some(B))
                })
            });
            let pick = "/model claude-sonnet-5-6";
            let picks = || {
                let sent = writes(&server, 0).into_iter();
                sent.filter(|r| r.url.contains(B) && r.body["model"] == "claude-sonnet-5-6")
                    .count()
            };
            if closes {
                let c = composer(&shell, &mut own, at);
                c.update_in(&mut own, |c, window, cx| {
                    c.append(pick, window, cx);
                    c.submit(window, cx);
                });
                if window {
                    own.update(|window, _| window.remove_window());
                } else {
                    shell.update(cx, |s, cx| s.close_split(cx));
                }
                wait(cx, &what, |cx| {
                    toast(&shell, cx, PaneId::Main).as_deref() == Some(PICK_NOT_SENT)
                });
                gate.open();
                settle(cx);
                assert_eq!(picks(), 0, "{what}");
                continue;
            }
            if way == "picked" {
                let status = own.read(|cx| shell.read(cx).pane_status(at, cx));
                status.expect("its status line").update(&mut own, |v, cx| {
                    v.pick(Pick::Model("claude-sonnet-5-6".into()), cx);
                });
            } else {
                say(&shell, &mut own, at, pick);
            }
            wait(&mut own, &what, |cx| {
                toast(&shell, cx, at).as_deref() == Some(PICK_NOT_SENT)
            });
            assert_eq!(toast(&shell, cx, PaneId::Main), None, "{what}");
            gate.open();
            wait(&mut own, "the pane open", |cx| {
                live(&shell, cx, at).as_deref() == Some(B)
            });
            assert_eq!(picks(), 0, "{what}");
            say(&shell, &mut own, at, pick);
            wait(&mut own, "the pick", |_| picks() == 1);
        }
    }
}

/// The title `at`'s session has.
fn title(shell: &Entity<Shell>, cx: &mut VisualTestContext, at: PaneId) -> Option<String> {
    cx.read(|cx| {
        let pane = shell.read(cx).pane(at, cx)?;
        pane.read(|s| s.session_title.as_str().map(str::to_owned))?
    })
}

/// How many new names `id` was sent.
fn renames(server: &Gated, id: &str) -> usize {
    let sent = server.seen("POST", "/api/sessions/rename");
    sent.iter().filter(|r| r.body["sessionId"] == id).count()
}

/// Who opened its title for renaming.
fn renaming(shell: &Entity<Shell>, cx: &mut VisualTestContext, ats: [PaneId; 2]) -> [bool; 2] {
    cx.read(|cx| ats.map(|at| shell.read(cx).recap_editing_in(at)))
}

/// What the goal row of `at` shows.
fn goal_row(shell: &Entity<Shell>, cx: &mut VisualTestContext, at: PaneId) -> Option<Banner> {
    cx.read(|cx| {
        let goal = shell.read(cx).goal_view_in(at, cx)?;
        goal.read(cx).banner().cloned()
    })
}

/// GF1125: the title shortcut and the field it opens are the pane's that has
/// the keyboard; the name goes to that pane's session, the focus to its box.
#[test]
fn each_pane_renames_its_own_session() {
    let server = Gated::new();
    each_pane(&server, |shell, cx, own, at| {
        let names = |id: &str| renames(&server, id);
        let before = names(B);
        write(shell, own, at, "");
        // Escape leaves the name as it is.
        own.simulate_keystrokes("cmd-alt-t");
        settle(own);
        assert_eq!(renaming(shell, own, [PaneId::Main, at]), [false, true]);
        own.simulate_input("not this");
        settle(own);
        own.simulate_keystrokes("escape");
        settle(own);
        assert_eq!(renaming(shell, own, [PaneId::Main, at]), [false, false]);
        assert_eq!(names(B), before);

        write(shell, own, at, "");
        own.simulate_keystrokes("cmd-alt-t");
        settle(own);
        own.simulate_input("Second chat");
        settle(own);
        assert!(own.debug_bounds("recap-title-input").is_some());
        own.simulate_keystrokes("enter");
        wait(own, "the new name", |cx| {
            title(shell, cx, at).as_deref() == Some("Second chat")
                && renaming(shell, cx, [PaneId::Main, at]) == [false, false]
        });
        assert_eq!(names(B), before + 1);
        assert_eq!(names(A), 0);
        assert!(focused(shell, own, at), "{at:?}");
        assert_ne!(
            title(shell, cx, PaneId::Main).as_deref(),
            Some("Second chat")
        );
    });
}

/// GF1125: a pane has its own goal row: a bare `/goal` opens it, and the goal
/// and its first message, typed at once, go to that pane's session.
#[test]
fn each_pane_sets_its_own_goal() {
    let server = Gated::new();
    each_pane(&server, |shell, cx, own, at| {
        let goals = |id: &str| {
            let url = format!("/api/sessions/{id}/goal");
            server.seen("POST", &url).len()
        };
        let sent = |id: &str| server.inputs(id).iter().filter(|t| *t == "ship it").count();
        let before = (goals(B), sent(B));
        say(shell, own, at, "/goal");
        wait(own, "the editor", |cx| {
            matches!(goal_row(shell, cx, at), Some(Banner::Editor { .. }))
        });
        assert!(own.debug_bounds("goal-banner-editor").is_some());
        let main = goal_row(shell, cx, PaneId::Main);
        assert!(!matches!(main, Some(Banner::Editor { .. })), "{main:?}");
        own.simulate_input("ship it");
        settle(own);
        own.simulate_keystrokes("enter");
        wait(own, "the goal and its message", |_| {
            (goals(B), sent(B)) == (before.0 + 1, before.1 + 1)
        });
        assert_eq!((goals(A), sent(A)), (0, 0));
    });
}

/// GF1125: the cross of one pane's empty goal row hides it in all of them, and
/// "Set a session goal" brings it back with that pane's editor open.
#[test]
fn hiding_the_goal_row_hides_it_in_every_pane() {
    let server = Gated::new();
    each_pane(&server, |shell, cx, own, at| {
        wait(own, "the row", |cx| {
            goal_row(shell, cx, at) == Some(Banner::Empty)
        });
        let goal = own.read(|cx| shell.read(cx).goal_view_in(at, cx).unwrap());
        goal.update(own, |g, cx| g.set_hidden(true, cx));
        settle(own);
        settle(cx);
        for p in [PaneId::Main, at] {
            assert_eq!(goal_row(shell, cx, p), Some(Banner::Hidden), "{p:?}");
        }
        // Over the row: the button shows on its hover.
        click(own, "recap-show-goal");
        settle(own);
        settle(cx);
        assert!(matches!(
            goal_row(shell, own, at),
            Some(Banner::Editor { .. })
        ));
        assert_eq!(goal_row(shell, cx, PaneId::Main), Some(Banner::Empty));
        let hidden = cx.read(|cx| {
            let key = claudius_panels::goal::GOAL_HIDDEN_KEY;
            shell.read(cx).store().get(key).map(str::to_owned)
        });
        assert_eq!(hidden, None);
    });
}

/// GF1125: what was open in the split pane's header goes with the pane, also
/// when the shortcut was used before.
#[test]
fn a_closed_split_pane_forgets_its_header() {
    let server = Gated::new();
    let mut app = app();
    let (_data, shell, cx) = split(&mut app, &server);
    write(&shell, cx, PaneId::Split, "");
    cx.simulate_keystrokes("cmd-alt-t");
    settle(cx);
    assert_eq!(
        renaming(&shell, cx, [PaneId::Main, PaneId::Split]),
        [false, true]
    );
    shell.update(cx, |s, cx| s.close_split(cx));
    settle(cx);
    assert!(cx.read(|cx| shell.read(cx).goal_view_in(PaneId::Split, cx).is_none()));
    shell.update(cx, |s, cx| s.open_in_split(B, cx));
    wait(cx, "the split pane", |cx| {
        goal_row(&shell, cx, PaneId::Split).is_some()
    });
    assert_eq!(
        renaming(&shell, cx, [PaneId::Main, PaneId::Split]),
        [false, false]
    );
    assert_eq!(renames(&server, B), 0);
}
