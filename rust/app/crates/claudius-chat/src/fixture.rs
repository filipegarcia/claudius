//! [`FixtureTranscripts`]: a [`TranscriptSource`] over recorded event logs.
//! Each session's log is replayed through `claudius_client::apply` (as the
//! SSE handler feeds it, `ChatState::on_message`), with a [`FixedEnv`]
//! whose clock is each event's recorded time. A streaming session keeps
//! the rest of its log back and applies it one event at a time
//! ([`FixtureTranscripts::advance`], or a player thread when the app runs).
//!
//! Each applied event bumps the session's revision; a main-thread stream
//! delta (`content_block_delta`) is logged as a change to its message
//! alone ([`delta_anchor`]), any other event as what it changed in the
//! state ([`changed_between`] the state before and after: an append, an
//! entry, the turn's start or end, U05w), so
//! [`TranscriptSource::read_since`] can hint which rows to rebuild (U05d).

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use claudius_client::FixedEnv;
use claudius_client::effect::FetchOutcome;
use claudius_client::state::ChatState;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::channel::oneshot;
use serde_json::Value;

use crate::script;
use crate::source::{
    Changed, Revision, TranscriptChange, TranscriptSource, changed_between, new_epoch,
};
use crate::splash::{SplashMemory, SplashSave};

/// One recorded SSE message: when it arrived and its `data`.
#[derive(Clone, Debug, PartialEq)]
pub struct EventLine {
    pub at: f64,
    pub data: String,
}

/// Parses a JSONL log of `{"at": ms, "data": "<SSE data>"}` lines; blank
/// lines are skipped.
pub fn parse_log(text: &str) -> Vec<EventLine> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let v: Value = serde_json::from_str(l).expect("a fixture log line is JSON");
            EventLine {
                at: v["at"].as_f64().unwrap_or(0.0),
                data: v["data"].as_str().expect("a log line has data").to_owned(),
            }
        })
        .collect()
}

fn apply(state: &mut ChatState, env: &mut FixedEnv, line: &EventLine) {
    env.now = line.at;
    // Effects (fetches, timers) go unanswered: a replay has no server.
    let _ = state.on_message(&line.data, env);
}

/// The state a fresh mount of tab `tab_id` reaches after `lines`.
pub fn replay(tab_id: &str, lines: &[EventLine]) -> ChatState {
    let mut state = ChatState::new(tab_id);
    let mut env = FixedEnv::new(lines.first().map_or(0.0, |l| l.at));
    for line in lines {
        apply(&mut state, &mut env, line);
    }
    state
}

/// How many applied events a session remembers the changes of; a reader
/// further behind is told everything changed.
const CHANGE_LOG: usize = 256;

/// The message a main-thread stream delta writes, as
/// `ChatState::on_stream_event` picks it: the scope's open message (the
/// last `message_start`'s id), else the envelope's uuid. `None` for any
/// other event. Such a delta writes that message's blocks and the delta
/// scratch, nothing else (`tests::a_delta_writes_only_its_message` holds
/// the client to it over every recorded log).
pub fn delta_anchor(state: &ChatState, data: &str) -> Option<String> {
    let v: Value = serde_json::from_str(data).ok()?;
    if v.get("type")?.as_str()? != "sdk" {
        return None;
    }
    let msg = v.get("message")?;
    if msg.get("type")?.as_str()? != "stream_event"
        || msg.get("event")?.get("type")?.as_str()? != "content_block_delta"
    {
        return None;
    }
    // `parent_tool_use_id` as a string scopes the delta (a non-empty one
    // to a subagent's list, not the transcript's messages).
    let scope = match msg.get("parent_tool_use_id") {
        Some(Value::String(p)) if !p.is_empty() => return None,
        Some(Value::String(p)) => p.as_str(),
        _ => "",
    };
    match state.scope_message_id.get(scope) {
        Some(a) => Some(a.clone()),
        None => Some(
            msg.get("uuid")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        ),
    }
}

