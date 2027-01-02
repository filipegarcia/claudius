//! U05d: a source's change hint rebuilds only the rows it names. Built
//! both ways over every fixture log, event by event, the hinted rows are
//! the full build's; and which rows an append, a mid-transcript edit, a
//! rewind or a reset rebuilds.

use std::sync::Arc;

use claudius_chat::TranscriptSource as _;
use claudius_chat::fixture::{self, DEMO_START_MS, EventLine, FixtureTranscripts};
use claudius_chat::rows::{
    AssistantBlock, Row, RowBuilder, Toggle, Transcript, Updated, ViewOptions, rows,
};
use claudius_chat::script;
use claudius_chat::source::{Changed, Parts, Revision};
use claudius_chat::verbose::Verbose;
use claudius_client::link_cwd::CwdMarker;
use claudius_client::state::ChatState;
use claudius_client::types::{DisplayBlock, DisplayMessage, Role};

/// The state `lines` leave.
fn state_of(id: &str, lines: &[EventLine]) -> ChatState {
    fixture::replay(id, lines)
}

/// Indices of the rows of `after` that aren't `before`'s own (a message
/// row by pointer, any other by value).
fn remade(before: &Transcript, after: &Transcript) -> Vec<usize> {
    assert_eq!(before.rows.len(), after.rows.len());
    (0..after.rows.len())
        .filter(|&i| match (&before.rows[i], &after.rows[i]) {
            (Row::User(a), Row::User(b)) => !Arc::ptr_eq(a, b),
            (Row::Assistant(a), Row::Assistant(b)) => !Arc::ptr_eq(a, b),
            (a, b) => a != b,
        })
        .collect()
}

/// The row showing message `uuid`.
fn row_of(t: &Transcript, uuid: &str) -> usize {
    t.rows
        .iter()
        .position(|r| match r {
            Row::User(u) => u.uuid == uuid,
            Row::Assistant(a) => a.uuid == uuid,
            _ => false,
        })
        .unwrap_or_else(|| panic!("a row for {uuid}"))
}

/// The indices of the assistant messages with a text block.
fn texts(state: &ChatState) -> Vec<usize> {
    (0..state.messages.len())
        .filter(|&i| {
            let m = &state.messages[i];
            m.role == Role::Assistant && m.blocks.iter().any(|b| b.as_text().is_some())
        })
        .collect()
}

fn append_text(state: &mut ChatState, i: usize, more: &str) {
    for b in &mut Arc::make_mut(&mut state.messages[i]).blocks {
        if let DisplayBlock::Text { text } = b {
            text.push_str(more);
            return;
        }
    }
    panic!("message {i} has a text block");
}

/// A built transcript over a synthetic history (prompts, replies, cards).
fn built(opts: &ViewOptions) -> (ChatState, RowBuilder, Transcript) {
    let state = state_of("p", &script::synthetic("p", 90, DEMO_START_MS));
    let mut b = RowBuilder::default();
    let t = b.build(&state, opts);
    (state, b, t)
}

#[test]
fn a_delta_rebuilds_only_its_row() {
    let opts = ViewOptions::default();
    let (mut state, mut b, mut t) = built(&opts);
    let k = *texts(&state).last().expect("a reply");
    append_text(&mut state, k, " and one more word");
    let before = t.clone();
    let r = row_of(&t, &state.messages[k].uuid);
    assert_eq!(
        b.update(&mut t, &state, &opts, &Changed::Messages(vec![k])),
        Updated::Rows(vec![r])
    );
    assert_eq!(b.rebuilt(), 1);
    assert_eq!(remade(&before, &t), [r]);
    assert_eq!(t, rows(&state, &opts));
}

#[test]
fn a_mid_transcript_edit_rebuilds_only_that_row() {
    let opts = ViewOptions::default();
    let (mut state, mut b, mut t) = built(&opts);
    let replies = texts(&state);
    assert!(replies.len() > 2, "{replies:?}");
    let k = replies[0];
    append_text(&mut state, k, " (edited)");
    let r = row_of(&t, &state.messages[k].uuid);
    let before = t.clone();
    assert_eq!(
        b.update(&mut t, &state, &opts, &Changed::Messages(vec![k])),
        Updated::Rows(vec![r])
    );
    assert_eq!((b.rebuilt(), remade(&before, &t)), (1, vec![r]));
    assert_eq!(t, rows(&state, &opts));
    // The same edit unhinted: a full walk, which still remakes only it.
    let (_, mut b2, mut t2) = built(&opts);
    let before = t2.clone();
    assert!(matches!(
        b2.update(&mut t2, &state, &opts, &Changed::Everything),
        Updated::Built(old) if old == before
    ));
    assert_eq!((b2.rebuilt(), remade(&before, &t2)), (1, vec![r]));
    assert_eq!(t2, t);
}

#[test]
fn an_append_builds_only_the_new_row() {
    let opts = ViewOptions::default();
    let (mut state, mut b, mut t) = built(&opts);
    let k = *texts(&state).last().expect("a reply");
    let mut m = DisplayMessage::clone(&state.messages[k]);
    m.uuid = "appended".into();
    m.created_at = m.created_at.map(|t| t + 1000.0);
    state.messages.push(m.into());
    // A hint can't name a message that wasn't there: a build.
    let n = t.rows.len();
    assert!(matches!(
        b.update(&mut t, &state, &opts, &Changed::Messages(vec![k])),
        Updated::Built(_)
    ));
    assert_eq!(b.rebuilt(), 1);
    assert!(t.rows.len() > n);
    assert_eq!(t, rows(&state, &opts));
}

/// The message rows' folders (U21p11a), top to bottom.
fn folders(t: &Transcript) -> Vec<Option<String>> {
    t.rows
        .iter()
        .filter_map(|r| match r {
            Row::User(u) => Some(u.link_cwd.as_deref().map(str::to_owned)),
            Row::Assistant(a) => Some(a.link_cwd.as_deref().map(str::to_owned)),
            _ => None,
        })
        .collect()
}

/// U21p11a: Claude's `cd` moves the folder of the rows after its anchor
/// (`linkCwdByMessage`). Hinted (the source names no part for the markers:
/// the rows compare them themselves) or walked in full, exactly those rows
/// are made again, and the transcript is a fresh build's; a message that
/// arrives after it takes the folder, and the marker gone, they are made
/// again at the root.
#[test]
fn a_cd_marker_remakes_the_rows_after_its_anchor() {
    let opts = ViewOptions::default();
    let (state, mut b, mut t) = built(&opts);
    let k = texts(&state)[texts(&state).len() / 2];
    let anchor = state.messages[k].uuid.clone();
    let mut moved = state.clone();
    moved.cwd_markers.push(CwdMarker {
        after_uuid: Some(anchor.clone()),
        cwd: Some(serde_json::json!("/w/src")),
    });
    let r = row_of(&t, &anchor);
    let after: Vec<usize> = (r + 1..t.rows.len())
        .filter(|&i| matches!(t.rows[i], Row::User(_) | Row::Assistant(_)))
        .collect();
    assert!(!after.is_empty());
    let before = t.clone();
    assert_eq!(
        b.update(&mut t, &moved, &opts, &Changed::Nothing),
        Updated::Rows(after.clone())
    );
    assert_eq!(remade(&before, &t), after);
    assert_eq!(t, rows(&moved, &opts));
    let fs = folders(&t);
    let split = fs
        .iter()
        .position(Option::is_some)
        .expect("a row in the folder");
    assert!(fs[..split].iter().all(Option::is_none));
    assert!(fs[split..].iter().all(|f| f.as_deref() == Some("/w/src")));
    // Walked in full from the last build: the same rows, the same result.
    let (_, mut b2, mut t2) = built(&opts);
    let before2 = t2.clone();
    assert!(matches!(
        b2.update(&mut t2, &moved, &opts, &Changed::Everything),
        Updated::Built(_)
    ));
    assert_eq!(remade(&before2, &t2), after);
    assert_eq!(t2, t);
    // An appended reply takes the folder.
    let mut more = moved.clone();
    let mut m = DisplayMessage::clone(&more.messages[k]);
    m.uuid = "appended".into();
    let latest = more
        .messages
        .iter()
        .filter_map(|m| m.created_at)
        .fold(0.0, f64::max);
    m.created_at = Some(latest + 1000.0);
    more.messages.push(m.into());
    b.update(&mut t, &more, &opts, &hint(&moved, &more));
    assert_eq!(t, rows(&more, &opts));
    assert_eq!(folders(&t).last().unwrap().as_deref(), Some("/w/src"));
    // The marker gone: the rows after the anchor are at the root again.
    let mut back = more.clone();
    back.cwd_markers.clear();
    b.update(&mut t, &back, &opts, &hint(&more, &back));
    assert_eq!(t, rows(&back, &opts));
    assert!(folders(&t).iter().all(Option::is_none));
}

#[test]
fn a_delete_or_a_rewind_keeps_the_rows_left() {
    let opts = ViewOptions::default();
    let (state, mut b, mut t) = built(&opts);
    // A delete in the middle: one reply goes.
    let mut deleted = state.clone();
    deleted.messages.remove(texts(&state)[1]);
    assert!(matches!(
        b.update(&mut t, &deleted, &opts, &Changed::Everything),
        Updated::Built(_)
    ));
    assert_eq!(b.rebuilt(), 0);
    assert_eq!(t, rows(&deleted, &opts));
    // A rewind within the last turn: its prompt stays the latest.
    let last_prompt = deleted
        .messages
        .iter()
        .rposition(|m| m.role == Role::User)
        .unwrap();
    assert!(last_prompt + 1 < deleted.messages.len());
    let mut rewound = deleted.clone();
    rewound.messages.truncate(last_prompt + 1);
    b.update(&mut t, &rewound, &opts, &Changed::Everything);
    assert_eq!(b.rebuilt(), 0);
    assert_eq!(t, rows(&rewound, &opts));
    // A rewind past it: another prompt is the latest, and pins. Only the
    // prompts read which one is (U05y): that one rebuilds, the old pin is
    // gone.
    rewound.messages.truncate(last_prompt);
    let before = t.clone();
    b.update(&mut t, &rewound, &opts, &Changed::Everything);
    assert_eq!(b.rebuilt(), 1);
    assert_eq!(t, rows(&rewound, &opts));
    let pinned = row_of(&t, &t.last_user_uuid);
    let Row::User(now) = &t.rows[pinned] else {
        panic!("the pinned prompt's row");
    };
    assert!(now.pinned);
    let Row::User(was) = &before.rows[pinned] else {
        panic!("the same prompt's row before");
    };
    assert!(!was.pinned && !Arc::ptr_eq(was, now));
}

