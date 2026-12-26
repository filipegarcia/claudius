//! I45: markdown-rs 1.0.0 panics on some short, realistic texts (a list
//! item that opens a code fence, then a line of the other kind of list item:
//! "mismatched (non-jsx): ListOrdered / ListUnordered"). gpui-base parses a
//! small text on the UI thread and a large or streamed one on its
//! background parser, so such a reply or prompt took the app down. Now a
//! panic is a failed parse: gpui-base shows the text as it is, the
//! transcript puts `MarkdownErrorBoundary`'s note under it (the TS's
//! react-markdown never throws on these texts; its boundary is what a
//! throwing parser gets), and the accessibility and find layers read the
//! text plain.
//!
//! `I45_FUZZ_COUNT` scales the generated texts of the last test (default
//! 3000). macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_chat::TranscriptView;
use claudius_chat::fixture::{DEMO_START_MS, EventLine, FixtureTranscripts};
use claudius_chat::markdown::UNFORMATTABLE_NOTE;
use claudius_chat::markdown_a11y::{self, blocks, encode, plain, split};
use claudius_chat::rows::{AssistantBlock, Fold, Row, UserSegment};
use claudius_chat::script::{self, Script};
use claudius_gpui_theme::ThemeName;
use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use gpui_kit::component::text::TextViewState;
use markdown::ParseOptions;

/// Texts markdown-rs 1.0.0 panics on. The first five are what a reply
/// writes: a step opening a fence (or `$$`) and a line of the other kind of
/// list item, a numbered step whose diff lines aren't indented. The last
/// two are fuzzing's other panics ("Cannot push to non-parent",
/// "mismatched (non-jsx): document / Paragraph").
const PANICKING: &[&str] = &[
    "1. ```\n-",
    "- ```\n1. step",
    "1. Apply this:\n\n   ```diff\n- a\n+ b\n   ```",
    "1. a\n   ```\n- b",
    "1. $$\n-",
    "[a]: b\n- \na\n=",
    "[a]: ba\n- \n   a$$* \n- \n   - ",
];

/// gpui-base's parse options with the transcript's `raw_html(false)`.
fn transcript_options() -> ParseOptions {
    markdown_a11y::parse_options()
}

/// gpui-base's default `MarkdownExtensions::parse_options` (raw HTML on):
/// what a `TextViewState` parses with until a `TextView` sets its own.
fn default_options() -> ParseOptions {
    let mut o = ParseOptions::gfm();
    o.constructs.math_text = true;
    o.constructs.math_flow = true;
    o
}

fn panics(text: &str, options: &ParseOptions) -> bool {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        markdown::to_mdast(text, options)
    }))
    .is_err()
}

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        gpui::TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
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

fn open<'a>(
    app: &'a mut TestAppContext,
    lines: &[EventLine],
    height: f32,
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    let src = FixtureTranscripts::new();
    src.insert("s", lines);
    let source: Arc<dyn claudius_chat::TranscriptSource> = Arc::new(src);
    let (view, cx) = app.add_window_view(|_, cx| {
        let mut v = TranscriptView::new(source, "s", ThemeName::Dark, cx);
        v.set_now(DEMO_START_MS + 3_600_000.0, cx);
        v
    });
    cx.simulate_resize(size(px(900.), px(height)));
    settle(cx);
    (view, cx)
}

/// Each reply's text block: its uuid, its index and the text it shows.
fn reply_texts(v: &TranscriptView) -> Vec<(String, usize, Arc<str>)> {
    v.transcript()
        .rows
        .iter()
        .filter_map(|r| match r {
            Row::Assistant(m) => Some(m),
            _ => None,
        })
        .flat_map(|m| {
            m.blocks.iter().filter_map(|b| match b {
                AssistantBlock::Text {
                    index, text, fold, ..
                } => {
                    assert!(matches!(fold, Fold::Whole), "{fold:?}");
                    Some((m.uuid.clone(), *index, text.clone()))
                }
                _ => None,
            })
        })
        .collect()
}

/// The premise: markdown-rs 1.0.0 (the latest release) still panics on
/// each text, with the transcript's options and gpui-base's defaults. When
/// a release stops, this fails, and the fallback can go.
#[test]
fn markdown_rs_panics_on_each_text() {
    for text in PANICKING {
        assert!(panics(text, &transcript_options()), "{text:?}");
        assert!(panics(text, &default_options()), "{text:?}");
    }
}

