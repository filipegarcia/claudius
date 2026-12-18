//! U21c2k: the transcript's other `scroll-thin` boxes, in a headless GPUI
//! window (layout; the thumb's pixels are read in `thin_scroll_pixels.rs`).
//!
//! - A tool card's input and result `<pre>` (`max-h-60` / `max-h-80
//!   overflow-auto scroll-thin`, ToolCall.tsx:437, :455): a strip at the
//!   right edge while the text is taller than the box, one at the bottom
//!   edge while a line is wider, both 8 px short of the corner when both.
//! - The opened system reminder (`max-h-60 overflow-auto scroll-thin`,
//!   SystemPill.tsx:290) and the opened compaction summary (`max-h-80`,
//!   :431): they stop at their height and scroll, the strip stands inside
//!   the border and the text wraps 8 px narrower.
//!
//! A box whose content fits has no strip and its old size. macOS (the
//! CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_chat::TranscriptView;
use claudius_chat::fixture::{DEMO_START_MS, EventLine, FixtureTranscripts};
use claudius_chat::rows::{Pill, Row};
use claudius_chat::script::Script;
use claudius_chat::verbose::Verbose;
use claudius_chat::view::{BASH_OUTPUT_MAX_H, COMPACT_BODY_MAX_H, REMINDER_BODY_MAX_H};
use claudius_gpui_theme::ThemeName;
use claudius_gpui_theme::thin_scroll::THIN_PX;
use gpui::{
    Bounds, Entity, FollowMode, ListOffset, Modifiers, Pixels, ScrollDelta, ScrollEvent,
    ScrollSource, TestAppContext, TestDispatcher, TouchPhase, VisualTestContext, point, px, size,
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
    for _ in 0..4 {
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
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    let src = FixtureTranscripts::new();
    src.insert("s", lines);
    let source: Arc<dyn claudius_chat::TranscriptSource> = Arc::new(src);
    let (view, cx) = app.add_window_view(|_, cx| {
        let mut v = TranscriptView::new(source, "s", ThemeName::Light, cx);
        v.set_verbose(Verbose::Verbose, cx);
        v
    });
    cx.simulate_resize(size(px(1000.), px(1600.)));
    settle(cx);
    (view, cx)
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = bounds(cx, selector);
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

/// One Bash call with `command` and the result `output`, its card opened.
fn bash<'a>(app: &'a mut TestAppContext, command: &str, output: &str) -> &'a mut VisualTestContext {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Run it.");
    s.tool("msg_1", "toolu_1", "Bash", json!({"command": command}));
    s.tool_result("toolu_1", output, false);
    s.result();
    let (_, cx) = open(app, &s.lines());
    click(cx, "tool-toggle:Bash");
    cx
}

