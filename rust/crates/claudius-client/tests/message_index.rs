//! U04o: the reducer's index over `messages` (`message_index.rs`) agrees
//! with a scan of the list after every event of a long synthetic replay
//! that changes the list in every way it changes: bubbles folded from
//! splits and from stream partials, tool results (main thread and
//! subagent), Task trails, superseded bubbles evicted from the middle,
//! optimistic prompts settling or dropped, a page of older history
//! spliced in front (with a duplicate uuid), edits made straight to the
//! public list between events (a rewind's truncation, an insert, a
//! replacement, in-place writes to blocks, uuid and flags) and a session
//! switch's reset.
//!
//! The golden replays check it after every step too
//! (`client_session_golden.rs`), and debug builds compare each lookup with
//! the scan it replaces.

use std::sync::Arc;

use claudius_client::effect::{Effect, FetchOutcome};
use claudius_client::queue::SendOpts;
use claudius_client::state::ChatState;
use claudius_client::{DisplayBlock, DisplayMessage, FixedEnv, Role};
use serde_json::{Value, json};

struct Replay {
    state: ChatState,
    env: FixedEnv,
    n: usize,
    events: usize,
    session: String,
    /// The next optimistic send's POST succeeds.
    send_ok: bool,
    /// The body the next transcript page fetch answers with.
    page: Option<String>,
    /// SDK uuids of earlier splits, for `supersedes`.
    splits: Vec<String>,
    /// Bubbles the `supersedes` evicted.
    evicted: usize,
    /// The most messages the list held.
    peak: usize,
}

impl Replay {
    fn new(tail: Option<usize>) -> Self {
        let mut state = ChatState::new("tab-index");
        if let Some(t) = tail {
            state.set_message_index_tail(t);
        }
        let mut r = Replay {
            state,
            env: FixedEnv::new(1_700_000_000_000.0),
            n: 0,
            events: 0,
            session: "s-1".into(),
            send_ok: false,
            page: None,
            splits: Vec::new(),
            evicted: 0,
            peak: 0,
        };
        // Bound, so a prompt can be sent and older history paged in.
        let fx = r.state.switch_session("s-1", &mut r.env);
        r.settle(fx);
        r.event(json!({"type": "ready", "sessionId": "s-1"}));
        r.event(json!({"type": "replay_done", "hasMoreAbove": true}));
        r
    }

    fn uuid(&mut self, p: &str) -> String {
        self.n += 1;
        format!("{p}-{:06}", self.n)
    }

    fn check(&mut self) {
        self.events += 1;
        self.peak = self.peak.max(self.state.messages.len());
        if let Err(e) = self.state.check_message_index() {
            panic!(
                "after event {} ({} messages): {e}",
                self.events,
                self.state.messages.len()
            );
        }
    }

    /// Answers every fetch the effects start (and those its answers start).
    fn settle(&mut self, fx: Vec<Effect>) {
        let mut queue: Vec<_> = fx
            .into_iter()
            .filter_map(|e| match e {
                Effect::Fetch(f) => Some(f),
                _ => None,
            })
            .collect();
        let mut n = 0;
        while let Some(f) = queue.pop() {
            n += 1;
            assert!(n < 64, "a fetch loop");
            let outcome = if f.url.ends_with("/input") && self.send_ok {
                FetchOutcome::Response {
                    status: 200,
                    body: "{}".into(),
                }
            } else if f.url.contains("/transcript")
                && let Some(body) = self.page.take()
            {
                FetchOutcome::Response { status: 200, body }
            } else {
                FetchOutcome::Failed("test".into())
            };
            let more = self.state.fetch_settled(f.id, outcome, &mut self.env);
            queue.extend(more.into_iter().filter_map(|e| match e {
                Effect::Fetch(f) => Some(f),
                _ => None,
            }));
        }
    }

    fn event(&mut self, ev: Value) {
        self.env.now += 1000.0;
        let fx = self.state.on_message(&ev.to_string(), &mut self.env);
        self.settle(fx);
        self.check();
    }

    fn sdk(&mut self, mut msg: Value, stamped: bool) {
        msg["session_id"] = json!(self.session);
        let mut ev = json!({"type": "sdk", "message": msg});
        if stamped {
            ev["at"] = json!(self.env.now + 1000.0);
        }
        self.event(ev);
    }