/// The accessibility and find layers' parse takes a panic as a text that
/// didn't parse: its nodes are its source as one paragraph.
#[test]
fn the_app_s_own_parse_takes_a_panic_as_no_tree() {
    for text in PANICKING {
        assert!(markdown_a11y::parse(text).is_none(), "{text:?}");
        assert_eq!(blocks(text, false), plain(text, None), "{text:?}");
        assert_eq!(blocks(text, true), plain(text, None), "{text:?}");
        let s = split(text, true);
        assert!(s.whole, "{text:?}");
        assert_eq!(s.nodes, plain(text, None), "{text:?}");
    }
    // A text that parses still does.
    assert!(markdown_a11y::parse("1. ```\nnpm i\n```\n- next").is_some());
}

/// The text a state shows (its plain copy), without the line break after
/// its last block.
fn shown(s: &TextViewState) -> String {
    let text = s.rendered_text();
    text.as_str().trim_end_matches('\n').to_owned()
}

/// gpui-base's state: the text it parses on the UI thread (small), on its
/// background parser (large), or appended (a stream), shows as it is and
/// says so; text that parses again formats again.
#[test]
fn a_text_view_state_shows_a_text_the_parser_panics_on_as_it_is() {
    let mut cx = app();
    for text in PANICKING {
        // Small: parsed as it's set, then again by the background parser.
        let state = cx.new(|cx| TextViewState::markdown(text, cx));
        cx.run_until_parked();
        cx.update(|cx| {
            let s = state.read(cx);
            assert!(s.parse_failed(), "{text:?}");
            assert_eq!(shown(s), *text, "{text:?}");
        });
        // Replaced by text that parses: formatted.
        state.update(&mut cx, |s, cx| s.set_text("fine **bold**", cx));
        cx.run_until_parked();
        cx.update(|cx| {
            let s = state.read(cx);
            assert!(!s.parse_failed(), "{text:?}");
            assert_eq!(shown(s), "fine bold");
        });

        // Large: past 4 KB the parse runs on the background parser.
        let large = format!("{}\n\n{text}", "word ".repeat(1000));
        let state = cx.new(|cx| TextViewState::markdown(&large, cx));
        cx.run_until_parked();
        cx.update(|cx| {
            let s = state.read(cx);
            assert!(s.parse_failed(), "{text:?}");
            assert_eq!(shown(s), large, "{text:?}");
        });
    }

    // Streamed: the delta that makes the last block one the parser panics
    // on, after a heading that stays formatted, then deltas that keep it.
    let state = cx.new(|cx| TextViewState::markdown("# Plan\n\n1. Apply this:\n\n", cx));
    cx.run_until_parked();
    for delta in ["   ```diff\n", "- a\n", "+ b\n", "   ```\n"] {
        state.update(&mut cx, |s, cx| s.push_str(delta, cx));
        cx.run_until_parked();
    }
    cx.update(|cx| {
        let s = state.read(cx);
        assert!(s.parse_failed());
        let rendered = s.rendered_text();
        assert_eq!(
            rendered.source(),
            "# Plan\n\n1. Apply this:\n\n   ```diff\n- a\n+ b\n   ```\n"
        );
        // The heading is still one; the list on is its source.
        let shown = shown(s);
        assert!(shown.starts_with("Plan"), "{shown:?}");
        assert!(!shown.contains('#'), "{shown:?}");
        assert!(
            shown.ends_with("1. Apply this:\n\n   ```diff\n- a\n+ b\n   ```"),
            "{shown:?}"
        );
    });
    // A delta that ends the list's trouble formats it again (a closed
    // fence, then a paragraph): what the whole text parses to.
    state.update(&mut cx, |s, cx| s.set_text("# Plan\n\n1. Apply it.\n", cx));
    cx.run_until_parked();
    cx.update(|cx| assert!(!state.read(cx).parse_failed()));
}