fn lines(n: usize) -> String {
    (1..=n)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `max-h-80` on the result, `max-h-60` on the input.
const RESULT_MAX_H: f32 = 320.;

#[test]
fn a_tall_result_gets_the_right_strip() {
    let mut app = app();
    // Under the fold's cap, so the whole text is in the box.
    let cx = bash(&mut app, "seq 1 60", &lines(60));
    let pre = bounds(cx, "tool-call-result");
    assert_eq!(pre.size.height, px(RESULT_MAX_H));
    // The text keeps its own height in the box (stretched to the box, as
    // a row's child is by default, GPUI saw nothing to scroll).
    assert_eq!(
        bounds(cx, "tool-call-result-text").size.height,
        px(60. * 16.)
    );
    let bar = bounds(cx, "tool-call-result-scrollbar");
    assert_eq!(bar.size, size(px(THIN_PX), px(RESULT_MAX_H)));
    assert_eq!((bar.top(), bar.right()), (pre.top(), pre.right()));
    assert!(!drawn(cx, "tool-call-result-scrollbar-x"), "no long line");
    // The three-line input fits: no strip, its old height (`text-xs`
    // lines of 16 px in `p-2`).
    assert_eq!(
        bounds(cx, "tool-call-input").size.height,
        px(3. * 16. + 16.)
    );
    assert!(!drawn(cx, "tool-call-input-scrollbar"));
    assert!(!drawn(cx, "tool-call-input-scrollbar-x"));
}

#[test]
fn a_tall_result_with_a_long_line_gets_both_strips_and_an_empty_corner() {
    let mut app = app();
    let output = format!("{}\n{}", "x".repeat(600), lines(60));
    let cx = bash(&mut app, "seq 1 60", &output);
    let pre = bounds(cx, "tool-call-result");
    assert_eq!(pre.size.height, px(RESULT_MAX_H));
    let (bar, bar_x) = (
        bounds(cx, "tool-call-result-scrollbar"),
        bounds(cx, "tool-call-result-scrollbar-x"),
    );
    assert_eq!(bar.size, size(px(THIN_PX), px(RESULT_MAX_H - THIN_PX)));
    assert_eq!((bar.top(), bar.right()), (pre.top(), pre.right()));
    assert_eq!(bar_x.size, size(pre.size.width - px(THIN_PX), px(THIN_PX)));
    assert_eq!((bar_x.left(), bar_x.bottom()), (pre.left(), pre.bottom()));
}

#[test]
fn a_result_that_fits_has_no_strip_and_its_old_size() {
    let mut app = app();
    let cx = bash(&mut app, "true", "done");
    assert_eq!(bounds(cx, "tool-call-result").size.height, px(32.));
    for sel in [
        "tool-call-result-scrollbar",
        "tool-call-result-scrollbar-x",
        "tool-call-input-scrollbar",
        "tool-call-input-scrollbar-x",
    ] {
        assert!(!drawn(cx, sel), "{sel}");
    }
}

/// The uuid of the first pill `pick` takes.
fn pill(
    view: &Entity<TranscriptView>,
    cx: &mut VisualTestContext,
    pick: impl Fn(&Pill) -> bool,
) -> String {
    cx.update(|_, cx| {
        view.read(cx)
            .transcript()
            .rows
            .iter()
            .find_map(|r| match r {
                Row::System(s) if pick(&s.pill) => Some(s.uuid.clone()),
                _ => None,
            })
            .expect("the pill")
    })
}

fn toggle(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, uuid: &str) {
    cx.update(|_, cx| view.update(cx, |v, cx| v.toggle(format!("pill:{uuid}"), cx)));
    settle(cx);
}

fn sentence(n: usize) -> String {
    "The summary keeps what the next turn needs and drops the rest. "
        .repeat(n)
        .trim_end()
        .to_owned()
}

/// A box of `max_h` with a 1 px border and `pad` px of padding: scrolling,
/// it is `max_h` tall with the strip inside its border and its text 8 px
/// narrower; fitting, it has no strip and its text the whole width.
fn check_box(
    cx: &mut VisualTestContext,
    (body, text, bar): (&'static str, &'static str, &'static str),
    max_h: f32,
    pad: f32,
    scrolls: bool,
) {
    let b = bounds(cx, body);
    let inner = b.size.width - px(2. * (pad + 1.));
    if scrolls {
        assert_eq!(b.size.height, px(max_h), "{body}");
        let strip = bounds(cx, bar);
        assert_eq!(strip.size, size(px(THIN_PX), px(max_h - 2.)), "{bar}");
        assert_eq!(strip.right(), b.right() - px(1.));
        assert_eq!(strip.top(), b.top() + px(1.));
        let t = bounds(cx, text);
        assert_eq!(t.size.width, inner - px(THIN_PX), "{text}");
        assert!(t.size.height > px(max_h));
    } else {
        assert!(b.size.height < px(max_h), "{body}: {:?}", b.size);
        assert!(!drawn(cx, bar), "{bar}");
        assert_eq!(bounds(cx, text).size.width, inner, "{text}");
    }
}

fn compaction(summary: &str) -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Carry on.");
    s.text("msg_1", "Carrying on.");
    s.result();
    s.compact_summary(summary);
    s.user("And then?");
    s.text("msg_2", "Then the rest.");
    s.result();
    s.lines()
}

#[test]
fn the_compaction_summary_stops_at_max_h_80_and_scrolls_thin() {
    assert_eq!(COMPACT_BODY_MAX_H, 320.);
    let sel = (
        "compact-summary-body",
        "compact-summary-text",
        "compact-summary-scrollbar",
    );
    for (n, scrolls) in [(60, true), (2, false)] {
        let mut app = app();
        let (view, cx) = open(&mut app, &compaction(&sentence(n)));
        let uuid = pill(&view, cx, |p| matches!(p, Pill::Compaction { .. }));
        assert!(!drawn(cx, sel.0));
        toggle(&view, cx, &uuid);
        check_box(cx, sel, COMPACT_BODY_MAX_H, 12., scrolls);
    }
}

fn reminder(body: &str) -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user(&format!(
        "<system-reminder>\n{body}\n</system-reminder>\nCarry on."
    ));
    s.text("msg_1", "Carrying on.");
    s.result();
    s.lines()
}

