//! U04d: a snapshot of the state (`ChatState::clone`, what a live chat
//! publishes up to 60 times a second) shares every message, and an event
//! copies only the messages it writes. So two snapshots share a message's
//! `Arc` exactly when the events between them left it alone, which is what
//! the native transcript's change hints read.

use std::sync::Arc;

use claudius_client::state::ChatState;
use claudius_client::{DisplayBlock, DisplayMessage, FixedEnv, Role};
use serde_json::{Value, json};

struct Session {
    state: ChatState,
    env: FixedEnv,
    n: usize,
}

impl Session {
    fn new() -> Self {
        let mut s = Session {
            state: ChatState::new("tab-1"),
            env: FixedEnv::new(1_000.0),
            n: 0,
        };
        s.send(json!({"type": "ready", "sessionId": "s1"}));
        s
    }

    fn send(&mut self, ev: Value) {
        self.env.now += 1_000.0;
        let _ = self.state.on_message(&ev.to_string(), &mut self.env);
    }

    fn sdk(&mut self, mut msg: Value) {
        self.n += 1;
        msg["session_id"] = json!("s1");
        if msg.get("uuid").is_none() {
            msg["uuid"] = json!(format!("e-{}", self.n));
        }
        let at = self.env.now + 1_000.0;
        self.send(json!({"type": "sdk", "message": msg, "at": at}));
    }

    fn user(&mut self, uuid: &str, text: &str) {
        self.sdk(
            json!({"type": "user", "uuid": uuid, "parent_tool_use_id": null,
            "message": {"role": "user", "content": text}}),
        );
    }

    fn split(&mut self, parent: Option<&str>, msg_id: &str, block: Value) {
        self.sdk(json!({"type": "assistant", "parent_tool_use_id": parent,
            "message": {"id": msg_id, "type": "message", "role": "assistant", "model": "claude-opus-4-5",
                "content": [block], "usage": {"input_tokens": 1, "output_tokens": 1}}}));
    }

    fn tool_result(&mut self, parent: Option<&str>, id: &str) {
        self.sdk(json!({"type": "user", "parent_tool_use_id": parent,
            "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": "ok"}]}}));
    }

    fn stream(&mut self, parent: Option<&str>, ev: Value) {
        self.sdk(json!({"type": "stream_event", "parent_tool_use_id": parent, "event": ev}));
    }

    /// A transcript of a prompt and two settled replies (one with a tool
    /// call and its result), then a second prompt and a reply streaming.
    fn with_history() -> Self {
        let mut s = Session::new();
        s.send(json!({"type": "replay_done", "hasMoreAbove": false}));
        s.user("u-1", "first");
        s.split(None, "msg_a", json!({"type": "text", "text": "Looking."}));
        s.split(
            None,
            "msg_a",
            json!({"type": "tool_use", "id": "tu-1", "name": "Read", "input": {"file_path": "/a"}}),
        );
        s.tool_result(None, "tu-1");
        s.split(None, "msg_b", json!({"type": "text", "text": "Done."}));
        s.sdk(json!({"type": "result", "subtype": "success", "is_error": false, "result": "Done"}));
        s.send(json!({"type": "turn_status", "status": "idle"}));
        s.user("u-2", "second");
        s.send(json!({"type": "turn_status", "status": "running"}));
        s.stream(
            None,
            json!({"type": "message_start", "message": {"id": "msg_c", "type": "message",
            "role": "assistant", "content": [], "usage": {"input_tokens": 1, "output_tokens": 1}}}),
        );
        s.stream(
            None,
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
        );
        s.delta("Partial");
        s
    }

    fn delta(&mut self, text: &str) {
        self.stream(
            None,
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": text}}),
        );
    }

    fn index_of(&self, uuid: &str) -> usize {
        self.state
            .messages
            .iter()
            .position(|m| m.uuid == uuid)
            .unwrap_or_else(|| panic!("no {uuid} in {:?}", self.uuids()))
    }

    fn uuids(&self) -> Vec<&str> {
        self.state
            .messages
            .iter()
            .map(|m| m.uuid.as_str())
            .collect()
    }
}

/// The indices whose message `after` holds in another `Arc` than `before`
/// (the lists have the same length).
fn copied(before: &[Arc<DisplayMessage>], after: &[Arc<DisplayMessage>]) -> Vec<usize> {
    assert_eq!(before.len(), after.len(), "the list changed length");
    (0..before.len())
        .filter(|&i| !Arc::ptr_eq(&before[i], &after[i]))
        .collect()
}

