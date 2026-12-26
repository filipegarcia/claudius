//! The reply's blocks on screen (U21p11j), in a headless GPUI window
//! (`TestAppContext`, CoreText), against what
//! `rust/scripts/block-margins-layout.test.mjs` reads from Chromium: the
//! real AssistantMessage and TaskBlock markup, where the cards and
//! ThinkingBlock are `my-2`, the limit panels `my-1`, and block margins
//! collapse with each other, with the column's `space-y-*` (4px, 6px in a
//! subagent's message) and with the header's `mb-*` above a leading
//! block. Each block is `[y, height]` from the bottom of its column's
//! header (the reply's "Claude" row, the trail message's "Subagent"
//! label), read from the column's gaps (`reply-gap:N` / `trail-gap:N`, the
//! space before block N) and the column's own box. 1280 px (28px lines).
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_chat::TranscriptView;
use claudius_chat::fixture::{DEMO_START_MS, EventLine, FixtureTranscripts};
use claudius_chat::script::Script;
use claudius_chat::verbose::Verbose;
use claudius_gpui_theme::ThemeName;
use gpui::{
    Bounds, Modifiers, Pixels, TestAppContext, TestDispatcher, VisualTestContext, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Light, cx);
    });
    cx
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

/// The session at `verbose` (thinking shows from Verbose) in a 1280 px
/// window.
fn open<'a>(
    app: &'a mut TestAppContext,
    lines: &[EventLine],
    verbose: Verbose,
) -> &'a mut VisualTestContext {
    let src = FixtureTranscripts::new();
    src.insert("s", lines);
    let source: Arc<dyn claudius_chat::TranscriptSource> = Arc::new(src);
    let (view, cx) =
        app.add_window_view(|_, cx| TranscriptView::new(source, "s", ThemeName::Light, cx));
    view.update(cx, |v, cx| v.set_verbose(verbose, cx));
    cx.simulate_resize(size(px(1280.), px(1400.)));
    settle(cx);
    cx
}