/// Replies the parser panics on: each is its text and the note (the
/// accessibility nodes say what the view shows), no panic, and the reply
/// before them still formats.
#[test]
fn a_reply_the_parser_panics_on_is_its_text_and_the_note() {
    let normal = "A normal reply with a list:\n\n1. one\n2. two";
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Show me.");
    s.text("msg_normal", normal);
    for (n, text) in PANICKING.iter().enumerate() {
        s.text(&format!("msg_p{n}"), text);
    }
    let mut app = app();
    let (view, cx) = open(&mut app, &s.lines(), 4000.);
    cx.update(|_, cx| view.update(cx, |v, cx| v.set_a11y_always(true, cx)));
    settle(cx);
    assert!(cx.debug_bounds("markdown-plain-fallback").is_some());
    let texts = cx.update(|_, cx| reply_texts(view.read(cx)));
    assert_eq!(texts.len(), PANICKING.len() + 1, "{texts:?}");
    let mut fell_back = 0;
    for (uuid, index, text) in &texts {
        let key = format!("t:{uuid}:{index}");
        let (failed, plan) = cx.update(|_, cx| {
            let v = view.read(cx);
            let state = v.markdown_state(uuid, *index).expect("a drawn block");
            (state.read(cx).parse_failed(), v.a11y_plan(&key))
        });
        let plan = plan.expect("the block's nodes");
        if **text == *normal {
            assert!(!failed);
            assert_eq!(*plan, encode(&blocks(text, false)));
            continue;
        }
        // The pre-passes may touch the text (`$$`), not the panic.
        assert!(panics(text, &transcript_options()), "{text:?}");
        assert!(failed, "{text:?}");
        assert_eq!(*plan, encode(&plain(text, Some(UNFORMATTABLE_NOTE))));
        fell_back += 1;
    }
    assert_eq!(fell_back, PANICKING.len());
}

