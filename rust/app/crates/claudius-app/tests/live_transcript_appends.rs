//! A reply's other events (U05w) over the engine in this process (a
//! temporary HOME and config dir, the fake CLI, never the real `claude`):
//! appended messages, tool results landing in the message that called them
//! (an earlier one too), a subagent's trail and task, a streamed block, a
//! superseded message (the list shrinking, as a rewind leaves it), an
//! interrupt and a session switch. `LiveTranscripts` hints each snapshot,
//! the rows patch from the hints, and after every read they are a fresh
//! build's: at every level with folds closed and open (U05x: ultra-compact
//! patches too), and, on two of those, after each session-wide input
//! changes and changes back on the state read (U05y).
//!
//! One test: one world per process.

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::time::{Duration, Instant};

use claudius_app::chat::LiveChat;
use claudius_app::data::ShellData as _;
use claudius_app::transcripts::LiveTranscripts;
use claudius_chat::TranscriptSource as _;
use claudius_chat::rows::{RowBuilder, Toggle, Transcript, Updated, ViewOptions, rows};
use claudius_chat::source::{Changed, Revision, changed_between};
use claudius_chat::verbose::Verbose;
use claudius_client::state::ChatState;
use futures::executor::block_on;
use serde_json::{Value, json};
use world::{wait_for, world};

const LIMIT: Duration = Duration::from_secs(30);

fn stream_event(event: Value) -> Value {
    json!({"type": "stream_event", "parent_tool_use_id": null, "event": event})
}

fn assistant(id: &str, content: Value, parent: Value) -> Value {
    json!({"type": "assistant", "parent_tool_use_id": parent,
        "message": {"id": id, "type": "message", "role": "assistant", "model": "claude-opus-4-5",
            "content": content, "stop_reason": null,
            "usage": {"input_tokens": 12, "output_tokens": 3}}})
}

fn tool_result(id: &str, content: &str, parent: Value) -> Value {
    json!({"type": "user", "parent_tool_use_id": parent,
        "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": id, "content": content, "is_error": false}]}})
}

const PAUSE: Value = Value::Null;

/// A turn of tool calls (two messages, the first one's result landing
/// after the second was added), a subagent, a streamed text block, then a
/// reply that supersedes the second message. Each step in its own snapshot
/// (the chat publishes every 16 ms at most).
fn tool_turn() -> String {
    let mut steps = vec![
        assistant(
            "msg_A1",
            json!([{"type": "text", "text": "Looking."},
            {"type": "tool_use", "id": "toolu_A", "name": "Bash", "input": {"command": "ls"}}]),
            Value::Null,
        ),
        PAUSE,
        assistant(
            "msg_A2",
            json!([{"type": "tool_use", "id": "toolu_B", "name": "Read", "input": {"file_path": "/x"}}]),
            Value::Null,
        ),
        PAUSE,
        // Lands in msg_A1, before the last message.
        tool_result("toolu_A", "a.txt", Value::Null),
        PAUSE,
        tool_result("toolu_B", "1\tx", Value::Null),
        PAUSE,
        assistant(
            "msg_A3",
            json!([{"type": "tool_use", "id": "toolu_T", "name": "Task",
                "input": {"description": "Look around", "prompt": "Look.", "subagent_type": "Explore"}}]),
            Value::Null,
        ),
        PAUSE,
        json!({"type": "system", "subtype": "task_started", "task_id": "task_1",
            "tool_use_id": "toolu_T", "description": "Look around", "task_type": "local_agent"}),
        PAUSE,
        assistant(
            "msg_S1",
            json!([{"type": "text", "text": "Inside the subagent."}]),
            json!("toolu_T"),
        ),
        PAUSE,
        json!({"type": "system", "subtype": "task_notification", "task_id": "task_1",
            "tool_use_id": "toolu_T", "status": "completed", "summary": "Looked",
            "usage": {"total_tokens": 100, "tool_uses": 1, "duration_ms": 900}}),
        PAUSE,
        tool_result("toolu_T", "Looked around.", Value::Null),
        PAUSE,
        stream_event(
            json!({"type": "message_start", "message": {"id": "msg_A4", "type": "message",
            "role": "assistant", "model": "claude-opus-4-5", "content": [],
            "usage": {"input_tokens": 12, "output_tokens": 1}}}),
        ),
        PAUSE,
        stream_event(
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
        ),
        PAUSE,
    ];
    let mut full = String::new();
    for i in 0..4 {
        let chunk = format!("part{i} ");
        full.push_str(&chunk);
        steps.push(stream_event(
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": chunk}}),
        ));
        steps.push(PAUSE);
    }
    steps.push(stream_event(
        json!({"type": "content_block_stop", "index": 0}),
    ));
    steps.push(PAUSE);
    steps.push(assistant(
        "msg_A4",
        json!([{"type": "text", "text": full}]),
        Value::Null,
    ));
    steps.push(PAUSE);
    steps.push(stream_event(json!({"type": "message_stop"})));
    steps.push(PAUSE);
    // A reply that replaces msg_A2 (SDK 0.3.323 `supersedes`).
    let mut last = assistant(
        "msg_A5",
        json!([{"type": "text", "text": "All done."}]),
        Value::Null,
    );
    last["supersedes"] = json!(["msg_A2"]);
    steps.push(last);
    let steps: Vec<Value> = steps
        .into_iter()
        .map(|s| {
            if s.is_null() {
                json!({"$delay_ms": 40})
            } else {
                s
            }
        })
        .collect();
    format!("script:{}", json!({"steps": steps, "result": "done"}))
}