#[test]
fn a_reset_rebuilds_every_row() {
    let opts = ViewOptions::default();
    let (_, mut b, mut t) = built(&opts);
    let other = state_of("h", &script::hooks_turn("h", DEMO_START_MS));
    b.update(&mut t, &other, &opts, &Changed::Everything);
    let messages = t
        .rows
        .iter()
        .filter(|r| matches!(r, Row::User(_) | Row::Assistant(_)))
        .count();
    assert!(messages > 0);
    assert_eq!(b.rebuilt(), messages);
    assert_eq!(t, rows(&other, &opts));
}

#[test]
fn a_hint_the_rows_cannot_take_falls_back_to_a_build() {
    let opts = ViewOptions::default();
    let fresh = |state: &ChatState, opts: &ViewOptions| rows(state, opts);
    // (what changes, the hint): each is a full build, and right.
    type Case = (
        &'static str,
        fn(&mut ChatState, &mut ViewOptions) -> Changed,
    );
    let cases: [Case; 7] = [
        ("everything", |s, _| {
            let k = *texts(s).last().unwrap();
            append_text(s, k, "!");
            Changed::Everything
        }),
        ("a prompt", |s, _| {
            let k = s
                .messages
                .iter()
                .rposition(|m| m.role == Role::User)
                .unwrap();
            Arc::make_mut(&mut s.messages[k])
                .blocks
                .push(DisplayBlock::text(" also"));
            Changed::Messages(vec![k])
        }),
        ("a message that moved", |s, _| {
            let k = texts(s)[0];
            let at = s.messages[k].created_at.unwrap_or(0.0) + 9e9;
            Arc::make_mut(&mut s.messages[k]).created_at = Some(at);
            Changed::Messages(vec![k])
        }),
        ("another message in its place", |s, _| {
            let k = texts(s)[0];
            Arc::make_mut(&mut s.messages[k]).uuid = "another".into();
            Changed::Messages(vec![k])
        }),
        ("a reply that became a prompt", |s, _| {
            let k = texts(s)[0];
            Arc::make_mut(&mut s.messages[k]).role = Role::User;
            Changed::Messages(vec![k])
        }),
        ("new options", |s, o| {
            let k = *texts(s).last().unwrap();
            append_text(s, k, "!");
            o.fold_bytes += 1;
            Changed::Messages(vec![k])
        }),
        // A run's end at ultra-compact, and the pin (U05x).
        ("a prompt that became a reply", |s, _| {
            let k = s
                .messages
                .iter()
                .rposition(|m| m.role == Role::User)
                .unwrap();
            Arc::make_mut(&mut s.messages[k]).role = Role::Assistant;
            Changed::Messages(vec![k])
        }),
    ];
    for (name, change) in cases {
        let mut o = opts.clone();
        let (mut state, mut b, mut t) = built(&o);
        let hint = change(&mut state, &mut o);
        assert!(
            matches!(b.update(&mut t, &state, &o, &hint), Updated::Built(_)),
            "{name}"
        );
        assert_eq!(t, fresh(&state, &o), "{name}");
    }
    // A transcript the builder didn't make (an equal copy of another
    // build's) isn't patched.
    let (mut state, mut b, _) = built(&opts);
    let mut theirs = rows(&state, &opts);
    let k = *texts(&state).last().unwrap();
    append_text(&mut state, k, "!");
    assert!(matches!(
        b.update(&mut theirs, &state, &opts, &Changed::Messages(vec![k])),
        Updated::Built(_)
    ));
    assert_eq!(theirs, rows(&state, &opts));
    // Nor is the builder's own with rows added to it.
    let (mut state, mut b, mut t) = built(&opts);
    t.rows.push(Row::Beginning);
    let k = *texts(&state).last().unwrap();
    append_text(&mut state, k, "!");
    assert!(matches!(
        b.update(&mut t, &state, &opts, &Changed::Messages(vec![k])),
        Updated::Built(_)
    ));
    assert_eq!(t, rows(&state, &opts));
}

#[test]
fn deltas_one_after_another_each_rebuild_their_row() {
    let opts = ViewOptions::default();
    let (mut state, mut b, mut t) = built(&opts);
    let k = *texts(&state).last().unwrap();
    let r = row_of(&t, &state.messages[k].uuid);
    for word in [" one", " two", " three"] {
        append_text(&mut state, k, word);
        let hint = Changed::Messages(vec![k]);
        assert_eq!(
            b.update(&mut t, &state, &opts, &hint),
            Updated::Rows(vec![r])
        );
        assert_eq!(t, rows(&state, &opts));
    }
    // A full walk after them keeps the patched row.
    let before = t.clone();
    b.update(&mut t, &state, &opts, &Changed::Everything);
    assert_eq!((b.rebuilt(), remade(&before, &t)), (0, vec![]));
}

/// A reply with a card, patched by a delta, is kept by the next full
/// walk: the patch left what its card reads beside it.
#[test]
fn a_patched_reply_with_a_card_is_kept_by_the_next_walk() {
    let (_, log) = fixture::logs()
        .into_iter()
        .find(|(id, _)| id == "blocks")
        .unwrap();
    let last = log
        .iter()
        .rposition(|l| l.data.contains("text_delta") && !l.data.contains("toolu_B0"))
        .unwrap();
    let src = FixtureTranscripts::new();
    src.insert_streaming("b", &log[..last], vec![log[last].clone()]);
    let opts = ViewOptions::default();
    let mut b = RowBuilder::default();
    let mut t = rows(&ChatState::new("b"), &opts);
    let mut seen = None;
    let mut read = |b: &mut RowBuilder, t: &mut Transcript| {
        let mut out = None;
        src.read_since("b", seen, &mut |state, rev, changed| {
            out = Some(b.update(t, state, &opts, changed));
            seen = Some(rev);
        });
        out.unwrap()
    };
    read(&mut b, &mut t);
    let card = |t: &Transcript| {
        t.rows.iter().any(|r| {
            matches!(r, Row::Assistant(a) if a.blocks.iter().any(|b| matches!(b, AssistantBlock::Tool(_))))
        })
    };
    assert!(card(&t));
    src.advance("b");
    assert!(matches!(read(&mut b, &mut t), Updated::Rows(r) if r.len() == 1));
    let before = t.clone();
    src.read("b", &mut |state| {
        b.update(&mut t, state, &opts, &Changed::Everything);
    });
    assert_eq!((b.rebuilt(), remade(&before, &t)), (0, vec![]));
}

/// The patch builds a row from what the walk would read besides its
/// message: the stream reconnecting (a running card's dot) and the
/// question waiting (its card's live form).
#[test]
fn a_patched_row_reads_the_session_as_the_walk_does() {
    let opts = ViewOptions::default();
    let cards = script::tool_cards("c", DEMO_START_MS, fixture::CARDS_ROOT, true);
    let mut state = state_of("c", &cards);
    state.stream_status = "reconnecting";
    let running = |m: &claudius_client::types::DisplayMessage| {
        m.blocks
            .iter()
            .any(|b| matches!(b, DisplayBlock::ToolUse { result: None, .. }))
    };
    let k = state
        .messages
        .iter()
        .rposition(|m| running(m))
        .expect("a running card");
    Arc::make_mut(&mut state.messages[k])
        .blocks
        .push(DisplayBlock::ToolUse {
            id: "toolu_Q".into(),
            name: "AskUserQuestion".into(),
            input: serde_json::json!({"questions": [{"question": "Which one?", "header": "Pick",
            "options": [{"label": "A", "description": "a"}, {"label": "B", "description": "b"}],
            "multiSelect": false}]}),
            result: None,
            started_at: None,
        });
    state.pending_asks = vec![claudius_client::state::Prompt(
        serde_json::json!({"toolUseId": "toolu_Q", "requestId": "q1"}),
    )];
    let mut b = RowBuilder::default();
    let mut t = b.build(&state, &opts);
    Arc::make_mut(&mut state.messages[k])
        .blocks
        .push(DisplayBlock::text("And one more thing."));
    let r = row_of(&t, &state.messages[k].uuid);
    assert_eq!(
        b.update(&mut t, &state, &opts, &Changed::Messages(vec![k])),
        Updated::Rows(vec![r])
    );
    assert_eq!(t, rows(&state, &opts));
}

/// Rows follow the messages' times, not their order in the list: a hint
/// (an index into the list) finds its row through that order.
#[test]
fn a_delta_finds_its_row_when_the_order_differs() {
    let opts = ViewOptions::default();
    let mut state = state_of("p", &script::synthetic("p", 90, DEMO_START_MS));
    let replies = texts(&state);
    // A later reply stamped before everything: it sorts first.
    let k = replies[replies.len() / 2];
    Arc::make_mut(&mut state.messages[k]).created_at = Some(DEMO_START_MS - 1e6);
    let mut b = RowBuilder::default();
    let mut t = b.build(&state, &opts);
    let r = row_of(&t, &state.messages[k].uuid);
    assert!(r < row_of(&t, &state.messages[replies[0]].uuid));
    append_text(&mut state, k, " (moved)");
    assert_eq!(
        b.update(&mut t, &state, &opts, &Changed::Messages(vec![k])),
        Updated::Rows(vec![r])
    );
    assert_eq!(t, rows(&state, &opts));
}

#[test]
fn no_change_leaves_every_row() {
    let opts = ViewOptions::default();
    let (state, mut b, mut t) = built(&opts);
    let before = t.clone();
    let k = *texts(&state).last().unwrap();
    for hint in [Changed::Nothing, Changed::Messages(vec![k])] {
        assert_eq!(
            b.update(&mut t, &state, &opts, &hint),
            Updated::Rows(vec![])
        );
        assert_eq!(b.rebuilt(), 0);
        assert!(remade(&before, &t).is_empty());
    }
    // A hidden reply that changes but stays hidden has no row to replace.
    let compact = ViewOptions {
        verbose: Verbose::Compact,
        ..ViewOptions::default()
    };
    let mut state = state_of("b", &blocks_log());
    let thinking = state
        .messages
        .iter()
        .position(|m| {
            m.role == Role::Assistant && matches!(m.blocks[..], [DisplayBlock::Thinking { .. }])
        })
        .expect("a thinking-only reply");
    let mut b = RowBuilder::default();
    let mut t = b.build(&state, &compact);
    // A fresh build makes the shown rows, not the hidden reply's.
    let shown = t
        .rows
        .iter()
        .filter(|r| matches!(r, Row::User(_) | Row::Assistant(_)))
        .count();
    assert_eq!(b.rebuilt(), shown);
    assert!(
        !t.rows
            .iter()
            .any(|r| matches!(r, Row::Assistant(a) if a.uuid == state.messages[thinking].uuid))
    );
    if let DisplayBlock::Thinking { text, .. } =
        &mut Arc::make_mut(&mut state.messages[thinking]).blocks[0]
    {
        text.push_str(" more");
    }
    assert_eq!(
        b.update(&mut t, &state, &compact, &Changed::Messages(vec![thinking])),
        Updated::Rows(vec![])
    );
    assert_eq!(t, rows(&state, &compact));
}

