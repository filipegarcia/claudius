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
use claudius_chat::source::{Changed, Revision};
use claudius_chat::verbose::Verbose;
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
    // A rewind past it: another prompt is the latest (it pins), and every
    // row reads which one is, so all of them rebuild.
    rewound.messages.truncate(last_prompt);
    b.update(&mut t, &rewound, &opts, &Changed::Everything);
    let messages = t
        .rows
        .iter()
        .filter(|r| matches!(r, Row::User(_) | Row::Assistant(_)))
        .count();
    assert_eq!(b.rebuilt(), messages);
    assert_eq!(t, rows(&rewound, &opts));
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
    let cases: [Case; 8] = [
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
        ("a reply that hides", |s, _| {
            let k = texts(s)[0];
            Arc::make_mut(&mut s.messages[k]).blocks.clear();
            Changed::Messages(vec![k])
        }),
        ("new options", |s, o| {
            let k = *texts(s).last().unwrap();
            append_text(s, k, "!");
            o.toggled.insert(Toggle::Pill("x".into()).key());
            Changed::Messages(vec![k])
        }),
        ("ultra-compact", |s, o| {
            o.verbose = Verbose::UltraCompact;
            let k = *texts(s).last().unwrap();
            append_text(s, k, "!");
            Changed::Messages(vec![k])
        }),
    ];
    for (name, change) in cases {
        let mut o = opts.clone();
        if name == "ultra-compact" {
            o.verbose = Verbose::UltraCompact;
        }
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

/// Every log streamed event by event through the source, at every level
/// and with every fold open or none: the rows the hint patches are the
/// rows a fresh build makes, after every event.
#[test]
fn hinted_rows_are_a_fresh_builds_over_every_log() {
    let (mut patched, mut built) = (0usize, 0usize);
    for (id, log) in fixture::logs() {
        for level in Verbose::ALL {
            for open in [false, true] {
                let src = FixtureTranscripts::new();
                src.insert_streaming(&id, &[], log.clone());
                let mut opts = ViewOptions {
                    verbose: level,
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
                            Updated::Built(_) => built += 1,
                        }
                        assert_eq!(
                            t,
                            rows(state, &opts),
                            "{id} at {level:?}, folds open {open}, after event {step}"
                        );
                        seen = Some(rev);
                    }));
                    if !src.advance(&id) {
                        break;
                    }
                    step += 1;
                }
            }
        }
    }
    // The hint did the work: the deltas patched.
    assert!(patched > 1200, "{patched} patched, {built} built");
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
