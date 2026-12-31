//! Several chats on screen at once (GF35 to GF42, GF46, GF105, GF393,
//! GF520): the split pane's and a pop-out's commands, buttons, keys, caps
//! and claims are their own chat's, and a session's text goes with it from
//! one pane to another. The whole shell over a held server. macOS (the
//! CoreText text system).

#![cfg(target_os = "macos")]

#[path = "support/resting_shell.rs"]
mod resting_shell;

use std::sync::Arc;
use std::time::Duration;

use claudius_app::pane::PaneId;
use claudius_app::shell::Shell;
use claudius_app::split_view::{SplitPaneId, split_session_key};
use claudius_app::store::LocalStore;
use claudius_chat::view::{CardAction, PillAction, RowAction};
use claudius_client::event::ServerEvent;
use claudius_composer::ComposerView;
use claudius_composer::model::Incoming;
use claudius_git::data::TransportGitData;
use claudius_overlays::{OverlaySources, TransportOverlayData};
use claudius_prompts::target::samples;
use claudius_status::view::Popup;
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};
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

    // What needs the main pane's header says so in its own pane.
    say(shell, cx, at, "/advisor");
    wait(cx, "the toast", |cx| toast(shell, cx, at).is_some());
    let what = match at {
        PaneId::Split => "In the split pane, use /advisor <model> or /advisor off",
        _ => "In this window, use /advisor <model> or /advisor off",
    };
    assert_eq!(toast(shell, cx, at).as_deref(), Some(what));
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
