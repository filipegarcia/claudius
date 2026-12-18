//! U05c's transcript parity in a headless GPUI window (`TestAppContext`,
//! CoreText): the latest prompt sticks to the top while its turn scrolls
//! under it, a bubble's time shows on hover when timestamps are off, an
//! attached image is a thumbnail, a message nested too deeply is plain
//! text, the compaction lists the tools used before it, and the rate-limit
//! pill carries its lines. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_chat::TranscriptView;
use claudius_chat::fixture::{DEMO_START_MS, FixtureTranscripts};
use claudius_chat::markdown::TOO_DEEP_NOTE;
use claudius_chat::markdown_a11y::{blocks, dump, encode, plain};
use claudius_chat::rate_limit::{Levers, PURCHASE_CREDITS_URL};
use claudius_chat::rows::{AssistantBlock, Fold, Pill, Row, UserSegment};
use claudius_chat::script::{self, Script};
use claudius_chat::verbose::Verbose;
use claudius_chat::view::PillAction;
use claudius_gpui_theme::ThemeName;
use gpui::{
    Entity, FollowMode, ListOffset, Modifiers, ScrollDelta, ScrollEvent, ScrollSource,
    TestAppContext, TestDispatcher, TouchPhase, VisualTestContext, point, px, size,
};
use gpui_apple::AppleTextSystem;

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    cx
}

fn open<'a>(
    app: &'a mut TestAppContext,
    lines: &[claudius_chat::fixture::EventLine],
    height: f32,
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    let src = FixtureTranscripts::new();
    src.insert("s", lines);
    open_source(app, Arc::new(src), height)
}

