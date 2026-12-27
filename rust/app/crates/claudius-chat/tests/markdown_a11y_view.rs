//! U22f: the transcript view and its text blocks' accessibility nodes, in a
//! headless GPUI window (`TestAppContext`, CoreText).
//!
//! GPUI's headless windows never report an assistive technology, so the
//! nodes are never pushed here (the push itself, the tree VoiceOver gets
//! and a `Click` arriving from it can't be asserted headless). What is:
//!
//! - nothing is built while nobody reads the transcript with one;
//! - with [`TranscriptView::set_a11y_always`], each drawn text block has
//!   the plan of the text it shows, built once, and built again only for
//!   the block whose text changed (every delta of a streaming reply), not
//!   on a redraw, a hover or another row's change;
//! - turning the nodes on moves nothing on screen;
//! - a link node's `Click` ([`link_click`]) opens exactly what a click on
//!   the link opens, through the transcript's `on_link_click`.
#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_chat::fixture::{DEMO_START_MS, EventLine, FixtureTranscripts};
use claudius_chat::markdown::{A11yStats, CAPACITY, TOO_DEEP_NOTE};
use claudius_chat::markdown_a11y::{blocks, encode, plain};
use claudius_chat::rows::{AssistantBlock, Fold, Row, UserSegment};
use claudius_chat::script::{self, Script};
use claudius_chat::view::link_click;
use claudius_chat::{TranscriptSource, TranscriptView};
use claudius_gpui_theme::ThemeName;
use gpui::{
    Bounds, Entity, ListOffset, Modifiers, MouseButton, Pixels, SharedString, TestAppContext,
    VisualTestContext, px, size,
};
use gpui_kit::accesskit::Role;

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

fn open<'a>(
    cx: &'a mut TestAppContext,
    src: &Arc<FixtureTranscripts>,
    session: &'static str,
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    let source: Arc<dyn TranscriptSource> = src.clone();
    let (view, vcx) =
        cx.add_window_view(|_, cx| TranscriptView::new(source, session, ThemeName::Dark, cx));
    vcx.simulate_resize(size(px(900.), px(1400.)));
    draw(vcx);
    (view, vcx)
}

/// A finished turn, then a prompt and `reply` streamed word by word (held
/// back) with the turn's result.
fn session(reply: &str) -> (Vec<EventLine>, Vec<EventLine>) {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Write the notes.").running(true);
    s.text(
        "msg_first",
        "# Notes\n\n1. One\n2. Two\n\n| A | B |\n|---|---|\n| 1 | 2 |",
    );
    s.result().running(false);
    s.user("And [the link](https://example.com/prompt)?")
        .running(true);
    let history = s.take();
    s.stream("msg_stream", &script::word_chunks(reply), 16.0);
    s.result().running(false);
    (history, s.lines())
}

const REPLY: &str = "## Streaming\n\nEach delta grows *this* reply, with a [link](https://example.com/reply) and a list:\n\n- one\n- two\n\n```rust\nfn main() {}\n```\n\nDone.";