/// What the reads saw.
#[derive(Default)]
struct Seen {
    hints: Vec<Changed>,
    /// The message count at each hint.
    lens: Vec<usize>,
    patched: usize,
    built: usize,
}

/// One reader's rows, at one level with folds closed or all open.
struct Lane {
    opts: ViewOptions,
    open: bool,
    builder: RowBuilder,
    t: Option<Transcript>,
    /// Also change each session-wide input on every state read (U05y).
    inject: bool,
    patched: usize,
    built: usize,
}

/// The rows readers keep from read to read: the first lane (normal,
/// folds closed) is the one `Seen` counts.
struct Reader {
    lanes: Vec<Lane>,
    since: Option<Revision>,
}

/// A session-wide input changed on copies of the state and the options
/// (U05y); `None` when the state has nothing to change it on.
type Input = (
    &'static str,
    fn(&mut ChatState, &mut ViewOptions) -> Option<()>,
);

fn inputs() -> [Input; 12] {
    [
        ("the pin (rewound)", |s, _| {
            let last = s
                .messages
                .iter()
                .rposition(|m| m.role == claudius_client::Role::User)?;
            s.messages.truncate(last);
            Some(())
        }),
        ("a goal badge", |s, _| {
            let u = s.messages.first()?.uuid.clone();
            s.goal_uuids.insert(u);
            Some(())
        }),
        ("a suggestion badge", |s, _| {
            let u = s.messages.first()?.uuid.clone();
            s.suggested_uuids.insert(u);
            Some(())
        }),
        ("the live question", |s, _| {
            s.pending_asks = vec![claudius_client::state::Prompt(
                json!({"requestId": "q", "toolUseId": "toolu_A"}),
            )];
            Some(())
        }),
        ("the stream dropping", |s, _| {
            s.stream_status = "reconnecting";
            Some(())
        }),
        ("catching_up", |_, o| {
            o.catching_up = !o.catching_up;
            Some(())
        }),
        ("rate_limit_warning_pct", |_, o| {
            o.rate_limit_warning_pct = 0.0;
            Some(())
        }),
        ("file_link", |_, o| {
            o.file_link = Some(claudius_chat::cards::FileLink {
                workspace_id: "w".into(),
                cwd: "/".into(),
            });
            Some(())
        }),
        ("show_previews", |_, o| {
            o.show_previews = !o.show_previews;
            Some(())
        }),
        ("editor", |_, o| {
            o.editor = "zed".into();
            Some(())
        }),
        ("workflow_size", |_, o| {
            o.workflow_size = "large".into();
            Some(())
        }),
        ("show_timestamps", |_, o| {
            o.show_timestamps = !o.show_timestamps;
            Some(())
        }),
    ]
}

impl Lane {
    /// Brings the rows up to `state` with the hint, checked against a
    /// fresh build; then each input changed and back, likewise.
    fn read(&mut self, state: &ChatState, changed: &Changed, at: &str) {
        if self.open {
            for m in &state.messages {
                for i in 0..m.blocks.len() {
                    self.opts
                        .toggled
                        .insert(Toggle::Fold(m.uuid.clone(), i).key());
                }
            }
        }
        match &mut self.t {
            None => self.t = Some(self.builder.build(state, &self.opts)),
            Some(t) => match self.builder.update(t, state, &self.opts, changed) {
                Updated::Built(_) => self.built += 1,
                Updated::Rows(_) | Updated::Spliced { .. } => self.patched += 1,
            },
        }
        let level = self.opts.verbose;
        assert_eq!(
            self.t.as_ref(),
            Some(&rows(state, &self.opts)),
            "rows from the hint {changed:?} at {at} ({level:?}, folds open {}) differ from a \
             fresh build",
            self.open
        );
        if !self.inject {
            return;
        }
        let t = self.t.as_mut().expect("built");
        for (name, change) in inputs() {
            let (mut s, mut o) = (state.clone(), self.opts.clone());
            if change(&mut s, &mut o).is_none() {
                continue;
            }
            for (from, to, o) in [(state, &s, &o), (&s, state, &self.opts)] {
                self.builder.update(t, to, o, &changed_between(from, to));
                assert_eq!(*t, rows(to, o), "{name} at {at} ({level:?})");
            }
        }
    }
}