fn open_source(
    app: &mut TestAppContext,
    src: Arc<FixtureTranscripts>,
    height: f32,
) -> (Entity<TranscriptView>, &mut VisualTestContext) {
    let source: Arc<dyn claudius_chat::TranscriptSource> = src;
    let (view, cx) = app.add_window_view(|_, cx| {
        let mut v = TranscriptView::new(source, "s", ThemeName::Dark, cx);
        v.set_now(DEMO_START_MS + 3_600_000.0, cx);
        v
    });
    cx.simulate_resize(size(px(900.), px(height)));
    settle(cx);
    (view, cx)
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

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn wheel(cx: &mut VisualTestContext, dy: f32) {
    let b = cx
        .debug_bounds("transcript")
        .expect("the transcript is drawn");
    cx.simulate_event(ScrollEvent {
        position: b.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    settle(cx);
}

fn update<R>(
    view: &Entity<TranscriptView>,
    cx: &mut VisualTestContext,
    f: impl FnOnce(&mut TranscriptView, &mut gpui::Context<TranscriptView>) -> R,
) -> R {
    let r = cx.update(|_, cx| view.update(cx, f));
    settle(cx);
    r
}

fn read<R>(
    view: &Entity<TranscriptView>,
    cx: &mut VisualTestContext,
    f: impl FnOnce(&TranscriptView) -> R,
) -> R {
    cx.update(|_, cx| f(view.read(cx)))
}

/// Puts row `ix` at the top of the viewport.
fn scroll_to_row(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, ix: usize) {
    update(view, cx, |v, _| {
        v.list_state().set_follow_mode(FollowMode::Normal);
        v.list_state().scroll_to(ListOffset {
            item_ix: ix,
            offset_in_item: px(0.),
        });
    });
}

fn parity() -> Vec<claudius_chat::fixture::EventLine> {
    script::parity_turns("s", DEMO_START_MS)
}

fn pinned_row(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> usize {
    read(view, cx, |v| v.pinned().expect("a pinned prompt").0.row)
}

#[test]
fn the_latest_prompt_sticks_to_the_top_while_its_turn_scrolls_under_it() {
    let mut app = app();
    let (view, cx) = open(&mut app, &parity(), 600.);
    // At the bottom the reply under the image prompt fills the viewport.
    let (g, stuck) = read(&view, cx, |v| v.pinned()).expect("pinned");
    assert!(stuck, "{g:?}");
    assert!(drawn(cx, "sticky-prompt"));
    let rows = read(&view, cx, |v| v.transcript().rows.clone());
    assert!(matches!(&rows[g.row], Row::User(u) if u.pinned));
    assert!(matches!(&rows[g.row + 1], Row::Assistant(_)));
    // Its own row in view: in the flow, not stuck.
    scroll_to_row(&view, cx, g.row);
    assert_eq!(read(&view, cx, |v| v.pinned().map(|p| p.1)), Some(false));
    assert!(!drawn(cx, "sticky-prompt"));
    assert!(drawn(cx, "pinned-flow"));
    // A few pixels past its top: it sticks.
    wheel(cx, -30.);
    assert_eq!(read(&view, cx, |v| v.pinned().map(|p| p.1)), Some(true));
    assert!(drawn(cx, "sticky-prompt"));
    // An earlier turn at the top: released.
    scroll_to_row(&view, cx, 0);
    assert!(!drawn(cx, "sticky-prompt"));
}

#[test]
fn a_new_prompt_takes_the_pin_from_the_last_one() {
    let mut app = app();
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("First question");
    s.text("msg_1", "First answer.");
    let history = s.take();
    s.user("Second question");
    let src = Arc::new(FixtureTranscripts::new());
    src.insert_streaming("s", &history, s.lines());
    let (view, cx) = open_source(&mut app, src.clone(), 600.);
    let prompt = |view: &Entity<TranscriptView>, cx: &mut VisualTestContext| {
        read(view, cx, |v| {
            let (g, _) = v.pinned().expect("a pinned prompt");
            match &v.transcript().rows[g.row] {
                Row::User(u) if u.pinned => format!("{:?}", u.body),
                r => panic!("the pin is on {r:?}"),
            }
        })
    };
    assert!(prompt(&view, cx).contains("First question"));
    src.advance("s");
    settle(cx);
    assert!(prompt(&view, cx).contains("Second question"));
}

#[test]
fn the_sticky_prompt_is_capped_at_a_fifth_of_the_window() {
    let mut app = app();
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    let long: String = (0..60)
        .map(|i| format!("Line {i} of the prompt.\n"))
        .collect();
    s.user(&long);
    let reply: String = (0..80).map(|i| format!("{i}. a step\n")).collect();
    s.text("msg_L", &reply);
    let (_, cx) = open(&mut app, &s.lines(), 800.);
    let b = cx
        .debug_bounds("sticky-prompt")
        .expect("stuck at the bottom");
    assert!(
        b.size.height <= px(160.5),
        "max-h-[20vh] of 800: {:?}",
        b.size
    );
}

#[test]
fn a_hidden_stamp_shows_while_its_row_is_hovered() {
    let mut app = app();
    let (view, cx) = open(&mut app, &script::code_turn("s", DEMO_START_MS), 900.);
    // `showMessageTimestamps` defaults on: both times show, no hover.
    assert!(drawn(cx, "user-stamp"));
    assert!(drawn(cx, "assistant-stamp"));
    update(&view, cx, |v, cx| v.set_show_timestamps(false, cx));
    assert!(drawn(cx, "user-stamp-hidden"), "keeps its place");
    assert!(!drawn(cx, "user-stamp"));
    assert!(drawn(cx, "assistant-stamp-hidden"));
    let bubble = cx.debug_bounds("user-bubble").expect("the prompt");
    cx.simulate_mouse_move(bubble.center(), None, Modifiers::none());
    settle(cx);
    assert!(drawn(cx, "user-stamp"));
    assert!(drawn(cx, "assistant-stamp-hidden"), "only the hovered row");
    let reply = cx.debug_bounds("assistant-message").expect("the reply");
    cx.simulate_mouse_move(reply.center(), None, Modifiers::none());
    settle(cx);
    assert!(drawn(cx, "assistant-stamp"));
    assert!(drawn(cx, "user-stamp-hidden"));
    // Ultra-verbose always shows them, with seconds.
    update(&view, cx, |v, cx| v.set_verbose(Verbose::UltraVerbose, cx));
    assert!(drawn(cx, "user-stamp"));
    let stamp = read(&view, cx, |v| v.stamp(Some(DEMO_START_MS))).expect("a stamp");
    assert!(stamp.always);
    assert_eq!(stamp.text.matches(':').count(), 2, "{}", stamp.text);
    update(&view, cx, |v, cx| v.set_verbose(Verbose::Normal, cx));
    let stamp = read(&view, cx, |v| v.stamp(Some(DEMO_START_MS))).expect("a stamp");
    assert!(!stamp.always);
    assert_eq!(stamp.text.matches(':').count(), 1, "{}", stamp.text);
    assert!(stamp.full.contains(", 20"), "with the year: {}", stamp.full);
}

#[test]
fn an_attached_image_is_a_thumbnail_with_its_number() {
    let mut app = app();
    let (view, cx) = open(&mut app, &parity(), 700.);
    let p = pinned_row(&view, cx);
    let rows = read(&view, cx, |v| v.transcript().rows.clone());
    let Row::User(u) = &rows[p] else {
        panic!("the image prompt")
    };
    assert!(
        matches!(&u.body[0], UserSegment::Images { parts } if parts.len() == 3),
        "{:?}",
        u.body
    );
    scroll_to_row(&view, cx, p);
    let thumb = cx.debug_bounds("user-thumb").expect("a thumbnail");
    // The 48 px image and its caption under it.
    assert!(
        thumb.size.width >= px(48.) && thumb.size.height > px(48.),
        "{thumb:?}"
    );
    assert!(drawn(cx, "user-images"));
    // The decoded PNG is painted in it.
    let image = cx.debug_bounds("user-thumb-image").expect("the image");
    assert!(thumb.contains(&image.center()), "{image:?} in {thumb:?}");
}

/// Renders a reply nested `depth` quotes deep; whether it fell back to
/// plain text.
fn nested_fallback(depth: usize) -> bool {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Nest it.");
    s.text("msg_D", &format!("{}deep", "> ".repeat(depth)));
    let mut app = app();
    let (_, cx) = open(&mut app, &s.lines(), 900.);
    drawn(cx, "markdown-plain-fallback")
}

#[test]
fn a_message_nested_too_deeply_is_plain_text_with_the_note() {
    // Past the cap the parser never sees it (with it, 80 quotes overflow
    // a test thread's 2 MB stack).
    assert!(nested_fallback(65));
    assert!(nested_fallback(3000));
    assert!(!nested_fallback(8));
}

/// `cc-parity-2.1.291-chat-surface` :131-153 (U21p): the spec's own two
/// replies, a short list and a quote, then quotes 2500 deep. The deep one
/// is its text with the note under it, read from the block's accessibility
/// nodes (U22f: the text the view shows); the reply before it still
/// formats.
#[test]
fn the_spec_s_deep_reply_is_its_text_and_the_note_and_the_one_before_formats() {
    let normal = "A normal reply with a short list:\n\n- one\n  - two\n\n> a quote";
    let deep = format!("{} the innermost quote", ">".repeat(2500));
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.text("msg_a-normal", normal);
    s.text("msg_a-deep", &deep);
    let mut app = app();
    let (view, cx) = open(&mut app, &s.lines(), 1600.);
    update(&view, cx, |v, cx| v.set_a11y_always(true, cx));
    // Each reply's text block: its plan's key, whether it fell back, its
    // text.
    let texts: Vec<(String, bool, String)> = read(&view, cx, |v| {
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
                        index,
                        fold,
                        text,
                        too_deep,
                        ..
                    } => {
                        assert!(matches!(fold, Fold::Whole), "{fold:?}");
                        let key = format!("t:{}:{index}", m.uuid);
                        let key = if *too_deep {
                            format!("plain:{key}")
                        } else {
                            key
                        };
                        Some((key, *too_deep, text.to_string()))
                    }
                    _ => None,
                })
            })
            .collect()
    });
    let [
        (normal_key, false, normal_text),
        (deep_key, true, deep_text),
    ] = &texts[..]
    else {
        panic!("{texts:?}")
    };
    assert_eq!(normal_text, normal);
    assert_eq!(deep_text, &deep);
    // :145: the fallback is drawn, once.
    assert!(drawn(cx, "markdown-plain-fallback"));
    // :146-147: the innermost quote's words, and the note under them.
    let plan = read(&view, cx, |v| v.a11y_plan(deep_key)).expect("the fallback's nodes");
    assert_eq!(*plan, encode(&plain(&deep, Some(TOO_DEEP_NOTE))));
    let text = plan.nodes()[0].value().expect("the text");
    assert!(text.ends_with(" the innermost quote"), "{text}");
    let note = plan.nodes()[2].value().expect("the note");
    assert!(
        note.contains("nests lists or quotes too deeply to format"),
        "{note}"
    );
    // :149-150: the ordinary reply still goes through the markdown parser:
    // a quote and the nested list's "two".
    let plan = read(&view, cx, |v| v.a11y_plan(normal_key)).expect("the reply's nodes");
    let parsed = blocks(normal, false);
    assert_eq!(*plan, encode(&parsed));
    let tree = dump(&parsed);
    assert!(tree.lines().any(|l| l.trim() == "quote"), "{tree}");
    assert!(tree.contains("a quote"), "{tree}");
    assert!(
        tree.lines().filter(|l| l.trim() == "item").count() >= 2,
        "{tree}"
    );
    assert!(tree.contains("two"), "{tree}");
}