/// Applies `line`; what it changed.
fn apply_logged(state: &mut ChatState, env: &mut FixedEnv, line: &EventLine) -> Changed {
    let anchor = delta_anchor(state, &line.data);
    let len = state.messages.len();
    // The state before shares every message (`Arc`s): the client copies
    // one before writing it, so a pointer that moved is a message written.
    // A delta needs none (its anchor says), but debug builds check it.
    let before = (anchor.is_none() || cfg!(debug_assertions)).then(|| state.clone());
    apply(state, env, line);
    let Some(anchor) = anchor else {
        return before.map_or(Changed::Everything, |b| changed_between(&b, state));
    };
    if state.messages.len() != len {
        return Changed::Everything;
    }
    // `iter_mut().find`: the first message with the anchor's uuid.
    let at = state.messages.iter().position(|m| m.uuid == anchor);
    #[cfg(debug_assertions)]
    if let Some(mut before) = before {
        if let Some(i) = at {
            before.messages[i] = state.messages[i].clone();
        }
        before.scratch = state.scratch.clone();
        assert!(
            before == *state,
            "a stream delta changed more than its message"
        );
    }
    // No such message (the contract test finds none): don't guess.
    match at {
        Some(i) => Changed::Messages(vec![i]),
        None => Changed::Everything,
    }
}

struct Session {
    base: (ChatState, FixedEnv),
    state: ChatState,
    env: FixedEnv,
    stream: Vec<EventLine>,
    next: usize,
    /// The line of history the state is on, and its count of changes.
    epoch: u64,
    rev: u64,
    /// The latest changes, by the revision they made.
    log: VecDeque<(u64, Changed)>,
}

impl Session {
    fn revision(&self) -> Revision {
        Revision {
            epoch: self.epoch,
            rev: self.rev,
        }
    }

    /// What changed since `since`.
    fn changed_since(&self, since: Option<Revision>) -> Changed {
        let Some(since) = since.filter(|s| s.epoch == self.epoch && s.rev <= self.rev) else {
            return Changed::Everything;
        };
        if since.rev == self.rev {
            return Changed::Nothing;
        }
        // The log must reach back to the change right after `since`.
        if self.log.front().is_none_or(|(rev, _)| *rev > since.rev + 1) {
            return Changed::Everything;
        }
        self.log
            .iter()
            .filter(|(rev, _)| *rev > since.rev)
            .fold(Changed::Nothing, |acc, (_, c)| acc.then(c.clone()))
    }

    fn record(&mut self, changed: Changed) {
        self.rev += 1;
        if self.log.len() == CHANGE_LOG {
            self.log.pop_front();
        }
        self.log.push_back((self.rev, changed));
    }

    /// A new line of history (the state was replaced).
    fn rebase(&mut self) {
        self.epoch = new_epoch();
        self.rev = 0;
        self.log.clear();
    }
}

/// Recorded sessions by id, with change notifications, and the splash's
/// settings answered from memory ([`SplashMemory`], T07b2d1).
#[derive(Default)]
pub struct FixtureTranscripts {
    sessions: Mutex<HashMap<String, Session>>,
    subscribers: Mutex<Vec<UnboundedSender<TranscriptChange>>>,
    splash: Mutex<SplashMemory>,
}

/// An answer that is already in.
fn answered(body: String) -> Option<oneshot::Receiver<FetchOutcome>> {
    let (tx, rx) = oneshot::channel();
    let _ = tx.send(FetchOutcome::Response { status: 200, body });
    Some(rx)
}

/// The builtin shell fixture's session ids (`claudius-app`'s
/// `fixtures/shell.json`) and the log each one shows.
pub mod ids {
    /// W1's active tab, "Port the app shell to GPUI": [`super::script::demo`], streaming.
    pub const DEMO: &str = "3e9a7c41-0b2d-4e8f-8c6a-1d2e3f405162";
    pub const COMPACTION: &str = "8c1f0b2e-5d4a-4f7e-9a61-2b3c4d5e6f70";
    pub const BUBBLES: &str = "b7d24f19-6c3e-4a5b-9d8e-7f6a5b4c3d2e";
    /// The spike's synthetic long transcript.
    pub const LONG: &str = "51c0e8a3-9f7b-4d2c-a1e6-0b9c8d7e6f5a";
    pub const HOOKS: &str = "e2a96d07-4b1c-4f3e-8d5a-6c7b8a9f0e1d";
    pub const PILLS: &str = "0f4b8c2a-7e6d-4c5b-9a3f-2e1d0c9b8a7f";
    /// W2's active tab.
    pub const STREAMED: &str = "a4c3e2f1-8b7a-4d6c-9e5f-3a2b1c0d9e8f";
    pub const TOOLS: &str = "c6e5d4f3-2a1b-4c0d-8e9f-7a6b5c4d3e2f";
    /// Every kind of tool card, finished ([`super::script::tool_cards`]);
    /// not in the shell fixture.
    pub const CARDS: &str = "d1c2b3a4-5e6f-4a7b-8c9d-0e1f2a3b4c5d";
    /// The same turn with a Bash still running.
    pub const CARDS_RUNNING: &str = "e5f4d3c2-b1a0-4f9e-8d7c-6b5a4f3e2d1c";
}