/// A prompt goes through `user_markdown` first; whatever it turns these
/// texts into, the view doesn't panic, and falls back exactly when the
/// parser would.
#[test]
fn a_prompt_the_parser_panics_on_never_panics() {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    for text in PANICKING {
        s.user(&format!("Why does this break?\n\n{text}"));
    }
    let mut app = app();
    let (view, cx) = open(&mut app, &s.lines(), 4000.);
    cx.update(|_, cx| view.update(cx, |v, cx| v.set_a11y_always(true, cx)));
    settle(cx);
    let prompts: Vec<(String, Arc<str>)> = cx.update(|_, cx| {
        view.read(cx)
            .transcript()
            .rows
            .iter()
            .filter_map(|r| match r {
                Row::User(u) => match u.body.first() {
                    Some(UserSegment::Markdown {
                        text,
                        too_deep: false,
                        ..
                    }) => Some((format!("u:{}:0", u.uuid), text.clone())),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    });
    assert_eq!(prompts.len(), PANICKING.len());
    let mut fell_back = 0;
    for (key, text) in &prompts {
        let plan = cx
            .update(|_, cx| view.read(cx).a11y_plan(key))
            .expect("the prompt's nodes");
        if panics(text, &transcript_options()) {
            assert_eq!(*plan, encode(&plain(text, Some(UNFORMATTABLE_NOTE))));
            fell_back += 1;
        } else {
            assert_eq!(*plan, encode(&blocks(text, false)), "{text:?}");
        }
    }
    assert!(fell_back > 0, "no prompt panics the parser");
}

/// A reply streamed word by word through a numbered step with an
/// unindented diff fence: the background parser panics on the step at
/// some deltas, and nothing escapes; the block says so as it streams and
/// its nodes follow.
#[test]
fn a_reply_streamed_through_a_panicking_step_never_panics() {
    let reply = "Here's the plan:\n\n1. Open the file.\n2. Apply this:\n\n   ```diff\n- old\n+ new\n   ```\n3. Save it.";
    let mut s = Script::new("s", DEMO_START_MS);
    s.user("Fix it.").running(true);
    let history = s.take();
    s.stream("msg_stream", &script::word_chunks(reply), 16.0);
    s.result().running(false);
    let stream = s.lines();

    let mut cx = app();
    let src = Arc::new(FixtureTranscripts::new());
    src.insert_streaming("s", &history, stream);
    let source: Arc<dyn claudius_chat::TranscriptSource> = src.clone();
    let (view, vcx) =
        cx.add_window_view(|_, cx| TranscriptView::new(source, "s", ThemeName::Dark, cx));
    vcx.simulate_resize(size(px(900.), px(900.)));
    vcx.update(|_, cx| view.update(cx, |v, cx| v.set_a11y_always(true, cx)));
    settle(vcx);
    let (mut steps, mut failed_steps) = (0, 0);
    while src.advance("s") {
        steps += 1;
        settle(vcx);
        let block = vcx.update(|_, cx| {
            let v = view.read(cx);
            let (uuid, index, text) = reply_texts(v).into_iter().last()?;
            let state = v.markdown_state(&uuid, index)?;
            let plan = v.a11y_plan(&format!("t:{uuid}:{index}"))?;
            Some((state.read(cx).parse_failed(), plan, text))
        });
        let Some((failed, plan, text)) = block else {
            continue;
        };
        if failed {
            failed_steps += 1;
            assert_eq!(*plan, encode(&plain(&text, Some(UNFORMATTABLE_NOTE))));
        }
    }
    assert!(steps > 10, "{steps} events");
    assert!(
        failed_steps > 0,
        "the stream never reached a panicking text"
    );
}

/// Find reads a block it never drew through the app's own parse: a reply
/// the parser panics on, scrolled far above the viewport, is its text.
#[test]
fn find_reads_a_panicking_reply_it_never_drew() {
    let text = PANICKING[2];
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("First.");
    s.text("msg_panic", text);
    for n in 0..40 {
        s.user(&format!("Prompt {n}."));
        s.text(&format!("msg_{n}"), &format!("Reply {n}, a line of text."));
    }
    let mut app = app();
    let (view, cx) = open(&mut app, &s.lines(), 300.);
    let rows = cx.update(|_, cx| {
        let v = view.read(cx);
        let (uuid, index, _) = reply_texts(v).into_iter().next().expect("the reply");
        assert!(
            v.markdown_state(&uuid, index).is_none(),
            "the reply was drawn"
        );
        v.searchable_rows(cx)
    });
    assert!(
        rows.iter().any(|r| r.segments.iter().any(|s| s == text)),
        "{rows:?}"
    );
}

/// A small xorshift: the same texts every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn pick<'a>(&mut self, of: &[&'a str]) -> &'a str {
        of[(self.next() % of.len() as u64) as usize]
    }
}

/// Short texts of list markers, fences, `$$`, quotes, indents and blank
/// lines.
fn generated(rng: &mut Rng) -> String {
    const PIECES: &[&str] = &[
        "- ", "1. ", "* ", "+ ", "2) ", "> ", "```", "~~~", "$$", "   ", "  ", " ", "\n", "\n\n",
        "a", "a\n", "step ", "# ", "=", "---", "\n- ", "\n1. ", "\n> ", "\n   ", "[a]: b",
        "[^1]: ", "\\", "`", "*", "<div>",
    ];
    let len = 1 + (rng.next() % 12) as usize;
    (0..len).map(|_| rng.pick(PIECES)).collect()
}

/// Generated texts through every fixed path: the app's own parse and
/// split, and gpui-base's state (a parse as it's set, then an append),
/// whose flag says exactly when markdown-rs panicked on the whole text.
#[test]
fn generated_texts_never_panic_through_the_fixed_paths() {
    let count = std::env::var("I45_FUZZ_COUNT")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(3000usize);
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut cx = app();
    let (mut raw_panics, mut flagged) = (0, 0);
    for _ in 0..count {
        let text = generated(&mut rng);
        let tail = generated(&mut rng);
        let panicked = panics(&text, &transcript_options());
        raw_panics += usize::from(panicked);
        assert_eq!(markdown_a11y::parse(&text).is_none(), panicked, "{text:?}");
        let _ = blocks(&text, true);
        let s = split(&text, true);
        if !s.whole {
            let _ = split(&format!("{}{tail}", &text[s.open..]), true);
        }
        let state = cx.new(|cx| TextViewState::markdown(&text, cx));
        cx.run_until_parked();
        let failed = cx.update(|cx| state.read(cx).parse_failed());
        assert_eq!(failed, panics(&text, &default_options()), "{text:?}");
        flagged += usize::from(failed);
        state.update(&mut cx, |s, cx| s.push_str(&tail, cx));
        cx.run_until_parked();
        cx.update(|cx| {
            let rendered = state.read(cx).rendered_text();
            assert_eq!(rendered.source(), format!("{text}{tail}"), "{text:?}");
        });
    }
    // The texts reach the panics (about 1 in 100).
    if count >= 1000 {
        assert!(raw_panics > 0 && flagged > 0, "{raw_panics} / {flagged}");
    }
    eprintln!("{count} texts: {raw_panics} panicked markdown-rs, {flagged} states fell back");
}
