//! U22a / U22f3: a text block's laid-out text and bounds in the
//! accessibility tree, from the vendored gpui-base `TextView`'s layout, read
//! with [`claudius_a11y::Tree`] from a headless window an assistive
//! technology is connected to (U22n's test hook).
//!
//! - A paragraph's text runs (one per drawn row of each of its text nodes)
//!   join into the paragraph's text, across the wrap, inline code and links,
//!   and their word starts are the paragraph's (a word starts after
//!   whitespace; a link inside a word starts none).
//! - Two paragraphs and a code block each have their own bounds, apart from
//!   one another, inside the text block, where they are painted: a click in
//!   the middle of a link node's bounds opens that link.
#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::Tree;
use claudius_chat::fixture::{DEMO_START_MS, FixtureTranscripts};
use claudius_chat::rows::Row;
use claudius_chat::script;
use claudius_chat::{TranscriptSource, TranscriptView};
use claudius_gpui_theme::ThemeName;
use gpui::{
    Bounds, Entity, Modifiers, MouseButton, Pixels, TestAppContext, VisualTestContext, point, px,
    size,
};
use gpui_kit::accesskit::{NodeId, Rect, Role};

/// A first paragraph long enough to wrap, with inline code, a link inside a
/// word and one after a space; a second paragraph; a code block.
const REPLY: &str = "Parsing starts in `parse_args()` and goes on through a sentence long \
enough to wrap over several lines of the transcript, past a re[write](https://example.com/write)able \
step, then [the docs](https://example.com/docs) for the flags, and on to the end of this first \
paragraph, which keeps going for one more line or two.\n\nA second paragraph.\n\n```rust\nfn main() {}\n```";

const FIRST: &str = "Parsing starts in parse_args() and goes on through a sentence long \
enough to wrap over several lines of the transcript, past a rewriteable step, then the docs for \
the flags, and on to the end of this first paragraph, which keeps going for one more line or two.";

fn test_app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        gpui::TestDispatcher::new(0),
        None,
        Arc::new(gpui_apple::AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    cx
}

fn draw(vcx: &mut VisualTestContext) {
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.refresh();
        let _ = window.draw(cx);
    });
    vcx.run_until_parked();
}

/// The turn's transcript in a 640 px wide window, with an assistive
/// technology connected.
fn open(cx: &mut TestAppContext) -> (Entity<TranscriptView>, &mut VisualTestContext) {
    let src = Arc::new(FixtureTranscripts::new());
    src.insert("s", &script::turn("s", DEMO_START_MS, "Where?", REPLY));
    let source: Arc<dyn TranscriptSource> = src;
    let (view, vcx) =
        cx.add_window_view(|_, cx| TranscriptView::new(source, "s", ThemeName::Dark, cx));
    vcx.simulate_resize(size(px(640.), px(1000.)));
    draw(vcx);
    assert!(vcx.simulate_a11y_activation());
    draw(vcx);
    (view, vcx)
}

fn tree(vcx: &mut VisualTestContext) -> Tree {
    vcx.update(|window, _| Tree::of(window))
        .expect("a tree, with an assistive technology connected")
}

/// The one node of `role` whose value or label is `text`.
fn node(tree: &Tree, role: Role, text: &str) -> NodeId {
    let found =
        tree.find_all(|n| n.role() == role && (n.value() == Some(text) || n.label() == Some(text)));
    assert_eq!(found.len(), 1, "{role:?} {text:?}:\n{}", tree.text());
    found[0]
}

/// Byte offsets in `text` where a word starts: after whitespace, never 0
/// (AccessKit's convention, and the input's `a11y_text`).
fn word_starts(text: &str) -> Vec<usize> {
    let mut prev_space = true;
    let mut out = Vec::new();
    for (at, c) in text.char_indices() {
        if prev_space && !c.is_whitespace() && at != 0 {
            out.push(at);
        }
        prev_space = c.is_whitespace();
    }
    out
}

/// The reply's text block's bounds in physical pixels.
fn text_block(view: &Entity<TranscriptView>, vcx: &mut VisualTestContext) -> Rect {
    let b: Bounds<Pixels> = view.read_with(vcx, |v, cx| {
        v.transcript()
            .rows
            .iter()
            .find_map(|r| match r {
                Row::Assistant(m) => v.markdown_state(&m.uuid, 0),
                _ => None,
            })
            .expect("the reply's markdown")
            .read(cx)
            .bounds()
    });
    let scale = f64::from(vcx.update(|window, _| window.scale_factor()));
    Rect {
        x0: f64::from(f32::from(b.origin.x)) * scale,
        y0: f64::from(f32::from(b.origin.y)) * scale,
        x1: f64::from(f32::from(b.origin.x + b.size.width)) * scale,
        y1: f64::from(f32::from(b.origin.y + b.size.height)) * scale,
    }
}

fn contains(outer: Rect, inner: Rect) -> bool {
    // A glyph can stick out of its line by a fraction of a pixel.
    outer.x0 - 1. <= inner.x0
        && inner.x1 <= outer.x1 + 1.
        && outer.y0 - 1. <= inner.y0
        && inner.y1 <= outer.y1 + 1.
}