/// The card sessions' workspace root.
pub const CARDS_ROOT: &str = "/Users/demo/Projects/claudius";

/// claudius-client's recorded scenarios, one log each. `static`, not `const`: the composer's
/// fixture uses them too, and the program would hold each log twice.
pub mod golden {
    pub static HOOKS: &str = include_str!("../fixtures/golden-hooks.jsonl");
    pub static PILLS: &str = include_str!("../fixtures/golden-pills.jsonl");
    pub static BUBBLES: &str = include_str!("../fixtures/golden-bubbles.jsonl");
    pub static STREAMED: &str = include_str!("../fixtures/golden-streamed.jsonl");
    pub static TOOLS: &str = include_str!("../fixtures/golden-tools.jsonl");
    pub static COMPACTION: &str = include_str!("../fixtures/golden-compaction.jsonl");
}

/// Every log the fixture knows, each with the session id it was made
/// for: the recorded ones, and the script's (the demo and a three-block
/// stream with their streams appended). What tests replay event by event
/// to hold the client and the rows to their contracts (U05d).
pub fn logs() -> Vec<(String, Vec<EventLine>)> {
    let mut out: Vec<(String, Vec<EventLine>)> = [
        (ids::COMPACTION, golden::COMPACTION),
        (ids::BUBBLES, golden::BUBBLES),
        (ids::HOOKS, golden::HOOKS),
        (ids::PILLS, golden::PILLS),
        (ids::STREAMED, golden::STREAMED),
        (ids::TOOLS, golden::TOOLS),
    ]
    .into_iter()
    .map(|(id, log)| (id.to_owned(), parse_log(log)))
    .collect();
    let (mut demo, stream) = script::demo(ids::DEMO, DEMO_START_MS, 60.0);
    demo.extend(stream);
    out.push((ids::DEMO.to_owned(), demo));
    for (id, running) in [(ids::CARDS, false), (ids::CARDS_RUNNING, true)] {
        let mut log = script::tool_cards(id, DEMO_START_MS, CARDS_ROOT, running);
        if running {
            // A reply streams under the running card: a Workflow's
            // input, which opens its card while it runs.
            let mut s = script::Script::new(id, DEMO_START_MS + 1e7);
            s.stream_blocks(
                "msg_S1",
                (
                    "toolu_S1",
                    "Workflow",
                    serde_json::json!({"script": "steps", "args": {"n": 2}}),
                ),
                "toolu_S0",
                5,
            );
            log.extend(s.lines());
        }
        out.push((id.to_owned(), log));
    }
    let mut blocks = script::Script::new("blocks", DEMO_START_MS);
    blocks
        .ready()
        .replay_done()
        .user("Stream every kind of block.")
        .running(true);
    blocks
        .stream_blocks(
            "msg_B1",
            (
                "toolu_B1",
                "Bash",
                serde_json::json!({"command": "ls -la", "description": "List"}),
            ),
            "toolu_B0",
            4,
        )
        .result()
        .running(false);
    out.push(("blocks".to_owned(), blocks.lines()));
    for (id, log) in [
        ("parity", script::parity_turns("parity", DEMO_START_MS)),
        (
            "synthetic",
            script::synthetic("synthetic", 150, DEMO_START_MS),
        ),
        (
            "limits",
            script::limit_turns("limits", DEMO_START_MS, serde_json::json!({})),
        ),
        ("hooks", script::hooks_turn("hooks", DEMO_START_MS)),
        ("markdown", script::markdown_turn("markdown", DEMO_START_MS)),
        ("math", script::math_turn("math", DEMO_START_MS)),
        ("code", script::code_turn("code", DEMO_START_MS)),
        ("long", script::long_turn("long", DEMO_START_MS, 6)),
    ] {
        out.push((id.to_owned(), log));
    }
    out
}