fn wheel(cx: &mut VisualTestContext, selector: &'static str, dx: f32, dy: f32) {
    let at = bounds(cx, selector).center();
    cx.simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    settle(cx);
}

fn check_sideways(
    cx: &mut VisualTestContext,
    (body, text, bar_y, bar_x): (&'static str, &'static str, &'static str, &'static str),
    max_h: f32,
    pad: f32,
    tall: bool,
) {
    let b = bounds(cx, body);
    let t = bounds(cx, text);
    // The unbreakable run stays wider than the box, and the box does not
    // widen past the transcript column.
    assert!(t.size.width > b.size.width, "{text} wider than {body}");
    assert!(b.size.width <= px(1000.), "{body} stays in the window");

    let strip_x = bounds(cx, bar_x);
    assert_eq!(strip_x.bottom(), b.bottom() - px(1.));
    assert_eq!(strip_x.left(), b.left() + px(1.));
    if tall {
        assert_eq!(b.size.height, px(max_h), "{body}");
        let strip_y = bounds(cx, bar_y);
        assert_eq!(strip_y.right(), b.right() - px(1.));
        assert_eq!(strip_y.top(), b.top() + px(1.));
        assert_eq!(
            strip_y.size,
            size(px(THIN_PX), px(max_h - 2. - THIN_PX)),
            "{bar_y}"
        );
        assert_eq!(
            strip_x.size,
            size(b.size.width - px(2. + THIN_PX), px(THIN_PX)),
            "{bar_x}"
        );
    } else {
        assert!(!drawn(cx, bar_y), "{bar_y}");
        assert_eq!(
            strip_x.size,
            size(b.size.width - px(2.), px(THIN_PX)),
            "{bar_x}"
        );
    }

    // Sideways wheel scrolls all the way to the box's right padding inside
    // its 1 px border (no 2 px border shortfall) and back.
    wheel(cx, body, -100_000., 0.);
    let right_edge = if tall {
        bounds(cx, bar_y).left() - px(pad)
    } else {
        b.right() - px(1. + pad)
    };
    assert_eq!(bounds(cx, text).right(), right_edge, "{text} reaches end");
    wheel(cx, body, 100_000., 0.);
    assert_eq!(bounds(cx, text).origin.x, t.origin.x, "{text} back");
}

#[test]
fn the_reminder_body_stops_at_max_h_60_and_scrolls_thin() {
    assert_eq!(REMINDER_BODY_MAX_H, 240.);
    let sel = (
        "reminder-body",
        "reminder-body-text",
        "reminder-body-scrollbar",
    );
    for (n, scrolls) in [(60, true), (2, false)] {
        let mut app = app();
        let (view, cx) = open(&mut app, &reminder(&sentence(n)));
        let uuid = pill(&view, cx, |p| matches!(p, Pill::Reminder { .. }));
        assert!(!drawn(cx, sel.0));
        toggle(&view, cx, &uuid);
        check_box(cx, sel, REMINDER_BODY_MAX_H, 8., scrolls);
    }
}

#[test]
fn an_unbreakable_run_in_compaction_summary_scrolls_sideways() {
    let token = "x".repeat(400);
    let sel = (
        "compact-summary-body",
        "compact-summary-text",
        "compact-summary-scrollbar",
        "compact-summary-scrollbar-x",
    );
    for (summary, tall) in [
        (token.clone(), false),
        (format!("{token}\n{}", sentence(60)), true),
    ] {
        let mut app = app();
        let (view, cx) = open(&mut app, &compaction(&summary));
        let uuid = pill(&view, cx, |p| matches!(p, Pill::Compaction { .. }));
        toggle(&view, cx, &uuid);
        check_sideways(cx, sel, COMPACT_BODY_MAX_H, 12., tall);
    }
}

