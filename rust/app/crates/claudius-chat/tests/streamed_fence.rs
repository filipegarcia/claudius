//! U05s: a streaming reply's markdown is fed each delta as the view takes
//! it ([`MarkdownCache::feed`]), not at the frame that draws it. Through a
//! fenced code block that closes and one that never does: at every delta
//! the delta reaches the block's parsed state before anything draws, the
//! rows are a fresh build's and the state reads as a fresh parse of the
//! text shown; once the stream ends the window draws what a fresh view of
//! the same session draws, pixel for pixel, highlighting included.
#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_chat::fixture::{DEMO_START_MS, EventLine, FixtureTranscripts};
use claudius_chat::markdown::MarkdownCache;
use claudius_chat::rows::{AssistantBlock, Fold, Row, rows};
use claudius_chat::script::{self, Script};
use claudius_chat::{TranscriptSource, TranscriptView};
use claudius_gpui_theme::ThemeName;
use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext, px, size};
use gpui_kit::component::text::TextViewState;

/// Prose, a fenced block with a string and a block comment (state a line
/// carries to the next), prose.
const CLOSED: &str = "Here's the fix, then a note.\n\n```rust\n/// Doubles the even values.\nfn evens(xs: &[i32]) -> Vec<i32> {\n    let s = \"a string // not a comment\";\n    /* a block\n       comment */\n    xs.iter().filter(|x| *x % 2 == 0).map(|x| x * 2).collect()\n}\n```\n\nThat's **all** of it, with `evens` tested.";

/// A reply that stops inside its fence, mid-line.
const OPEN: &str = "Here's the start of it.\n\n```rust\nfn evens(xs: &[i32]) -> Vec<i32> {\n    /* still\n       open */\n    let tail = vec![1, 2";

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

/// A prompt, then `reply` streamed word by word (held back) and the turn's
/// result.
fn session(reply: &str) -> (Vec<EventLine>, Vec<EventLine>) {
    let mut s = Script::new("s", DEMO_START_MS);
    s.user("Fix it.").running(true);
    let history = s.take();
    s.stream("msg_fence", &script::word_chunks(reply), 16.0);
    s.result().running(false);
    (history, s.lines())
}

/// The reply's text block: its message, index and the text it shows.
fn reply_block(v: &TranscriptView) -> Option<(String, usize, Arc<str>)> {
    v.transcript().rows.iter().rev().find_map(|r| match r {
        Row::Assistant(m) => m.blocks.iter().find_map(|b| match b {
            AssistantBlock::Text {
                index, text, fold, ..
            } => Some((
                m.uuid.clone(),
                *index,
                match fold {
                    Fold::Folded { shown, .. } => shown.clone(),
                    _ => text.clone(),
                },
            )),
            _ => None,
        }),
        _ => None,
    })
}

fn draw(vcx: &mut VisualTestContext) {
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.refresh();
        let _ = window.draw(cx);
    });
}

/// A host for a bare cache's states.
struct Host;

#[test]
fn feed_brings_only_live_states_up_to_date_and_leaves_their_age() {
    let mut cx = test_app();
    let host = cx.new(|_| Host);
    let mut md = MarkdownCache::with_capacity(2);
    let (one, two): (Arc<str>, Arc<str>) = (Arc::from("Hello"), Arc::from("Hello, world"));
    host.update(&mut cx, |_, cx| {
        // No state: none is made.
        assert!(!md.feed("a", &one, cx));
        assert!(!md.contains("a"));
        assert_eq!(md.stats().created, 0);
        md.get("a", &one, cx);
        md.get("b", &one, cx);
        // A grown text appends its tail.
        assert!(md.feed("a", &two, cx));
        assert_eq!((md.stats().appended, md.stats().replaced), (1, 0));
        // Fed but not rendered since, "a" is still the oldest render: a
        // third block evicts it.
        md.get("c", &one, cx);
        md.evict(cx);
        assert!(!md.contains("a"));
        assert!(md.contains("b") && md.contains("c"));
        assert!(!md.feed("a", &two, cx));
        // Any other text replaces, and the render after has nothing left to
        // do.
        let bye: Arc<str> = Arc::from("Bye");
        assert!(md.feed("b", &bye, cx));
        assert_eq!((md.stats().appended, md.stats().replaced), (1, 1));
        md.get("b", &bye, cx);
        assert_eq!((md.stats().appended, md.stats().replaced), (1, 1));
        assert_eq!(md.stats().created, 3);
    });
}