fn bounds(cx: &mut VisualTestContext, selector: &str) -> Bounds<Pixels> {
    let leaked: &'static str = selector.to_owned().leak();
    cx.debug_bounds(leaked)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let b = bounds(cx, selector);
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

/// What the script measures: the column's `[y, height]` and each of its
/// `n` blocks', `y` from `header`'s bottom; a block runs from the gap
/// before it (the column's top for the first) to the gap after it (the
/// column's bottom for the last).
fn measure(
    cx: &mut VisualTestContext,
    header: &str,
    column: &str,
    gap: &str,
    n: usize,
) -> ([f32; 2], Vec<[f32; 2]>) {
    let top = bounds(cx, header).bottom();
    let col = bounds(cx, column);
    let y = |p: Pixels| f32::from(p - top);
    let mut blocks = Vec::with_capacity(n);
    for i in 0..n {
        let start = match i {
            0 => col.top(),
            _ => bounds(cx, &format!("{gap}:{i}")).bottom(),
        };
        let end = match i + 1 == n {
            true => col.bottom(),
            false => bounds(cx, &format!("{gap}:{}", i + 1)).top(),
        };
        blocks.push([y(start), f32::from(end - start)]);
    }
    ([y(col.top()), f32::from(col.size.height)], blocks)
}

/// Text, two cards, two texts, thinking and text, all in one message.
const MIXED: &[Kind] = &[
    Kind::Text("Grepping."),
    Kind::Bash("toolu_1", "ls"),
    Kind::Bash("toolu_2", "pwd"),
    Kind::Text("Found them."),
    Kind::Text("Reading."),
    Kind::Thinking("Which one?"),
    Kind::Text("Done."),
];
/// A leading and a trailing card around a thinking block.
const LEADING: &[Kind] = &[
    Kind::Bash("toolu_3", "ls"),
    Kind::Thinking("Now what?"),
    Kind::Bash("toolu_4", "pwd"),
];
/// A leading thinking block, text, a trailing card.
const THINKING: &[Kind] = &[
    Kind::Thinking("First."),
    Kind::Text("Then this."),
    Kind::Bash("toolu_5", "ls"),
];

#[derive(Clone, Copy)]
enum Kind {
    Text(&'static str),
    Thinking(&'static str),
    Bash(&'static str, &'static str),
}

/// A `[y, height]` box, px.
type Span = [f32; 2];

/// A reply's blocks, its column's box and each block's box.
type Case = (&'static [Kind], Span, &'static [Span]);

/// A subagent message's blocks, its column, its blocks and the message.
type TrailCase = (&'static [Kind], Span, &'static [Span], Span);

/// One reply of `blocks`, its calls answered "ok".
fn reply(blocks: &[Kind]) -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Go.");
    for b in blocks {
        match *b {
            Kind::Text(t) => {
                s.text("msg_1", t);
            }
            Kind::Thinking(t) => {
                s.thinking("msg_1", t);
            }
            Kind::Bash(id, command) => {
                s.tool("msg_1", id, "Bash", json!({"command": command}));
                s.tool_result(id, "ok", false);
            }
        }
    }
    s.lines()
}

/// An Agent call whose subagent sent one message of `blocks`.
fn trail(blocks: &[Kind]) -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Find the cards.");
    s.tool(
        "msg_1",
        "toolu_T",
        "Agent",
        json!({"description": "Find the cards", "prompt": "List them.", "subagent_type": "Explore"}),
    );
    s.task_event(
        "task_started",
        json!({"task_id": "t1", "tool_use_id": "toolu_T", "description": "Find the cards", "task_type": "local_agent"}),
    );
    for (n, b) in blocks.iter().enumerate() {
        match *b {
            Kind::Text(t) => {
                s.sub_text("toolu_T", "msg_S", t);
            }
            Kind::Thinking(t) => {
                s.event(json!({"type": "sdk", "message": {"type": "assistant",
                    "message": {"id": "msg_S", "type": "message", "role": "assistant",
                        "model": "claude-haiku-4-5",
                        "content": [{"type": "thinking", "thinking": t, "signature": "sig"}],
                        "stop_reason": null,
                        "usage": {"input_tokens": 10, "output_tokens": 5,
                            "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0}},
                    "parent_tool_use_id": "toolu_T", "uuid": format!("a-sub-think-{n}"),
                    "session_id": "s"}}));
            }
            Kind::Bash(id, command) => {
                s.sub_tool("toolu_T", "msg_S", id, "Bash", json!({"command": command}));
                s.sub_result("toolu_T", id, "ok");
            }
        }
    }
    s.tool_result("toolu_T", "Found it.", false);
    s.lines()
}

/// The top-level column (`space-y-1` under the header's `mb-1`): a card
/// or a thinking block is 8px from its neighbours and 8px under the
/// header when it leads; text after text is 4px down; a trailing block's
/// margin leaves the column (its box ends at the block). The closed
/// cards and thinking blocks are 30px (ThinkingBlock's `py-1.5` header),
/// each text line 28px.
#[test]
fn a_replys_blocks_sit_on_collapsed_margins() {
    let cases: [Case; 3] = [
        (
            MIXED,
            [4., 246.],
            &[
                [4., 28.],
                [40., 30.],
                [78., 30.],
                [116., 28.],
                [148., 28.],
                [184., 30.],
                [222., 28.],
            ],
        ),
        (LEADING, [8., 106.], &[[8., 30.], [46., 30.], [84., 30.]]),
        (THINKING, [8., 104.], &[[8., 30.], [46., 28.], [82., 30.]]),
    ];
    for (blocks, col, want) in cases {
        let mut app = app();
        let cx = open(&mut app, &reply(blocks), Verbose::Verbose);
        let got = measure(
            cx,
            "assistant-header",
            "assistant-column",
            "reply-gap",
            blocks.len(),
        );
        assert_eq!(got, (col, want.to_vec()), "Chromium's column");
        // The thinking block is the one the gaps frame.
        let i = blocks
            .iter()
            .position(|b| matches!(b, Kind::Thinking(_)))
            .expect("a thinking block");
        let think = bounds(cx, "thinking-card");
        let top = bounds(cx, "assistant-header").bottom();
        assert_eq!(
            [f32::from(think.top() - top), f32::from(think.size.height)],
            want[i]
        );
    }
}

/// The high-demand notice's panel (`my-1`) is 4px under its text, and its
/// bottom margin leaves the column with it.
#[test]
fn a_panel_under_the_text_keeps_its_collapsed_margin() {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Try again on Opus 4.");
    s.text("msg_1", "We are experiencing high demand for Opus 4.");
    let mut app = app();
    let cx = open(&mut app, &s.lines(), Verbose::Normal);
    let got = measure(cx, "assistant-header", "assistant-column", "reply-gap", 2);
    assert_eq!(got, ([4., 94.], vec![[4., 28.], [36., 62.]]));
    let panel = bounds(cx, "opus-high-demand-panel");
    let top = bounds(cx, "assistant-header").bottom();
    assert_eq!(f32::from(panel.top() - top), 36.);
}

/// A subagent's message (`space-y-1.5` under the label's `mb-0.5`): the
/// same collapsed margins, 6px between texts, 2px under the label for
/// leading text and 8px for a leading block, and a trailing block's
/// margin kept in the message above its `py-1`.
#[test]
fn a_subagents_blocks_sit_on_collapsed_margins() {
    let cases: [TrailCase; 3] = [
        (
            MIXED,
            [2., 216.],
            &[
                [2., 20.],
                [30., 30.],
                [68., 30.],
                [106., 20.],
                [132., 20.],
                [160., 30.],
                [198., 20.],
            ],
            [-32., 254.],
        ),
        (
            LEADING,
            [8., 106.],
            &[[8., 30.], [46., 30.], [84., 30.]],
            [-32., 158.],
        ),
        (
            THINKING,
            [8., 96.],
            &[[8., 30.], [46., 20.], [74., 30.]],
            [-32., 148.],
        ),
    ];
    for (blocks, col, want, msg) in cases {
        let mut app = app();
        let cx = open(&mut app, &trail(blocks), Verbose::Normal);
        click(cx, "task-toggle");
        let got = measure(
            cx,
            "subagent-message-label",
            "subagent-message-column",
            "trail-gap",
            blocks.len(),
        );
        assert_eq!(got, (col, want.to_vec()), "Chromium's trail");
        let top = bounds(cx, "subagent-message-label").bottom();
        let m = bounds(cx, "subagent-message");
        assert_eq!(
            [f32::from(m.top() - top), f32::from(m.size.height)],
            msg,
            "the message's box"
        );
    }
}