#[test]
fn an_unbreakable_run_in_reminder_body_scrolls_sideways() {
    let token = "x".repeat(400);
    let sel = (
        "reminder-body",
        "reminder-body-text",
        "reminder-body-scrollbar",
        "reminder-body-scrollbar-x",
    );
    for (body, tall) in [
        (token.clone(), false),
        (format!("{token}\n{}", sentence(60)), true),
    ] {
        let mut app = app();
        let (view, cx) = open(&mut app, &reminder(&body));
        let uuid = pill(&view, cx, |p| matches!(p, Pill::Reminder { .. }));
        toggle(&view, cx, &uuid);
        check_sideways(cx, sel, REMINDER_BODY_MAX_H, 8., tall);
    }
}

#[test]
fn nested_scroll_box_reaches_its_end_and_only_chains_after_the_end() {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    // Enough turns before the reminder so the transcript itself overflows
    // the 1600 px window and can scroll.
    for i in 1..=35 {
        s.user(&format!("Turn {i}."));
        s.text(&format!("msg_{i}"), &format!("Reply {i}."));
        s.result();
    }
    s.user(&format!(
        "<system-reminder>\n{}\n</system-reminder>\nFinal turn.",
        sentence(60)
    ));
    s.text("msg_last", "Final reply.");
    s.result();
    let mut app = app();
    let (view, cx) = open(&mut app, &s.lines());

    let uuid = pill(&view, cx, |p| matches!(p, Pill::Reminder { .. }));
    toggle(&view, cx, &uuid);

    // At the bottom of the transcript, the reminder starts at its top end:
    // an upward wheel turn over it chains to the enclosing transcript.
    let y0 = bounds(cx, "reminder-body").origin.y;
    wheel(cx, "reminder-body", 0., 120.);
    let box_before = bounds(cx, "reminder-body");
    assert!(
        box_before.origin.y > y0,
        "transcript scrolls up when the nested box is already at its top"
    );
    let text_before = bounds(cx, "reminder-body-text");

    // While the nested box has room to scroll down, it consumes the wheel
    // and the enclosing transcript stays still.
    wheel(cx, "reminder-body", 0., -80.);
    assert_eq!(bounds(cx, "reminder-body").origin.y, box_before.origin.y);
    assert_eq!(
        bounds(cx, "reminder-body-text").origin.y,
        text_before.origin.y - px(80.)
    );

    // A big wheel turn scrolls the nested box all the way to its exact end
    // (8 px padding inside the 1 px border — no 2 px border shortfall)
    // without moving the transcript.
    wheel(cx, "reminder-body", 0., -100_000.);
    assert_eq!(bounds(cx, "reminder-body").origin.y, box_before.origin.y);
    assert_eq!(
        bounds(cx, "reminder-body-text").bottom(),
        box_before.bottom() - px(1. + 8.)
    );

    // Once the nested box is already at its bottom end, another downward
    // wheel turn chains to the enclosing transcript (matching browser
    // `overscroll-behavior: auto`).
    wheel(cx, "reminder-body", 0., -120.);
    assert!(
        bounds(cx, "reminder-body").origin.y < box_before.origin.y,
        "transcript scrolls down once the nested box is already at its end"
    );
}

fn bang(command: &str, stdout: &str, stderr: &str) -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user(&format!(
        "<bash-input>{command}</bash-input><bash-stdout>{stdout}</bash-stdout><bash-stderr>{stderr}</bash-stderr>"
    ));
    s.lines()
}