#[test]
fn a_message_at_the_cap_formats_on_a_main_thread_sized_stack() {
    // 64 quotes still go to the parser: in a debug build that takes more
    // than a test thread's 2 MB but fits the 8 MB the app's main thread
    // has on macOS.
    let t = std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(|| nested_fallback(64))
        .expect("a thread");
    assert!(!t.join().expect("no overflow"));
}

#[test]
fn an_expanded_compaction_lists_the_tools_used_before_it() {
    let mut app = app();
    let (view, cx) = open(&mut app, &parity(), 1600.);
    let uuid = read(&view, cx, |v| {
        v.transcript().rows.iter().find_map(|r| match r {
            Row::System(s) => match &s.pill {
                Pill::Compaction { tools, summary, .. } => {
                    assert_eq!(tools, &["Bash", "Edit", "Read"]);
                    assert!(!summary.as_deref().unwrap().contains("tools-used"));
                    Some(s.uuid.clone())
                }
                _ => None,
            },
            _ => None,
        })
    })
    .expect("the compaction");
    scroll_to_row(&view, cx, 0);
    assert!(!drawn(cx, "compact-summary-tools"));
    update(&view, cx, |v, cx| v.toggle(format!("pill:{uuid}"), cx));
    assert!(drawn(cx, "compact-summary-body"));
    assert!(drawn(cx, "compact-summary-tools"));
}