/// The demo's clock: 2026-11-26T09:00:00Z.
pub const DEMO_START_MS: f64 = 1_795_683_600_000.0;

impl FixtureTranscripts {
    pub fn new() -> Self {
        Self::default()
    }

    /// The builtin shell fixture's sessions (see [`ids`]).
    pub fn builtin() -> Arc<Self> {
        let me = Self::new();
        let (history, stream) = script::demo(ids::DEMO, DEMO_START_MS, 60.0);
        me.insert_streaming(ids::DEMO, &history, stream);
        me.insert(
            ids::LONG,
            &script::synthetic(ids::LONG, 4400, DEMO_START_MS),
        );
        for (id, running) in [(ids::CARDS, false), (ids::CARDS_RUNNING, true)] {
            me.insert(
                id,
                &script::tool_cards(id, DEMO_START_MS, CARDS_ROOT, running),
            );
        }
        for (id, log) in [
            (ids::COMPACTION, golden::COMPACTION),
            (ids::BUBBLES, golden::BUBBLES),
            (ids::HOOKS, golden::HOOKS),
            (ids::PILLS, golden::PILLS),
            (ids::STREAMED, golden::STREAMED),
            (ids::TOOLS, golden::TOOLS),
        ] {
            me.insert(id, &parse_log(log));
        }
        Arc::new(me)
    }

    /// Adds (or replaces) a session at the end of `lines`.
    pub fn insert(&self, id: &str, lines: &[EventLine]) {
        self.insert_streaming(id, lines, Vec::new());
    }

    /// Adds a session at the end of `history`, with `stream` held back for
    /// [`Self::advance`].
    pub fn insert_streaming(&self, id: &str, history: &[EventLine], stream: Vec<EventLine>) {
        let mut state = ChatState::new(id);
        let mut env = FixedEnv::new(history.first().map_or(0.0, |l| l.at));
        for line in history {
            apply(&mut state, &mut env, line);
        }
        let session = Session {
            base: (state.clone(), env.clone()),
            state,
            env,
            stream,
            next: 0,
            epoch: new_epoch(),
            rev: 0,
            log: VecDeque::new(),
        };
        self.sessions.lock().unwrap().insert(id.to_owned(), session);
        self.notify(id);
    }

    /// Applies the session's next held-back event; whether there was one.
    pub fn advance(&self, id: &str) -> bool {
        let moved = {
            let mut sessions = self.sessions.lock().unwrap();
            match sessions.get_mut(id) {
                Some(s) if s.next < s.stream.len() => {
                    let line = s.stream[s.next].clone();
                    let changed = apply_logged(&mut s.state, &mut s.env, &line);
                    s.record(changed);
                    s.next += 1;
                    true
                }
                _ => false,
            }
        };
        if moved {
            self.notify(id);
        }
        moved
    }

    /// Events still held back.
    pub fn remaining(&self, id: &str) -> usize {
        let sessions = self.sessions.lock().unwrap();
        sessions.get(id).map_or(0, |s| s.stream.len() - s.next)
    }

    /// Back to the end of the history, the stream held back again.
    pub fn restart(&self, id: &str) {
        let restarted = {
            let mut sessions = self.sessions.lock().unwrap();
            match sessions.get_mut(id) {
                Some(s) => {
                    (s.state, s.env) = s.base.clone();
                    s.next = 0;
                    s.rebase();
                    true
                }
                None => false,
            }
        };
        if restarted {
            self.notify(id);
        }
    }

    fn streaming_ids(&self) -> Vec<String> {
        let sessions = self.sessions.lock().unwrap();
        let mut ids: Vec<String> = sessions
            .iter()
            .filter(|(_, s)| !s.stream.is_empty())
            .map(|(id, _)| id.clone())
            .collect();
        ids.sort();
        ids
    }

