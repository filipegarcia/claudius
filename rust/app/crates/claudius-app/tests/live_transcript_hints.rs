//! The live transcript's change hints (U04d) over the engine in this
//! process (a temporary HOME and config dir, the fake CLI, never the real
//! `claude`): while a reply streams, the chat's consecutive snapshots share
//! every message but the streaming one, `LiveTranscripts` hints that
//! message alone, and the rows built from the hints are a fresh build's
//! after every read. A stream event that leaves the reply as it was (a
//! block stop carrying its payload) copies nothing, so its snapshot hints
//! nothing (U04p).
//!
//! The streamed turn's CLI holds after each step until a read has shown it
//! (U05y1b, as U05y1a did in `live_transcript_appends.rs`), so what its
//! hints say doesn't hang on how fast the reads are.
//!
//! One test: one world per process.

// The fake CLI and its process control are Unix only.
#![cfg(unix)]

#[path = "support/gated_steps.rs"]
mod gated_steps;
#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::transcripts::LiveTranscripts;
use claudius_chat::TranscriptSource as _;
use claudius_chat::rows::{RowBuilder, Transcript, ViewOptions, rows};
use claudius_chat::source::{Changed, Revision};
use claudius_client::DisplayMessage;
use claudius_client::state::ChatState;
use futures::executor::block_on;
use gated_steps::{Step, gate, gated_script, next_snapshot, step};
use serde_json::{Value, json};
use world::{wait_for, world};

const LIMIT: Duration = Duration::from_secs(30);
const DELTAS: usize = 16;
/// The block stops that carry the text so far.
const STOPS: usize = 3;

fn stream_event(event: Value) -> Value {
    json!({"type": "stream_event", "parent_tool_use_id": null, "event": event})
}

/// The streamed reply, once the state has it.
fn reply(s: &ChatState) -> Option<&DisplayMessage> {
    s.messages
        .iter()
        .find(|m| m.uuid == "msg_stream")
        .map(|m| &**m)
}

/// A turn that streams one text reply of [`DELTAS`] deltas, [`STOPS`]
/// block stops that carry the text so far (they change nothing), then its
/// final split and `message_stop`; `before`: the message count before its
/// prompt. The CLI holds after each step on a gate (`$wait_file`) that the
/// test opens once a read has shown the step, so every step is a snapshot
/// read of its own, however slow the reads (U05y1b: with 40 ms pauses
/// instead, a reader slower than them read a few steps at once, and could
/// miss every block stop's snapshot).
///
/// A block stop shows nothing, so the CLI marks each one: right after it,
/// a `message_start` in a subagent scope no tool opened, which only names
/// that scope's message (`ChatState::scope_message_id`, which neither the
/// hints nor the rows read). The read that shows the mark has the block
/// stop. Two steps write more than one line: the stream's start with its
/// first block (the start alone shows nothing), and its last block stop,
/// final message, `message_delta` and stop (edits of the reply only, read
/// together or apart).
fn streamed_turn(gates: &Path, before: usize) -> (String, Vec<Step>) {
    let mut steps = vec![
        step("the prompt", vec![], move |s| {
            s.pending && s.messages.len() > before
        }),
        step(
            "the stream's start",
            vec![
                stream_event(
                    json!({"type": "message_start", "message": {"id": "msg_stream", "type": "message",
                    "role": "assistant", "model": "claude-opus-4-5", "content": [],
                    "usage": {"input_tokens": 12, "output_tokens": 1}}}),
                ),
                stream_event(
                    json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
                ),
            ],
            |s| reply(s).is_some(),
        ),
    ];
    let mut full = String::new();
    for i in 0..DELTAS {
        let chunk = format!("word{i} ");
        full.push_str(&chunk);
        let text = full.clone();
        steps.push(step(
            &format!("delta {i}"),
            vec![stream_event(
                json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": chunk}}),
            )],
            move |s| reply(s).and_then(|m| m.blocks.first()?.as_text()) == Some(text.as_str()),
        ));
    }
    for j in 0..STOPS {
        let scope = format!("toolu_mark_{j}");
        let mark = json!({"type": "stream_event", "parent_tool_use_id": scope,
            "event": {"type": "message_start", "message": {"id": format!("msg_mark_{j}"),
                "type": "message", "role": "assistant", "model": "claude-opus-4-5", "content": [],
                "usage": {"input_tokens": 1, "output_tokens": 1}}}});
        steps.push(step(
            &format!("block stop {j}"),
            vec![
                stream_event(json!({"type": "content_block_stop", "index": 0,
                    "content_block": {"type": "text", "text": full}})),
                mark,
            ],
            move |s| s.scope_message_id.contains_key(&scope),
        ));
    }
    steps.push(step(
        "the stop",
        vec![
            stream_event(json!({"type": "content_block_stop", "index": 0})),
            json!({"type": "assistant", "parent_tool_use_id": null,
                "message": {"id": "msg_stream", "type": "message", "role": "assistant",
                    "model": "claude-opus-4-5", "content": [{"type": "text", "text": full}],
                    "stop_reason": "end_turn", "usage": {"input_tokens": 12, "output_tokens": 30}}}),
            stream_event(
                json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 30}}),
            ),
            stream_event(json!({"type": "message_stop"})),
        ],
        |s| reply(s).is_some_and(|m| m.streaming == Some(false)),
    ));
    // The turn's result (the CLI writes it after the last step).
    steps.push(step("the result", vec![], |s| {
        !s.pending && reply(s).is_some_and(|m| m.streaming == Some(false))
    }));
    let script = gated_script(gates, &steps, "streamed");
    (script, steps)
}