#[test]
fn a_snapshot_shares_every_message_and_a_delta_copies_only_its_own() {
    let mut s = Session::with_history();
    assert_eq!(s.uuids(), ["u-1", "msg_a", "msg_b", "u-2", "msg_c"]);
    let snap = s.state.clone();
    assert_eq!(
        copied(&snap.messages, &s.state.messages),
        Vec::<usize>::new()
    );
    s.delta(" text");
    let c = s.index_of("msg_c");
    assert_eq!(copied(&snap.messages, &s.state.messages), [c]);
    // The snapshot still holds the message as it was.
    assert_eq!(snap.messages[c].blocks[0].as_text(), Some("Partial"));
    assert_eq!(
        s.state.messages[c].blocks[0].as_text(),
        Some("Partial text")
    );
    // A second delta before the next snapshot writes the copy in place.
    let copy = Arc::as_ptr(&s.state.messages[c]);
    s.delta("!");
    assert_eq!(Arc::as_ptr(&s.state.messages[c]), copy);
}

#[test]
fn a_tool_result_copies_only_the_message_holding_its_block() {
    let mut s = Session::with_history();
    s.split(
        None,
        "msg_c",
        json!({"type": "tool_use", "id": "tu-2", "name": "Bash", "input": {"command": "ls"}}),
    );
    let snap = s.state.clone();
    s.tool_result(None, "tu-2");
    assert_eq!(
        copied(&snap.messages, &s.state.messages),
        [s.index_of("msg_c")]
    );
}

#[test]
fn settling_a_turn_copies_only_the_messages_it_changes() {
    let mut s = Session::with_history();
    // `message_stop` on the streaming reply: only it stops streaming.
    let snap = s.state.clone();
    s.stream(None, json!({"type": "message_stop"}));
    let c = s.index_of("msg_c");
    assert_eq!(copied(&snap.messages, &s.state.messages), [c]);
    assert_eq!(s.state.messages[c].streaming, Some(false));
    // The final split re-marks it streaming; `result` settles it again,
    // and nothing else (the earlier replies were settled already).
    s.split(None, "msg_c", json!({"type": "text", "text": "Partial"}));
    let snap = s.state.clone();
    s.sdk(json!({"type": "result", "subtype": "success", "is_error": false, "result": "ok"}));
    assert_eq!(copied(&snap.messages, &s.state.messages), [c]);
    // An idle `turn_status` clears pending prompts only: none pend.
    let snap = s.state.clone();
    s.send(json!({"type": "turn_status", "status": "idle"}));
    assert_eq!(
        copied(&snap.messages, &s.state.messages),
        Vec::<usize>::new()
    );
}

#[test]
fn a_write_that_changes_nothing_keeps_the_message_shared() {
    let mut s = Session::with_history();
    s.stream(None, json!({"type": "message_stop"}));
    s.split(None, "msg_c", json!({"type": "text", "text": "Partial"}));
    // A split already folded into a bubble that is still streaming.
    let folded = s.state.messages[s.index_of("msg_c")]
        .folded_sdk_uuids
        .clone()
        .unwrap();
    assert_eq!(s.state.messages[s.index_of("msg_c")].streaming, Some(true));
    let snap = s.state.clone();
    s.sdk(json!({"type": "assistant", "parent_tool_use_id": null, "uuid": folded[0],
        "message": {"id": "msg_c", "type": "message", "role": "assistant", "model": "claude-opus-4-5",
            "content": [{"type": "text", "text": "Partial"}]}}));
    assert_eq!(
        copied(&snap.messages, &s.state.messages),
        Vec::<usize>::new()
    );
    // A second `message_stop` for a reply already stopped.
    let start = json!({"type": "message_start", "message": {"id": "msg_c", "type": "message",
        "role": "assistant", "content": []}});
    s.stream(None, start.clone());
    s.stream(None, json!({"type": "message_stop"}));
    assert_eq!(s.state.messages[s.index_of("msg_c")].streaming, Some(false));
    s.stream(None, start);
    let snap = s.state.clone();
    s.stream(None, json!({"type": "message_stop"}));
    assert_eq!(
        copied(&snap.messages, &s.state.messages),
        Vec::<usize>::new()
    );
}