    /// Plays every streaming session: one event each `every`, then a
    /// `pause` at the end, then from the start again. The thread ends once
    /// the source is dropped.
    pub fn spawn_player(
        self: &Arc<Self>,
        every: Duration,
        pause: Duration,
    ) -> std::thread::JoinHandle<()> {
        let weak: Weak<Self> = Arc::downgrade(self);
        std::thread::Builder::new()
            .name("transcript-fixture-player".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(every);
                    let Some(me) = weak.upgrade() else { return };
                    for id in me.streaming_ids() {
                        if !me.advance(&id) {
                            drop(me);
                            std::thread::sleep(pause);
                            let Some(me) = weak.upgrade() else { return };
                            me.restart(&id);
                            break;
                        }
                    }
                }
            })
            .expect("spawn the fixture player")
    }

    fn notify(&self, id: &str) {
        let change = TranscriptChange {
            session_id: id.to_owned(),
        };
        self.subscribers
            .lock()
            .unwrap()
            .retain(|tx| tx.unbounded_send(change.clone()).is_ok());
    }
}

impl TranscriptSource for FixtureTranscripts {
    fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        let sessions = self.sessions.lock().unwrap();
        match sessions.get(session_id) {
            Some(s) => {
                f(&s.state);
                true
            }
            None => false,
        }
    }

    fn read_since(
        &self,
        session_id: &str,
        since: Option<Revision>,
        f: &mut dyn FnMut(&ChatState, Revision, &Changed),
    ) -> bool {
        let sessions = self.sessions.lock().unwrap();
        match sessions.get(session_id) {
            Some(s) => {
                f(&s.state, s.revision(), &s.changed_since(since));
                true
            }
            None => false,
        }
    }

    fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
        let (tx, rx) = unbounded();
        self.subscribers.lock().unwrap().push(tx);
        rx
    }

    /// The splash's settings, from memory (one store for every tab).
    fn splash_examples(&self) -> Option<oneshot::Receiver<FetchOutcome>> {
        answered(self.splash.lock().unwrap().get())
    }

    fn splash_save(&self, save: &SplashSave) -> Option<oneshot::Receiver<FetchOutcome>> {
        answered(self.splash.lock().unwrap().put(save))
    }

    fn splash_reset(&self) -> Option<oneshot::Receiver<FetchOutcome>> {
        answered(self.splash.lock().unwrap().delete())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rows::{Row, ViewOptions, rows};

    fn read_rows(src: &FixtureTranscripts, id: &str) -> Vec<Row> {
        let mut out = Vec::new();
        assert!(src.read(id, &mut |s| out = rows(s, &ViewOptions::default()).rows));
        out
    }

    #[test]
    fn every_golden_log_replays_to_rows() {
        let src = FixtureTranscripts::builtin();
        for id in [
            ids::COMPACTION,
            ids::BUBBLES,
            ids::HOOKS,
            ids::PILLS,
            ids::STREAMED,
            ids::TOOLS,
            ids::CARDS,
            ids::CARDS_RUNNING,
            ids::DEMO,
            ids::LONG,
        ] {
            assert!(!read_rows(&src, id).is_empty(), "{id} has rows");
        }
        assert!(!src.read("nope", &mut |_| {}));
    }

    #[test]
    fn the_long_session_has_thousands_of_rows() {
        let src = FixtureTranscripts::builtin();
        let n = read_rows(&src, ids::LONG).len();
        assert!(n > 1900, "{n} rows");
    }

    #[test]
    fn advancing_streams_the_reply_and_restart_rewinds_it() {
        let src = FixtureTranscripts::builtin();
        let mut changes = src.subscribe();
        let before = read_rows(&src, ids::DEMO);
        assert!(matches!(before.last(), Some(Row::Working { .. })));
        let total = src.remaining(ids::DEMO);
        assert!(total > 20);
        for _ in 0..10 {
            assert!(src.advance(ids::DEMO));
        }
        assert_eq!(src.remaining(ids::DEMO), total - 10);
        let mid = read_rows(&src, ids::DEMO);
        let live = mid
            .iter()
            .any(|r| matches!(r, Row::Assistant(a) if a.streaming_live));
        assert!(live, "a live bubble mid-stream");
        while src.advance(ids::DEMO) {}
        assert!(!src.advance(ids::DEMO));
        let done = read_rows(&src, ids::DEMO);
        assert!(!done.iter().any(|r| matches!(r, Row::Working { .. })));
        src.restart(ids::DEMO);
        assert_eq!(read_rows(&src, ids::DEMO), before);
        assert_eq!(src.remaining(ids::DEMO), total);
        let mut n = 0;
        while let Ok(c) = changes.try_recv() {
            assert_eq!(c.session_id, ids::DEMO);
            n += 1;
        }
        assert_eq!(n, total + 1);
    }

    #[test]
    fn a_dropped_subscriber_is_forgotten() {
        let src = FixtureTranscripts::builtin();
        drop(src.subscribe());
        src.advance(ids::DEMO);
        assert!(src.subscribers.lock().unwrap().is_empty());
    }

    /// What `delta_anchor` and the change log rely on, held here and not
    /// only under `debug_assertions`: over every log, a main-thread delta
    /// writes its anchor message and the delta scratch, nothing else.
    #[test]
    fn a_delta_writes_only_its_message() {
        let mut deltas = 0;
        for (id, log) in logs() {
            let mut state = ChatState::new(&id);
            let mut env = FixedEnv::new(log.first().map_or(0.0, |l| l.at));
            for line in &log {
                let anchor = delta_anchor(&state, &line.data);
                let mut before = state.clone();
                apply(&mut state, &mut env, line);
                let Some(anchor) = anchor else { continue };
                deltas += 1;
                assert_eq!(
                    before.messages.len(),
                    state.messages.len(),
                    "{id}: {}",
                    line.data
                );
                let at = state.messages.iter().position(|m| m.uuid == anchor);
                let i = at.unwrap_or_else(|| panic!("{id}: no message {anchor}"));
                before.messages[i] = state.messages[i].clone();
                before.scratch = state.scratch.clone();
                assert!(before == state, "{id}: a delta changed more: {}", line.data);
            }
        }
        assert!(deltas > 150, "{deltas} deltas");
    }

    #[test]
    fn only_a_main_thread_content_delta_has_an_anchor() {
        let mut state = ChatState::new("s");
        let se = |event: &str, parent: &str| {
            format!(
                r#"{{"type":"sdk","message":{{"type":"stream_event","event":{{"type":"{event}"}},"parent_tool_use_id":{parent},"uuid":"env"}}}}"#
            )
        };
        // No open message: the envelope's uuid.
        assert_eq!(
            delta_anchor(&state, &se("content_block_delta", "null")).as_deref(),
            Some("env")
        );
        state.scope_message_id.insert(String::new(), "msg_1".into());
        state
            .scope_message_id
            .insert("toolu_T".into(), "msg_sub".into());
        for parent in ["null", "\"\""] {
            assert_eq!(
                delta_anchor(&state, &se("content_block_delta", parent)).as_deref(),
                Some("msg_1"),
                "{parent}"
            );
        }
        // A subagent's, another stream event, another message, not JSON.
        for data in [
            se("content_block_delta", "\"toolu_T\""),
            se("content_block_start", "null"),
            se("message_start", "null"),
            r#"{"type":"sdk","message":{"type":"assistant","uuid":"a"}}"#.to_owned(),
            r#"{"type":"status","message":{"type":"stream_event","event":{"type":"content_block_delta"}}}"#.to_owned(),
            "not json".to_owned(),
        ] {
            assert_eq!(delta_anchor(&state, &data), None, "{data}");
        }
    }

    fn since(
        src: &FixtureTranscripts,
        id: &str,
        since: Option<Revision>,
    ) -> (Revision, Changed, usize) {
        let mut out = None;
        assert!(src.read_since(id, since, &mut |s, rev, c| out =
            Some((rev, c.clone(), s.messages.len()))));
        out.expect("a read")
    }

    /// A stream of `n` text deltas after a prompt.
    fn deltas(n: usize) -> (Vec<EventLine>, Vec<EventLine>) {
        let mut s = script::Script::new("d", DEMO_START_MS);
        s.ready().replay_done().user("Go.").running(true);
        let history = s.take();
        s.stream("msg_1", &script::word_chunks(&"word ".repeat(n)), 16.0);
        let mut stream = s.lines();
        // From the first delta on.
        let first = stream
            .iter()
            .position(|l| l.data.contains("content_block_delta"))
            .unwrap();
        let mut history = history;
        history.extend(stream.drain(..first));
        (history, stream)
    }

    #[test]
    fn each_event_is_logged_as_what_it_changed() {
        let src = FixtureTranscripts::new();
        let (history, stream) = script::demo("d", DEMO_START_MS, 60.0);
        src.insert_streaming("d", &history, stream.clone());
        assert!(!src.read_since("nope", None, &mut |_, _, _| {}));
        let (mut rev, c, _) = since(&src, "d", None);
        assert_eq!((rev.rev, c), (0, Changed::Everything));
        assert_eq!(since(&src, "d", Some(rev)).1, Changed::Nothing);
        let (mut deltas, mut others) = (0, Vec::new());
        let mut state = ChatState::new("d");
        src.read("d", &mut |s| state = s.clone());
        for line in &stream {
            assert!(src.advance("d"));
            let (next, c, len) = since(&src, "d", Some(rev));
            assert_eq!((next.epoch, next.rev), (rev.epoch, rev.rev + 1));
            let before = std::mem::replace(&mut state, ChatState::new("d"));
            src.read("d", &mut |s| state = s.clone());
            if line.data.contains("content_block_delta") {
                // The streaming reply, the last message.
                assert_eq!(c, Changed::Messages(vec![len - 1]));
                deltas += 1;
            } else {
                // What the state shows it changed: a reply's events are
                // all placed (U05w), none is everything.
                assert_eq!(c, changed_between(&before, &state), "{}", line.data);
                assert_ne!(c, Changed::Everything, "{}", line.data);
                others.push(c);
            }
            rev = next;
        }
        assert!(deltas > 20 && others.len() > 3, "{deltas} / {others:?}");
        // The reply's block appended its message; the turn's end is the
        // working row's.
        let appended = |c: &Changed| matches!(c, Changed::Parts(p) if p.appended_from.is_some());
        let pending = |c: &Changed| matches!(c, Changed::Parts(p) if p.pending);
        assert_eq!(others.iter().filter(|c| appended(c)).count(), 1);
        assert!(others.iter().any(pending), "{others:?}");
    }

    #[test]
    fn a_reader_off_the_log_or_on_another_history_reads_everything() {
        let src = FixtureTranscripts::new();
        let (history, stream) = deltas(CHANGE_LOG + 10);
        src.insert_streaming("d", &history, stream);
        let (start, _, len) = since(&src, "d", None);
        let at = |rev: u64| Revision { rev, ..start };
        for _ in 0..5 {
            src.advance("d");
        }
        // Five deltas to one message fold into one change.
        assert_eq!(
            since(&src, "d", Some(start)).1,
            Changed::Messages(vec![len - 1])
        );
        // A revision the source hasn't reached, or another source's.
        assert_eq!(since(&src, "d", Some(at(6))).1, Changed::Everything);
        let other = Revision {
            epoch: new_epoch(),
            rev: 5,
        };
        assert_eq!(since(&src, "d", Some(other)).1, Changed::Everything);
        for _ in 5..CHANGE_LOG + 1 {
            src.advance("d");
        }
        // The log holds the last CHANGE_LOG changes: a reader one change
        // behind its start still folds them, one more behind can't.
        let (now, _, _) = since(&src, "d", None);
        assert_eq!(now.rev, CHANGE_LOG as u64 + 1);
        assert_eq!(
            since(&src, "d", Some(at(1))).1,
            Changed::Messages(vec![len - 1])
        );
        assert_eq!(since(&src, "d", Some(at(0))).1, Changed::Everything);
        // A restart starts another history: the old revisions mean nothing.
        src.restart("d");
        let (fresh, c, _) = since(&src, "d", Some(now));
        assert!(fresh.epoch != now.epoch && fresh.rev == 0 && c == Changed::Everything);
        assert_eq!(since(&src, "d", Some(fresh)).1, Changed::Nothing);
        // Its log starts over too: one delta later, just that delta.
        src.advance("d");
        assert_eq!(
            since(&src, "d", Some(fresh)).1,
            Changed::Messages(vec![len - 1])
        );
        // So does a new insert under the same id.
        let (history, stream) = deltas(3);
        src.insert_streaming("d", &history, stream);
        let (again, c, _) = since(&src, "d", Some(fresh));
        assert!(again.epoch != fresh.epoch && c == Changed::Everything);
    }

    #[test]
    fn parse_log_skips_blank_lines() {
        let lines = parse_log("{\"at\":5,\"data\":\"{}\"}\n\n");
        assert_eq!(
            lines,
            [EventLine {
                at: 5.0,
                data: "{}".into()
            }]
        );
    }
}
