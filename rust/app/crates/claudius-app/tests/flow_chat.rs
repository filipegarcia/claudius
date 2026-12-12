//! Flow batch 1, the chat (U21f): Playwright chat specs as native flow
//! tests on the headless driver (`claudius-ui-driver`) over the engine in
//! this process (a temporary HOME and config dir, the fake CLI, the updater
//! off). Each test is one spec, named after it, with the spec's steps and
//! assertions in its order and its lines cited; each runs in a process of
//! its own (`world_extra::own_process`). The conventions are
//! `flow_chat_smoke.rs`'s (U21d).
//!
//! Where a spec mocks the chat backend its stream and replies are canned
//! (`support/canned.rs`); where it drives a real session (`chat-scroll-pin`,
//! `session-resume`) the engine answers.
//!
//! What the native port reads from the model, where GPUI has no text query
//! (the drawn element is checked by its selector): the status line's label,
//! the transcript's messages, the composer's value, notices and queue rows.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

#[path = "support/canned.rs"]
mod canned;
#[path = "support/flow.rs"]
mod flow;
#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;
#[path = "support/world_extra.rs"]
mod world_extra;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use canned::{CannedTransport, Reply};
use claudius_app::data::ShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::Shell;
use claudius_client::types::Role;
use claudius_composer::model::Menu;
use claudius_core::session_manager::session_manager;
use claudius_transport::Request;
use claudius_ui_driver::{Drive as _, app};
use flow::{
    LIMIT, box_text, canned_page, close, fill, message_role, messages_saying, open_composer, page,
    ready_session, row_keys, scroll_metrics, side_routes, spec_backend, wheel,
};
use gpui::{Entity, VisualTestContext};
use serde_json::{Value, json};
use world::World;
use world_extra::{own_process, world_env};

/// A request on the engine, as `page.request` sends it from workspace
/// `ws`'s page.
fn api(w: &World, ws: &str, req: Request) -> (u16, Value) {
    let t = w.data.page(ws);
    let res = w
        .backend
        .handle()
        .block_on(async move { t.fetch(req).await })
        .unwrap();
    (
        res.status,
        serde_json::from_slice(&res.body).unwrap_or(Value::Null),
    )
}