/// The three-block stream up to its thinking block's last delta.
fn blocks_log() -> Vec<EventLine> {
    let (_, log) = fixture::logs()
        .into_iter()
        .find(|(id, _)| id == "blocks")
        .expect("the blocks log");
    let stop = log
        .iter()
        .position(|l| l.data.contains("content_block_stop"))
        .expect("a block stop");
    log[..stop].to_vec()
}

/// A session-wide input changed on a copy of the state or the options
/// (U05y), or `None` when the state has nothing to change it on.
type Input = (
    &'static str,
    fn(&mut ChatState, &mut ViewOptions) -> Option<()>,
);

/// Each session-wide input the rows read (U05y): the pin, the live
/// question, the badges, the stream dropping, and every option but the
/// toggles (which the harness opens itself).
fn inputs() -> Vec<Input> {
    fn prompt(s: &ChatState) -> Option<String> {
        let m = s.messages.iter().rev().find(|m| m.role == Role::User)?;
        Some(m.uuid.clone())
    }
    vec![
        ("the pin (rewound to the prompt before)", |s, _| {
            let last = s.messages.iter().rposition(|m| m.role == Role::User)?;
            s.messages
                .iter()
                .take(last)
                .any(|m| m.role == Role::User)
                .then_some(())?;
            s.messages.truncate(last);
            Some(())
        }),
        ("a goal badge", |s, _| {
            let u = prompt(s)?;
            if !s.goal_uuids.shift_remove(&u) {
                s.goal_uuids.insert(u);
            }
            Some(())
        }),
        ("a suggestion badge", |s, _| {
            let u = prompt(s)?;
            if !s.suggested_uuids.shift_remove(&u) {
                s.suggested_uuids.insert(u);
            }
            Some(())
        }),
        // U05y1: more ways a badge moves, each the source's badges part.
        ("a goal badge on the first prompt", |s, _| {
            let u = s
                .messages
                .iter()
                .find(|m| m.role == Role::User)?
                .uuid
                .clone();
            if !s.goal_uuids.shift_remove(&u) {
                s.goal_uuids.insert(u);
            }
            Some(())
        }),
        ("a goal over a suggestion", |s, _| {
            let u = prompt(s)?;
            s.goal_uuids.insert(u.clone());
            s.suggested_uuids.insert(u);
            Some(())
        }),
        ("every prompt a goal", |s, _| {
            let before = s.goal_uuids.len();
            s.goal_uuids.extend(
                s.messages
                    .iter()
                    .filter(|m| m.role == Role::User)
                    .map(|m| m.uuid.clone()),
            );
            (s.goal_uuids.len() > before).then_some(())
        }),
        ("a badge on a reply", |s, _| {
            let u = s
                .messages
                .iter()
                .rev()
                .find(|m| m.role == Role::Assistant)?;
            s.suggested_uuids.insert(u.uuid.clone());
            Some(())
        }),
        ("a badge for no message", |s, _| {
            s.goal_uuids.insert("no-such-message".into());
            Some(())
        }),
        ("the live question", |s, _| {
            if !s.pending_asks.is_empty() {
                s.pending_asks.clear();
                return Some(());
            }
            // An AskUserQuestion call the transcript holds, if any.
            let id = s
                .messages
                .iter()
                .flat_map(|m| &m.blocks)
                .find_map(|b| match b {
                    DisplayBlock::ToolUse { id, name, .. } if name == "AskUserQuestion" => {
                        Some(id.clone())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| "toolu_none".into());
            s.pending_asks.push(claudius_client::state::Prompt(
                serde_json::json!({"requestId": "q", "toolUseId": id}),
            ));
            Some(())
        }),
        // U21p11a: Claude's `cd`s, which move the folder the rows after
        // their anchor resolve their file links against (each row carries
        // its folder; the rows that read none are made again too).
        ("a cd marker mid-transcript", |s, _| {
            let mid = s.messages.get(s.messages.len() / 2)?.uuid.clone();
            s.cwd_markers.push(CwdMarker {
                after_uuid: Some(mid),
                cwd: Some(serde_json::json!(format!("{}/src", fixture::CARDS_ROOT))),
            });
            Some(())
        }),
        ("a cd marker from before the history", |s, _| {
            s.cwd_markers.push(CwdMarker {
                after_uuid: Some("older-history".into()),
                cwd: Some(serde_json::json!(format!("{}/docs", fixture::CARDS_ROOT))),
            });
            Some(())
        }),
        ("the stream dropping", |s, _| {
            s.stream_status = if s.stream_status == "reconnecting" {
                "live"
            } else {
                "reconnecting"
            };
            Some(())
        }),
        ("verbose", |_, o| {
            o.verbose = o.verbose.next();
            Some(())
        }),
        ("catching_up", |_, o| {
            o.catching_up = !o.catching_up;
            Some(())
        }),
        ("fold_bytes", |_, o| {
            o.fold_bytes = 64;
            Some(())
        }),
        ("rate_limit_warning_pct", |_, o| {
            o.rate_limit_warning_pct = 95.0;
            Some(())
        }),
        ("file_link", |_, o| {
            o.file_link = match o.file_link {
                Some(_) => None,
                None => Some(link()),
            };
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
        ("levers", |_, o| {
            o.levers.model = Some("opus".into());
            Some(())
        }),
        ("auto_continue", |_, o| {
            o.auto_continue = !o.auto_continue;
            Some(())
        }),
        ("find_query", |_, o| {
            o.find_query = match o.find_query {
                Some(_) => None,
                None => Some(("e".into(), false)),
            };
            Some(())
        }),
    ]
}

/// The cards logs' workspace (their paths link, and their finished calls
/// on a file preview).
fn link() -> claudius_chat::cards::FileLink {
    claudius_chat::cards::FileLink {
        workspace_id: "w".into(),
        cwd: fixture::CARDS_ROOT.into(),
    }
}

/// The updates an input's changes (`[0]`) and undos (`[1]`) made over a
/// list (not a placeholder, which a patch never takes).
#[derive(Default)]
struct Injected {
    patched: [usize; 2],
    built: [usize; 2],
}

/// Each input changed at this point of a log and changed back, rows from
/// the source's hint checked against a fresh build both ways (U05y).
fn inject(
    b: &mut RowBuilder,
    t: &mut Transcript,
    state: &ChatState,
    opts: &ViewOptions,
    tally: &mut std::collections::BTreeMap<&'static str, Injected>,
    at: &str,
) {
    for (name, change) in inputs() {
        let (mut s, mut o) = (state.clone(), opts.clone());
        if change(&mut s, &mut o).is_none() {
            continue;
        }
        let e = tally.entry(name).or_default();
        for (k, (from, to, o)) in [(state, &s, &o), (&s, state, opts)].into_iter().enumerate() {
            let list = t.placeholder == claudius_chat::rows::Placeholder::List;
            let u = b.update(t, to, o, &hint(from, to));
            if list {
                match u {
                    Updated::Built(_) => e.built[k] += 1,
                    _ => e.patched[k] += 1,
                }
            }
            assert_eq!(*t, rows(to, o), "{name} at {at}");
            // A badge patch remakes at most the prompts whose badge moved
            // (U05y1): none for a reply's or a missing message's.
            let prompts = |s: &ChatState| {
                s.messages
                    .iter()
                    .filter(|m| m.role == Role::User)
                    .map(|m| &m.uuid)
                    .filter(|u| {
                        state.goal_uuids.contains(*u) != s.goal_uuids.contains(*u)
                            || state.suggested_uuids.contains(*u) != s.suggested_uuids.contains(*u)
                    })
                    .count()
            };
            let badge = name.contains("badge") || name.contains("goal");
            if list && badge && !matches!(u, Updated::Built(_)) {
                assert!(
                    b.rebuilt() <= prompts(&s),
                    "{name} at {at}: {}",
                    b.rebuilt()
                );
            }
        }
    }
}

/// Every log streamed event by event through the source, at every level
/// and with every fold open or none: the rows the hint patches are the
/// rows a fresh build makes, after every event; and at every 9th event
/// and the last, after each session-wide input changes and changes back
/// (U05y).
#[test]
fn hinted_rows_are_a_fresh_builds_over_every_log() {
    let (mut patched, mut spliced, mut built) = (0usize, 0usize, 0usize);
    let mut tally = std::collections::BTreeMap::new();
    // The builds past the first message, at every level (U05x: ultra-compact
    // patches too), but for the list crossing "Beginning of conversation"'s
    // 20 messages.
    let mut built_listed = Vec::new();
    for (id, log) in fixture::logs() {
        for level in Verbose::ALL {
            for open in [false, true] {
                let src = FixtureTranscripts::new();
                src.insert_streaming(&id, &[], log.clone());
                let mut opts = ViewOptions {
                    verbose: level,
                    file_link: Some(link()),
                    ..ViewOptions::default()
                };
                let mut b = RowBuilder::default();
                let mut t = Transcript {
                    placeholder: claudius_chat::rows::Placeholder::Splash,
                    rows: Vec::new(),
                    last_user_uuid: String::new(),
                    replaying: false,
                };
                let mut seen: Option<Revision> = None;
                let mut step = 0;
                let mut len = 0;
                loop {
                    assert!(src.read_since(&id, seen, &mut |state, rev, changed| {
                        if open {
                            // Every fold the transcript has, open (the
                            // view opens a streaming reply's).
                            for m in &state.messages {
                                for i in 0..m.blocks.len() {
                                    opts.toggled.insert(Toggle::Fold(m.uuid.clone(), i).key());
                                }
                            }
                        }
                        match b.update(&mut t, state, &opts, changed) {
                            Updated::Rows(_) => patched += 1,
                            Updated::Spliced { .. } => spliced += 1,
                            Updated::Built(_) => {
                                built += 1;
                                let n = state.messages.len();
                                let crossed = (len <= 20) != (n <= 20);
                                if n > 1 && !crossed {
                                    built_listed.push(format!("{id}/{level:?}/{step}"));
                                }
                            }
                        }
                        len = state.messages.len();
                        let at =
                            format!("{id} at {level:?}, folds open {open}, after event {step}");
                        assert_eq!(t, rows(state, &opts), "{at}");
                        if step % 9 == 0 {
                            inject(&mut b, &mut t, state, &opts, &mut tally, &at);
                        }
                        seen = Some(rev);
                    }));
                    if !src.advance(&id) {
                        break;
                    }
                    step += 1;
                }
                // And at the log's end.
                let at = format!("{id} at {level:?}, folds open {open}, at the end");
                src.read(&id, &mut |state| {
                    inject(&mut b, &mut t, state, &opts, &mut tally, &at);
                });
            }
        }
    }
    // The hint did the work: the deltas patched.
    println!(
        "{patched} patched, {spliced} spliced, {built} built ({} past the first message \
         and not crossing 20 messages: {built_listed:?})",
        built_listed.len()
    );
    assert!(patched > 1200, "{patched} patched, {built} built");
    assert!(built_listed.is_empty(), "{built_listed:?}");
    // Each input, changed and changed back: a new level or fold size and
    // what the source says is everything (a rewind) build; the rest patch
    // (U05y1: the badges too).
    for (name, e) in &tally {
        println!(
            "  {name}: changed {} patched / {} built, back {} patched / {} built",
            e.patched[0], e.built[0], e.patched[1], e.built[1]
        );
        let n = e.patched[0] + e.built[0];
        assert!(n > 100, "{name}: injected {n} times");
        match *name {
            // Every row reads these.
            "verbose" | "fold_bytes" => assert_eq!(e.patched, [0, 0], "{name}"),
            // A shorter list is everything to the source; the way back is
            // an append.
            "the pin (rewound to the prompt before)" => assert_eq!(e.patched[0], 0, "{name}"),
            _ => assert_eq!(e.built, [0, 0], "{name}"),
        }
    }
}

/// A reader that skips events folds their changes; one that falls behind
/// the log, or reads across a restart, builds.
#[test]
fn a_reader_that_skips_events_still_matches() {
    let (_, log) = fixture::logs()
        .into_iter()
        .find(|(id, _)| id == fixture::ids::DEMO)
        .unwrap();
    let src = FixtureTranscripts::new();
    src.insert_streaming("d", &[], log);
    let opts = ViewOptions::default();
    let mut b = RowBuilder::default();
    let mut t = rows(&ChatState::new("d"), &opts);
    let mut seen = None;
    let mut every = 1;
    let mut restarted = false;
    loop {
        src.read_since("d", seen, &mut |state, rev, changed| {
            b.update(&mut t, state, &opts, changed);
            assert_eq!(t, rows(state, &opts));
            seen = Some(rev);
        });
        let mut moved = false;
        for _ in 0..every {
            moved |= src.advance("d");
        }
        every = every % 7 + 1;
        if !moved {
            if restarted {
                break;
            }
            src.restart("d");
            restarted = true;
        }
    }
}

/// Through the view: after every event of the streaming logs, the
/// transcript it shows (patched in place, its list remeasured row by row)
/// is a fresh build's under its options, and its list has a row for each.
#[cfg(target_os = "macos")]
#[test]
fn the_view_shows_a_fresh_build_after_every_event() {
    use claudius_chat::TranscriptView;
    use claudius_gpui_theme::ThemeName;
    use gpui::{TestAppContext, TestDispatcher, px, size};

    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(gpui_apple::AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    let mut cx = cx;
    // The logs with deltas.
    let streaming = [
        fixture::ids::DEMO,
        fixture::ids::STREAMED,
        fixture::ids::CARDS_RUNNING,
        "blocks",
    ];
    for (id, log) in fixture::logs()
        .into_iter()
        .filter(|(id, _)| streaming.contains(&id.as_str()))
    {
        let src = Arc::new(FixtureTranscripts::new());
        src.insert_streaming(&id, &[], log);
        let source: Arc<dyn claudius_chat::TranscriptSource> = src.clone();
        let session = id.clone();
        let (view, vcx) =
            cx.add_window_view(|_, cx| TranscriptView::new(source, &session, ThemeName::Dark, cx));
        vcx.simulate_resize(size(px(900.), px(700.)));
        let mut step = 0;
        loop {
            vcx.run_until_parked();
            vcx.update(|window, cx| {
                window.refresh();
                let _ = window.draw(cx);
            });
            view.update(vcx, |v, _| {
                src.read(&id, &mut |state| {
                    assert_eq!(
                        *v.transcript(),
                        rows(state, v.options()),
                        "{id} after event {step}"
                    );
                });
                assert_eq!(
                    v.list_state().item_count(),
                    v.transcript().rows.len(),
                    "{id} after event {step}"
                );
            });
            if !src.advance(&id) {
                break;
            }
            step += 1;
        }
        assert!(step > 10, "{id}: {step} events");
    }
}

#[cfg(target_os = "macos")]
fn test_app() -> gpui::TestAppContext {
    let cx = gpui::TestAppContext::build_with_text_system(
        gpui::TestDispatcher::new(0),
        None,
        Arc::new(gpui_apple::AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(claudius_gpui_theme::ThemeName::Dark, cx);
    });
    cx
}

/// Streaming redraws the view by itself (no window refresh from outside):
/// each delta's patch asks for a frame, so the reply's markdown grows.
#[cfg(target_os = "macos")]
#[test]
fn a_patched_reply_redraws_without_a_nudge() {
    use claudius_chat::TranscriptView;
    use gpui::{px, size};

    let mut cx = test_app();
    let (history, stream) = script::demo("d", DEMO_START_MS, 60.0);
    let src = Arc::new(FixtureTranscripts::new());
    src.insert_streaming("d", &history, stream);
    let source: Arc<dyn claudius_chat::TranscriptSource> = src.clone();
    let (view, vcx) = cx.add_window_view(|_, cx| {
        TranscriptView::new(source, "d", claudius_gpui_theme::ThemeName::Dark, cx)
    });
    vcx.simulate_resize(size(px(900.), px(700.)));
    vcx.run_until_parked();
    let appended =
        |vcx: &mut gpui::VisualTestContext| view.update(vcx, |v, _| v.markdown_stats().appended);
    let start = appended(vcx);
    let mut deltas = 0;
    while src.advance("d") {
        vcx.run_until_parked();
        deltas += 1;
    }
    // Each delta's text reached the bubble's markdown as it was drawn.
    assert!(
        appended(vcx) > start + deltas / 2,
        "{} of {deltas}",
        appended(vcx) - start
    );
}

/// A source whose hints come from the test: the state, its revision, and
/// what the test says changed.
#[cfg(target_os = "macos")]
struct Hinted {
    state: std::sync::Mutex<(ChatState, u64, Changed)>,
    subscribers: std::sync::Mutex<
        Vec<futures::channel::mpsc::UnboundedSender<claudius_chat::TranscriptChange>>,
    >,
}

#[cfg(target_os = "macos")]
impl Hinted {
    fn change(&self, f: impl FnOnce(&mut ChatState) -> Changed) {
        {
            let mut g = self.state.lock().unwrap();
            g.2 = f(&mut g.0);
            g.1 += 1;
        }
        for tx in self.subscribers.lock().unwrap().iter() {
            let _ = tx.unbounded_send(claudius_chat::TranscriptChange {
                session_id: "h".into(),
            });
        }
    }
}

#[cfg(target_os = "macos")]
impl claudius_chat::TranscriptSource for Hinted {
    fn read(&self, id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        self.read_since(id, None, &mut |s, _, _| f(s))
    }

    fn read_since(
        &self,
        _: &str,
        since: Option<Revision>,
        f: &mut dyn FnMut(&ChatState, Revision, &Changed),
    ) -> bool {
        let g = self.state.lock().unwrap();
        let rev = Revision { epoch: 7, rev: g.1 };
        let changed = match since {
            Some(s) if s == rev => Changed::Nothing,
            Some(s) if s.rev + 1 == rev.rev => g.2.clone(),
            _ => Changed::Everything,
        };
        f(&g.0, rev, &changed);
        true
    }

    fn subscribe(
        &self,
    ) -> futures::channel::mpsc::UnboundedReceiver<claudius_chat::TranscriptChange> {
        let (tx, rx) = futures::channel::mpsc::unbounded();
        self.subscribers.lock().unwrap().push(tx);
        rx
    }
}

/// A hint that names a streaming reply which gained blocks (a source that
/// hints more than deltas, as U04d's may): the view still opens the new
/// blocks' folds and the running Workflow's card, as a full change would.
/// And a hinted card whose timer starts starts the ticker.
#[cfg(target_os = "macos")]
#[test]
fn a_hinted_reply_opens_its_new_blocks_and_starts_its_timer() {
    use claudius_chat::TranscriptView;
    use gpui::{px, size};

    let mut cx = test_app();
    // The three-block stream, mid-thinking: a streaming reply.
    let state = state_of("h", &blocks_log());
    let k = state.messages.len() - 1;
    assert_eq!(state.messages[k].streaming, Some(true));
    let uuid = state.messages[k].uuid.clone();
    let src = Arc::new(Hinted {
        state: std::sync::Mutex::new((state, 1, Changed::Everything)),
        subscribers: Default::default(),
    });
    let source: Arc<dyn claudius_chat::TranscriptSource> = src.clone();
    let (view, vcx) = cx.add_window_view(|_, cx| {
        let mut v = TranscriptView::new(source, "h", claudius_gpui_theme::ThemeName::Dark, cx);
        v.set_now(DEMO_START_MS + 3_600_000.0, cx);
        v
    });
    vcx.simulate_resize(size(px(900.), px(700.)));
    vcx.run_until_parked();
    // The first read (everything) opened the streaming reply's blocks.
    let opened = view.update(vcx, |v, _| {
        v.options()
            .toggled
            .contains(&Toggle::Fold(uuid.clone(), 0).key())
    });
    assert!(
        opened,
        "the streaming reply's blocks open on the first read"
    );
    src.change(|s| {
        let m = Arc::make_mut(&mut s.messages[k]);
        m.blocks.push(DisplayBlock::text("word ".repeat(1200)));
        m.blocks.push(DisplayBlock::ToolUse {
            id: "toolu_WF".into(),
            name: "Workflow".into(),
            input: serde_json::json!({"script": "steps"}),
            result: None,
            started_at: None,
        });
        m.blocks.push(DisplayBlock::ToolUse {
            id: "toolu_SH".into(),
            name: "Bash".into(),
            input: serde_json::json!({"command": "sleep 5"}),
            result: None,
            started_at: None,
        });
        Changed::Messages(vec![k])
    });
    vcx.run_until_parked();
    let (fold, live) = view.update(vcx, |v, _| {
        let o = v.options();
        (
            o.toggled.contains(&Toggle::Fold(uuid.clone(), 1).key()),
            o.opened_live.contains(&Toggle::Tool(uuid.clone(), 2).key()),
        )
    });
    assert!(fold, "the new text block streams open");
    assert!(live, "the running Workflow's card opens");
    // The Bash card starts running: only its row is hinted, and the clock
    // ticks for it.
    let ticks = view.update(vcx, |v, _| v.ticks());
    vcx.executor()
        .advance_clock(std::time::Duration::from_secs(3));
    vcx.run_until_parked();
    assert_eq!(
        view.update(vcx, |v, _| v.ticks()),
        ticks,
        "nothing ticks yet"
    );
    src.change(|s| {
        if let DisplayBlock::ToolUse { started_at, .. } =
            &mut Arc::make_mut(&mut s.messages[k]).blocks[3]
        {
            *started_at = Some(DEMO_START_MS + 3_590_000.0);
        }
        Changed::Messages(vec![k])
    });
    vcx.run_until_parked();
    vcx.executor()
        .advance_clock(std::time::Duration::from_secs(3));
    vcx.run_until_parked();
    assert!(
        view.update(vcx, |v, _| v.ticks()) > ticks,
        "the timer ticks"
    );
}

/// A finished reply too long to show whole is folded; a hint that patches
/// its row (its card's timer starting) feeds the folded state the cut it
/// shows, so the frame has nothing to bring in (U05s). "Show more" then
/// opens a state of its own on the whole text, and the folded one stays
/// for "Show less".
#[cfg(target_os = "macos")]
#[test]
fn a_folded_block_in_a_patched_row_is_fed_what_it_shows() {
    use claudius_chat::TranscriptView;
    use claudius_chat::rows::Fold;
    use gpui::{VisualTestContext, px, size};

    let long = "word ".repeat(1200);
    let mut s = script::Script::new("h", DEMO_START_MS);
    s.user("Run it.");
    // One message, so the text and the card share a row.
    s.event(
        serde_json::json!({"type": "sdk", "at": DEMO_START_MS + 5000.0, "message": {
        "type": "assistant", "session_id": "h", "parent_tool_use_id": null, "uuid": "a-long",
        "message": {"id": "msg_long", "type": "message", "role": "assistant",
            "model": "claude-opus-4-5", "stop_reason": null,
            "content": [
                {"type": "text", "text": long},
                {"type": "tool_use", "id": "toolu_L", "name": "Bash", "input": {"command": "ls"}},
            ],
            "usage": {"input_tokens": 10, "output_tokens": 5,
                "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0}}}}),
    );
    s.result();
    let state = state_of("h", &s.lines());
    let k = state.messages.len() - 1;
    assert_eq!(state.messages[k].role, Role::Assistant);
    let uuid = state.messages[k].uuid.clone();
    let src = Arc::new(Hinted {
        state: std::sync::Mutex::new((state, 1, Changed::Everything)),
        subscribers: Default::default(),
    });
    let source: Arc<dyn claudius_chat::TranscriptSource> = src.clone();
    let mut cx = test_app();
    let (view, vcx) = cx.add_window_view(|_, cx| {
        TranscriptView::new(source, "h", claudius_gpui_theme::ThemeName::Dark, cx)
    });
    vcx.simulate_resize(size(px(900.), px(2000.)));
    vcx.run_until_parked();
    let brought = |v: &TranscriptView| {
        let s = v.markdown_stats();
        (s.created, s.appended, s.replaced)
    };
    let (shown, before) = view.update(vcx, |v, _| {
        let Some(Row::Assistant(m)) = v.transcript().rows.get(row_of(v.transcript(), &uuid)) else {
            panic!("the reply's row");
        };
        let Some(AssistantBlock::Text {
            fold: Fold::Folded { shown, .. },
            ..
        }) = m.blocks.first()
        else {
            panic!("a folded text block first");
        };
        (shown.clone(), brought(v))
    });
    let source = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        let state = view.update(vcx, |v, _| v.markdown_state(&uuid, 0).expect("a state"));
        vcx.update(|_, cx| state.read(cx).rendered_text().source().to_owned())
    };
    assert_eq!(source(vcx), *shown);
    // The card's timer starts: a hint for the reply only.
    src.change(|s| {
        if let DisplayBlock::ToolUse { started_at, .. } =
            &mut Arc::make_mut(&mut s.messages[k]).blocks[1]
        {
            *started_at = Some(DEMO_START_MS + 6000.0);
        }
        Changed::Messages(vec![k])
    });
    view.update(vcx, |v, cx| {
        let old = v.transcript().clone();
        v.refresh(cx);
        // Patched in place: only the reply's row is a new one.
        assert_eq!(
            remade(&old, v.transcript()),
            vec![row_of(v.transcript(), &uuid)]
        );
        assert_eq!(brought(v), before);
    });
    vcx.run_until_parked();
    view.update(vcx, |v, _| assert_eq!(brought(v), before));
    assert_eq!(source(vcx), *shown);
    view.update(vcx, |v, cx| {
        v.toggle(Toggle::Fold(uuid.clone(), 0).key(), cx)
    });
    vcx.run_until_parked();
    let after = view.update(vcx, |v, _| brought(v));
    assert_eq!(after, (before.0 + 1, before.1, before.2));
    assert_eq!(source(vcx), long);
}

// ---------------------------------------------------------------- U05w

/// What the source says changed from `prev` to `next`.
fn hint(prev: &ChatState, next: &ChatState) -> Changed {
    claudius_chat::source::changed_between(prev, next)
}

/// `state`'s message `k` under a new uuid, `ms` after the last message.
fn later_copy(state: &ChatState, k: usize, uuid: &str, ms: f64) -> Arc<DisplayMessage> {
    let latest = state
        .messages
        .iter()
        .filter_map(|m| m.created_at)
        .fold(f64::NEG_INFINITY, f64::max);
    let mut m = DisplayMessage::clone(&state.messages[k]);
    m.uuid = uuid.into();
    m.created_at = Some(latest + ms);
    Arc::new(m)
}

/// `update` with the source's hint, checked against a fresh build.
fn step(b: &mut RowBuilder, t: &mut Transcript, prev: &ChatState, next: &ChatState) -> Updated {
    step_with(b, t, prev, next, &ViewOptions::default())
}

fn step_with(
    b: &mut RowBuilder,
    t: &mut Transcript,
    prev: &ChatState,
    next: &ChatState,
    opts: &ViewOptions,
) -> Updated {
    let out = b.update(t, next, opts, &hint(prev, next));
    assert_eq!(*t, rows(next, opts));
    out
}

fn splices(u: &Updated) -> Vec<(usize, usize, usize)> {
    match u {
        Updated::Spliced { splices, .. } => splices
            .iter()
            .map(|s| (s.at, s.removed, s.inserted))
            .collect(),
        other => panic!("not spliced: {other:?}"),
    }
}

/// A built transcript over the synthetic history with a turn running.
fn running() -> (ChatState, RowBuilder, Transcript) {
    let (mut state, mut b, _) = built(&ViewOptions::default());
    state.pending = true;
    let t = b.build(&state, &ViewOptions::default());
    assert!(matches!(t.rows.last(), Some(Row::Working { .. })));
    (state, b, t)
}

#[test]
fn an_appended_reply_is_spliced_in_before_the_working_row() {
    let (prev, mut b, mut t) = running();
    let mut next = prev.clone();
    let k = *texts(&prev).last().unwrap();
    next.messages.push(later_copy(&prev, k, "a-new", 1000.0));
    let n = t.rows.len();
    let before = t.clone();
    let u = step(&mut b, &mut t, &prev, &next);
    // One row, before the working row; nothing else remade.
    assert_eq!(splices(&u), [(n - 1, 0, 1)]);
    assert_eq!(b.rebuilt(), 1);
    assert_eq!(row_of(&t, "a-new"), n - 1);
    assert!(matches!(t.rows.last(), Some(Row::Working { .. })));
    let kept = (0..n - 1).all(|i| before.rows[i].same(&t.rows[i]));
    assert!(kept, "the rows before it are the build's own");
    // The next full walk keeps every row the patch left.
    let after = t.clone();
    b.update(&mut t, &next, &ViewOptions::default(), &Changed::Everything);
    assert_eq!((b.rebuilt(), remade(&after, &t)), (0, vec![]));
}

#[test]
fn an_appended_prompt_takes_the_pin_and_rebuilds_the_old_pinned_row() {
    let (prev, mut b, mut t) = built(&ViewOptions::default());
    let pinned = |t: &Transcript| -> Vec<String> {
        t.rows
            .iter()
            .filter_map(|r| match r {
                Row::User(u) if u.pinned => Some(u.uuid.clone()),
                _ => None,
            })
            .collect()
    };
    let old = pinned(&t);
    assert_eq!(old.len(), 1);
    let k = prev
        .messages
        .iter()
        .rposition(|m| m.role == Role::User)
        .unwrap();
    let mut next = prev.clone();
    next.messages.push(later_copy(&prev, k, "u-new", 1000.0));
    let before = t.clone();
    let u = step(&mut b, &mut t, &prev, &next);
    let n = before.rows.len();
    assert_eq!(splices(&u), [(n, 0, 1)]);
    assert_eq!(pinned(&t), ["u-new"]);
    assert_eq!(t.last_user_uuid, "u-new");
    // The prompt that had the pin, rebuilt in place, and the new one.
    let was = row_of(&t, &old[0]);
    assert_eq!(
        remade(
            &before,
            &Transcript {
                rows: t.rows[..n].to_vec(),
                ..t.clone()
            }
        ),
        [was]
    );
    assert!(matches!(u, Updated::Spliced { ref rows, .. } if rows == &[was]));
    assert_eq!(b.rebuilt(), 2);
    let after = t.clone();
    b.update(&mut t, &next, &ViewOptions::default(), &Changed::Everything);
    assert_eq!((b.rebuilt(), remade(&after, &t)), (0, vec![]));
}

#[test]
fn an_append_that_sorts_before_the_end_is_a_build() {
    let (prev, mut b, mut t) = built(&ViewOptions::default());
    let mut next = prev.clone();
    let k = texts(&prev)[0];
    let mut m = DisplayMessage::clone(&prev.messages[k]);
    m.uuid = "early".into();
    m.created_at = prev.messages[k].created_at.map(|t| t + 1.0);
    next.messages.push(m.into());
    assert!(matches!(
        step(&mut b, &mut t, &prev, &next),
        Updated::Built(_)
    ));
    // At the latest time (a tie sorts by index): spliced at the end.
    let mut tie = next.clone();
    let latest = next
        .messages
        .iter()
        .filter_map(|m| m.created_at)
        .fold(0.0, f64::max);
    let mut m = DisplayMessage::clone(&next.messages[k]);
    m.uuid = "tie".into();
    m.created_at = Some(latest);
    tie.messages.push(m.into());
    assert!(matches!(
        step(&mut b, &mut t, &next, &tie),
        Updated::Spliced { .. }
    ));
    // Without a time, it sorts by the last one before it: the end too.
    let mut untimed = tie.clone();
    let mut m = DisplayMessage::clone(&tie.messages[k]);
    m.uuid = "untimed".into();
    m.created_at = None;
    untimed.messages.push(m.into());
    assert!(matches!(
        step(&mut b, &mut t, &tie, &untimed),
        Updated::Spliced { .. }
    ));
}

#[test]
fn an_append_past_twenty_messages_is_a_build() {
    let opts = ViewOptions::default();
    let full = state_of("p", &script::synthetic("p", 90, DEMO_START_MS));
    let mut prev = full.clone();
    prev.messages.truncate(20);
    let mut b = RowBuilder::default();
    let mut t = b.build(&prev, &opts);
    assert!(!t.rows.iter().any(|r| matches!(r, Row::Beginning)));
    let mut next = prev.clone();
    next.messages.push(full.messages[20].clone());
    assert!(matches!(
        step(&mut b, &mut t, &prev, &next),
        Updated::Built(_)
    ));
    assert!(matches!(t.rows.first(), Some(Row::Beginning)));
    // Past it, an append is spliced again.
    let mut more = next.clone();
    more.messages.push(full.messages[21].clone());
    assert!(matches!(
        step(&mut b, &mut t, &next, &more),
        Updated::Spliced { .. }
    ));
}

#[test]
fn the_turns_start_and_end_splice_the_working_row() {
    let (prev, mut b, mut t) = built(&ViewOptions::default());
    let mut next = prev.clone();
    next.pending = true;
    let n = t.rows.len();
    assert_eq!(splices(&step(&mut b, &mut t, &prev, &next)), [(n, 0, 1)]);
    assert_eq!(b.rebuilt(), 0);
    // A question waiting hides it; another live question rebuilds only
    // the rows with an AskUserQuestion call (U05y: none here).
    let mut ended = next.clone();
    ended.pending = false;
    assert_eq!(splices(&step(&mut b, &mut t, &next, &ended)), [(n, 1, 0)]);
    let mut asked = ended.clone();
    asked.pending = true;
    asked.pending_asks = vec![claudius_client::state::Prompt(
        serde_json::json!({"requestId": "q1", "toolUseId": "toolu_nowhere"}),
    )];
    assert_eq!(step(&mut b, &mut t, &ended, &asked), Updated::Rows(vec![]));
    assert_eq!(b.rebuilt(), 0);
}

#[test]
fn the_replay_ending_changes_no_row() {
    let (mut prev, mut b, _) = built(&ViewOptions::default());
    prev.replaying = true;
    let mut t = b.build(&prev, &ViewOptions::default());
    let mut next = prev.clone();
    next.replaying = false;
    let u = step(&mut b, &mut t, &prev, &next);
    assert_eq!(
        u,
        Updated::Spliced {
            rows: vec![],
            splices: vec![]
        }
    );
    assert!(!t.replaying);
}

#[test]
fn the_stream_dropping_patches_the_rows_that_read_it_and_another_stream_status_is_nothing() {
    let (prev, mut b, mut t) = built(&ViewOptions::default());
    let mut next = prev.clone();
    next.stream_status = if prev.stream_status == "connecting" {
        "open"
    } else {
        "connecting"
    };
    assert_eq!(step(&mut b, &mut t, &prev, &next), Updated::Rows(vec![]));
    // Every call finished, nothing streams (U05y): no row reads it.
    let mut dropped = next.clone();
    dropped.stream_status = "reconnecting";
    assert_eq!(step(&mut b, &mut t, &next, &dropped), Updated::Rows(vec![]));
    assert_eq!(b.rebuilt(), 0);
    // A turn running: the working row says so, in place.
    let (mut running, mut b, mut t) = running();
    let n = t.rows.len();
    running.stream_status = "live";
    b.update(
        &mut t,
        &running,
        &ViewOptions::default(),
        &Changed::Everything,
    );
    let mut down = running.clone();
    down.stream_status = "reconnecting";
    assert_eq!(
        step(&mut b, &mut t, &running, &down),
        Updated::Rows(vec![n - 1])
    );
    assert_eq!(t.rows[n - 1], Row::Working { disconnected: true });
    assert_eq!(
        step(&mut b, &mut t, &down, &running),
        Updated::Rows(vec![n - 1])
    );
}

fn entry(uuid: &str, after: &str) -> claudius_client::SystemEntry {
    claudius_client::SystemEntry::new(uuid, after, claudius_client::SystemEntryKind::Info, uuid)
}

#[test]
fn an_entry_appended_or_edited_rebuilds_the_pills_of_the_message_it_follows() {
    let (prev, mut b, mut t) = built(&ViewOptions::default());
    let k = texts(&prev)[1];
    let anchor = prev.messages[k].uuid.clone();
    let mut next = prev.clone();
    next.system_entries.push(entry("e-new", &anchor));
    let r = row_of(&t, &anchor);
    let old = prev
        .system_entries
        .iter()
        .filter(|e| e.after_message_uuid == anchor)
        .count();
    let u = step(&mut b, &mut t, &prev, &next);
    assert_eq!(splices(&u), [(r + 1, old, old + 1)]);
    assert_eq!(b.rebuilt(), 0);
    // Edited in place: its pill again.
    let mut edited = next.clone();
    edited.system_entries.last_mut().unwrap().count = Some(4.0);
    let u = step(&mut b, &mut t, &next, &edited);
    assert_eq!(splices(&u), [(r + 1, old + 1, old + 1)]);
    // One after the last message, with a reply appended: the pill stays
    // with its message, before the new row.
    let last = edited.messages.last().unwrap().uuid.clone();
    let mut both = edited.clone();
    both.system_entries.push(entry("e-last", &last));
    both.messages.push(later_copy(&edited, k, "a-after", 500.0));
    step(&mut b, &mut t, &edited, &both);
    assert!(row_of(&t, "a-after") > row_of(&t, &last) + 1);
}

#[test]
fn an_unanchored_entry_goes_to_the_top_and_a_hidden_messages_shows_nowhere() {
    let opts = ViewOptions::default();
    let (prev, mut b, mut t) = built(&opts);
    let mut next = prev.clone();
    next.system_entries.push(entry("e-top", ""));
    let top = usize::from(matches!(
        t.rows.first(),
        Some(Row::Older { .. } | Row::Beginning)
    ));
    let old = prev
        .system_entries
        .iter()
        .filter(|e| e.after_message_uuid.is_empty())
        .count();
    assert_eq!(
        splices(&step(&mut b, &mut t, &prev, &next)),
        [(top, old, old + 1)]
    );
    // Anchored to a message the level hides: no pill, no splice.
    let compact = ViewOptions {
        verbose: Verbose::Compact,
        ..ViewOptions::default()
    };
    let state = state_of("b", &blocks_log());
    let thinking = state
        .messages
        .iter()
        .position(|m| {
            m.role == Role::Assistant && matches!(m.blocks[..], [DisplayBlock::Thinking { .. }])
        })
        .unwrap();
    let mut b = RowBuilder::default();
    let mut t = b.build(&state, &compact);
    let mut next = state.clone();
    next.system_entries
        .push(entry("e-hidden", &state.messages[thinking].uuid));
    assert_eq!(
        step_with(&mut b, &mut t, &state, &next, &compact),
        Updated::Rows(vec![])
    );
}

#[test]
fn a_reply_that_shows_or_hides_is_spliced_in_or_out_with_its_pills() {
    let opts = ViewOptions::default();
    // The three-block stream mid-thinking: a thinking-only reply, hidden
    // at the normal level.
    let prev = state_of("b", &blocks_log());
    let k = prev.messages.len() - 1;
    let mut b = RowBuilder::default();
    let mut t = b.build(&prev, &opts);
    let uuid = prev.messages[k].uuid.clone();
    assert!(
        !t.rows
            .iter()
            .any(|r| matches!(r, Row::Assistant(a) if a.uuid == uuid))
    );
    let mut with_pill = prev.clone();
    with_pill.system_entries.push(entry("e-k", &uuid));
    step(&mut b, &mut t, &prev, &with_pill);
    // A text block starts: it shows, with its pill.
    let mut shown = with_pill.clone();
    Arc::make_mut(&mut shown.messages[k])
        .blocks
        .push(DisplayBlock::text("Now the answer."));
    let n = t.rows.len();
    let u = step(&mut b, &mut t, &with_pill, &shown);
    let at = n - usize::from(matches!(t.rows.last(), Some(Row::Working { .. })));
    assert_eq!(splices(&u), [(at, 0, 2)]);
    assert_eq!(b.rebuilt(), 1);
    // And hides again, its pill with it.
    let mut hidden = shown.clone();
    Arc::make_mut(&mut hidden.messages[k]).blocks.pop();
    assert_eq!(
        splices(&step(&mut b, &mut t, &shown, &hidden)),
        [(at, 2, 0)]
    );
}

#[test]
fn two_replies_that_show_keep_their_order() {
    let opts = ViewOptions::default();
    let (mut prev, _, _) = built(&opts);
    let k = *texts(&prev).last().unwrap();
    for (i, uuid) in ["h1", "h2"].into_iter().enumerate() {
        let mut m = DisplayMessage::clone(&later_copy(&prev, k, uuid, 1000.0 * (i + 1) as f64));
        m.blocks = vec![DisplayBlock::Thinking {
            text: "hm".into(),
            redacted: None,
        }];
        prev.messages.push(m.into());
    }
    let mut b = RowBuilder::default();
    let mut t = b.build(&prev, &opts);
    let mut next = prev.clone();
    let n = next.messages.len();
    for i in [n - 2, n - 1] {
        Arc::make_mut(&mut next.messages[i])
            .blocks
            .push(DisplayBlock::text("shown"));
    }
    let u = step(&mut b, &mut t, &prev, &next);
    assert_eq!(splices(&u).len(), 2);
    assert!(row_of(&t, "h1") < row_of(&t, "h2"));
}

#[test]
fn a_cards_task_moving_rebuilds_only_its_row() {
    let opts = ViewOptions::default();
    let cards = script::tool_cards("c", DEMO_START_MS, fixture::CARDS_ROOT, false);
    let prev = state_of("c", &cards);
    let mut b = RowBuilder::default();
    let mut t = b.build(&prev, &opts);
    let mut next = prev.clone();
    let task = next
        .tasks
        .values_mut()
        .find(|t| t.tool_use_id.as_deref() == Some("toolu_C19"))
        .expect("the stopped subagent's task");
    task.description = "Profile the scroll, again".into();
    let owner = prev
        .messages
        .iter()
        .find(|m| {
            m.blocks
                .iter()
                .any(|b| matches!(b, DisplayBlock::ToolUse { id, .. } if id == "toolu_C19"))
        })
        .unwrap()
        .uuid
        .clone();
    let before = t.clone();
    let u = step(&mut b, &mut t, &prev, &next);
    let r = row_of(&t, &owner);
    assert_eq!(u, Updated::Rows(vec![r]));
    assert_eq!((b.rebuilt(), remade(&before, &t)), (1, vec![r]));
}

#[test]
fn a_toggle_rebuilds_only_its_owners_row() {
    let opts = ViewOptions::default();
    let cards = script::tool_cards("c", DEMO_START_MS, fixture::CARDS_ROOT, false);
    let state = state_of("c", &cards);
    let mut b = RowBuilder::default();
    let mut t = b.build(&state, &opts);
    let (k, i) = state
        .messages
        .iter()
        .enumerate()
        .find_map(|(k, m)| {
            m.blocks
                .iter()
                .position(|b| matches!(b, DisplayBlock::ToolUse { .. }))
                .map(|i| (k, i))
        })
        .unwrap();
    let uuid = state.messages[k].uuid.clone();
    let r = row_of(&t, &uuid);
    // A card opened, then a part inside it, then its file preview.
    let mut o = opts.clone();
    for key in [
        Toggle::Tool(uuid.clone(), i).key(),
        format!("{}/input", Toggle::Tool(uuid.clone(), i).key()),
        format!("preview:{}", Toggle::Tool(uuid.clone(), i).key()),
    ] {
        o.toggled.insert(key);
        let before = t.clone();
        assert_eq!(
            b.update(&mut t, &state, &o, &Changed::Nothing),
            Updated::Rows(vec![r])
        );
        assert_eq!((b.rebuilt(), remade(&before, &t)), (1, vec![r]));
        assert_eq!(t, rows(&state, &o));
    }
    // A card first seen running (`opened_live`) likewise.
    o.opened_live.insert(Toggle::Tool(uuid.clone(), i).key());
    assert_eq!(
        b.update(&mut t, &state, &o, &Changed::Nothing),
        Updated::Rows(vec![r])
    );
    assert_eq!(t, rows(&state, &o));
    // A pill's toggle rebuilds its run.
    let mut with_hook = state.clone();
    with_hook.system_entries.push(entry("e-pill", &uuid));
    b.update(&mut t, &with_hook, &o, &hint(&state, &with_hook));
    o.toggled.insert(Toggle::Pill("e-pill".into()).key());
    assert!(matches!(
        b.update(&mut t, &with_hook, &o, &Changed::Nothing),
        Updated::Spliced { .. }
    ));
    assert_eq!(t, rows(&with_hook, &o));
    // A key of no kind the rows know is a build.
    o.toggled.insert("mystery:x".into());
    assert!(matches!(
        b.update(&mut t, &with_hook, &o, &Changed::Nothing),
        Updated::Built(_)
    ));
    assert_eq!(t, rows(&with_hook, &o));
}

#[test]
fn each_toggle_kind_names_its_message_and_so_does_its_undo() {
    let opts = ViewOptions::default();
    let cards = script::tool_cards("c", DEMO_START_MS, fixture::CARDS_ROOT, false);
    let mut state = state_of("c", &cards);
    let shown = rows(&state, &opts);
    let k = (0..state.messages.len())
        .find(|&k| {
            let m = &state.messages[k];
            m.role == Role::Assistant
                && shown
                    .rows
                    .iter()
                    .any(|r| matches!(r, Row::Assistant(a) if a.uuid == m.uuid))
        })
        .unwrap();
    // A uuid may hold `:` (each prefix before one is a candidate).
    Arc::make_mut(&mut state.messages[k]).uuid = "a:b".into();
    let mut b = RowBuilder::default();
    let mut t = b.build(&state, &opts);
    let r = row_of(&t, "a:b");
    let mut o = opts.clone();
    for key in [
        Toggle::Fold("a:b".into(), 0).key(),
        Toggle::Thinking("a:b".into(), 0).key(),
        Toggle::Tool("a:b".into(), 0).key(),
        Toggle::Bash("a:b".into(), 0).key(),
        Toggle::Peer("a:b".into()).key(),
    ] {
        o.toggled.insert(key.clone());
        let u = b.update(&mut t, &state, &o, &Changed::Nothing);
        assert_eq!(u, Updated::Rows(vec![r]), "{key}");
        assert_eq!(t, rows(&state, &o), "{key}");
        o.toggled.remove(&key);
        let u = b.update(&mut t, &state, &o, &Changed::Nothing);
        assert_eq!(u, Updated::Rows(vec![r]), "{key} undone");
        assert_eq!(t, rows(&state, &o), "{key} undone");
    }
    // A card first seen running, then nothing new: nothing to rebuild.
    o.opened_live.insert(Toggle::Tool("a:b".into(), 0).key());
    let u = b.update(&mut t, &state, &o, &Changed::Nothing);
    assert_eq!(u, Updated::Rows(vec![r]));
    let u = b.update(&mut t, &state, &o, &Changed::Nothing);
    assert_eq!(u, Updated::Rows(vec![]));
}

#[test]
fn a_fold_inside_a_card_names_the_cards_message() {
    // Every text folds past 8 bytes: a subagent's in a Task card too.
    let opts = ViewOptions {
        fold_bytes: 8,
        ..ViewOptions::default()
    };
    let cards = script::tool_cards("c", DEMO_START_MS, fixture::CARDS_ROOT, false);
    let state = state_of("c", &cards);
    // A card's markdown fold: `fold:tool:{uuid}:{i}/inner:{uuid}:{j}`.
    let folds: Vec<(String, usize, String)> = state
        .messages
        .iter()
        .flat_map(|m| {
            m.blocks.iter().enumerate().filter_map(|(i, block)| {
                let DisplayBlock::ToolUse { id, .. } = block else {
                    return None;
                };
                let trail = state.subagent_messages.get(id.as_str())?;
                let inner = trail.iter().find_map(|x| {
                    x.blocks
                        .iter()
                        .position(|b| matches!(b, DisplayBlock::Text { .. }))
                        .map(|j| format!("inner:{}:{j}", x.uuid))
                })?;
                Some((m.uuid.clone(), i, inner))
            })
        })
        .collect();
    // One whose fold shows (with the card opened or not).
    let (uuid, o) = folds
        .iter()
        .flat_map(|(uuid, i, inner)| {
            let card = Toggle::Tool(uuid.clone(), *i).key();
            let fold = format!("fold:{card}/{inner}");
            [false, true].map(|open| {
                let mut o = opts.clone();
                if open {
                    o.toggled.insert(card.clone());
                }
                (uuid.clone(), o, fold.clone())
            })
        })
        .find_map(|(uuid, o, fold)| {
            let mut with = o.clone();
            with.toggled.insert(fold);
            (rows(&state, &o) != rows(&state, &with)).then_some((uuid, (o, with)))
        })
        .expect("a subagent's text that folds");
    let mut b = RowBuilder::default();
    let mut t = b.build(&state, &o.0);
    let r = row_of(&t, &uuid);
    assert_eq!(
        b.update(&mut t, &state, &o.1, &Changed::Nothing),
        Updated::Rows(vec![r])
    );
    assert_eq!(t, rows(&state, &o.1));
}

/// U05y: a new level or fold size is a build (every row reads them);
/// any other option rebuilds the rows that read it, here none but the
/// calls with a path for the file link (`ToolCall`'s `useFileLink`), and
/// the options the view reads as it draws rebuild nothing.
#[test]
fn a_new_level_or_fold_size_is_a_build_and_any_other_option_patches() {
    let opts = ViewOptions::default();
    let (state, mut b, mut t) = built(&opts);
    let linked = state
        .messages
        .iter()
        .filter(|m| {
            m.blocks.iter().any(|b| {
                matches!(b, DisplayBlock::ToolUse { input, .. } if input.get("file_path").is_some())
            })
        })
        .count();
    assert!(linked > 0);
    let calls = state
        .messages
        .iter()
        .filter(|m| {
            m.blocks
                .iter()
                .any(|b| matches!(b, DisplayBlock::ToolUse { .. }))
        })
        .count();
    assert!(calls > 0 && calls < t.rows.len());
    type Change = fn(&mut ViewOptions);
    // (the option, a full build, the rows it rebuilds)
    let changes: [(&str, Change, bool, usize); 12] = [
        ("verbose", |o| o.verbose = Verbose::Verbose, true, 0),
        ("fold_bytes", |o| o.fold_bytes += 1, true, 0),
        ("catching_up", |o| o.catching_up = true, false, 0),
        (
            "rate_limit_warning_pct",
            |o| o.rate_limit_warning_pct += 1.0,
            false,
            0,
        ),
        (
            "file_link",
            |o| {
                o.file_link = Some(claudius_chat::cards::FileLink {
                    workspace_id: "w".into(),
                    cwd: "/".into(),
                })
            },
            false,
            linked,
        ),
        (
            "show_previews",
            |o| o.show_previews = !o.show_previews,
            false,
            0,
        ),
        ("editor", |o| o.editor = "zed".into(), false, 0),
        (
            "workflow_size",
            |o| o.workflow_size = "large".into(),
            false,
            0,
        ),
        (
            "show_timestamps",
            |o| o.show_timestamps = !o.show_timestamps,
            false,
            0,
        ),
        ("levers", |o| o.levers.model = Some("opus".into()), false, 0),
        (
            "auto_continue",
            |o| o.auto_continue = !o.auto_continue,
            false,
            0,
        ),
        // GP06: a key in the find bar makes the calls' cards, not every row.
        (
            "find_query",
            |o| o.find_query = Some(("e".into(), false)),
            false,
            calls,
        ),
    ];
    for (name, change, builds, made) in changes {
        let mut o = opts.clone();
        change(&mut o);
        for (o, way) in [(&o, "there"), (&opts, "back")] {
            let u = b.update(&mut t, &state, o, &Changed::Nothing);
            assert_eq!(
                matches!(u, Updated::Built(_)),
                builds,
                "{name} {way}: {u:?}"
            );
            assert_eq!(t, rows(&state, o), "{name} {way}");
            if !builds {
                assert_eq!(b.rebuilt(), made, "{name} {way}");
            }
        }
    }
}

/// A message of its own: `uuid` (its text too), `role`, `at`.
fn message(uuid: &str, role: Role, at: Option<f64>) -> Arc<DisplayMessage> {
    let mut m = DisplayMessage::new(uuid, role, vec![DisplayBlock::text(uuid)]);
    m.created_at = at;
    Arc::new(m)
}

fn session(messages: Vec<Arc<DisplayMessage>>) -> ChatState {
    let mut s = ChatState::new("m");
    s.messages = messages;
    s
}

#[test]
fn a_message_without_a_finite_time_sorts_at_the_last_one_before_it() {
    let order = |messages| {
        let t = rows(&session(messages), &ViewOptions::default());
        t.rows
            .iter()
            .filter_map(|r| match r {
                Row::Assistant(a) => Some(a.uuid.to_string()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let a = |uuid, at| message(uuid, Role::Assistant, at);
    // NaN takes the time before it, so "b" stays after "a".
    assert_eq!(
        order(vec![
            a("a", Some(1000.0)),
            a("b", Some(f64::NAN)),
            a("c", Some(500.0))
        ]),
        ["c", "a", "b"]
    );
    // With no time before it, a message sorts at 0: after a negative one.
    assert_eq!(order(vec![a("a", None), a("b", Some(-5.0))]), ["b", "a"]);
}

#[test]
fn an_append_after_the_last_message_but_before_the_latest_is_a_build() {
    // The last message in the list isn't the latest.
    let prev = session(vec![
        message("u1", Role::User, Some(1000.0)),
        message("a1", Role::Assistant, Some(3000.0)),
        message("a2", Role::Assistant, Some(2000.0)),
    ]);
    let mut b = RowBuilder::default();
    let mut t = b.build(&prev, &ViewOptions::default());
    let mut next = prev.clone();
    next.messages
        .push(message("a3", Role::Assistant, Some(2500.0)));
    let u = step(&mut b, &mut t, &prev, &next);
    assert!(matches!(u, Updated::Built(_)), "{u:?}");
}

#[test]
fn an_appended_prompt_at_the_pins_time_takes_the_pin() {
    let prev = session(vec![
        message("u1", Role::User, Some(1000.0)),
        message("a1", Role::Assistant, Some(1000.0)),
    ]);
    let mut b = RowBuilder::default();
    let mut t = b.build(&prev, &ViewOptions::default());
    let mut next = prev.clone();
    next.messages.push(message("u2", Role::User, Some(1000.0)));
    let u = step(&mut b, &mut t, &prev, &next);
    assert!(matches!(u, Updated::Spliced { .. }), "{u:?}");
    assert_eq!(t.last_user_uuid, "u2");
}

#[test]
fn a_prompt_appended_without_a_time_takes_the_pin_when_none_has_one() {
    let prev = session(vec![
        message("u1", Role::User, None),
        message("a1", Role::Assistant, None),
    ]);
    let mut b = RowBuilder::default();
    let mut t = b.build(&prev, &ViewOptions::default());
    let mut next = prev.clone();
    next.messages.push(message("u2", Role::User, None));
    let u = step(&mut b, &mut t, &prev, &next);
    assert!(matches!(u, Updated::Spliced { .. }), "{u:?}");
    assert_eq!(t.last_user_uuid, "u2");
}

#[test]
fn a_reply_that_shows_as_the_next_one_hides_keeps_the_order() {
    let opts = ViewOptions::default();
    let (mut prev, _, _) = built(&opts);
    let k = *texts(&prev).last().unwrap();
    let thinking = DisplayBlock::Thinking {
        text: "hm".into(),
        redacted: None,
    };
    for (i, uuid) in ["h1", "h2"].into_iter().enumerate() {
        let mut m = DisplayMessage::clone(&later_copy(&prev, k, uuid, 1000.0 * (i + 1) as f64));
        m.blocks = vec![thinking.clone()];
        if uuid == "h2" {
            m.blocks.push(DisplayBlock::text("shown"));
        }
        prev.messages.push(m.into());
    }
    let mut b = RowBuilder::default();
    let mut t = b.build(&prev, &opts);
    let n = prev.messages.len();
    let mut next = prev.clone();
    Arc::make_mut(&mut next.messages[n - 2])
        .blocks
        .push(DisplayBlock::text("shown"));
    Arc::make_mut(&mut next.messages[n - 1]).blocks = vec![thinking];
    let u = step(&mut b, &mut t, &prev, &next);
    assert_eq!(splices(&u).len(), 2);
    row_of(&t, "h1");
}

#[test]
fn a_toggle_under_a_placeholder_is_a_build_and_so_is_its_undo() {
    let opts = ViewOptions::default();
    // A builder that built a list before (a switch to an empty session).
    let (_, mut b, _) = built(&opts);
    let mut state = ChatState::new("p");
    state.system_entries.push(claudius_client::SystemEntry::new(
        "e-top",
        "",
        claudius_client::SystemEntryKind::CompactBoundary,
        "Compacted",
    ));
    let mut t = b.build(&state, &opts);
    assert_ne!(t.placeholder, claudius_chat::rows::Placeholder::List);
    let mut open = opts.clone();
    open.toggled.insert(Toggle::Pill("e-top".into()).key());
    assert_ne!(rows(&state, &open), rows(&state, &opts));
    for o in [&open, &opts] {
        let u = b.update(&mut t, &state, o, &Changed::Nothing);
        assert!(matches!(u, Updated::Built(_)), "{u:?}");
        assert_eq!(t, rows(&state, o));
    }
}

#[test]
fn a_change_the_hint_does_not_name_is_still_a_build() {
    let opts = ViewOptions::default();
    let (state, mut b, mut t) = built(&opts);
    let len = state.messages.len();
    type Change = fn(&mut ChatState);
    // (A badge the hint doesn't name is compared and patched, U05y:
    // `tests/input_hints.rs`.)
    let cases: [(&str, Change, Changed); 1] = [(
        "a message gone, hinted as an append",
        |s| {
            s.messages.pop();
        },
        Changed::Parts(Parts {
            appended_from: Some(len),
            ..Parts::default()
        }),
    )];
    for (name, change, hint) in cases {
        let mut next = state.clone();
        change(&mut next);
        let u = b.update(&mut t, &next, &opts, &hint);
        assert!(matches!(u, Updated::Built(_)), "{name}: {u:?}");
        assert_eq!(t, rows(&next, &opts), "{name}");
        b.update(&mut t, &state, &opts, &Changed::Everything);
    }
    // Messages under a placeholder, hinted as nothing.
    let empty = ChatState::new("e");
    let mut t = b.build(&empty, &opts);
    let u = b.update(&mut t, &state, &opts, &Changed::Nothing);
    assert!(matches!(u, Updated::Built(_)), "{u:?}");
    assert_eq!(t, rows(&state, &opts));
}

#[test]
fn the_first_message_under_older_pages_is_a_build() {
    let mut prev = ChatState::new("o");
    prev.has_more_above = Some(serde_json::Value::Bool(true));
    let mut b = RowBuilder::default();
    let mut t = b.build(&prev, &ViewOptions::default());
    assert!(matches!(t.rows.first(), Some(Row::Older { .. })));
    let mut next = prev.clone();
    next.messages
        .push(message("a1", Role::Assistant, Some(1000.0)));
    let u = step(&mut b, &mut t, &prev, &next);
    assert!(matches!(u, Updated::Built(_)), "{u:?}");
}

#[test]
fn an_appended_reply_brings_the_pills_that_follow_it() {
    let (prev, mut b, mut t) = running();
    let mut next = prev.clone();
    let k = *texts(&prev).last().unwrap();
    next.messages.push(later_copy(&prev, k, "a-new", 1000.0));
    next.system_entries.push(entry("e-new", "a-new"));
    let u = step(&mut b, &mut t, &prev, &next);
    assert!(matches!(u, Updated::Spliced { .. }), "{u:?}");
    let r = row_of(&t, "a-new");
    assert!(matches!(&t.rows[r + 1], Row::System(s) if s.uuid == "e-new"));
}

#[test]
fn rows_after_a_splice_keep_their_place_for_the_next_patch() {
    let opts = ViewOptions::default();
    let (prev, mut b, mut t) = built(&opts);
    // Two replies whose rows are next to each other.
    let (a, c) = t
        .rows
        .windows(2)
        .find_map(|w| match w {
            [Row::Assistant(a), Row::Assistant(c)] => {
                Some((a.uuid.to_string(), c.uuid.to_string()))
            }
            _ => None,
        })
        .expect("two reply rows in a row");
    let ic = prev.messages.iter().position(|m| *m.uuid == *c).unwrap();
    // A pill after the first, and the second edited.
    let mut next = prev.clone();
    next.system_entries.push(entry("e-mid", &a));
    Arc::make_mut(&mut next.messages[ic])
        .blocks
        .push(DisplayBlock::text("more"));
    let u = step(&mut b, &mut t, &prev, &next);
    let Updated::Spliced { rows: replaced, .. } = &u else {
        panic!("not spliced: {u:?}");
    };
    assert_eq!(replaced, &[row_of(&t, &c)]);
    // The second, edited again: patched where it is now.
    let mut later = next.clone();
    Arc::make_mut(&mut later.messages[ic])
        .blocks
        .push(DisplayBlock::text("again"));
    let u = step(&mut b, &mut t, &next, &later);
    assert_eq!(u, Updated::Rows(vec![row_of(&t, &c)]));
}

#[test]
fn a_hidden_reply_edited_again_is_patched_with_no_row() {
    let opts = ViewOptions::default();
    let (prev, mut b, mut t) = built(&opts);
    let k = *texts(&prev).last().unwrap();
    let thinking = |text: &str| DisplayBlock::Thinking {
        text: text.into(),
        redacted: None,
    };
    let mut next = prev.clone();
    Arc::make_mut(&mut next.messages[k]).blocks = vec![thinking("hm")];
    let u = step(&mut b, &mut t, &prev, &next);
    assert!(matches!(u, Updated::Spliced { .. }), "{u:?}");
    let mut later = next.clone();
    Arc::make_mut(&mut later.messages[k]).blocks = vec![thinking("hmm")];
    assert_eq!(step(&mut b, &mut t, &next, &later), Updated::Rows(vec![]));
}

#[test]
fn two_replies_appended_at_once_are_each_patched_after() {
    let (prev, mut b, mut t) = running();
    let mut next = prev.clone();
    let k = *texts(&prev).last().unwrap();
    next.messages.push(later_copy(&prev, k, "a-1", 1000.0));
    next.messages.push(later_copy(&prev, k, "a-2", 2000.0));
    step(&mut b, &mut t, &prev, &next);
    // A delta to the second: its row alone.
    let mut later = next.clone();
    let n = later.messages.len() - 1;
    append_text(&mut later, n, " more");
    let u = step(&mut b, &mut t, &next, &later);
    assert_eq!(u, Updated::Rows(vec![row_of(&t, "a-2")]));
}

/// A reply that grows as its turn ends: the view takes a splice (the
/// working row goes) and feeds the reply's text before the frame, as it
/// does for a delta (U05s).
#[cfg(target_os = "macos")]
#[test]
fn a_reply_patched_in_a_splice_is_fed_as_the_view_takes_it() {
    use claudius_chat::TranscriptView;
    use gpui::{px, size};

    let mut s = script::Script::new("h", DEMO_START_MS);
    s.user("Say it.");
    s.text("msg_say", "The first words");
    let mut state = state_of("h", &s.lines());
    let k = state.messages.len() - 1;
    assert_eq!(state.messages[k].role, Role::Assistant);
    state.pending = true;
    let src = Arc::new(Hinted {
        state: std::sync::Mutex::new((state, 1, Changed::Everything)),
        subscribers: Default::default(),
    });
    let source: Arc<dyn claudius_chat::TranscriptSource> = src.clone();
    let mut cx = test_app();
    let (view, vcx) = cx.add_window_view(|_, cx| {
        TranscriptView::new(source, "h", claudius_gpui_theme::ThemeName::Dark, cx)
    });
    vcx.simulate_resize(size(px(900.), px(700.)));
    vcx.run_until_parked();
    src.change(|s| {
        append_text(s, k, " and the last ones");
        s.pending = false;
        Changed::Parts(Parts {
            messages: vec![k],
            pending: true,
            ..Parts::default()
        })
    });
    let fed = view.update(vcx, |v, cx| {
        let before = v.markdown_stats().appended;
        v.refresh(cx);
        assert!(!matches!(
            v.transcript().rows.last(),
            Some(Row::Working { .. })
        ));
        assert_eq!(v.list_state().item_count(), v.transcript().rows.len());
        v.markdown_stats().appended - before
    });
    assert_eq!(fed, 1, "the grown text reached its state before the frame");
}