    fn user(&mut self, text: &str) {
        let uuid = self.uuid("u");
        self.sdk(
            json!({"type": "user", "uuid": uuid, "parent_tool_use_id": null,
                "message": {"role": "user", "content": text}}),
            true,
        );
    }

    fn split_with(
        &mut self,
        parent: Option<&str>,
        msg_id: &str,
        block: Value,
        supersedes: &[String],
    ) {
        let uuid = self.uuid("a");
        self.splits.push(uuid.clone());
        let mut msg = json!({"type": "assistant", "uuid": uuid, "parent_tool_use_id": parent,
            "message": {"id": msg_id, "type": "message", "role": "assistant", "model": "claude-opus-4-5",
                "content": [block], "stop_reason": null,
                "usage": {"input_tokens": 10, "output_tokens": 5}}});
        if !supersedes.is_empty() {
            msg["supersedes"] = json!(supersedes);
        }
        self.sdk(msg, true);
    }

    fn split(&mut self, parent: Option<&str>, msg_id: &str, block: Value) {
        self.split_with(parent, msg_id, block, &[]);
    }

    fn result_for(&mut self, parent: Option<&str>, id: &str) {
        let uuid = self.uuid("r");
        self.sdk(
            json!({"type": "user", "uuid": uuid, "parent_tool_use_id": parent,
                "message": {"role": "user", "content": [
                    {"type": "tool_result", "tool_use_id": id, "content": "fn main() {}", "is_error": false}]}}),
            false,
        );
    }

    fn se(&mut self, parent: Option<&str>, ev: Value) {
        let uuid = self.uuid("se");
        self.sdk(
            json!({"type": "stream_event", "uuid": uuid, "parent_tool_use_id": parent, "event": ev}),
            false,
        );
    }

    /// A streamed reply: a text block and a tool_use block from partials
    /// (the block stops merge to the same blocks), then its terminal splits.
    fn streamed(&mut self, parent: Option<&str>, msg_id: &str, tool: &str) {
        self.se(
            parent,
            json!({"type": "message_start", "message": {"id": msg_id, "type": "message",
                "role": "assistant", "content": [], "usage": {"input_tokens": 3, "output_tokens": 1}}}),
        );
        self.se(
            parent,
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
        );
        for w in ["Reading ", "the ", "module."] {
            self.se(
                parent,
                json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": w}}),
            );
        }
        self.se(
            parent,
            json!({"type": "content_block_stop", "index": 0, "content_block": {"type": "text"}}),
        );
        self.se(
            parent,
            json!({"type": "content_block_start", "index": 1,
                "content_block": {"type": "tool_use", "id": tool, "name": "Read", "input": {}}}),
        );
        self.se(
            parent,
            json!({"type": "content_block_delta", "index": 1,
                "delta": {"type": "input_json_delta", "partial_json": "{\"file_path\":\"/a.rs\"}"}}),
        );
        self.se(
            parent,
            json!({"type": "content_block_stop", "index": 1, "content_block": {"type": "tool_use"}}),
        );
        self.se(parent, json!({"type": "message_stop"}));
        self.split(
            parent,
            msg_id,
            json!({"type": "text", "text": "Reading the module."}),
        );
        self.split(
            parent,
            msg_id,
            json!({"type": "tool_use", "id": tool, "name": "Read", "input": {"file_path": "/a.rs"}}),
        );
    }

    fn result(&mut self) {
        let uuid = self.uuid("res");
        self.sdk(
            json!({"type": "result", "subtype": "success", "is_error": false, "uuid": uuid,
                "duration_ms": 10, "num_turns": 1, "result": "Done", "total_cost_usd": 0.01,
                "usage": {"input_tokens": 10, "output_tokens": 5}}),
            false,
        );
    }

    fn running(&mut self, on: bool) {
        self.event(json!({"type": "turn_status", "status": if on { "running" } else { "idle" }}));
    }

    fn send(&mut self, ok: bool) {
        self.send_ok = ok;
        self.env.now += 1000.0;
        let fx = self
            .state
            .send("A follow-up.", None, &SendOpts::default(), &mut self.env);
        self.settle(fx);
        self.check();
        let pending = self
            .state
            .messages
            .iter()
            .filter(|m| m.pending == Some(true));
        assert_eq!(
            pending.count(),
            usize::from(ok),
            "the bubble stays only if sent"
        );
    }