/// One read of the session through the source.
struct Read {
    rev: Revision,
    changed: Changed,
    messages: Vec<Arc<DisplayMessage>>,
}

/// Reads the session through the source, building rows from each read's
/// hint and checking them against a fresh build; one [`Read`] per
/// snapshot.
#[derive(Default)]
struct Reader {
    builder: RowBuilder,
    t: Option<Transcript>,
    since: Option<Revision>,
    reads: Vec<Read>,
}

impl Reader {
    /// One read of `sid` through `src`: `shown` on the state first (the
    /// snapshot and its hint are taken by then), then the rows. Whether
    /// `shown` held, and whether the read was of a snapshot not read
    /// before.
    fn read(
        &mut self,
        src: &LiveTranscripts,
        sid: &str,
        shown: &mut dyn FnMut(&ChatState) -> bool,
    ) -> (bool, bool) {
        let opts = ViewOptions::default();
        let (mut held, mut fresh) = (false, false);
        let found = src.read_since(sid, self.since, &mut |state, rev, changed| {
            held = shown(state);
            match &mut self.t {
                None => self.t = Some(self.builder.build(state, &opts)),
                Some(t) => {
                    self.builder.update(t, state, &opts, changed);
                }
            }
            assert_eq!(
                self.t.as_ref(),
                Some(&rows(state, &opts)),
                "rows from the hint {changed:?} at {rev:?} differ from a fresh build"
            );
            // The same snapshot again (no change within the wait).
            if self.since == Some(rev) {
                assert_eq!(changed, &Changed::Nothing);
                return;
            }
            self.since = Some(rev);
            fresh = true;
            self.reads.push(Read {
                rev,
                changed: changed.clone(),
                messages: state.messages.clone(),
            });
        });
        assert!(found, "the chat left {sid}");
        (held, fresh)
    }

    fn hints(&self) -> Vec<&Changed> {
        self.reads.iter().map(|r| &r.changed).collect()
    }
}

fn index_of(messages: &[Arc<DisplayMessage>], uuid: &str) -> Option<usize> {
    messages.iter().position(|m| m.uuid == uuid)
}