impl Reader {
    fn new() -> Self {
        let mut lanes = Vec::new();
        for open in [false, true] {
            for level in [
                Verbose::Normal,
                Verbose::UltraCompact,
                Verbose::Compact,
                Verbose::Verbose,
                Verbose::UltraVerbose,
            ] {
                lanes.push(Lane {
                    opts: ViewOptions {
                        verbose: level,
                        ..ViewOptions::default()
                    },
                    open,
                    builder: RowBuilder::default(),
                    t: None,
                    inject: (level, open) == (Verbose::Normal, false)
                        || (level, open) == (Verbose::UltraCompact, true),
                    patched: 0,
                    built: 0,
                });
            }
        }
        Reader { lanes, since: None }
    }

    /// The ultra-compact lane with folds closed: (patched, built).
    fn ultra(&self) -> (usize, usize) {
        let l = &self.lanes[1];
        assert_eq!((l.opts.verbose, l.open), (Verbose::UltraCompact, false));
        (l.patched, l.built)
    }

    /// One read of `sid` through `src`, rows from its hint checked against
    /// a fresh build in every lane; `done` on the state read. `None` when
    /// the chat isn't on `sid`.
    fn read(
        &mut self,
        src: &LiveTranscripts,
        sid: &str,
        seen: &mut Seen,
        done: &mut dyn FnMut(&claudius_client::state::ChatState) -> bool,
    ) -> Option<bool> {
        let mut finished = false;
        let found = src.read_since(sid, self.since, &mut |state, rev, changed| {
            let same = self.since == Some(rev);
            self.since = Some(rev);
            let first = (self.lanes[0].patched, self.lanes[0].built);
            let at = format!("{rev:?}");
            for lane in &mut self.lanes {
                lane.read(state, changed, &at);
            }
            seen.patched += self.lanes[0].patched - first.0;
            seen.built += self.lanes[0].built - first.1;
            if !same {
                seen.hints.push(changed.clone());
                seen.lens.push(state.messages.len());
            }
            finished = done(state);
        });
        found.then_some(finished)
    }
}

/// Reads on every snapshot the chat publishes until `done` holds.
fn follow(
    w: &world::World,
    chat: &LiveChat,
    src: &LiveTranscripts,
    sid: &str,
    reader: &mut Reader,
    mut done: impl FnMut(&claudius_client::state::ChatState) -> bool,
) -> Seen {
    let mut seen = Seen::default();
    let mut changes = chat.changes();
    let t0 = Instant::now();
    loop {
        let finished = reader
            .read(src, sid, &mut seen, &mut done)
            .unwrap_or_else(|| panic!("the chat left {sid}"));
        if finished {
            return seen;
        }
        if t0.elapsed() >= LIMIT {
            let s = chat.state();
            let ms: Vec<String> = s
                .messages
                .iter()
                .map(|m| format!("{} {:?} {}", m.uuid, m.role, m.blocks.len()))
                .collect();
            panic!(
                "timed out following the chat: pending {}, {ms:?}",
                s.pending
            );
        }
        let _ = w.backend.handle().block_on(async {
            tokio::time::timeout(Duration::from_millis(500), changes.changed()).await
        });
    }
}

fn has(state: &claudius_client::state::ChatState, uuid: &str) -> Option<usize> {
    state.messages.iter().position(|m| m.uuid == uuid)
}

fn appended(c: &Changed) -> bool {
    matches!(c, Changed::Parts(p) if p.appended_from.is_some())
}