/// `request.put("/api/sessions/open-tabs", {tabs: [], activeId: null})`:
/// the next page starts with no tab to restore.
fn clear_open_tabs(w: &World, ws: &str) {
    let (status, _) = api(
        w,
        ws,
        Request::new("PUT", "/api/sessions/open-tabs").json(r#"{"tabs":[],"activeId":null}"#),
    );
    assert_eq!(status, 200);
}

// ---- turn-status ------------------------------------------------------------

const TURN_SID: &str = "11111111-2222-3333-4444-555555555555";

/// `PRELUDE` (turn-status.spec.ts:82-93).
fn turn_prelude() -> Vec<Value> {
    vec![
        json!({"type": "ready", "sessionId": TURN_SID}),
        json!({"type": "sdk", "message": {"type": "system", "subtype": "init", "uuid": "sys-1", "model": "claude-sonnet-4-6"}}),
    ]
}

/// `assistantEvent(uuid, text)` (turn-status.spec.ts:95-109; the same in
/// sticky-user-message and sse-stream-recovery).
fn assistant_event(uuid: &str, text: &str) -> Value {
    json!({"type": "sdk", "message": {
        "type": "assistant", "uuid": uuid, "parent_tool_use_id": null,
        "message": {
            "model": "claude-sonnet-4-6",
            "content": [{"type": "text", "text": text}],
            "usage": {"input_tokens": 10, "output_tokens": 10},
        },
    }})
}

/// `status-line-text`'s text and `status-line-dot`'s `data-status`, once
/// the status line is drawn. The native dot carries its status in its
/// selector (`status-line-dot-<status>`).
fn status_line(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<(String, String)> {
    if !cx.drawn("status-line-text") {
        return None;
    }
    let m = cx.read(|cx| shell.read(cx).status_view()?.read(cx).model())?;
    let status = m.status.as_str().to_owned();
    cx.drawn(&format!("status-line-dot-{status}"))
        .then_some((m.label, status))
}

/// One of the spec's pages: the stream is `events` after the prelude; the
/// status line settles on `label` with the dot's `data-status` `status`.
fn turn_status_page(
    app: &mut gpui::TestAppContext,
    w: &World,
    store: &str,
    tail: Vec<Value>,
    label: &str,
    status: &str,
) {
    let ws = w.workspaces[0].id.clone();
    let t = CannedTransport::new(Some(w.data.page(&ws)));
    let mut events = turn_prelude();
    events.extend(tail);
    spec_backend(&t, TURN_SID, events);
    let (shell, cx) = canned_page(app, w, &t, store);
    // `toBeVisible({timeout: 15_000})`, then `toHaveText` (it retries).
    cx.wait_until_real("status-line-text", LIMIT, |cx| cx.drawn("status-line-text"));
    let want = (label.to_owned(), status.to_owned());
    let mut last = None;
    let t0 = std::time::Instant::now();
    while last.as_ref() != Some(&want) {
        assert!(
            t0.elapsed() < LIMIT,
            "the status line stayed {last:?}, not {want:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
        cx.settle();
        last = status_line(&shell, cx);
    }
    // The terminal state holds (a later replay of the mocked stream, which
    // ends and is fetched again, doesn't move it).
    std::thread::sleep(Duration::from_millis(300));
    cx.settle();
    assert_eq!(status_line(&shell, cx), Some(want));
    close(cx);
}

#[test]
fn turn_status() {
    own_process("turn_status", turn_status_flow);
}

fn turn_status_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let mut app = app();

    // ── "idle attach: StatusLine settles on 'Idle' when the server reports
    // idle" (:112-132): text "Idle" (:127), data-status "idle" (:128-131).
    turn_status_page(
        &mut app,
        &w,
        "store-1.json",
        vec![
            json!({"type": "replay_done", "hasMoreAbove": false}),
            json!({"type": "turn_status", "status": "idle"}),
        ],
        "Idle",
        "idle",
    );

    // ── "mid-turn attach: 'turn_status=running' after replay_done flips the
    // StatusLine to 'Working'" (:134-158): "Working" (:153), "working"
    // (:154-157).
    turn_status_page(
        &mut app,
        &w,
        "store-2.json",
        vec![
            assistant_event("a1", "partial reply mid-turn..."),
            json!({"type": "replay_done", "hasMoreAbove": false}),
            json!({"type": "turn_status", "status": "running"}),
        ],
        "Working",
        "working",
    );

    // ── "running → idle transition: a later 'turn_status=idle' settles the
    // StatusLine" (:160-186): "Idle" (:181), "idle" (:182-185).
    turn_status_page(
        &mut app,
        &w,
        "store-3.json",
        vec![
            assistant_event("a1", "still working..."),
            json!({"type": "replay_done", "hasMoreAbove": false}),
            json!({"type": "turn_status", "status": "running"}),
            json!({"type": "turn_status", "status": "idle"}),
        ],
        "Idle",
        "idle",
    );
    w.shutdown();
}

// ---- chat-scroll-pin --------------------------------------------------------

/// `NEAR_BOTTOM_PX` (chat-scroll-pin.spec.ts:33), MessageList.tsx's.
const NEAR_BOTTOM_PX: f32 = 80.;

/// `POST /api/sessions/<id>/dev-broadcast` with `{event}`: the route is
/// `Session::broadcast` behind the dev gate (claudius-server
/// `sessions.rs` `dev_broadcast`), and the in-process engine keeps the dev
/// routes off, so the port calls the session's `broadcast` itself.
fn dev_broadcast(session_id: &str, event: Value) {
    let s = session_manager()
        .get(session_id)
        .unwrap_or_else(|| panic!("dev-broadcast should succeed for {session_id}"));
    s.broadcast(event);
}

/// The event's `at`, when the spec passes one.
fn stamped(mut event: Value, at: Option<u64>) -> Value {
    if let Some(at) = at {
        event["at"] = json!(at);
    }
    event
}

/// `pushAssistant` (:42-69).
fn push_assistant(session_id: &str, text: &str, uuid: &str, at: Option<u64>) {
    dev_broadcast(session_id, stamped(assistant_event(uuid, text), at));
}

/// `pushUser` (:71-89).
fn push_user(session_id: &str, text: &str, uuid: &str, at: Option<u64>) {
    let event = json!({"type": "sdk", "message": {
        "type": "user", "uuid": uuid,
        "message": {"content": [{"type": "text", "text": text}]},
    }});
    dev_broadcast(session_id, stamped(event, at));
}

/// `longReplyText()` (:91-97; the same in sticky-user-message).
fn long_reply_text() -> String {
    let paragraph =
        "This is a long paragraph of assistant reply text designed to fill the chat viewport. "
            .repeat(8);
    (1..=80)
        .map(|i| format!("Paragraph {i}. {paragraph}"))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// `[data-message-uuid="<uuid>"]` attached, in a drawn transcript.
fn attached(shell: &Entity<Shell>, cx: &mut VisualTestContext, uuid: &str) -> bool {
    cx.drawn("transcript") && row_keys(shell, cx).contains(&format!("m:{uuid}"))
}

/// `scrollMetrics(page, anchor)?.distFromBottom ?? 9999`.
fn dist_from_bottom(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> f32 {
    scroll_metrics(shell, cx).map_or(9999., |m| m.dist_from_bottom)
}

/// `page.goto("/")` and `waitForBoundSession` on the engine, after the
/// spec's `beforeEach` (:136-138).
fn bound_page<'a>(
    app: &'a mut gpui::TestAppContext,
    w: &World,
    store: &str,
) -> (Entity<Shell>, &'a mut VisualTestContext, String) {
    let ws = w.workspaces[0].id.clone();
    clear_open_tabs(w, &ws);
    let data: Arc<dyn ShellData> = w.data.clone();
    let (shell, cx) = page(app, w, data, store);
    let id = cx.wait_until_real("the bound session", LIMIT, |cx| ready_session(&shell, cx));
    assert_eq!(id.len(), 36, "{id}");
    (shell, cx, id)
}

#[test]
fn chat_scroll_pin() {
    own_process("chat_scroll_pin", chat_scroll_pin_flow);
}

fn chat_scroll_pin_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let mut app = app();

    // ── "a reader scrolled up into history is NOT yanked to the bottom when
    // the model sends another message" (:140-183)
    let (shell, cx, id) = bound_page(&mut app, &w, "store-1.json");
    // :148-149
    push_user(&id, "What is the meaning of life?", "user-bug2", None);
    push_assistant(&id, &long_reply_text(), "asst-1", None);
    // :151
    cx.wait_until_real("asst-1", LIMIT, |cx| attached(&shell, cx, "asst-1"));
    assert_eq!(message_role(&shell, cx, "asst-1"), Some(Role::Assistant));
    // :154-158: the reply overflows the viewport.
    cx.wait_until_real("the reply to overflow", LIMIT, |cx| {
        scroll_metrics(&shell, cx).is_some_and(|m| m.scroll_height > 1500.)
    });
    // :163-164: the reader scrolls to the top; "Jump to latest" shows.
    wheel(cx, 1_000_000.);
    cx.wait_until_real("jump-to-latest", LIMIT, |cx| cx.drawn("jump-to-latest"));
    // :166-168
    let before = scroll_metrics(&shell, cx).expect("the scroll container");
    assert!(before.dist_from_bottom > 300., "{before:?}");
    // :172-173: another message arrives.
    push_assistant(
        &id,
        "A second assistant message arrives mid-read.",
        "asst-2",
        None,
    );
    cx.wait_until_real("asst-2", LIMIT, |cx| attached(&shell, cx, "asst-2"));
    // :176-182: the reader stayed.
    std::thread::sleep(Duration::from_millis(300));
    cx.settle();
    assert!(cx.drawn("jump-to-latest"));
    let after = scroll_metrics(&shell, cx).expect("the scroll container");
    assert!(
        after.dist_from_bottom > 300.,
        "reader was yanked toward the bottom: distFromBottom {} → {}",
        before.dist_from_bottom,
        after.dist_from_bottom
    );
    close(cx);

    // ── "a reader sitting at the bottom keeps following new messages"
    // (:207-281)
    let (shell, cx, id) = bound_page(&mut app, &w, "store-2.json");
    // :215-216
    push_user(&id, "Walk me through it.", "user-follow", None);
    push_assistant(&id, &long_reply_text(), "follow-1", None);
    // :218-220
    cx.wait_until_real("follow-1", LIMIT, |cx| attached(&shell, cx, "follow-1"));
    // :223-232: overflowing, and pinned at the bottom.
    cx.wait_until_real("the reply to overflow", LIMIT, |cx| {
        scroll_metrics(&shell, cx).is_some_and(|m| m.scroll_height > 1500.)
    });
    cx.wait_until_real("the bottom", LIMIT, |cx| {
        dist_from_bottom(&shell, cx) <= NEAR_BOTTOM_PX
    });
    // :249-266: a burst of messages; the reader doesn't scroll.
    for i in 2..=12 {
        let text = (1..=6)
            .map(|k| {
                format!(
                    "Follow-up message {i}, line {k}. {}",
                    "Filler text to add height. ".repeat(6)
                )
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        push_assistant(&id, &text, &format!("follow-{i}"), None);
    }
    cx.wait_until_real("follow-12", LIMIT, |cx| attached(&shell, cx, "follow-12"));
    // :270-276: still following the tail.
    cx.wait_until_real("the bottom, after the burst", LIMIT, |cx| {
        dist_from_bottom(&shell, cx) <= NEAR_BOTTOM_PX
    });
    // :280
    assert!(cx.hidden("jump-to-latest"));
    close(cx);

    // ── "a record that sorts to the front does not move a reader who is at
    // the bottom" (:300-360)
    let (shell, cx, id) = bound_page(&mut app, &w, "store-3.json");
    // :313-326: 25 turns with explicit, ordered timestamps.
    let base: u64 = 1_800_000_000_000;
    for i in 0..25_u64 {
        push_user(
            &id,
            &format!("Question {i}?"),
            &format!("q-{i}"),
            Some(base + i * 1000),
        );
        let text = (0..4)
            .map(|k| format!("Answer {i} line {k}. {}", "body ".repeat(30)))
            .collect::<Vec<_>>()
            .join("\n\n");
        push_assistant(&id, &text, &format!("ans-{i}"), Some(base + i * 1000 + 1));
    }
    // :327-329
    cx.wait_until_real("ans-24", LIMIT, |cx| attached(&shell, cx, "ans-24"));
    // :332-336: overflowing, and parked at the bottom.
    cx.wait_until_real("the bottom", LIMIT, |cx| {
        dist_from_bottom(&shell, cx) <= NEAR_BOTTOM_PX
    });
    // :339-348: a record from the past sorts ahead of everything.
    push_assistant(
        &id,
        "An older record replayed from disk mid-turn.",
        "ghost-old",
        Some(base - 500_000),
    );
    cx.wait_until_real("ghost-old", LIMIT, |cx| attached(&shell, cx, "ghost-old"));
    // It sorts ahead of everything on screen (the spec's premise).
    let first = row_keys(&shell, cx)
        .into_iter()
        .find(|k| k.starts_with("m:"));
    assert_eq!(first.as_deref(), Some("m:ghost-old"));
    // :352-358: the reader is still at the bottom.
    std::thread::sleep(Duration::from_millis(300));
    cx.settle();
    let dist = dist_from_bottom(&shell, cx);
    assert!(
        dist <= NEAR_BOTTOM_PX,
        "a front-sorting record scrolled the reader up: {dist}"
    );
    // :359
    assert!(cx.hidden("jump-to-latest"));
    close(cx);
    w.shutdown();
}

// ---- sticky-user-message ----------------------------------------------------

const STICKY_SID: &str = "11111111-2222-3333-4444-555555555555";
const USER_UUID: &str = "user-1";
const ASSISTANT_UUID: &str = "asst-1";
const USER_TEXT: &str = "What is the meaning of life, the universe, and everything?";

/// The spec's stream (sticky-user-message.spec.ts:138-143, :212-217):
/// `PRELUDE`, one user message, one very long reply, the replay's end.
fn sticky_events() -> Vec<Value> {
    vec![
        json!({"type": "ready", "sessionId": STICKY_SID}),
        json!({"type": "sdk", "message": {"type": "system", "subtype": "init", "uuid": "sys-1", "model": "claude-sonnet-4-6"}}),
        // `userEvent` (:94-103).
        json!({"type": "sdk", "message": {
            "type": "user", "uuid": USER_UUID,
            "message": {"content": [{"type": "text", "text": USER_TEXT}]},
        }}),
        assistant_event(ASSISTANT_UUID, &long_reply_text()),
        json!({"type": "replay_done", "hasMoreAbove": false}),
    ]
}

/// The spec's page, with both messages mounted (:151-152, :223-224).
fn sticky_page<'a>(
    app: &'a mut gpui::TestAppContext,
    w: &World,
    store: &str,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    let ws = w.workspaces[0].id.clone();
    let t = CannedTransport::new(Some(w.data.page(&ws)));
    spec_backend(&t, STICKY_SID, sticky_events());
    let (shell, cx) = canned_page(app, w, &t, store);
    cx.wait_until_real("both messages", LIMIT, |cx| {
        attached(&shell, cx, USER_UUID) && attached(&shell, cx, ASSISTANT_UUID)
    });
    assert_eq!(message_role(&shell, cx, USER_UUID), Some(Role::User));
    assert_eq!(messages_saying(&shell, cx, USER_TEXT), 1);
    (shell, cx)
}

/// `Math.abs(userMsg.getBoundingClientRect().top - scrollerTop)`, with the
/// user message in the viewport (`toBeInViewport`). The latest prompt is
/// drawn stuck to the transcript's top (`sticky-prompt`) or in the flow
/// (`pinned-flow`).
fn user_message_top_delta(cx: &mut VisualTestContext) -> f32 {
    let scroller = cx.bounds("transcript");
    let user = cx
        .try_bounds("sticky-prompt")
        .or_else(|| cx.try_bounds("pinned-flow"))
        .expect("the latest prompt is drawn");
    assert!(
        user.intersects(&scroller),
        "the user message is in the viewport: {user:?} in {scroller:?}"
    );
    f32::from(user.origin.y - scroller.origin.y).abs()
}

#[test]
fn sticky_user_message() {
    own_process("sticky_user_message", sticky_user_message_flow);
}

fn sticky_user_message_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let mut app = app();

    // ── "keeps the most recent user message visible at the top of the chat
    // while scrolled through a long reply" (:135-202)
    let (shell, cx) = sticky_page(&mut app, &w, "store-1.json");
    // :157-178: scroll to the bottom.
    wheel(cx, -1_000_000.);
    let m = scroll_metrics(&shell, cx).expect("the scroll container");
    // :183-186: the reply overflows the viewport.
    assert!(m.scroll_height > m.client_height + 100., "{m:?}");
    assert!(m.scroll_top > 100., "{m:?}");
    // :191: still in the viewport, stuck to its top.
    assert!(cx.drawn("sticky-prompt"));
    // :197-201
    let delta = user_message_top_delta(cx);
    assert!(delta < 16., "{delta}");
    close(cx);

    // ── "on initial activation, lands with the last user message at the top
    // of the viewport (no manual scroll)" (:204-257)
    let (shell, cx) = sticky_page(&mut app, &w, "store-2.json");
    // :241: the scroll container.
    assert!(scroll_metrics(&shell, cx).is_some());
    // :252-256
    let delta = user_message_top_delta(cx);
    assert!(delta < 16., "{delta}");
    close(cx);
    w.shutdown();
}

// ---- sse-stream-recovery ----------------------------------------------------

const RECOVERY_SID: &str = "99999999-8888-7777-6666-555555555555";
/// Only the first stream serves it (sse-stream-recovery.spec.ts:29).
const BEFORE_TEXT: &str = "Checking how that page renders timestamps.";
/// Only served after the recovery (:31).
const AFTER_TEXT: &str = "Everything on that page is stored in UTC.";
/// Only `system:init` announces it (:50).
const SDK_COMMAND: &str = "zz-fake-deploy";

/// One entry of the spec's per-connection script (:102).
#[derive(Clone)]
enum Attempt {
    NotFound,
    Events(Vec<Value>),
}

/// `PRELUDE` (:52-64), or without `system:init` (`PRELUDE_WITHOUT_INIT`,
/// :67).
fn recovery_prelude(init: bool) -> Vec<Value> {
    let mut out = vec![json!({"type": "ready", "sessionId": RECOVERY_SID})];
    if init {
        out.push(json!({"type": "sdk", "message": {
            "type": "system", "subtype": "init", "uuid": "sys-1",
            "model": "claude-sonnet-4-6", "slash_commands": [SDK_COMMAND],
        }}));
    }
    out
}

/// `TAIL` (:85-88).
fn recovery_tail() -> Vec<Value> {
    vec![
        json!({"type": "replay_done", "hasMoreAbove": false}),
        json!({"type": "turn_status", "status": "idle"}),
    ]
}

/// The spec's `mockChatBackend(page, script)` (:100-160): the stream
/// answers the script's entries in turn and holds the last one; its bodies
/// start with `retry: 500` (`sseBody`, :42-44). The counter is the spec's
/// `attempts()`.
fn recovery_backend(t: &CannedTransport, script: Vec<Attempt>) -> Arc<AtomicUsize> {
    let attempts = Arc::new(AtomicUsize::new(0));
    t.route("**/api/sessions", |r| {
        (r.method == "POST").then(|| Reply::json(json!({ "id": RECOVERY_SID }).to_string()))
    });
    let n = attempts.clone();
    t.route(
        &format!("**/api/sessions/{RECOVERY_SID}/stream*"),
        move |_| {
            let i = n.fetch_add(1, Ordering::SeqCst);
            Some(match &script[i.min(script.len() - 1)] {
                Attempt::NotFound => Reply {
                    status: 404,
                    headers: vec![("content-type", "text/plain".into())],
                    body: "session not found".into(),
                },
                Attempt::Events(events) => {
                    let mut reply = Reply::sse(events);
                    reply.body = format!("retry: 500\n\n{}", reply.body);
                    reply
                }
            })
        },
    );
    side_routes(t, RECOVERY_SID);
    attempts
}

/// The spec's script (:164-187, :225-245): a healthy attach, three 404s,
/// then `recovered`.
fn recovery_script(recovered: Vec<Value>) -> Vec<Attempt> {
    let mut first = recovery_prelude(true);
    first.push(assistant_event("a1", BEFORE_TEXT));
    first.extend(recovery_tail());
    vec![
        Attempt::Events(first),
        Attempt::NotFound,
        Attempt::NotFound,
        Attempt::NotFound,
        Attempt::Events(recovered),
    ]
}

/// `page.getByText(text)` visible: one message says it, in a drawn
/// transcript.
fn text_visible(shell: &Entity<Shell>, cx: &mut VisualTestContext, text: &str) -> bool {
    cx.drawn("transcript") && messages_saying(shell, cx, text) == 1
}

#[test]
fn sse_stream_recovery() {
    own_process("sse_stream_recovery", sse_stream_recovery_flow);
}

fn sse_stream_recovery_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let ws = w.workspaces[0].id.clone();
    let mut app = app();

    // ── "a dead stream reconnects and rebuilds the transcript it missed"
    // (:163-213)
    let mut recovered = recovery_prelude(true);
    recovered.push(assistant_event("a1", BEFORE_TEXT));
    recovered.push(assistant_event("a2", AFTER_TEXT));
    recovered.extend(recovery_tail());
    let t = CannedTransport::new(Some(w.data.page(&ws)));
    let attempts = recovery_backend(&t, recovery_script(recovered));
    let (shell, cx) = canned_page(&mut app, &w, &t, "store-1.json");
    // :192-193: the tab has a transcript.
    cx.wait_until_real("the first reply", LIMIT, |cx| {
        text_visible(&shell, cx, BEFORE_TEXT)
    });
    assert_eq!(messages_saying(&shell, cx, AFTER_TEXT), 0);
    // :198-199: the stream dies and stays dead past the debounce.
    cx.wait_until_real("the Reconnecting badge", LIMIT, |cx| {
        cx.drawn("status-line-stream")
    });
    // :202: the stale transcript is still there.
    assert!(text_visible(&shell, cx, BEFORE_TEXT));
    assert_eq!(messages_saying(&shell, cx, AFTER_TEXT), 0);
    // :205-207: recovery lands; the badge clears.
    cx.wait_until_real("the missed reply", LIMIT, |cx| {
        text_visible(&shell, cx, AFTER_TEXT)
    });
    cx.wait_until_real("the badge gone", LIMIT, |cx| {
        cx.count("status-line-stream") == 0
    });
    assert!(text_visible(&shell, cx, BEFORE_TEXT));
    // :212: the reconnects past the second are the client's own.
    let n = attempts.load(Ordering::SeqCst);
    assert!(n >= 5, "{n} stream attempts");
    close(cx);

    // ── "init-derived chrome survives a rebuild that replays no
    // system:init" (:215-262)
    let mut recovered = recovery_prelude(false);
    recovered.push(assistant_event("a1", BEFORE_TEXT));
    recovered.push(assistant_event("a2", AFTER_TEXT));
    recovered.push(json!({
        "type": "session_snapshot",
        "init": {"slashCommands": [SDK_COMMAND], "agents": [], "skills": []},
    }));
    recovered.extend(recovery_tail());
    let t = CannedTransport::new(Some(w.data.page(&ws)));
    recovery_backend(&t, recovery_script(recovered));
    let (shell, cx) = canned_page(&mut app, &w, &t, "store-2.json");
    // :248
    cx.wait_until_real("the first reply", LIMIT, |cx| {
        text_visible(&shell, cx, BEFORE_TEXT)
    });
    // :252: the rebuild landed.
    cx.wait_until_real("the missed reply", LIMIT, |cx| {
        text_visible(&shell, cx, AFTER_TEXT)
    });
    // :254-257
    open_composer(&shell, cx);
    cx.click("prompt-input");
    for ch in "/zz-fake".chars() {
        cx.simulate_input(&ch.to_string());
        cx.settle();
    }
    // :261: the picker lists the SDK's command.
    cx.wait_until_real("the SDK command in the picker", LIMIT, |cx| {
        cx.count("composer-slash-row-{n}") > 0
            && cx.read(|cx| {
                let c = shell.read(cx).composer().expect("the composer");
                match c.read(cx).model().menu() {
                    Some(Menu::Slash(m)) => m.rows.iter().any(|r| r.suggestion.name == SDK_COMMAND),
                    _ => false,
                }
            })
    });
    close(cx);
    w.shutdown();
}

// ---- session-resume ---------------------------------------------------------

/// `waitForBoundSession` (session-resume.spec.ts:5-12): the session the
/// page's URL names (`?session=<id>`), which the chat writes once it is
/// bound. A page that restored its tab (U23) rests on the session without
/// a URL of its own: the strip's bound tab names it.
fn bound_session(shell: &Entity<Shell>, cx: &mut VisualTestContext, ws: &str) -> Option<String> {
    cx.read(|cx| {
        let s = shell.read(cx);
        let in_url = match s.state().route() {
            Route::Workspace {
                page: WorkspacePage::Chat { session },
                ..
            } => session.clone(),
            _ => None,
        };
        let resting = s.live_chat().and_then(|c| c.resting()).map(|r| r.session);
        let bound = s.state().strip(ws)?.bound().map(str::to_owned)?;
        (in_url.as_ref() == Some(&bound) || resting.as_ref() == Some(&bound)).then_some(bound)
    })
}

/// `^[0-9a-f-]{36}$`.
fn looks_like_a_uuid(id: &str) -> bool {
    id.len() == 36
        && id
            .bytes()
            .all(|b| b == b'-' || b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The sessions the engine holds, by id.
fn engine_sessions() -> Vec<String> {
    let mut ids: Vec<String> = session_manager()
        .list()
        .iter()
        .map(|s| s.id.clone())
        .collect();
    ids.sort();
    ids
}

#[test]
fn session_resume() {
    own_process("session_resume", session_resume_flow);
}

fn session_resume_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let ws = w.workspaces[0].id.clone();
    let mut app = app();
    let data = || -> Arc<dyn ShellData> { w.data.clone() };

    // ── "refreshing /?session=<id> keeps the same session id" (:15-39)
    // :18-19
    let (shell, cx) = page(&mut app, &w, data(), "store-a.json");
    let initial = cx.wait_until_real("the bound session", LIMIT, |cx| {
        bound_session(&shell, cx, &ws)
    });
    assert!(looks_like_a_uuid(&initial), "{initial}");
    // :24
    std::thread::sleep(Duration::from_millis(750));
    cx.settle();
    let live = engine_sessions();
    assert!(live.contains(&initial), "{live:?}");
    // :28-29: reload: the window goes, a new one opens on the same storage.
    close(cx);
    let (shell, cx) = page(&mut app, &w, data(), "store-a.json");
    let after_reload = cx.wait_until_real("the bound session, reloaded", LIMIT, |cx| {
        bound_session(&shell, cx, &ws)
    });
    // :32-35
    assert_eq!(after_reload, initial);
    // :38: and it stays (no new session takes its place).
    std::thread::sleep(Duration::from_millis(750));
    cx.settle();
    assert_eq!(bound_session(&shell, cx, &ws).as_deref(), Some(&*initial));
    assert_eq!(engine_sessions(), live, "the reload made no session");
    close(cx);

    // ── "opening /?session=<id> in a fresh browser context resumes it"
    // (:41-63)
    // :43-48: the first context makes a session.
    clear_open_tabs(&w, &ws);
    let (shell, cx) = page(&mut app, &w, data(), "store-b.json");
    let id = cx.wait_until_real("the first context's session", LIMIT, |cx| {
        bound_session(&shell, cx, &ws)
    });
    assert!(looks_like_a_uuid(&id), "{id}");
    assert_ne!(id, initial);
    std::thread::sleep(Duration::from_millis(750));
    cx.settle();
    close(cx);
    // More than the spec asks: the engine's strip forgets the tab, so the
    // second context can only learn the session from its URL (the TS
    // contexts share the server's open tabs, which would restore it).
    clear_open_tabs(&w, &ws);
    // :52-55: a fresh context on `/?session=<id>`. A window has no address
    // bar: the session's deep link is what opens that URL
    // (`claudius://session/<id>`, deep_links.rs).
    let (shell, cx) = page(&mut app, &w, data(), "store-c.json");
    let link = vec![format!("claudius://session/{id}")];
    shell.update(cx, |s, cx| s.open_deep_links(link, cx));
    cx.settle();
    let after = cx.wait_until_real("the session of the URL", LIMIT, |cx| {
        let bound = bound_session(&shell, cx, &ws)?;
        (ready_session(&shell, cx).as_deref() == Some(&*bound) && bound == id).then_some(bound)
    });
    // :57-60
    assert_eq!(after, id);
    close(cx);
    w.shutdown();
}

// ---- sdk-update-0.3.205-interrupt-still-queued ------------------------------

const INTERRUPT_SID: &str = "aaaaaaaa-bbbb-cccc-dddd-000000205a2";

/// `PRELUDE` and `ASSISTANT_MID_TURN`
/// (sdk-update-0.3.205-interrupt-still-queued.spec.ts:97-130): an assistant
/// message with no closing `result`, so the turn stays pending.
fn interrupt_events() -> Vec<Value> {
    vec![
        json!({"type": "ready", "sessionId": INTERRUPT_SID}),
        json!({"type": "sdk", "message": {"type": "system", "subtype": "init", "uuid": "sys-init-0", "model": "claude-sonnet-4-6"}}),
        json!({"type": "replay_done", "hasMoreAbove": false}),
        json!({"type": "sdk", "at": 1_770_000_000_000_u64, "message": {
            "type": "assistant", "uuid": "a1", "parent_tool_use_id": null,
            "message": {
                "id": "msg_1", "model": "claude-sonnet-4-6",
                "content": [{"type": "text", "text": "Working on it\u{2026}"}],
                "usage": {"input_tokens": 50, "output_tokens": 15},
            },
        }}),
    ]
}

/// The info pills the transcript draws, by label: the system entries whose
/// row is in the shown transcript.
fn drawn_pills(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<String> {
    if !cx.drawn("pill") {
        return Vec::new();
    }
    let rows = row_keys(shell, cx);
    cx.read(|cx| {
        let st = shell.read(cx).live_chat().expect("the chat").state();
        st.system_entries
            .iter()
            .filter(|e| rows.contains(&format!("s:{}", e.uuid)))
            .map(|e| e.label.clone())
            .collect()
    })
}

#[test]
fn sdk_update_0_3_205_interrupt_still_queued() {
    own_process(
        "sdk_update_0_3_205_interrupt_still_queued",
        interrupt_still_queued_flow,
    );
}

fn interrupt_still_queued_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let ws = w.workspaces[0].id.clone();
    let mut app = app();

    // ── 'Stop shows a "N queued messages will still run" pill' (:137-157)
    let t = CannedTransport::new(Some(w.data.page(&ws)));
    spec_backend(&t, INTERRUPT_SID, interrupt_events());
    // :84-93: the receipt, two uuids that will still run.
    let interrupt = format!("**/api/sessions/{INTERRUPT_SID}/interrupt");
    t.route(&interrupt, |_| {
        Some(Reply::json(
            json!({"ok": true, "stillQueued": ["queued-uuid-1", "queued-uuid-2"]}).to_string(),
        ))
    });
    let (shell, cx) = canned_page(&mut app, &w, &t, "store.json");
    // :142-143: the turn is pending, the Stop button shows.
    cx.wait_until_real("prompt-interrupt", LIMIT, |cx| cx.drawn("prompt-interrupt"));
    let before = drawn_pills(&shell, cx);
    assert!(!before.iter().any(|p| p.starts_with("Stop:")), "{before:?}");
    // :145
    cx.click("prompt-interrupt");
    // :147-148
    let pills = cx.wait_until_real("the pill", LIMIT, |cx| {
        Some(drawn_pills(&shell, cx)).filter(|p| p.iter().any(|l| l.starts_with("Stop:")))
    });
    let stop: Vec<&String> = pills.iter().filter(|l| l.starts_with("Stop:")).collect();
    assert_eq!(stop, ["Stop: 2 queued messages will still run"]);
    assert_eq!(t.count(Some("POST"), &interrupt), 1);
    close(cx);
    w.shutdown();
}

// ---- cc-parity-2.1.302-session-start-error ----------------------------------

/// `mockFailingCreate` (cc-parity-2.1.302-session-start-error.spec.ts:22-30).
fn failing_create(t: &CannedTransport, fail: Reply) {
    t.route("**/api/sessions", move |r| {
        (r.method == "POST").then(|| fail.clone())
    });
    t.route("**/api/sessions/open-tabs", |_| {
        Some(Reply::json(r#"{"activeId":null,"tabs":[]}"#))
    });
}

/// `session-error`'s text, once the banner is drawn: the chat's
/// `createError` (the native banner is `chat-create-error`).
fn session_error(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    if !cx.drawn("session-error") {
        return None;
    }
    cx.read(|cx| shell.read(cx).live_chat()?.state().create_error.clone())
}

#[test]
fn cc_parity_2_1_302_session_start_error() {
    own_process(
        "cc_parity_2_1_302_session_start_error",
        session_start_error_flow,
    );
}

fn session_start_error_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let ws = w.workspaces[0].id.clone();
    let mut app = app();

    // ── "an unreachable server reads 'connection lost', not 'Failed to
    // fetch'" (:37-47)
    let t = CannedTransport::new(Some(w.data.page(&ws)));
    failing_create(&t, Reply::abort("failed"));
    let (shell, cx) = canned_page(&mut app, &w, &t, "store-1.json");
    // :41-43
    let banner = cx.wait_until_real("session-error", LIMIT, |cx| session_error(&shell, cx));
    assert_eq!(
        banner,
        "create session failed: connection lost \u{2014} couldn't reach Claudius"
    );
    // :44
    assert!(!banner.contains("Failed to fetch") && !banner.contains("Load failed"));
    assert_eq!(cx.count("session-error"), 1);
    close(cx);

    // ── "a 5xx reads 'server error' and keeps the route's detail" (:49-62)
    let t = CannedTransport::new(Some(w.data.page(&ws)));
    failing_create(
        &t,
        Reply {
            status: 500,
            headers: vec![("content-type", "application/json".into())],
            body: json!({"error": "spawn ENOENT", "name": "Error"}).to_string(),
        },
    );
    let (shell, cx) = canned_page(&mut app, &w, &t, "store-2.json");
    // :59-61
    let banner = cx.wait_until_real("session-error", LIMIT, |cx| session_error(&shell, cx));
    assert_eq!(
        banner,
        "create session failed: server error (500) \u{2014} Error: spawn ENOENT"
    );
    close(cx);
    w.shutdown();
}

// ---- cc-parity-2.1.299-send-failed-restore ----------------------------------

const SEND_FAILED_SID: &str = "aaaaaaaa-bbbb-cccc-dddd-00000299sf01";
const MESSAGE: &str = "Summarise the failing tests and propose a fix";

/// `PRELUDE` with the spec's init uuid: ready, init, the replay's end (the
/// queue specs' is the same).
fn idle_prelude(session_id: &str, init_uuid: &str) -> Vec<Value> {
    vec![
        json!({"type": "ready", "sessionId": session_id}),
        json!({"type": "sdk", "message": {"type": "system", "subtype": "init", "uuid": init_uuid, "model": "claude-sonnet-4-6"}}),
        json!({"type": "replay_done", "hasMoreAbove": false}),
    ]
}

/// The `text` of each request body `t` saw for `method` on `pattern`
/// (`route.request().postDataJSON().text`).
fn texts(t: &CannedTransport, method: &str, pattern: &str) -> Vec<String> {
    t.requests()
        .into_iter()
        .filter(|r| {
            r.method == method
                && canned::glob_matches(pattern, &format!("http://localhost{}", r.url))
        })
        .map(|r| {
            let body: Value =
                serde_json::from_str(r.body.as_deref().unwrap_or("")).unwrap_or(Value::Null);
            body["text"].as_str().unwrap_or("").to_owned()
        })
        .collect()
}

/// The composer's notice under the box, while `prompt-send-failed-notice`
/// is drawn.
fn send_failed_notice(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    if !cx.drawn("prompt-send-failed-notice") {
        return None;
    }
    cx.read(|cx| {
        let c = shell.read(cx).composer()?;
        c.read(cx).model().send_failed_notice().map(str::to_owned)
    })
}

#[test]
fn cc_parity_2_1_299_send_failed_restore() {
    own_process(
        "cc_parity_2_1_299_send_failed_restore",
        send_failed_restore_flow,
    );
}

fn send_failed_restore_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let ws = w.workspaces[0].id.clone();
    let mut app = app();

    // ── "a send that can't reach the server keeps the text in the box"
    // (:149-198). The spec's `mockChatBackend` (:47-129):
    let t = CannedTransport::new(Some(w.data.page(&ws)));
    spec_backend(
        &t,
        SEND_FAILED_SID,
        idle_prelude(SEND_FAILED_SID, "sys-init-299sf"),
    );
    // :76-80: the user-turn POST never gets an answer.
    let input = format!("**/api/sessions/{SEND_FAILED_SID}/input");
    t.route(&input, |_| Some(Reply::abort("connectionrefused")));
    // :84-102: the per-session draft store.
    let draft = format!("**/api/sessions/{SEND_FAILED_SID}/prompt-draft");
    t.route(&draft, |r| {
        Some(Reply::json(if r.method == "GET" {
            r#"{"text":"","images":[]}"#
        } else {
            r#"{"ok":true}"#
        }))
    });
    let (shell, cx) = canned_page(&mut app, &w, &t, "store.json");
    // :153-154
    open_composer(&shell, cx);
    // :156-160
    fill(cx, MESSAGE);
    let puts_before_send = texts(&t, "PUT", &draft).len();
    cx.press("enter");
    // :164-165: the send was attempted.
    let attempts = cx.wait_until_real("the input POST", LIMIT, |_| {
        Some(texts(&t, "POST", &input)).filter(|a| !a.is_empty())
    });
    assert_eq!(attempts[0], MESSAGE);
    // :169-172
    let hint = cx.wait_until_real("the send-failed notice", LIMIT, |cx| {
        send_failed_notice(&shell, cx)
    });
    assert!(hint.contains("Couldn't reach Claudius"), "{hint}");
    assert!(hint.contains("back in the box"), "{hint}");
    // :175-177: no session error repeats it.
    assert_eq!(cx.count("session-error"), 0);
    let errors = cx.read(|cx| {
        let st = shell.read(cx).live_chat().unwrap().state();
        format!("{:?} {:?}", st.errors, st.create_error).to_lowercase()
    });
    assert!(
        !errors.contains("send failed") && !errors.contains("couldn't reach"),
        "{errors}"
    );
    // :180: the text is back where the user typed it.
    assert_eq!(box_text(&shell, cx), MESSAGE);
    // :182-183: the optimistic bubble was rolled back.
    assert_eq!(cx.count("user-message"), 0);
    let (users, pending) = cx.read(|cx| {
        let st = shell.read(cx).live_chat().unwrap().state();
        (
            st.messages.iter().filter(|m| m.role == Role::User).count(),
            st.messages
                .iter()
                .filter(|m| m.pending == Some(true))
                .count(),
        )
    });
    assert_eq!((users, pending), (0, 0));
    // :187-189: the restored message is saved again as the session's draft.
    // The save is debounced on the window's clock, which a test moves.
    cx.wait_until_real("the draft's PUT", LIMIT, |cx| {
        cx.advance(Duration::from_millis(250));
        texts(&t, "PUT", &draft)[puts_before_send..]
            .iter()
            .any(|x| x == MESSAGE)
    });
    // :195-197: editing the restored message dismisses the hint.
    cx.press("end");
    cx.simulate_input(" please");
    cx.settle();
    cx.wait_until_real("the notice gone", LIMIT, |cx| {
        cx.count("prompt-send-failed-notice") == 0
    });
    assert_eq!(box_text(&shell, cx), format!("{MESSAGE} please"));
    close(cx);
    w.shutdown();
}

// ---- the queue specs --------------------------------------------------------

/// `Date.now()` as the specs' `NOW`.
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

/// A `queue:updated` event with `rows` (`(uuid, text)`), as the specs
/// write it.
fn queue_updated(session_id: &str, now: u64, rows: &[(&str, &str)]) -> Value {
    let queue: Vec<Value> = rows
        .iter()
        .enumerate()
        .map(|(i, (uuid, text))| json!({"uuid": uuid, "text": text, "createdAtMs": now + i as u64}))
        .collect();
    json!({"type": "queue:updated", "at": now, "sessionId": session_id, "queue": queue, "sdkQueuedTurns": 0})
}

/// The queue strip's rows as drawn: `(data-queue-id, text)` per
/// `queue-item`, in order. Empty until `queue-indicator` is drawn.
fn queue_rows(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<(String, String)> {
    if !cx.drawn("queue-indicator") {
        return Vec::new();
    }
    let rows: Vec<(String, String)> = cx.read(|cx| {
        let c = shell.read(cx).composer().expect("the composer");
        let v = c.read(cx);
        v.session()
            .queue
            .iter()
            .map(|q| (q.id.clone(), q.text.clone()))
            .collect()
    });
    assert_eq!(cx.count("queue-item"), rows.len(), "{rows:?}");
    rows
}

/// `expect(strip).toBeVisible()`, with its rows.
fn wait_for_strip(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<(String, String)> {
    cx.wait_until_real("queue-indicator", LIMIT, |cx| {
        Some(queue_rows(shell, cx)).filter(|r| !r.is_empty())
    })
}

// ---- cc-parity-2.1.275-send-all-queued --------------------------------------

const SEND_ALL_SID: &str = "aaaaaaaa-bbbb-cccc-dddd-0000002751q";

/// The spec's `mockChatBackend(page, events)`
/// (cc-parity-2.1.275-send-all-queued.spec.ts:41-110): the stream is
/// `PRELUDE` and one `queue:updated`.
fn send_all_backend(w: &World, rows: &[(&str, &str)]) -> CannedTransport {
    let ws = w.workspaces[0].id.clone();
    let t = CannedTransport::new(Some(w.data.page(&ws)));
    let mut events = idle_prelude(SEND_ALL_SID, "sys-init-0");
    events.push(queue_updated(SEND_ALL_SID, now_ms(), rows));
    spec_backend(&t, SEND_ALL_SID, events);
    t.route(
        &format!("**/api/sessions/{SEND_ALL_SID}/queue/send-all"),
        |_| Some(Reply::json(r#"{"ok":true,"dispatched":["q-1","q-2"]}"#)),
    );
    t.route(&format!("**/api/sessions/{SEND_ALL_SID}/interrupt"), |_| {
        Some(Reply::json(r#"{"ok":true,"stillQueued":[]}"#))
    });
    t
}

/// `sendAllCalls.length`.
fn send_all_calls(t: &CannedTransport, session_id: &str) -> usize {
    t.count(
        None,
        &format!("**/api/sessions/{session_id}/queue/send-all"),
    )
}

/// `TWO_QUEUED` (:127-136).
const TWO_QUEUED: [(&str, &str); 2] = [
    ("q-1", "run the migration"),
    ("q-2", "then update the changelog"),
];

#[test]
fn cc_parity_2_1_275_send_all_queued() {
    own_process("cc_parity_2_1_275_send_all_queued", send_all_queued_flow);
}

fn send_all_queued_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let mut app = app();

    // ── "'Send all now' button appears once more than one message is queued
    // and hits the new endpoint" (:143-166)
    let t = send_all_backend(&w, &TWO_QUEUED);
    let (shell, cx) = canned_page(&mut app, &w, &t, "store-1.json");
    // :149-152
    let rows = wait_for_strip(&shell, cx);
    let said: Vec<&str> = rows.iter().map(|(_, text)| text.as_str()).collect();
    assert_eq!(said, ["run the migration", "then update the changelog"]);
    // :154-155
    assert!(cx.drawn("queue-send-all-now"));
    assert_eq!(send_all_calls(&t, SEND_ALL_SID), 0);
    // :164-165
    cx.click("queue-send-all-now");
    cx.wait_until_real("the send-all POST", LIMIT, |_| {
        send_all_calls(&t, SEND_ALL_SID) > 0
    });
    close(cx);

    // ── "Ctrl+Enter in the composer triggers the same send-all action"
    // (:168-180)
    let t = send_all_backend(&w, &TWO_QUEUED);
    let (shell, cx) = canned_page(&mut app, &w, &t, "store-2.json");
    // :172-173
    wait_for_strip(&shell, cx);
    // :175-177
    cx.click("prompt-input");
    assert_eq!(send_all_calls(&t, SEND_ALL_SID), 0);
    cx.press("ctrl-enter");
    // :179
    cx.wait_until_real("the send-all POST", LIMIT, |_| {
        send_all_calls(&t, SEND_ALL_SID) > 0
    });
    close(cx);

    // ── "a single queued message does not show 'Send all now' — only the
    // per-item Send now" (:182-201)
    let t = send_all_backend(&w, &[("q-1", "just this one")]);
    let (shell, cx) = canned_page(&mut app, &w, &t, "store-3.json");
    // :197-198
    let rows = wait_for_strip(&shell, cx);
    assert_eq!(rows, [("q-1".to_owned(), "just this one".to_owned())]);
    // :199
    assert_eq!(cx.count("queue-send-all-now"), 0);
    // :200: one "Send now" button.
    assert_eq!(cx.count("queue-send-now-{n}"), 1);
    close(cx);
    w.shutdown();
}

// ---- cc-parity-2.1.295-queue-lift-history -----------------------------------

const LIFT_SID: &str = "aaaaaaaa-bbbb-cccc-dddd-00000029501q";

/// `QUEUED` (cc-parity-2.1.295-queue-lift-history.spec.ts:32-36).
const QUEUED: [(&str, &str); 3] = [
    ("q-a", "rename the config loader to loadSettings"),
    ("q-b", "then add a unit test for the empty-file case"),
    ("q-c", "finally bump the changelog"),
];

/// The spec's `mockChatBackend(page)` (:58-132): the stream serves the
/// queue minus what was lifted, and a row's DELETE answers its text. The
/// list is the spec's `deleted`.
fn lift_backend(w: &World) -> (CannedTransport, Arc<Mutex<Vec<String>>>) {
    let ws = w.workspaces[0].id.clone();
    let t = CannedTransport::new(Some(w.data.page(&ws)));
    let deleted: Arc<Mutex<Vec<String>>> = Arc::default();
    let now = now_ms();
    t.route("**/api/sessions", |r| {
        (r.method == "POST").then(|| Reply::json(json!({ "id": LIFT_SID }).to_string()))
    });
    let gone = deleted.clone();
    t.route(&format!("**/api/sessions/{LIFT_SID}/stream*"), move |_| {
        let gone = gone.lock().unwrap().clone();
        let left: Vec<Value> = QUEUED
            .iter()
            .enumerate()
            .filter(|(_, (uuid, _))| !gone.iter().any(|g| g == uuid))
            .map(|(i, (uuid, text))| json!({"uuid": uuid, "text": text, "createdAtMs": now + i as u64}))
            .collect();
        let mut events = idle_prelude(LIFT_SID, "sys-init-0");
        events.push(json!({"type": "queue:updated", "at": now, "sessionId": LIFT_SID, "queue": left, "sdkQueuedTurns": 0}));
        Some(Reply::sse(&events))
    });
    let gone = deleted.clone();
    t.route(&format!("**/api/sessions/{LIFT_SID}/queue/*"), move |r| {
        if r.method != "DELETE" {
            return None;
        }
        let qid = r.url.rsplit('/').next().unwrap_or("");
        let Some((_, text)) = QUEUED.iter().find(|(uuid, _)| *uuid == qid) else {
            return Some(Reply {
                status: 404,
                headers: vec![],
                body: "{}".into(),
            });
        };
        gone.lock().unwrap().push(qid.to_owned());
        Some(Reply::json(json!({ "text": text }).to_string()))
    });
    side_routes(&t, LIFT_SID);
    (t, deleted)
}

/// A click on the row `[data-queue-id="<id>"]`'s `queue-item-edit`.
fn click_edit(shell: &Entity<Shell>, cx: &mut VisualTestContext, id: &str) {
    let i = queue_rows(shell, cx)
        .iter()
        .position(|(uuid, _)| uuid == id)
        .unwrap_or_else(|| panic!("no queue-item with data-queue-id {id}"));
    // `queue-item-edit` on the i-th row (the React id's family, `{n}` = i).
    assert!(
        cx.members("queue-item-edit")
            .contains(&format!("queue-edit-{i}"))
    );
    cx.click(format!("queue-edit-{i}").as_str());
}

/// `liftAThenB` (:135-149).
fn lift_a_then_b(shell: &Entity<Shell>, cx: &mut VisualTestContext, deleted: &Mutex<Vec<String>>) {
    // :136-138
    let rows = wait_for_strip(shell, cx);
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert_eq!(cx.count("queue-item"), 3);
    for (id, text) in [QUEUED[0], QUEUED[1]] {
        // :141-143, :145-147
        click_edit(shell, cx, id);
        cx.wait_until_real("the lifted text in the box", LIMIT, |cx| {
            box_text(shell, cx) == text
        });
        cx.wait_until_real("the row's DELETE", LIMIT, |_| {
            deleted.lock().unwrap().iter().any(|d| d == id)
        });
    }
}

#[test]
fn cc_parity_2_1_295_queue_lift_history() {
    own_process(
        "cc_parity_2_1_295_queue_lift_history",
        queue_lift_history_flow,
    );
}

fn queue_lift_history_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let mut app = app();

    // ── "Cmd/Ctrl+↑ recalls the queued message a later lift overwrote"
    // (:156-181)
    let (t, deleted) = lift_backend(&w);
    let (shell, cx) = canned_page(&mut app, &w, &t, "store-1.json");
    // :160
    lift_a_then_b(&shell, cx, &deleted);
    // :164: the stream comes back with the queue after the DELETEs.
    cx.wait_until_real("one queue-item left", LIMIT, |cx| {
        queue_rows(&shell, cx).len() == 1
    });
    assert_eq!(queue_rows(&shell, cx)[0].0, "q-c");
    // :167-169: the first press skips B and recalls A.
    cx.press("cmd-up");
    assert_eq!(box_text(&shell, cx), QUEUED[0].1);
    // :179-180: back out of history to the live draft.
    cx.press("cmd-down");
    assert_eq!(box_text(&shell, cx), QUEUED[1].1);
    close(cx);

    // ── "plain ↑ on the emptied composer restores the draft a lift
    // overwrote" (:183-194)
    let (t, deleted) = lift_backend(&w);
    let (shell, cx) = canned_page(&mut app, &w, &t, "store-2.json");
    // :187
    lift_a_then_b(&shell, cx, &deleted);
    // :189-190
    fill(cx, "");
    assert_eq!(box_text(&shell, cx), "");
    // :191-193
    cx.press("up");
    assert_eq!(box_text(&shell, cx), QUEUED[0].1);
    close(cx);
    w.shutdown();
}

// ---- cc-parity-2.1.312-queue-send-now-hint ----------------------------------

const HINT_SID: &str = "aaaaaaaa-bbbb-cccc-dddd-00000312qh01";

/// `EVENTS` (cc-parity-2.1.312-queue-send-now-hint.spec.ts:29-71): a turn
/// still running, with two messages queued behind it.
fn hint_events() -> Vec<Value> {
    let now = now_ms();
    let mut events = idle_prelude(HINT_SID, "sys-init-312qh");
    events.extend([
        json!({"type": "sdk", "at": now - 5_000, "message": {
            "type": "user", "uuid": "user-qh-1", "parent_tool_use_id": null, "isSynthetic": false,
            "message": {"role": "user", "content": [{"type": "text", "text": "Run the full test suite and fix what breaks."}]},
        }}),
        json!({"type": "sdk", "at": now - 4_000, "message": {
            "type": "assistant", "uuid": "assistant-qh-1", "parent_tool_use_id": null,
            "message": {
                "id": "msg_qh_1", "model": "claude-sonnet-4-6",
                "content": [{"type": "text", "text": "Running the suite now \u{2014} 412 tests so far, two failures in the upload client."}],
                "usage": {"input_tokens": 40, "output_tokens": 20},
            },
        }}),
        json!({"type": "turn_status", "status": "running"}),
        queue_updated(
            HINT_SID,
            now,
            &[
                ("q-1", "also bump the retry limit to 5"),
                ("q-2", "then update the changelog"),
            ],
        ),
    ]);
    events
}

/// `calls.sendOne`: the URLs of the per-row send-now requests.
fn send_one_calls(t: &CannedTransport) -> Vec<String> {
    let pattern = format!("http://localhost/api/sessions/{HINT_SID}/queue/*/send-now");
    t.requests()
        .into_iter()
        .map(|r| format!("http://localhost{}", r.url))
        .filter(|u| canned::glob_matches(&pattern, u))
        .collect()
}

#[test]
fn cc_parity_2_1_312_queue_send_now_hint() {
    own_process(
        "cc_parity_2_1_312_queue_send_now_hint",
        queue_send_now_hint_flow,
    );
}

fn queue_send_now_hint_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let ws = w.workspaces[0].id.clone();
    let mut app = app();

    // ── "the queue hint names Ctrl+Enter, and clicking it does what the key
    // does" (:115-151). The spec's `mockChatBackend` (:73-109):
    let t = CannedTransport::new(Some(w.data.page(&ws)));
    spec_backend(&t, HINT_SID, hint_events());
    t.route(
        &format!("**/api/sessions/{HINT_SID}/queue/send-all"),
        |_| Some(Reply::json(r#"{"ok":true,"dispatched":["q-1","q-2"]}"#)),
    );
    t.route(
        &format!("**/api/sessions/{HINT_SID}/queue/*/send-now"),
        |_| Some(Reply::json(r#"{"ok":true}"#)),
    );
    t.route(&format!("**/api/sessions/{HINT_SID}/prompt-draft"), |r| {
        Some(Reply::json(if r.method == "GET" {
            r#"{"text":"","images":[]}"#
        } else {
            r#"{"ok":true}"#
        }))
    });
    let (shell, cx) = canned_page(&mut app, &w, &t, "store.json");
    // :119-121
    let rows = wait_for_strip(&shell, cx);
    assert_eq!(rows[0].1, "also bump the retry limit to 5");
    // :123-125: the hint names the key.
    cx.wait_until_real("the send-now hint", LIMIT, |cx| {
        cx.drawn("prompt-queue-send-now-hint")
    });
    assert_eq!(
        claudius_composer::rules::SEND_NOW_HINT,
        "\u{b7} Ctrl+Enter to send now"
    );
    // :126: its `title` names the key. The tooltip a hover opens is the
    // TS title (PromptInput.tsx:2459), drawn under `tooltip: <text>`.
    let title = claudius_composer::view::SEND_ALL_TITLE;
    assert!(title.contains("(Ctrl+Enter)"), "{title}");
    let tooltip = format!("tooltip: {title}");
    assert!(!cx.drawn(&tooltip), "no tooltip before the hover");
    cx.hover("prompt-queue-send-now-hint");
    cx.advance(Duration::from_millis(600));
    assert!(cx.drawn(&tooltip), "the hint's tooltip");
    // :132-134: a click does what the key does.
    cx.click("prompt-queue-send-now-hint");
    cx.wait_until_real("the first send-all", LIMIT, |_| {
        send_all_calls(&t, HINT_SID) == 1
    });
    assert_eq!(send_one_calls(&t).len(), 0);
    // :137-140: the key.
    cx.click("prompt-input");
    cx.press("ctrl-enter");
    cx.wait_until_real("the second send-all", LIMIT, |_| {
        send_all_calls(&t, HINT_SID) == 2
    });
    assert_eq!(send_one_calls(&t).len(), 0);
    // :144-146: plain Enter on the empty box sends the first queued one.
    cx.press("enter");
    cx.wait_until_real("the first send-now", LIMIT, |_| {
        send_one_calls(&t).len() == 1
    });
    assert!(send_one_calls(&t)[0].contains("/queue/q-1/send-now"));
    // :147-150: the second row's own "Send now".
    cx.click("queue-send-now-1");
    cx.wait_until_real("the second send-now", LIMIT, |_| {
        send_one_calls(&t).len() == 2
    });
    assert!(send_one_calls(&t)[1].contains("/queue/q-2/send-now"));
    assert_eq!(send_all_calls(&t, HINT_SID), 2);
    close(cx);
    w.shutdown();
}