#[test]
fn a_pending_prompt_settling_copies_only_that_bubble() {
    let mut s = Session::with_history();
    s.stream(None, json!({"type": "message_stop"}));
    // The optimistic bubble `send` shows until the turn picks it up.
    let mut bubble = DisplayMessage::new("u-3", Role::User, vec![DisplayBlock::text("third")]);
    bubble.pending = Some(true);
    s.state.messages.push(Arc::new(bubble));
    let snap = s.state.clone();
    s.send(json!({"type": "turn_status", "status": "running"}));
    let i = s.index_of("u-3");
    assert_eq!(copied(&snap.messages, &s.state.messages), [i]);
    assert_eq!(s.state.messages[i].pending, Some(false));
}

#[test]
fn a_subagent_delta_copies_only_its_trail_message() {
    let mut s = Session::with_history();
    s.split(
        None,
        "msg_c",
        json!({"type": "tool_use", "id": "task-1", "name": "Task", "input": {"description": "d", "prompt": "p"}}),
    );
    s.split(
        Some("task-1"),
        "sub_a",
        json!({"type": "text", "text": "inner one"}),
    );
    s.stream(
        Some("task-1"),
        json!({"type": "message_start", "message": {"id": "sub_b", "type": "message",
        "role": "assistant", "content": []}}),
    );
    s.stream(
        Some("task-1"),
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
    );
    let trail = |s: &Session| s.state.subagent_messages["task-1"].clone();
    assert_eq!(trail(&s).len(), 2, "{:?}", trail(&s));
    let snap = s.state.clone();
    s.stream(
        Some("task-1"),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "x"}}),
    );
    assert_eq!(copied(&snap.subagent_messages["task-1"], &trail(&s)), [1]);
    // The main transcript is untouched.
    assert_eq!(
        copied(&snap.messages, &s.state.messages),
        Vec::<usize>::new()
    );
}

#[test]
fn the_seen_sets_are_shared_until_an_event_adds_to_them() {
    let mut s = Session::with_history();
    let snap = s.state.clone();
    assert!(Arc::ptr_eq(&snap.counted_usage, &s.state.counted_usage));
    assert!(Arc::ptr_eq(
        &snap.seen_result_uuids,
        &s.state.seen_result_uuids
    ));
    // A delta adds to neither.
    s.delta(" more");
    assert!(Arc::ptr_eq(&snap.counted_usage, &s.state.counted_usage));
    // A new message's usage and a new result each copy theirs.
    s.split(None, "msg_d", json!({"type": "text", "text": "Another."}));
    assert!(!Arc::ptr_eq(&snap.counted_usage, &s.state.counted_usage));
    assert_eq!(snap.counted_usage.len() + 1, s.state.counted_usage.len());
    assert!(Arc::ptr_eq(
        &snap.seen_result_uuids,
        &s.state.seen_result_uuids
    ));
    s.sdk(json!({"type": "result", "subtype": "success", "is_error": false, "result": "ok"}));
    assert!(!Arc::ptr_eq(
        &snap.seen_result_uuids,
        &s.state.seen_result_uuids
    ));
    assert_eq!(
        snap.seen_result_uuids.len() + 1,
        s.state.seen_result_uuids.len()
    );
}

#[test]
fn a_session_switch_starts_new_seen_sets_and_a_snapshot_keeps_the_old_ones() {
    let mut s = Session::with_history();
    let snap = s.state.clone();
    assert!(!snap.counted_usage.is_empty() && !snap.seen_result_uuids.is_empty());
    let _ = s.state.switch_session("s2", &mut s.env);
    // `resetState()`'s `new Set()`: empty, and not written through the
    // snapshot's.
    assert!(s.state.counted_usage.is_empty());
    assert!(s.state.seen_result_uuids.is_empty());
    assert!(!snap.counted_usage.is_empty() && !snap.seen_result_uuids.is_empty());
    assert!(s.state.messages.is_empty() && !snap.messages.is_empty());
}

// ---- U04p: the stream merge writes only a change.