#[test]
fn the_rate_limit_pills_carry_their_lines_and_links() {
    let mut app = app();
    let (view, cx) = open(&mut app, &parity(), 900.);
    // The soft warning: its reset clock, extra usage on, and only the
    // threshold chip (no levers set).
    for sel in [
        "rate-limit-resets",
        "rate-limit-overage",
        "rate-limit-extra-usage-on",
        "rate-limit-burn",
        "rate-limit-threshold",
        "rate-limit-credits",
        "rate-limit-buy-credits-link",
    ] {
        assert!(drawn(cx, sel), "{sel}");
    }
    assert!(!drawn(cx, "rate-limit-try-sonnet"));
    assert!(!drawn(cx, "rate-limit-try-effort"));
    update(&view, cx, |v, cx| {
        v.set_levers(
            Levers {
                model: Some("claude-opus-4-5".into()),
                effort: Some("high".into()),
                subscription_type: Some("max".into()),
            },
            cx,
        )
    });
    assert!(drawn(cx, "rate-limit-try-sonnet"));
    assert!(drawn(cx, "rate-limit-try-effort"));
    for (sel, action) in [
        (
            "rate-limit-buy-credits-link",
            PillAction::OpenUrl(PURCHASE_CREDITS_URL.into()),
        ),
        ("rate-limit-try-sonnet", PillAction::SwitchToSonnet),
        ("rate-limit-try-effort", PillAction::StepEffortDown),
        ("rate-limit-threshold", PillAction::Threshold),
    ] {
        let b = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel}"));
        cx.simulate_click(b.center(), Modifiers::default());
        settle(cx);
        assert_eq!(
            read(&view, cx, |v| v.pill_actions().last().cloned()),
            Some(action),
            "{sel}"
        );
    }
    // A week later the rejection has reset: only the notice is left.
    update(&view, cx, |v, cx| {
        v.set_now(DEMO_START_MS + 7.0 * 86_400_000.0, cx)
    });
    assert!(drawn(cx, "rate-limit-pill-reset-notice"));
    assert!(!drawn(cx, "rate-limit-credits"));
}