/// Every delta of a stream: it reaches the block's state as the view takes
/// it, and once drawn the rows are a fresh build's and the state's text
/// (its plain copy, and the source it was parsed from) a fresh parse's;
/// how many events were fed.
fn streams_as_fresh((history, stream): (Vec<EventLine>, Vec<EventLine>)) -> usize {
    let mut cx = test_app();
    let src = Arc::new(FixtureTranscripts::new());
    src.insert_streaming("s", &history, stream);
    let source: Arc<dyn TranscriptSource> = src.clone();
    let (view, vcx) =
        cx.add_window_view(|_, cx| TranscriptView::new(source, "s", ThemeName::Dark, cx));
    vcx.simulate_resize(size(px(900.), px(700.)));
    draw(vcx);
    let (mut step, mut fed) = (0, 0);
    while src.advance("s") {
        step += 1;
        // Taken before anything draws: a grown block's live state has the
        // delta already.
        let taken = view.update(vcx, |v, cx| {
            let block = reply_block(v);
            let live = block
                .as_ref()
                .is_some_and(|(uuid, index, _)| v.markdown_state(uuid, *index).is_some());
            let brought = |v: &TranscriptView| {
                let s = v.markdown_stats();
                s.appended + s.replaced
            };
            let n = brought(v);
            v.refresh(cx);
            let grown = match (&block, reply_block(v)) {
                (Some((u0, i0, t0)), Some((u1, i1, t1))) => {
                    *u0 == u1 && *i0 == i1 && t1.len() > t0.len() && t1.starts_with(&**t0)
                }
                _ => false,
            };
            (live && grown, n, brought(v))
        });
        let (fed_now, before, after) = taken;
        if fed_now {
            assert_eq!(after, before + 1, "after event {step}");
            fed += 1;
        }
        draw(vcx);
        let (state, shown) = view.update(vcx, |v, _| {
            src.read("s", &mut |state| {
                assert_eq!(
                    *v.transcript(),
                    rows(state, v.options()),
                    "after event {step}"
                );
            });
            // The frame had nothing left to bring in.
            let s = v.markdown_stats();
            assert_eq!(s.appended + s.replaced, after, "after event {step}");
            let block = reply_block(v);
            let state = block
                .as_ref()
                .and_then(|(uuid, index, _)| v.markdown_state(uuid, *index));
            (state, block.map(|(_, _, shown)| shown))
        });
        match (state, shown) {
            (Some(state), Some(shown)) => assert_parses_as_fresh(vcx, &state, &shown, step),
            (None, Some(shown)) => {
                assert!(
                    shown.is_empty(),
                    "after event {step}: a drawn block has a state"
                )
            }
            _ => {}
        }
    }
    assert!(step > 10, "{step} events");
    fed
}

fn assert_parses_as_fresh(
    vcx: &mut VisualTestContext,
    state: &Entity<TextViewState>,
    shown: &Arc<str>,
    step: usize,
) {
    let fresh = vcx.update(|_, cx| cx.new(|cx| TextViewState::markdown(shown, cx)));
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let (got, want) = (
            state.read(cx).rendered_text(),
            fresh.read(cx).rendered_text(),
        );
        assert_eq!(got.source(), &**shown, "after event {step}");
        assert_eq!(got.as_str(), want.as_str(), "after event {step}");
    });
}

#[test]
fn a_streamed_fence_parses_as_fresh_at_every_delta() {
    let events = session(CLOSED).1.len();
    let fed = streams_as_fresh(session(CLOSED));
    assert!(fed > events / 2, "{fed} of {events} events fed");
}

#[test]
fn a_fence_that_never_closes_parses_as_fresh_at_every_delta() {
    let events = session(OPEN).1.len();
    let fed = streams_as_fresh(session(OPEN));
    assert!(fed > events / 2, "{fed} of {events} events fed");
}