/// A stream event whose merge rebuilds the bubble's blocks as they were (a
/// block stop carrying its payload, a delta or block the slots ignore)
/// writes nothing: the bubble keeps its `Arc`, so a snapshot reader (the
/// live transcript's hints) sees it unchanged. A real change still copies.
#[test]
fn a_stream_event_that_changes_no_block_keeps_the_bubble_shared() {
    let mut s = Session::with_history();
    let c = s.index_of("msg_c");
    let snap = s.state.clone();
    s.stream(
        None,
        json!({"type": "content_block_stop", "index": 0,
            "content_block": {"type": "text", "text": "Partial"}}),
    );
    assert!(Arc::ptr_eq(&snap.messages[c], &s.state.messages[c]));
    for ev in [
        json!({"type": "content_block_delta", "index": 0,
            "delta": {"type": "signature_delta", "signature": "c2ln"}}),
        json!({"type": "content_block_delta", "index": 0,
            "delta": {"type": "text_delta", "text": ""}}),
        json!({"type": "content_block_start", "index": 1,
            "content_block": {"type": "server_tool_use", "id": "srv-1", "name": "web_search"}}),
    ] {
        s.stream(None, ev);
    }
    assert_eq!(
        copied(&snap.messages, &s.state.messages),
        Vec::<usize>::new()
    );
    assert_eq!(s.state.messages[c].blocks.len(), 1);
    s.delta(" more");
    assert_eq!(copied(&snap.messages, &s.state.messages), [c]);
    assert_eq!(
        s.state.messages[c].blocks[0].as_text(),
        Some("Partial more")
    );
}

#[test]
fn a_tool_use_block_stop_keeps_the_bubble_and_a_thinking_body_on_the_stop_copies_it() {
    let mut s = Session::with_history();
    let c = s.index_of("msg_c");
    s.stream(
        None,
        json!({"type": "content_block_start", "index": 1,
            "content_block": {"type": "tool_use", "id": "tu-9", "name": "Read", "input": {}}}),
    );
    s.stream(
        None,
        json!({"type": "content_block_delta", "index": 1,
            "delta": {"type": "input_json_delta", "partial_json": "{\"file_path\":\"/z\"}"}}),
    );
    let snap = s.state.clone();
    s.stream(
        None,
        json!({"type": "content_block_stop", "index": 1,
            "content_block": {"type": "tool_use", "id": "tu-9", "name": "Read", "input": {"file_path": "/z"}}}),
    );
    assert!(Arc::ptr_eq(&snap.messages[c], &s.state.messages[c]));
    let DisplayBlock::ToolUse {
        input, started_at, ..
    } = &s.state.messages[c].blocks[1]
    else {
        panic!("{:?}", s.state.messages[c].blocks);
    };
    assert_eq!(
        (input, started_at.is_some()),
        (&json!({"file_path": "/z"}), true)
    );
    // A short thinking block whose body comes only on its stop: a change.
    s.stream(
        None,
        json!({"type": "content_block_start", "index": 2,
            "content_block": {"type": "thinking", "thinking": ""}}),
    );
    let snap = s.state.clone();
    s.stream(
        None,
        json!({"type": "content_block_stop", "index": 2,
            "content_block": {"type": "thinking", "thinking": "Pondered."}}),
    );
    assert_eq!(copied(&snap.messages, &s.state.messages), [c]);
    assert_eq!(
        s.state.messages[c].blocks[2],
        DisplayBlock::Thinking {
            text: "Pondered.".into(),
            redacted: None
        }
    );
}

#[test]
fn a_subagent_block_stop_keeps_its_trail_message_shared() {
    let mut s = Session::with_history();
    s.split(
        None,
        "msg_c",
        json!({"type": "tool_use", "id": "task-1", "name": "Task", "input": {"description": "d", "prompt": "p"}}),
    );
    s.stream(
        Some("task-1"),
        json!({"type": "message_start", "message": {"id": "sub_b", "type": "message",
        "role": "assistant", "content": []}}),
    );
    s.stream(
        Some("task-1"),
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
    );
    s.stream(
        Some("task-1"),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "inner"}}),
    );
    let trail = |s: &Session| s.state.subagent_messages["task-1"].clone();
    let snap = s.state.clone();
    s.stream(
        Some("task-1"),
        json!({"type": "content_block_stop", "index": 0,
            "content_block": {"type": "text", "text": "inner"}}),
    );
    assert_eq!(
        copied(&snap.subagent_messages["task-1"], &trail(&s)),
        Vec::<usize>::new()
    );
    s.stream(
        Some("task-1"),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "!"}}),
    );
    assert_eq!(copied(&snap.subagent_messages["task-1"], &trail(&s)), [0]);
}