#[test]
fn a_replys_other_events_patch_the_rows_and_stay_a_fresh_build() {
    let w = world(test_bins::fake_claude(), &["Alpha"]);
    let ws = w.workspaces[0].id.clone();
    let sid = block_on(w.data.create_session(&ws)).unwrap();
    let href = format!("http://localhost/{ws}?session={sid}");
    let page = w.data.open_chat(&ws, &href, &format!("/{ws}")).unwrap();
    let chat = page.chat;
    wait_for("the chat bound and ready", LIMIT, || {
        let s = chat.state();
        (s.session_id.as_deref() == Some(sid.as_str()) && s.ready && !s.catching_up).then_some(())
    });
    let src = LiveTranscripts::new();
    src.set_chat(Some(chat.clone()));
    let mut reader = Reader::new();
    // An echoed turn first: a prompt and its reply appended.
    let before = chat.state().messages.len();
    w.input(&ws, &sid, "first prompt");
    let seen = follow(&w, &chat, &src, &sid, &mut reader, |s| {
        !s.pending && s.messages.len() >= before + 2
    });
    assert!(seen.hints.iter().any(appended), "{:?}", seen.hints);

    // ── tool calls, a result in an earlier message, a subagent, a stream,
    // a superseded message
    w.input(&ws, &sid, &tool_turn());
    let mut a1_edited_behind = false;
    let seen = follow(&w, &chat, &src, &sid, &mut reader, |s| {
        // msg_A1's result lands while msg_A2 follows it.
        if let (Some(a1), Some(a2)) = (has(s, "msg_A1"), has(s, "msg_A2"))
            && a1 < a2
            && s.messages[a1].blocks.iter().any(|b| {
                matches!(b, claudius_client::DisplayBlock::ToolUse { id, result: Some(_), .. } if id == "toolu_A")
            })
        {
            a1_edited_behind = true;
        }
        has(s, "msg_A5").is_some() && has(s, "msg_A2").is_none() && !s.pending
    });
    assert!(a1_edited_behind, "the first result landed before the end");
    eprintln!(
        "the tool turn: {} patched, {} built: {:?}",
        seen.patched, seen.built, seen.hints
    );
    // A result landing in a message before the last one: hinted by index.
    let behind = seen.hints.iter().zip(&seen.lens).any(|(c, &len)| {
        matches!(c, Changed::Parts(p) if p.messages.iter().any(|&i| i + 1 < len))
            || matches!(c, Changed::Messages(ix) if ix.iter().any(|&i| i + 1 < len))
    });
    assert!(behind, "{:?}", seen.hints);
    let appends = seen.hints.iter().filter(|c| appended(c)).count();
    assert!(appends >= 4, "{appends} appends: {:?}", seen.hints);
    // The subagent's trail and its task are the cards' part.
    assert!(
        seen.hints
            .iter()
            .any(|c| matches!(c, Changed::Parts(p) if p.cards)),
        "{:?}",
        seen.hints
    );
    // The superseded message shrank the list: everything.
    assert!(
        seen.hints.contains(&Changed::Everything),
        "{:?}",
        seen.hints
    );
    assert!(
        seen.patched > seen.built * 2,
        "{} patched, {} built: {:?}",
        seen.patched,
        seen.built,
        seen.hints
    );
    // Ultra-compact patches as much (U05x).
    let (patched, built) = reader.ultra();
    eprintln!("ultra-compact so far: {patched} patched, {built} built");
    assert!(patched > built * 2, "{patched} patched, {built} built");

    // ── an interrupt: a turn without a result, held open on a gate, ends
    // when the CLI answers the interrupt (it reads it once the gate opens)
    let gate = w.root.path().join("gate");
    let path = serde_json::to_string(&gate.display().to_string()).unwrap();
    let held = format!(
        r#"script:{{"steps":[{{"$text":"working"}},{{"$wait_file":{path}}}],"result":false}}"#
    );
    let before = chat.state().messages.len();
    w.input(&ws, &sid, &held);
    follow(&w, &chat, &src, &sid, &mut reader, |s| {
        s.pending && s.messages.len() >= before + 2
    });
    chat.act(|s, env| s.interrupt(env));
    world::open_gate(&gate);
    follow(&w, &chat, &src, &sid, &mut reader, |s| !s.pending);
    assert!(w.control_log().contains(r#""subtype":"interrupt""#));

    // ── a session switch: the other session reads as everything, and so
    // does the way back
    let seq = chat.act(|s, env| s.create_new_session(env));
    let fresh = wait_for("a fresh session", LIMIT, || {
        let snap = chat.snapshot();
        let id = snap.state.session_id.clone()?;
        (snap.applied >= seq && id != sid).then_some(id)
    });
    let mut seen = Seen::default();
    let found = reader.read(&src, &fresh, &mut seen, &mut |_| true);
    assert_eq!(found, Some(true));
    assert_eq!(seen.hints, [Changed::Everything]);
    let to = sid.clone();
    chat.act(move |s, env| s.switch_session(&to, env));
    wait_for("switched back", LIMIT, || {
        (chat.session_id().as_deref() == Some(sid.as_str())).then_some(())
    });
    let seen = follow(&w, &chat, &src, &sid, &mut reader, |s| {
        !s.catching_up && has(s, "msg_A5").is_some()
    });
    assert_eq!(seen.hints.first(), Some(&Changed::Everything));
    drop(page.ui);
    w.shutdown();
}