/// A reply whose text is its third block, after a thinking block and a
/// tool call that streamed first.
#[test]
fn a_later_text_block_is_fed_too() {
    let mut s = Script::new("s", DEMO_START_MS);
    s.user("Look.").running(true);
    let history = s.take();
    s.stream_blocks(
        "msg_blocks",
        ("toolu_B", "Bash", serde_json::json!({"command": "ls"})),
        "toolu_none",
        12,
    );
    s.result().running(false);
    let fed = streams_as_fresh((history, s.lines()));
    // The text's deltas after its first (which replaces the empty text).
    assert!(fed >= 10, "{fed} fed");
}

/// Streamed through to its end, then drawn: the pixels a fresh view of the
/// finished session draws, in both themes. Skipped without Metal.
#[test]
fn a_streamed_fence_draws_as_a_fresh_view_once_done() {
    use claudius_gpui_theme::icons::IconAssets;
    use gpui::{AnyWindowHandle, Bounds, HeadlessAppContext, WindowBounds, WindowOptions};
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    if let Err(e) = MetalHeadlessRenderer::new() {
        // GF817: CI can ask for the pixels.
        let required = std::env::var_os("CLAUDIUS_REQUIRE_METAL").is_some();
        assert!(!required, "no Metal renderer: {e}");
        eprintln!("no Metal renderer ({e}): skipped");
        return;
    }
    fn open(
        cx: &mut HeadlessAppContext,
        src: &Arc<FixtureTranscripts>,
        theme: ThemeName,
    ) -> AnyWindowHandle {
        let source: Arc<dyn TranscriptSource> = src.clone();
        let (handle, _): (AnyWindowHandle, Entity<TranscriptView>) = cx
            .update(|cx| {
                gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds {
                            origin: Default::default(),
                            size: size(px(900.), px(700.)),
                        })),
                        focus: false,
                        show: false,
                        ..Default::default()
                    },
                    cx,
                    |_, cx| {
                        cx.new(|cx| {
                            let mut v = TranscriptView::new(source, "s", theme, cx);
                            v.set_now(DEMO_START_MS + 3_600_000.0, cx);
                            v
                        })
                    },
                )
            })
            .expect("the window");
        handle
    }
    fn draw(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) {
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .expect("the window");
    }
    for theme in [ThemeName::Dark, ThemeName::Light] {
        for (name, reply) in [("closed", CLOSED), ("open", OPEN)] {
            let mut cx = HeadlessAppContext::with_platform(
                Arc::new(AppleTextSystem::new()),
                Arc::new(IconAssets),
                || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
            );
            cx.update(|cx| {
                gpui_kit::init(cx);
                claudius_gpui_theme::init(theme, cx);
            });
            let (history, stream) = session(reply);
            let all: Vec<EventLine> = history.iter().chain(&stream).cloned().collect();
            let streamed = Arc::new(FixtureTranscripts::new());
            streamed.insert_streaming("s", &history, stream);
            let live = open(&mut cx, &streamed, theme);
            draw(&mut cx, live);
            while streamed.advance("s") {
                draw(&mut cx, live);
            }
            let done = Arc::new(FixtureTranscripts::new());
            done.insert("s", &all);
            let fresh = open(&mut cx, &done, theme);
            for _ in 0..4 {
                draw(&mut cx, live);
                draw(&mut cx, fresh);
            }
            let got = cx.capture_screenshot(live).expect("a screenshot");
            let want = cx.capture_screenshot(fresh).expect("a screenshot");
            assert_eq!(got.dimensions(), want.dimensions(), "{name} in {theme:?}");
            let off = got
                .pixels()
                .zip(want.pixels())
                .filter(|(a, b)| a != b)
                .count();
            assert_eq!(off, 0, "{name} in {theme:?}: {off} pixels differ");
            // Something drew: the code block's own background is there.
            let distinct: std::collections::HashSet<_> = got.pixels().map(|p| p.0).collect();
            assert!(distinct.len() > 8, "{name} in {theme:?}: a blank frame");
        }
    }
}