#[test]
fn bang_command_output_stops_at_max_h_80_and_scrolls_thin() {
    assert_eq!(BASH_OUTPUT_MAX_H, 320.);

    // Tall output: stops at max-h-80 and shows the vertical thin scrollbar.
    {
        let mut app = app();
        let (_, cx) = open(&mut app, &bang("seq 1 40", &lines(40), ""));
        let out = bounds(cx, "bash-output");
        assert_eq!(out.size.height, px(BASH_OUTPUT_MAX_H));
        let bar = bounds(cx, "bash-output-scrollbar");
        assert_eq!(bar.size, size(px(THIN_PX), px(BASH_OUTPUT_MAX_H)));
        assert_eq!((bar.top(), bar.right()), (out.top(), out.right()));
        assert!(!drawn(cx, "bash-output-scrollbar-x"));
    }

    // Tall output with an unbreakable wide line: both strips, empty corner.
    {
        let mut app = app();
        let wide = format!("{}\n{}", "x".repeat(400), lines(40));
        let (_, cx) = open(&mut app, &bang("wide", &wide, ""));
        let out = bounds(cx, "bash-output");
        assert_eq!(out.size.height, px(BASH_OUTPUT_MAX_H));
        let bar = bounds(cx, "bash-output-scrollbar");
        let bar_x = bounds(cx, "bash-output-scrollbar-x");
        assert_eq!(bar.size, size(px(THIN_PX), px(BASH_OUTPUT_MAX_H - THIN_PX)));
        assert_eq!((bar.top(), bar.right()), (out.top(), out.right()));
        assert_eq!(bar_x.size, size(out.size.width - px(THIN_PX), px(THIN_PX)));
        assert_eq!((bar_x.left(), bar_x.bottom()), (out.left(), out.bottom()));
    }

    // Fitting output: no scrollbars.
    {
        let mut app = app();
        let (_, cx) = open(&mut app, &bang("echo ok", "ok", ""));
        assert!(bounds(cx, "bash-output").size.height < px(BASH_OUTPUT_MAX_H));
        assert!(!drawn(cx, "bash-output-scrollbar"));
        assert!(!drawn(cx, "bash-output-scrollbar-x"));
    }

    // Empty output `(no output)`: no scrollbars.
    {
        let mut app = app();
        let (_, cx) = open(&mut app, &bang("true", "", ""));
        assert!(!drawn(cx, "bash-output"));
        assert!(!drawn(cx, "bash-output-scrollbar"));
        assert!(!drawn(cx, "bash-output-scrollbar-x"));
    }
}

#[test]
fn sticky_prompt_and_pinned_flow_scroll_thin_past_20vh() {
    // Long latest prompt (> 20vh of 800 px = 160 px): shows thin scrollbar
    // both when stuck at the top and when scrolled back into the flow.
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    let long: String = (0..60)
        .map(|i| format!("Line {i} of the prompt.\n"))
        .collect();
    s.user(&long);
    let reply: String = (0..80).map(|i| format!("{i}. a step\n")).collect();
    s.text("msg_L", &reply);

    {
        let mut app = app();
        let (view, cx) = open(&mut app, &s.lines());
        cx.simulate_resize(size(px(1000.), px(800.)));
        settle(cx);

        let sticky = bounds(cx, "sticky-prompt");
        assert_eq!(sticky.size.height, px(160.));
        let bar = bounds(cx, "sticky-prompt-scrollbar");
        assert_eq!(bar.size, size(px(THIN_PX), px(159.)));
        assert_eq!((bar.top(), bar.right()), (sticky.top(), sticky.right()));
        assert!(!drawn(cx, "pinned-flow-scrollbar"));

        // Scroll to the top so the prompt sits in the flow instead of stuck.
        cx.update(|_, cx| {
            view.update(cx, |v, _| {
                v.list_state().set_follow_mode(FollowMode::Normal);
                v.list_state().scroll_to(ListOffset {
                    item_ix: 0,
                    offset_in_item: px(0.),
                });
            });
        });
        settle(cx);
        assert!(!drawn(cx, "sticky-prompt"));
        let flow_bar = bounds(cx, "pinned-flow-scrollbar");
        assert_eq!(flow_bar.size, size(px(THIN_PX), px(160.)));
    }

    // Short latest prompt: neither strip is drawn.
    {
        let mut s2 = Script::new("s", DEMO_START_MS);
        s2.ready().replay_done();
        s2.user("Short prompt.");
        s2.text("msg_S", &reply);
        let mut app = app();
        let (view, cx) = open(&mut app, &s2.lines());
        cx.simulate_resize(size(px(1000.), px(800.)));
        settle(cx);
        assert!(drawn(cx, "sticky-prompt"));
        assert!(!drawn(cx, "sticky-prompt-scrollbar"));
        cx.update(|_, cx| {
            view.update(cx, |v, _| {
                v.list_state().set_follow_mode(FollowMode::Normal);
                v.list_state().scroll_to(ListOffset {
                    item_ix: 0,
                    offset_in_item: px(0.),
                });
            });
        });
        settle(cx);
        assert!(!drawn(cx, "sticky-prompt"));
        assert!(drawn(cx, "pinned-flow"));
        assert!(!drawn(cx, "pinned-flow-scrollbar"));
    }
}