/// Every text block the rows show: its markdown cache key, the text shown
/// and whether math is on.
fn text_blocks(v: &TranscriptView) -> Vec<(String, Arc<str>, bool)> {
    let shown = |kind: &str, uuid: &str, index: usize, text: &Arc<str>, fold: &Fold| match fold {
        Fold::Folded { shown, .. } => (format!("fold:{kind}:{uuid}:{index}"), shown.clone()),
        _ => (format!("{kind}:{uuid}:{index}"), text.clone()),
    };
    let mut out = Vec::new();
    for row in &v.transcript().rows {
        match row {
            Row::User(u) => {
                for (n, seg) in u.body.iter().enumerate() {
                    if let UserSegment::Markdown {
                        text,
                        fold,
                        too_deep: false,
                    } = seg
                    {
                        let (key, text) = shown("u", &u.uuid, n, text, fold);
                        out.push((key, text, false));
                    }
                }
            }
            Row::Assistant(m) => {
                for b in &m.blocks {
                    if let AssistantBlock::Text {
                        index,
                        text,
                        fold,
                        too_deep: false,
                        math,
                    } = b
                    {
                        let (key, text) = shown("t", &m.uuid, *index, text, fold);
                        out.push((key, text, *math));
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn stats(view: &Entity<TranscriptView>, vcx: &mut VisualTestContext) -> A11yStats {
    view.read_with(vcx, |v, _| v.a11y_stats())
}

/// The plans of the chrome's texts that showed so far (U22f4a: the working
/// row's line and tip, a streaming reply's "streaming…"). Each text stays
/// the same, so each was built once, as it first showed.
fn chrome_plans(view: &Entity<TranscriptView>, vcx: &mut VisualTestContext) -> usize {
    view.read_with(vcx, |v, _| {
        let mut keys = vec!["working/label".to_owned(), "working/tip".to_owned()];
        for r in &v.transcript().rows {
            if let Row::Assistant(m) = r {
                keys.push(format!("head:{}/streaming", m.uuid));
            }
        }
        keys.iter().filter(|k| v.a11y_plan(k).is_some()).count()
    })
}

/// [`stats`] of the text blocks alone: less the chrome's plans.
fn block_stats(view: &Entity<TranscriptView>, vcx: &mut VisualTestContext) -> A11yStats {
    let (s, chrome) = (stats(view, vcx), chrome_plans(view, vcx));
    A11yStats {
        live: s.live - chrome,
        built: s.built - chrome,
        ..s
    }
}

/// Every drawn text block's plan is the plan of the text it shows.
fn assert_plans_current(view: &Entity<TranscriptView>, vcx: &mut VisualTestContext) -> usize {
    view.read_with(vcx, |v, _| {
        let mut live = 0;
        for (key, text, math) in text_blocks(v) {
            if let Some(plan) = v.a11y_plan(&key) {
                live += 1;
                assert_eq!(*plan, encode(&blocks(&text, math)), "{key}");
            }
        }
        live
    })
}

#[test]
fn nothing_is_built_while_no_assistive_technology_is_connected() {
    let mut cx = test_app();
    let src = Arc::new(FixtureTranscripts::new());
    let (history, stream) = session(REPLY);
    src.insert_streaming("s", &history, stream);
    let (view, vcx) = open(&mut cx, &src, "s");
    while src.advance("s") {
        draw(vcx);
    }
    draw(vcx);
    assert_eq!(stats(&view, vcx), A11yStats::default());
    assert_eq!(assert_plans_current(&view, vcx), 0);
    // The markdown itself was drawn.
    assert!(view.read_with(vcx, |v, _| v.markdown_stats().created) >= 3);
}

#[test]
fn a_blocks_nodes_are_built_when_its_text_changes_and_not_otherwise() {
    let mut cx = test_app();
    let src = Arc::new(FixtureTranscripts::new());
    let (history, stream) = session(REPLY);
    src.insert_streaming("s", &history, stream);
    let (view, vcx) = open(&mut cx, &src, "s");
    view.update(vcx, |v, cx| v.set_a11y_always(true, cx));
    draw(vcx);

    // The three blocks on screen (the first prompt, its reply, the second
    // prompt), each built once. (The working row's texts are built too.)
    assert_eq!(chrome_plans(&view, vcx), 2);
    let first = block_stats(&view, vcx);
    assert_eq!((first.live, first.built), (3, 3));
    assert_eq!(assert_plans_current(&view, vcx), 3);
    let prompt = view.read_with(vcx, |v, _| text_blocks(v)[2].0.clone());
    let plan = view
        .read_with(vcx, |v, _| v.a11y_plan(&prompt))
        .expect("the prompt's plan");
    assert_eq!(plan.links().len(), 1);
    assert_eq!(plan.links()[0].1.as_ref(), "https://example.com/prompt");
    assert_eq!(plan.nodes()[0].role(), Role::Paragraph);

    // Drawn again, hovered, ticked: every block finds its plan.
    for _ in 0..3 {
        draw(vcx);
    }
    let key = view.read_with(vcx, |v, _| v.transcript().rows[0].key());
    view.update(vcx, |v, cx| v.set_hovered(&key, true, cx));
    draw(vcx);
    view.update(vcx, |v, cx| v.set_now(DEMO_START_MS + 9e6, cx));
    draw(vcx);
    let idle = block_stats(&view, vcx);
    assert_eq!((idle.live, idle.built), (3, 3));
    assert!(idle.reused >= first.reused + 15, "{idle:?} after {first:?}");

    // The reply streams: a delta that changes its text brings that block's
    // nodes up to date, once, and no other block's: built as it first
    // shows (empty, then with its first words: growing from nothing is a
    // new text, as for the parsed states), then extended, its open part
    // parsed again (U22f2), each time to the plan a whole build makes.
    let work = |s: A11yStats| s.built + s.extended;
    let (mut deltas, mut done) = (0, work(idle));
    let mut last_text: Option<Arc<str>> = None;
    while src.advance("s") {
        draw(vcx);
        let reply = view.read_with(vcx, |v, _| text_blocks(v).get(3).cloned());
        let now = block_stats(&view, vcx);
        let grew = reply.as_ref().map(|r| &r.1) != last_text.as_ref();
        if grew {
            deltas += 1;
            assert_eq!(work(now), done + 1, "one build for a grown reply");
        } else {
            assert_eq!(work(now), done, "no build without new text");
        }
        done = work(now);
        last_text = reply.map(|r| r.1);
        assert_plans_current(&view, vcx);
    }
    assert!(deltas > 15, "the reply streamed in {deltas} deltas");
    let streamed = block_stats(&view, vcx);
    assert_eq!(
        (streamed.built, streamed.extended),
        (idle.built + 2, idle.extended + deltas - 2),
        "built as it shows, then extended"
    );
    assert_eq!(chrome_plans(&view, vcx), 3, "and its \"streaming…\"");
    assert_eq!(block_stats(&view, vcx).live, 4);
    assert_eq!(assert_plans_current(&view, vcx), 4);

    // The finished reply's nodes: the heading first, and its link.
    let (key, text, _) = view.read_with(vcx, |v, _| text_blocks(v)[3].clone());
    assert_eq!(&*text, REPLY);
    let plan = view.read_with(vcx, |v, _| v.a11y_plan(&key)).unwrap();
    assert_eq!(plan.nodes()[0].role(), Role::Heading);
    assert_eq!(plan.nodes()[0].label(), Some("Streaming"));
    assert_eq!(plan.links()[0].1.as_ref(), "https://example.com/reply");

    // Off again: the next frames ask for nothing.
    view.update(vcx, |v, cx| v.set_a11y_always(false, cx));
    let before = stats(&view, vcx);
    draw(vcx);
    draw(vcx);
    assert_eq!(stats(&view, vcx), before);
}

#[test]
fn a_blocks_formulas_follow_its_math_flag() {
    let mut cx = test_app();
    let src = Arc::new(FixtureTranscripts::new());
    // A prompt's `math` fence is code (`<Markdown math={false}>`); a
    // reply's formula is typeset, so it is the math plugin's node.
    src.insert(
        "s",
        &script::turn(
            "s",
            DEMO_START_MS,
            "Typeset this:\n\n```math\ne^x\n```",
            "So $$x^2$$ holds.",
        ),
    );
    let (view, vcx) = open(&mut cx, &src, "s");
    view.update(vcx, |v, cx| v.set_a11y_always(true, cx));
    draw(vcx);
    assert_eq!(assert_plans_current(&view, vcx), 2);
    let blocks = view.read_with(vcx, |v, _| text_blocks(v));
    assert_eq!((blocks[0].2, blocks[1].2), (false, true));
    let plan = |key: &str, vcx: &mut VisualTestContext| {
        view.read_with(vcx, |v, _| v.a11y_plan(key))
            .expect("a plan")
    };
    let prompt = plan(&blocks[0].0, vcx);
    let code: Vec<_> = prompt
        .nodes()
        .iter()
        .filter(|n| n.role() == Role::Code)
        .collect();
    assert_eq!(code.len(), 1);
    assert_eq!(code[0].label(), Some("Code, math"));
    let reply = plan(&blocks[1].0, vcx);
    assert_eq!(reply.nodes()[0].value(), Some("So x^2 holds."));
}

#[test]
fn plans_past_the_capacity_are_dropped_as_the_list_scrolls() {
    let mut cx = test_app();
    let src = Arc::new(FixtureTranscripts::new());
    src.insert("s", &script::synthetic("s", 900, DEMO_START_MS));
    let (view, vcx) = open(&mut cx, &src, "s");
    view.update(vcx, |v, cx| v.set_a11y_always(true, cx));
    let rows = view.read_with(vcx, |v, _| v.transcript().rows.len());
    assert!(rows > 300, "{rows} rows");
    for item_ix in (0..rows).step_by(5) {
        view.read_with(vcx, |v, _| {
            v.list_state().scroll_to(ListOffset {
                item_ix,
                offset_in_item: px(0.),
            })
        });
        draw(vcx);
    }
    let end = stats(&view, vcx);
    assert!(end.built > 2 * CAPACITY, "{end:?}");
    assert_eq!(end.live, CAPACITY);
}

#[test]
fn a_too_deep_message_is_its_plain_text_and_the_note() {
    let mut cx = test_app();
    let deep = format!("{}deep", "> ".repeat(80));
    let src = Arc::new(FixtureTranscripts::new());
    src.insert("s", &script::turn("s", DEMO_START_MS, "Nest it.", &deep));
    let (view, vcx) = open(&mut cx, &src, "s");
    view.update(vcx, |v, cx| v.set_a11y_always(true, cx));
    draw(vcx);
    let (uuid, index) = view.read_with(vcx, |v, _| {
        v.transcript()
            .rows
            .iter()
            .find_map(|r| match r {
                Row::Assistant(m) => m.blocks.iter().find_map(|b| match b {
                    AssistantBlock::Text {
                        index,
                        too_deep: true,
                        ..
                    } => Some((m.uuid.clone(), *index)),
                    _ => None,
                }),
                _ => None,
            })
            .expect("the too-deep reply")
    });
    let plan = view
        .read_with(vcx, |v, _| v.a11y_plan(&format!("plain:t:{uuid}:{index}")))
        .expect("the plain block's plan");
    assert_eq!(*plan, encode(&plain(&deep, Some(TOO_DEEP_NOTE))));
    assert_eq!(plan.nodes()[0].value(), Some(deep.as_str()));
    assert_eq!(plan.nodes()[2].value(), Some(TOO_DEEP_NOTE));
}

#[test]
fn turning_the_nodes_on_moves_nothing() {
    let mut cx = test_app();
    let src = Arc::new(FixtureTranscripts::new());
    src.insert("s", &script::markdown_turn("s", DEMO_START_MS));
    let (view, vcx) = open(&mut cx, &src, "s");
    let bounds =
        |view: &Entity<TranscriptView>, vcx: &mut VisualTestContext| -> Vec<Bounds<Pixels>> {
            view.read_with(vcx, |v, cx| {
                v.transcript()
                    .rows
                    .iter()
                    .filter_map(|r| match r {
                        Row::Assistant(m) => v.markdown_state(&m.uuid, 0),
                        _ => None,
                    })
                    .map(|s| s.read(cx).bounds())
                    .collect()
            })
        };
    let off = bounds(&view, vcx);
    assert_eq!(off.len(), 1);
    assert!(off[0].size.height > px(300.), "{off:?}");
    view.update(vcx, |v, cx| v.set_a11y_always(true, cx));
    draw(vcx);
    assert_eq!(stats(&view, vcx).built, 2);
    assert_eq!(bounds(&view, vcx), off);
}

#[test]
fn a_link_nodes_click_opens_what_a_click_on_the_link_opens() {
    let mut cx = test_app();
    let src = Arc::new(FixtureTranscripts::new());
    src.insert(
        "s",
        &script::turn(
            "s",
            DEMO_START_MS,
            "Where?",
            "[the docs](https://example.com/docs?a=1#frag)",
        ),
    );
    let (view, vcx) = open(&mut cx, &src, "s");
    view.update(vcx, |v, cx| v.set_a11y_always(true, cx));
    draw(vcx);
    assert_eq!(vcx.opened_url(), None);

    // What the mouse opens: a left click on the link's text.
    let state = view
        .read_with(vcx, |v, _| {
            v.transcript().rows.iter().find_map(|r| match r {
                Row::Assistant(m) => v.markdown_state(&m.uuid, 0),
                _ => None,
            })
        })
        .expect("the reply's markdown");
    let b = state.read_with(vcx, |s, _| s.bounds());
    let at = gpui::point(b.origin.x + px(12.), b.origin.y + b.size.height / 2.);
    vcx.simulate_mouse_move(at, None, Modifiers::default());
    vcx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
    vcx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
    draw(vcx);
    let by_mouse = vcx.opened_url();
    assert_eq!(
        by_mouse.as_deref(),
        Some("https://example.com/docs?a=1#frag")
    );

    // The node's Click: the plan's URL for the link, through `link_click`.
    let key = view.read_with(vcx, |v, _| text_blocks(v)[1].0.clone());
    let plan = view.read_with(vcx, |v, _| v.a11y_plan(&key)).unwrap();
    let (node, url) = plan.links()[0].clone();
    assert_eq!(plan.nodes()[node].label(), Some("the docs"));
    // (Another URL than the mouse's, to see this call's own effect.)
    let other = SharedString::from("mailto:someone@example.com");
    vcx.update(|window, cx| link_click(&other, window, cx));
    assert_eq!(
        vcx.opened_url().as_deref(),
        Some("mailto:someone@example.com")
    );
    vcx.update(|window, cx| link_click(&url, window, cx));
    assert_eq!(vcx.opened_url(), by_mouse);
}

/// CC 2.1.353: an autolink with Japanese text glued to its port ends at
/// the port, in the drawn text (gpui-base's parse) and in the node the
/// accessibility tree gives it (`markdown_a11y::parse`).
#[test]
fn cc_2_1_353_a_link_ends_at_the_port_cjk_text_follows() {
    let mut cx = test_app();
    let src = Arc::new(FixtureTranscripts::new());
    src.insert(
        "s",
        &script::turn(
            "s",
            DEMO_START_MS,
            "Where is it running?",
            "http://localhost:3000\u{3067}\u{52d5}\u{3044}\u{3066}\u{3044}\u{307e}\u{3059}",
        ),
    );
    let (view, vcx) = open(&mut cx, &src, "s");
    view.update(vcx, |v, cx| v.set_a11y_always(true, cx));
    draw(vcx);

    let state = view
        .read_with(vcx, |v, _| {
            v.transcript().rows.iter().find_map(|r| match r {
                Row::Assistant(m) => v.markdown_state(&m.uuid, 0),
                _ => None,
            })
        })
        .expect("the reply's markdown");
    let b = state.read_with(vcx, |s, _| s.bounds());
    let at = gpui::point(b.origin.x + px(12.), b.origin.y + b.size.height / 2.);
    vcx.simulate_mouse_move(at, None, Modifiers::default());
    vcx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
    vcx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
    draw(vcx);
    assert_eq!(vcx.opened_url().as_deref(), Some("http://localhost:3000"));

    let key = view.read_with(vcx, |v, _| text_blocks(v)[1].0.clone());
    let plan = view.read_with(vcx, |v, _| v.a11y_plan(&key)).unwrap();
    let (node, url) = plan.links()[0].clone();
    assert_eq!(url.as_ref(), "http://localhost:3000");
    assert_eq!(plan.nodes()[node].label(), Some("http://localhost:3000"));
}