#[test]
fn a_paragraphs_runs_are_its_text_row_by_row_with_its_word_starts() {
    let mut cx = test_app();
    let (_view, vcx) = open(&mut cx);
    let tree = tree(vcx);
    let paragraph = node(&tree, Role::Paragraph, FIRST);
    let runs: Vec<&gpui_kit::accesskit::Node> = tree
        .text_runs(paragraph)
        .into_iter()
        .map(|r| tree.node(r).unwrap())
        .collect();
    assert!(!runs.is_empty(), "no text runs:\n{}", tree.text());

    // The runs join into the paragraph's text.
    let joined: String = runs.iter().map(|r| r.value().unwrap()).collect();
    assert_eq!(joined, FIRST);

    // Each run is a part of one drawn row, in reading order: left to right
    // on a row (inline code sits a little lower in it, in its own box), and
    // a run starting below the one before starts the next row. The
    // paragraph wraps over at least three. Each run's characters are its
    // value.
    let mut rows = 1;
    for pair in runs.windows(2) {
        let (a, b) = (pair[0].bounds().unwrap(), pair[1].bounds().unwrap());
        if b.y0 >= a.y1 - 1. {
            rows += 1;
        } else {
            assert!(b.y1 > a.y0 && b.x0 >= a.x1 - 1., "{a:?} then {b:?}");
        }
    }
    assert!(rows >= 3, "{rows} rows");
    for r in &runs {
        let value = r.value().unwrap();
        let lengths = r.character_lengths();
        assert_eq!(
            lengths.iter().map(|&l| usize::from(l)).sum::<usize>(),
            value.len()
        );
        assert_eq!(
            r.character_positions().map(<[f32]>::len),
            Some(lengths.len())
        );
        assert_eq!(r.character_widths().map(<[f32]>::len), Some(lengths.len()));
    }

    // Their word starts, in the paragraph's bytes, are the paragraph's.
    let mut at = 0;
    let mut starts = Vec::new();
    for r in &runs {
        let lengths = r.character_lengths();
        let offset = |c: usize| at + lengths[..c].iter().map(|&l| usize::from(l)).sum::<usize>();
        starts.extend(r.word_starts().iter().map(|&w| offset(usize::from(w))));
        at += r.value().unwrap().len();
    }
    assert_eq!(starts, word_starts(FIRST));

    // The link inside "rewriteable" starts no word, nor does the text after
    // it; the inline code and the link after a space each start one.
    let run_of = |parent: NodeId| -> Vec<&gpui_kit::accesskit::Node> {
        tree.text_runs(parent)
            .into_iter()
            .map(|r| tree.node(r).unwrap())
            .collect()
    };
    let write = run_of(node(&tree, Role::Link, "write"));
    assert_eq!(write.len(), 1);
    assert_eq!(write[0].value(), Some("write"));
    assert!(write[0].word_starts().is_empty());
    let docs = run_of(node(&tree, Role::Link, "the docs"));
    assert_eq!(
        docs.iter().map(|r| r.value().unwrap()).collect::<String>(),
        "the docs"
    );
    assert_eq!(docs[0].word_starts().first(), Some(&0));
    let code_at = FIRST.find("parse_args()").unwrap();
    assert!(starts.contains(&code_at));
}

#[test]
fn two_paragraphs_and_a_code_block_have_their_own_bounds_where_they_are_painted() {
    let mut cx = test_app();
    let (view, vcx) = open(&mut cx);
    let tree = tree(vcx);
    let first = node(&tree, Role::Paragraph, FIRST);
    let second = node(&tree, Role::Paragraph, "A second paragraph.");
    let code = tree.find_all(|n| n.role() == Role::Code);
    assert_eq!(code.len(), 1, "{}", tree.text());
    let bounds = |id: NodeId| tree.node(id).unwrap().bounds().unwrap();
    let (a, b, c) = (bounds(first), bounds(second), bounds(code[0]));

    // Top to bottom, apart, all inside the reply's text block.
    assert!(a.y1 <= b.y0 && b.y1 <= c.y0, "{a:?} {b:?} {c:?}");
    let block = text_block(&view, vcx);
    for r in [a, b, c] {
        assert!(contains(block, r), "{r:?} outside {block:?}");
    }
    // The first paragraph is several rows, the second one.
    assert!(a.height() > 2.5 * b.height(), "{a:?} {b:?}");
    // The code block's text sits inside its padding.
    assert!(c.x0 > a.x0, "{c:?} {a:?}");

    // Where they're painted: a click in the middle of a link node opens it.
    let scale = f64::from(vcx.update(|window, _| window.scale_factor()));
    for (label, url) in [
        ("write", "https://example.com/write"),
        ("the docs", "https://example.com/docs"),
    ] {
        let r = bounds(node(&tree, Role::Link, label));
        assert!(contains(a, r), "{label}: {r:?} outside {a:?}");
        let (x, y) = ((r.x0 + r.x1) / 2., (r.y0 + r.y1) / 2.);
        let at = point(px((x / scale) as f32), px((y / scale) as f32));
        vcx.simulate_mouse_move(at, None, Modifiers::default());
        vcx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
        draw(vcx);
        assert_eq!(vcx.opened_url().as_deref(), Some(url), "{label} at {r:?}");
    }
}
