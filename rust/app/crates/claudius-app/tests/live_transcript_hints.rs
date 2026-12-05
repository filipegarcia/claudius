//! The live transcript's change hints (U04d) over the engine in this
//! process (a temporary HOME and config dir, the fake CLI, never the real
//! `claude`): while a reply streams, the chat's consecutive snapshots share
//! every message but the streaming one, `LiveTranscripts` hints that
//! message alone, and the rows built from the hints are a fresh build's
//! after every read. A stream event that leaves the reply as it was (a
//! block stop carrying its payload) copies nothing, so its snapshot hints
//! nothing (U04p).
//!
//! One test: one world per process.

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::chat::LiveChat;
use claudius_app::data::ShellData;
use claudius_app::transcripts::LiveTranscripts;
use claudius_chat::TranscriptSource as _;
use claudius_chat::rows::{RowBuilder, ViewOptions, rows};
use claudius_chat::source::{Changed, Revision};
use claudius_client::DisplayMessage;
use futures::executor::block_on;
use serde_json::{Value, json};
use world::{wait_for, world};

const LIMIT: Duration = Duration::from_secs(30);
const DELTAS: usize = 16;

fn stream_event(event: Value) -> Value {
    json!({"type": "stream_event", "parent_tool_use_id": null, "event": event})
}

/// A turn that streams one text reply of [`DELTAS`] deltas, 40 ms apart
/// (each lands in its own snapshot: the chat publishes every 16 ms at
/// most), three block stops that carry the text so far (they change
/// nothing), then its final split and `message_stop`.
fn streamed_turn() -> String {
    let mut steps = vec![
        stream_event(
            json!({"type": "message_start", "message": {"id": "msg_stream", "type": "message",
            "role": "assistant", "model": "claude-opus-4-5", "content": [],
            "usage": {"input_tokens": 12, "output_tokens": 1}}}),
        ),
        stream_event(
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
        ),
    ];
    let mut full = String::new();
    for i in 0..DELTAS {
        let chunk = format!("word{i} ");
        full.push_str(&chunk);
        steps.push(stream_event(
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": chunk}}),
        ));
        steps.push(json!({"$delay_ms": 40}));
    }
    for _ in 0..3 {
        steps.push(stream_event(
            json!({"type": "content_block_stop", "index": 0,
                "content_block": {"type": "text", "text": full}}),
        ));
        steps.push(json!({"$delay_ms": 40}));
    }
    steps.push(stream_event(
        json!({"type": "content_block_stop", "index": 0}),
    ));
    steps.push(json!({"type": "assistant", "parent_tool_use_id": null,
        "message": {"id": "msg_stream", "type": "message", "role": "assistant", "model": "claude-opus-4-5",
            "content": [{"type": "text", "text": full}], "stop_reason": "end_turn",
            "usage": {"input_tokens": 12, "output_tokens": 30}}}));
    steps.push(stream_event(
        json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 30}}),
    ));
    steps.push(stream_event(json!({"type": "message_stop"})));
    format!("script:{}", json!({"steps": steps, "result": "streamed"}))
}

/// One read of the session through the source.
struct Read {
    rev: Revision,
    changed: Changed,
    messages: Vec<Arc<DisplayMessage>>,
}

/// Reads the session through `src` on every snapshot the chat publishes
/// until `done` holds, building rows from each read's hint and checking
/// them against a fresh build.
fn follow(
    w: &world::World,
    chat: &LiveChat,
    src: &LiveTranscripts,
    sid: &str,
    mut done: impl FnMut(&[Arc<DisplayMessage>], bool) -> bool,
) -> Vec<Read> {
    let opts = ViewOptions::default();
    let mut builder = RowBuilder::default();
    let mut t = None;
    let mut since = None;
    let mut reads = Vec::new();
    let mut changes = chat.changes();
    let t0 = Instant::now();
    loop {
        let mut finished = false;
        let found = src.read_since(sid, since, &mut |state, rev, changed| {
            since = Some(rev);
            match &mut t {
                None => t = Some(builder.build(state, &opts)),
                Some(t) => {
                    builder.update(t, state, &opts, changed);
                }
            }
            assert_eq!(
                t.as_ref(),
                Some(&rows(state, &opts)),
                "rows from the hint {changed:?} at {rev:?} differ from a fresh build"
            );
            finished = done(&state.messages, state.pending);
            // The same snapshot again (no change within the wait).
            if reads.last().is_some_and(|r: &Read| r.rev == rev) {
                assert_eq!(changed, &Changed::Nothing);
                return;
            }
            reads.push(Read {
                rev,
                changed: changed.clone(),
                messages: state.messages.clone(),
            });
        });
        assert!(found, "the chat left {sid}");
        if finished {
            return reads;
        }
        assert!(t0.elapsed() < LIMIT, "timed out following the chat");
        let _ = w.backend.handle().block_on(async {
            tokio::time::timeout(Duration::from_millis(500), changes.changed()).await
        });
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

    w.input(&ws, &sid, &streamed_turn());
    let reads = follow(&w, &chat, &src, &sid, |messages, pending| {
        index_of(messages, "msg_stream")
            .is_some_and(|k| messages[k].streaming == Some(false) && !pending)
    });

    // While the reply streamed, each snapshot after the one that added it
    // shares every other message with the one before, and the hint names
    // the reply alone.
    let mut hinted = 0;
    let mut unchanged = 0;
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
            Changed::Messages(ix) => {
                assert_eq!(ix, &[k], "the hint names the reply alone");
                hinted += 1;
            }
            // Something else the rows read moved too (the turn's start or
            // end); never a hint that misses the reply.
            Changed::Everything => {}
            // (U05w) The same, named: the copied messages and the fields.
            Changed::Parts(p) => assert_eq!((&p.messages, p.appended_from), (&copied, None)),
            Changed::Nothing => {
                assert!(copied.is_empty());
                if b.messages[k].streaming == Some(true) {
                    unchanged += 1;
                }
            }
        }
    }
    // The block stops' snapshots: the reply kept its `Arc` (U04p).
    assert!(
        unchanged >= 1,
        "no unchanged read while the reply streamed ({:?})",
        reads.iter().map(|r| &r.changed).collect::<Vec<_>>()
    );
    assert!(
        hinted >= 3,
        "{hinted} hinted reads of {} ({:?})",
        reads.len(),
        reads.iter().map(|r| &r.changed).collect::<Vec<_>>()
    );
    // The reply ended up whole.
    let last = reads.last().unwrap();
    let k = index_of(&last.messages, "msg_stream").unwrap();
    let text = last.messages[k].blocks[0].as_text().unwrap();
    assert!(text.starts_with("word0 word1 ") && text.ends_with(&format!("word{} ", DELTAS - 1)));
    drop(page.ui);
    w.shutdown();
}