#[test]
fn a_streaming_reply_is_hinted_alone_and_its_rows_stay_a_fresh_build() {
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
    // Some history first: two echoed turns.
    for text in ["first prompt", "second prompt"] {
        let before = chat.state().messages.len();
        w.input(&ws, &sid, text);
        wait_for("the turn's end", LIMIT, || {
            let s = chat.state();
            (!s.pending && s.messages.len() >= before + 2).then_some(())
        });
    }
    let history = chat.state().messages.len();
    assert!(history >= 4, "{:?}", chat.state().messages);

    // The streamed turn, each step read on its own (U05y1b); the history
    // read first, so every read of the turn has a hint.
    let gates = w.root.path().join("streamed-turn");
    std::fs::create_dir(&gates).unwrap();
    let (script, steps) = streamed_turn(&gates, history);
    let mut changes = chat.changes();
    changes.borrow_and_update();
    let mut reader = Reader::default();
    reader.read(&src, &sid, &mut |_| true);
    w.input(&ws, &sid, &script);
    // Each step's read, as an index into `reader.reads`.
    let mut shown_at = Vec::new();
    for (k, step) in steps.iter().enumerate() {
        let t0 = Instant::now();
        loop {
            let (shown, fresh) = reader.read(&src, &sid, &mut |s| {
                // The read has its snapshot and hint: the next step can go
                // while the rows check this one.
                let shown = (step.shown)(s);
                if shown && k + 1 < steps.len() {
                    world::open_gate(&gate(&gates, k));
                }
                shown
            });
            if shown {
                assert!(
                    fresh,
                    "the read that showed {} is of a snapshot read before ({:?})",
                    step.what,
                    reader.hints()
                );
                break;
            }
            assert!(
                t0.elapsed() < LIMIT,
                "timed out following the chat to {} ({:?})",
                step.what,
                reader.hints()
            );
            next_snapshot(&w, &mut changes);
        }
        shown_at.push((step.what.as_str(), reader.reads.len() - 1));
    }
    eprintln!(
        "the streamed turn: {} reads, {} steps: {:?}",
        reader.reads.len(),
        steps.len(),
        reader.hints()
    );
    let reads = &reader.reads;
    let showing = |what: &str| {
        let (_, i) = shown_at
            .iter()
            .find(|(w, _)| *w == what)
            .unwrap_or_else(|| panic!("no read showed {what}"));
        &reads[*i]
    };

    // While the reply streamed, each snapshot after the one that added it
    // shares every other message with the one before, and a hint never
    // misses the reply.
    for pair in reads.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        assert!(b.rev.rev > a.rev.rev, "{:?} then {:?}", a.rev, b.rev);
        let (Some(k), Some(k2)) = (
            index_of(&a.messages, "msg_stream"),
            index_of(&b.messages, "msg_stream"),
        ) else {
            continue;
        };
        if a.messages.len() != b.messages.len() || k != k2 {
            // A message moved, or (U05w) one was appended after them all.
            let appended = matches!(&b.changed,
                Changed::Parts(p) if p.appended_from == Some(a.messages.len()));
            assert!(
                appended || b.changed == Changed::Everything,
                "{:?}",
                b.changed
            );
            continue;
        }
        let copied: Vec<usize> = (0..a.messages.len())
            .filter(|&i| !Arc::ptr_eq(&a.messages[i], &b.messages[i]))
            .collect();
        assert!(
            copied.iter().all(|&i| i == k),
            "a snapshot copied {copied:?}, not just the reply at {k}"
        );
        match &b.changed {
            Changed::Messages(ix) => assert_eq!(ix, &[k], "the hint names the reply alone"),
            // Something else the rows read moved too (the turn's start or
            // end); never a hint that misses the reply.
            Changed::Everything => {}
            // (U05w) The same, named: the copied messages and the fields.
            Changed::Parts(p) => assert_eq!((&p.messages, p.appended_from), (&copied, None)),
            Changed::Nothing => assert!(copied.is_empty()),
        }
    }
    // Each delta's read: the reply was all that changed since the read
    // before, and the hint names it alone.
    for i in 0..DELTAS {
        let r = showing(&format!("delta {i}"));
        let k = index_of(&r.messages, "msg_stream").expect("the reply");
        assert_eq!(
            r.changed,
            Changed::Messages(vec![k]),
            "delta {i} at {:?}: {:?}",
            r.rev,
            reader.hints()
        );
    }
    // Each block stop's read: the reply kept its `Arc` (U04p), so nothing
    // changed, while it streams.
    for j in 0..STOPS {
        let r = showing(&format!("block stop {j}"));
        let k = index_of(&r.messages, "msg_stream").expect("the reply");
        assert_eq!(
            (&r.changed, r.messages[k].streaming),
            (&Changed::Nothing, Some(true)),
            "block stop {j} at {:?}: {:?}",
            r.rev,
            reader.hints()
        );
    }
    // The reply ended up whole.
    let last = reads.last().unwrap();
    let k = index_of(&last.messages, "msg_stream").unwrap();
    let text = last.messages[k].blocks[0].as_text().unwrap();
    assert!(text.starts_with("word0 word1 ") && text.ends_with(&format!("word{} ", DELTAS - 1)));
    drop(page.ui);
    w.shutdown();
}