    /// A page of older history: two records with one uuid, one already
    /// shown, and a reply with a tool call and its result.
    fn load_older(&mut self) {
        let shown = self.state.messages[self.state.messages.len() / 2]
            .uuid
            .clone();
        let page = json!({"hasMore": true, "messages": [
            {"type": "user", "uuid": "old-1", "timestamp": "2023-11-14T00:00:00.000Z",
                "message": {"role": "user", "content": "An old prompt."}},
            {"type": "user", "uuid": "old-1", "timestamp": "2023-11-14T00:00:01.000Z",
                "message": {"role": "user", "content": "The same uuid again."}},
            {"type": "user", "uuid": shown, "timestamp": "2023-11-14T00:00:02.000Z",
                "message": {"role": "user", "content": "Already shown."}},
            {"type": "assistant", "uuid": "old-a", "message": {"id": "old-msg", "role": "assistant",
                "content": [{"type": "tool_use", "id": "old-tool", "name": "Read", "input": {}}]}},
            {"type": "user", "uuid": "old-r", "message": {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "old-tool", "content": "x"}]}},
        ]});
        self.page = Some(page.to_string());
        self.env.now += 1000.0;
        let fx = self.state.load_older(&mut self.env);
        self.settle(fx);
        self.check();
        let count = |u: &str| self.state.messages.iter().filter(|m| m.uuid == u).count();
        assert_eq!(
            (count("old-1"), count("old-msg")),
            (2, 1),
            "the page landed"
        );
    }

    /// Edits made straight to the public list between events.
    fn edit(&mut self, kind: usize) {
        let len = self.state.messages.len();
        if len < 6 {
            return;
        }
        let m = &mut self.state.messages;
        match kind % 6 {
            // A rewind: the newest messages go.
            0 => m.truncate(len - 3),
            // A message in front.
            1 => m.insert(
                0,
                Arc::new(DisplayMessage::new(
                    format!("front-{}", self.n),
                    Role::User,
                    vec![DisplayBlock::text("Inserted.")],
                )),
            ),
            // One replaced by another with a tool call.
            2 => {
                let mut x =
                    DisplayMessage::new(format!("swapped-{}", self.n), Role::Assistant, Vec::new());
                x.blocks.push(DisplayBlock::ToolUse {
                    id: format!("swap-tool-{}", self.n),
                    name: "Bash".into(),
                    input: json!({"command": "ls"}),
                    result: None,
                    started_at: None,
                });
                m[len / 2] = Arc::new(x);
            }
            // In place: a block added, which a tool result then finds.
            3 => {
                let id = format!("added-tool-{}", self.n);
                Arc::make_mut(&mut m[len / 3])
                    .blocks
                    .push(DisplayBlock::ToolUse {
                        id: id.clone(),
                        name: "Grep".into(),
                        input: json!({}),
                        result: None,
                        started_at: None,
                    });
                self.check();
                self.result_for(None, &id);
            }
            // In place: a uuid renamed, then a prompt with the old one.
            4 => {
                let k = len / 4;
                let old = m[k].uuid.clone();
                Arc::make_mut(&mut m[k]).uuid = format!("renamed-{}", self.n);
                Arc::make_mut(&mut m[k + 1]).streaming = Some(true);
                Arc::make_mut(&mut m[k + 2]).pending = Some(true);
                self.check();
                self.sdk(
                    json!({"type": "user", "uuid": old, "parent_tool_use_id": null,
                        "message": {"role": "user", "content": "Reusing a uuid."}}),
                    true,
                );
            }
            // A duplicate of an existing bubble, appended.
            _ => {
                let dup = DisplayMessage::clone(&m[len / 2]);
                m.push(Arc::new(dup));
            }
        }
        self.check();
    }

    /// `turns` turns of history, with every kind of change mixed in.
    fn run(&mut self, turns: usize) {
        for turn in 0..turns {
            self.user(&format!("Turn {turn}: fix the failing test."));
            self.running(true);
            for r in 0..3 {
                let msg_id = format!("msg_{turn:05}_{r}");
                let tool = format!("toolu_{turn:05}_{r}");
                if (turn + r) % 3 == 0 {
                    self.streamed(None, &msg_id, &tool);
                } else {
                    self.split(
                        None,
                        &msg_id,
                        json!({"type": "text", "text": format!("Round {r}.")}),
                    );
                    self.split(
                        None,
                        &msg_id,
                        json!({"type": "tool_use", "id": tool, "name": "Read", "input": {"file_path": "/b.rs"}}),
                    );
                }
                self.result_for(None, &tool);
            }
            if turn % 5 == 2 {
                let task = format!("toolu_{turn:05}_task");
                self.split(
                    None,
                    &format!("msg_{turn:05}_task"),
                    json!({"type": "tool_use", "id": task, "name": "Task",
                        "input": {"description": "Survey", "prompt": "Find callers.", "subagent_type": "general-purpose"}}),
                );
                self.event(
                    json!({"type": "sdk", "message": {"type": "system", "subtype": "task_started",
                    "task_id": format!("task-{turn}"), "tool_use_id": task, "description": "Survey",
                    "session_id": self.session.clone(), "uuid": format!("ts-{turn}")}}),
                );
                for k in 0..3 {
                    let sub = format!("msg_{turn:05}_sub{k}");
                    let tid = format!("toolu_{turn:05}_sub{k}");
                    if k == 1 {
                        self.streamed(Some(&task), &sub, &tid);
                    } else {
                        self.split(
                            Some(&task),
                            &sub,
                            json!({"type": "text", "text": "Next caller."}),
                        );
                        self.split(
                            Some(&task),
                            &sub,
                            json!({"type": "tool_use", "id": tid, "name": "Grep", "input": {"pattern": "x"}}),
                        );
                    }
                    self.result_for(Some(&task), &tid);
                }
                self.result_for(None, &task);
            }
            if turn % 7 == 6 && self.splits.len() > 20 {
                // Supersedes a split from a few turns back: its bubble goes.
                let gone = vec![self.splits[self.splits.len() - 20].clone()];
                let before = self.state.messages.len();
                self.split_with(
                    None,
                    &format!("msg_{turn:05}_redo"),
                    json!({"type": "text", "text": "Redone."}),
                    &gone,
                );
                self.evicted += before + 1 - self.state.messages.len();
            }
            self.split(
                None,
                &format!("msg_{turn:05}_sum"),
                json!({"type": "text", "text": "All green."}),
            );
            self.result();
            self.running(false);
            if turn % 6 == 3 {
                self.send(turn % 12 == 3);
                self.running(true);
                self.running(false);
            }
            if turn % 11 == 10 {
                self.edit(turn / 11);
            }
            if turn == turns / 2 {
                self.load_older();
            }
            if turn == turns * 3 / 4 {
                self.session = "s-2".into();
                let fx = self.state.switch_session("s-2", &mut self.env);
                self.settle(fx);
                self.check();
                assert!(
                    self.state.messages.is_empty(),
                    "the switch reset the transcript"
                );
                self.event(json!({"type": "ready", "sessionId": "s-2"}));
            }
        }
    }
}

#[test]
fn the_index_agrees_with_a_scan_after_every_event_every_message_filed() {
    let mut r = Replay::new(Some(0));
    r.run(240);
    assert!(r.state.messages.len() > 250, "{}", r.state.messages.len());
    assert!(r.events > 5000, "{}", r.events);
    assert!(r.evicted > 10, "{}", r.evicted);
    eprintln!(
        "{} events, {} messages, {} evicted",
        r.events,
        r.state.messages.len(),
        r.evicted
    );
}

#[test]
fn the_index_agrees_with_a_scan_after_every_event_with_the_default_tail() {
    let mut r = Replay::new(None);
    r.run(120);
    assert!(r.state.messages.len() > 100, "{}", r.state.messages.len());
}

/// The same over a 10k-message transcript (before the switch). Slow in a
/// debug build; run it with `--release -- --ignored`.
#[test]
#[ignore]
fn the_index_agrees_with_a_scan_over_a_10k_transcript() {
    let mut r = Replay::new(Some(0));
    r.run(2700);
    assert!(r.peak > 9000, "{}", r.peak);
    eprintln!("{} events, {} messages at the peak", r.events, r.peak);
}
