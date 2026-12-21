//! U21j: Playwright specs' transcript assertions on the drawn rows, in
//! a headless GPUI window (`TestAppContext`, CoreText). Each test replays
//! the spec's own SSE events through `claudius-client`.
//!
//! - `cc-parity-2.1.199-hook-stderr`: a failed hook's pill shows the start
//!   of its stderr by default, and the pill's toggle opens and closes the
//!   whole output.
//! - `sdk-update-0.3.214-interrupted-badge`: a reply an interrupt cut short
//!   carries the "Interrupted" badge with its title.
//! - `cc-parity-2.1.301-compact-transcript-path`: a resumed session's
//!   top-of-thread compaction row says where the earlier messages are
//!   saved, also when the row comes from the "load older" page that reaches
//!   the top; a fresh session's row has no such line.
//! - `cc-parity-2.1.216-context-and-compact`, the client half of its two
//!   `/compact` tests only: the spec's streams leave "Compaction failed: …"
//!   (or the budget stop alone) in the session's errors. The chat's error
//!   list draws them (`session-error`, U26:
//!   `claudius-app/tests/chat_surface_banners.rs`).
//! - `cc-parity-2.1.326-rate-limit-reset-and-hook-stop` (U21o): a limit
//!   whose reset has passed leaves the panel's header and "This limit has
//!   reset." in the panel and the pill, with no countdown and no upgrade
//!   link; a failed PostToolUse hook shows its reason under its pill by
//!   default, and a Stop hook that ended the turn is one amber info line
//!   with "blocked".
//! - `cc-parity-2.1.326-stopped-agent-rows` (U21o2): a stopped agent's
//!   unfinished Bash reads "Interrupted · agent stopped" (its title on
//!   hover, no timer, no pulse), and its finished Read keeps its check.
//! - `cc-parity-2.1.247-peer-message-collapse` (U21o2): peer messages
//!   read back from disk, in both delivery shapes, are one-line previews
//!   with no envelope text.
//!
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_a11y::{Role, probe};
use claudius_chat::cards::{CallCard, CallStatus, Card, SubBlock, SubMessage, TaskCard};
use claudius_chat::fixture::{self, DEMO_START_MS, EventLine};
use claudius_chat::rate_limit::{self, HitTitle, LIMIT_RESET_NOTICE, Levers, Part};
use claudius_chat::rows::{AssistantBlock, Pill, Row, Tone};
use claudius_chat::script::Script;
use claudius_chat::tool_text::SettledToolReason;
use claudius_chat::view::{
    ABORTED_BADGE, ABORTED_TITLE, EARLIER_HISTORY_LINK, EARLIER_SAVED_LEAD, HOOK_REASON_LINES,
    HOOK_REASON_MAX_H, RowAction, history_href,
};
use claudius_chat::{TranscriptChange, TranscriptSource, TranscriptView};
use claudius_client::SystemEntryKind;
use claudius_client::effect::{Effect, FetchOutcome};
use claudius_client::env::FixedEnv;
use claudius_client::state::ChatState;
use claudius_gpui_theme::ThemeName;
use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use gpui::{
    Bounds, Context, Entity, InteractiveElement as _, IntoElement, Modifiers, ParentElement as _,
    Pixels, Render, ScrollDelta, ScrollEvent, ScrollSource, SharedString, Styled as _,
    TestAppContext, TestDispatcher, TouchPhase, VisualTestContext, Window, div, point, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

/// One session's state, as the test built it.
struct Source(Mutex<ChatState>);

impl TranscriptSource for Source {
    fn read(&self, _: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        f(&self.0.lock().unwrap());
        true
    }

    fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
        unbounded().1
    }
}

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
    probe::enable();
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

fn open_state(
    app: &mut TestAppContext,
    state: ChatState,
    width: f32,
) -> (Entity<TranscriptView>, &mut VisualTestContext) {
    let source: Arc<dyn TranscriptSource> = Arc::new(Source(Mutex::new(state)));
    let (view, cx) = app.add_window_view(|_, cx| {
        let mut v = TranscriptView::new(source, "s", ThemeName::Dark, cx);
        v.set_now(DEMO_START_MS + 3_600_000.0, cx);
        v
    });
    cx.simulate_resize(size(px(width), px(900.)));
    settle(cx);
    (view, cx)
}

fn open<'a>(
    app: &'a mut TestAppContext,
    lines: &[EventLine],
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    open_state(app, replay(lines), 900.)
}

/// The state after `lines`, in session [`SESSION`] (the id the chat's
/// mount holds once its session exists, `use-session.ts`'s `sessionId`).
fn replay(lines: &[EventLine]) -> ChatState {
    let mut state = fixture::replay("s", lines);
    state.session_id = Some(SESSION.into());
    state
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn pills(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> Vec<(String, Pill)> {
    cx.update(|_, cx| {
        view.read(cx)
            .transcript()
            .rows
            .iter()
            .filter_map(|r| match r {
                Row::System(s) => Some((s.uuid.clone(), s.pill.clone())),
                _ => None,
            })
            .collect()
    })
}

/// The specs' `PRELUDE` (`ready`, then the `init`), before `replay_done`.
fn prelude(ready: Value) -> Script {
    let mut s = Script::new("s", DEMO_START_MS);
    s.event(ready);
    s.event(json!({"type": "sdk", "message": {
        "type": "system", "subtype": "init", "uuid": "sys-init-0", "model": "claude-sonnet-4-6"}}));
    s
}

fn ready() -> Value {
    json!({"type": "ready", "sessionId": "s"})
}

fn done(s: &mut Script) {
    s.event(json!({"type": "replay_done", "hasMoreAbove": false}));
}

// ---- cc-parity-2.1.199-hook-stderr -------------------------------------

/// The spec's `HOOK_STARTED` and `HOOK_RESPONSE_FAILED`, with `stderr`.
fn failed_hook(stderr: &str) -> Vec<EventLine> {
    let mut s = prelude(ready());
    s.event(json!({"type": "sdk", "message": {
        "type": "system", "subtype": "hook_started", "uuid": "hook-started-199", "hook_id": "h1",
        "hook_name": "SessionStart", "hook_event": "SessionStart"}}));
    s.event(json!({"type": "sdk", "message": {
        "type": "system", "subtype": "hook_response", "uuid": "hook-response-199", "hook_id": "h1",
        "hook_name": "SessionStart", "hook_event": "SessionStart", "output": "", "stdout": "",
        "stderr": stderr, "exit_code": 2, "outcome": "error"}}));
    done(&mut s);
    s.lines()
}

fn hook_pill(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> (String, Pill) {
    pills(view, cx)
        .into_iter()
        .find(|(_, p)| matches!(p, Pill::HookFailure { .. }))
        .expect("the failed hook's pill")
}

/// Clicks the pill's own button (its first line, not the reason under it).
fn click_hook_toggle(cx: &mut VisualTestContext) {
    let pill = bounds(cx, "hook-failure-pill");
    cx.simulate_click(pill.origin + point(px(40.), px(10.)), Modifiers::default());
    settle(cx);
}

/// The reason box's height with `lines` text lines: `leading-5`, `p-2` and
/// the border (SystemPill.tsx:329).
fn reason_height(lines: usize) -> Pixels {
    px(lines as f32 * 20. + 16. + 2.)
}

const SPEC_STDERR: &str = "SessionStart hook failed: missing CLAUDE_PROJECT_TOKEN env var";

#[test]
fn a_failed_hook_shows_its_reason_and_the_toggle_opens_and_closes_it() {
    let mut app = app();
    let (view, cx) = open(&mut app, &failed_hook(SPEC_STDERR));
    // :135-139: the pill's text and the exit code beside it.
    let (uuid, pill) = hook_pill(&view, cx);
    assert_eq!(
        pill,
        Pill::HookFailure {
            label: "Hook SessionStart \u{2192} error".into(),
            detail: Some("exit 2".into()),
            stderr: Some(Arc::from(SPEC_STDERR)),
            expanded: false,
        }
    );
    // :144-147: the reason shows under the pill before any click
    // (`data-expanded="false"`).
    let pill_box = bounds(cx, "hook-failure-pill");
    let reason = bounds(cx, "hook-failure-reason");
    assert!(!drawn(cx, "hook-failure-reason-expanded"));
    assert_eq!(reason.size.height, reason_height(1), "one line of stderr");
    assert!(
        reason.origin.y > pill_box.origin.y && reason.bottom() <= pill_box.bottom(),
        "under the pill's line: {reason:?} in {pill_box:?}"
    );
    let toggle = format!("pill-{uuid}");
    let state = |cx: &mut VisualTestContext| {
        cx.update(|window, _| probe::find(window, &toggle))
            .expect("the pill's button")
    };
    assert_eq!(state(cx).expanded(), Some(false));
    assert_eq!(state(cx).description(), Some("Show all of the hook output"));
    // :149-151: the click opens it, and the stderr is still there.
    click_hook_toggle(cx);
    assert!(drawn(cx, "hook-failure-reason-expanded"));
    assert!(!drawn(cx, "hook-failure-reason"));
    assert!(matches!(
        hook_pill(&view, cx).1,
        Pill::HookFailure { expanded: true, stderr: Some(s), .. } if &*s == SPEC_STDERR
    ));
    assert_eq!(state(cx).expanded(), Some(true));
    assert_eq!(
        state(cx).description(),
        Some("Show less of the hook output")
    );
    // :142-143: "the toggle ... closes it again".
    click_hook_toggle(cx);
    assert!(drawn(cx, "hook-failure-reason"));
    assert!(!drawn(cx, "hook-failure-reason-expanded"));
    assert_eq!(state(cx).expanded(), Some(false));
}

#[test]
fn the_hook_reason_is_its_first_three_lines_until_opened() {
    assert_eq!(HOOK_REASON_LINES, 3, "line-clamp-3");
    // Ten lines of stderr: three show, the toggle opens all ten.
    let ten: Vec<String> = (1..=10).map(|i| format!("line {i} of the trace")).collect();
    let mut app = app();
    let (_, cx) = open(&mut app, &failed_hook(&ten.join("\n")));
    assert_eq!(
        bounds(cx, "hook-failure-reason").size.height,
        reason_height(3)
    );
    click_hook_toggle(cx);
    assert_eq!(
        bounds(cx, "hook-failure-reason-expanded").size.height,
        reason_height(10)
    );
    click_hook_toggle(cx);
    assert_eq!(
        bounds(cx, "hook-failure-reason").size.height,
        reason_height(3)
    );
    // One long line that wraps past three rows is clamped too.
    let long = "error: the hook could not find its token ".repeat(20);
    let mut app = self::app();
    let (_, cx) = open(&mut app, &failed_hook(long.trim_end()));
    assert_eq!(
        bounds(cx, "hook-failure-reason").size.height,
        reason_height(3)
    );
    click_hook_toggle(cx);
    assert!(
        bounds(cx, "hook-failure-reason-expanded").size.height > reason_height(3),
        "the whole line once opened"
    );
    // Two lines stay two lines: the clamp is a cap, not a height.
    let mut app = self::app();
    let (_, cx) = open(&mut app, &failed_hook("first\nsecond"));
    assert_eq!(
        bounds(cx, "hook-failure-reason").size.height,
        reason_height(2)
    );
}

/// The reason's text as the box sets it (`font-mono text-[10.5px]
/// leading-5`), `width` wide, never clamped.
struct Reference {
    text: SharedString,
    width: Pixels,
}

impl Render for Reference {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(
            div()
                .debug_selector(|| "reference".into())
                .w(self.width)
                .font_family(claudius_gpui_theme::fonts::MONO)
                .text_size(px(10.5))
                .line_height(px(20.))
                .child(self.text.clone()),
        )
    }
}

/// The reason's text inside its box (`p-2` and the border around it).
fn reason_text(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    bounds(cx, "hook-failure-reason-text")
}

/// U21j1: `line-clamp-3` (SystemPill.tsx:330) cuts the text itself, and
/// the cut ends in "…". The clamped text is exactly its first three
/// lines whether they come from the text's own line breaks, from one
/// line that wraps, or from both; and the text opened is whole again each
/// time (GPUI's bare clamp does neither: `tests/gpui_line_clamp.rs`).
#[test]
fn the_clamped_hook_reason_is_cut_to_three_lines_and_opens_whole() {
    let ten: Vec<String> = (1..=10).map(|i| format!("line {i} of the trace")).collect();
    let long = "error: the hook could not find its token ".repeat(20);
    let mixed = format!("{}\nthen a second line\nand a third", long.trim_end());
    let mut wholes = Vec::new();
    let mut gutters = Vec::new();
    for stderr in [ten.join("\n"), long.trim_end().to_owned(), mixed] {
        let mut app = app();
        let (_, cx) = open(&mut app, &failed_hook(&stderr));
        // The text's size, and its place in its box (the transcript is
        // anchored to its end, so the box itself moves as it grows).
        let text_in = |cx: &mut VisualTestContext, frame: &'static str| {
            let text = reason_text(cx);
            (text.size, text.origin - bounds(cx, frame).origin)
        };
        let closed = text_in(cx, "hook-failure-reason");
        assert_eq!(closed.0.height, px(3. * 20.), "clamped: {stderr:?}");
        assert_eq!(closed.1, point(px(9.), px(9.)), "p-2 and the border");
        assert_eq!(
            bounds(cx, "hook-failure-reason").size.height,
            reason_height(3)
        );
        click_hook_toggle(cx);
        let whole = text_in(cx, "hook-failure-reason-expanded");
        assert!(whole.0.height > px(3. * 20.), "opened: {stderr:?}");
        // The text keeps its place and width: only its length changes.
        // (U21c2j: but for the 8 px of the scrollbar, when the opened
        // text is taller than `max-h-60` and scrolls.)
        let gutter = if drawn(cx, "hook-failure-reason-scrollbar") {
            px(8.)
        } else {
            px(0.)
        };
        gutters.push(gutter);
        assert_eq!(whole.1, closed.1);
        assert_eq!(whole.0.width, closed.0.width - gutter);
        // Closed and opened again: the same two layouts, not a stale one.
        click_hook_toggle(cx);
        assert_eq!(text_in(cx, "hook-failure-reason"), closed);
        click_hook_toggle(cx);
        assert_eq!(text_in(cx, "hook-failure-reason-expanded"), whole);
        wholes.push(whole.0.height);
    }
    assert_eq!(wholes[0], px(10. * 20.), "ten lines of text");
    // Ten lines fit the 240 px; the long line's rows do not.
    assert_eq!(gutters, [px(0.), px(8.), px(8.)]);
    // The wrapped line is as many rows as it is when never clamped, and
    // the two lines after it add two rows.
    let never_clamped = {
        let mut app = app();
        let width = {
            let (_, cx) = open(&mut app, &failed_hook(long.trim_end()));
            reason_text(cx).size.width - gutters[1]
        };
        let text = SharedString::from(long.trim_end().to_owned());
        let (_, cx) = app.add_window_view(|_, _| Reference { text, width });
        cx.simulate_resize(size(px(1600.), px(2000.)));
        settle(cx);
        bounds(cx, "reference").size.height
    };
    assert!(never_clamped > px(3. * 20.));
    assert_eq!(wholes[1], never_clamped);
    assert_eq!(wholes[2], never_clamped + px(2. * 20.));

    // Text that fits is not cut: one, two and three lines.
    for (stderr, lines) in [("one", 1.), ("one\ntwo", 2.), ("one\ntwo\nthree", 3.)] {
        let mut app = app();
        let (_, cx) = open(&mut app, &failed_hook(stderr));
        assert_eq!(reason_text(cx).size.height, px(lines * 20.));
        click_hook_toggle(cx);
        assert_eq!(reason_text(cx).size.height, px(lines * 20.));
    }
}

/// U36c2b: closed, the reason is `whitespace-pre-wrap line-clamp-3`
/// (SystemPill.tsx:329-330). A Node stack trace at the reason's width
/// draws headless Chromium's three lines
/// (`claudius-gpui-theme/tests/fixtures/clamp_pre_wrap_golden.json`, case
/// `hook_reason_at_the_chat_width`): the long first line wraps, the spaces
/// that end a line stay, and the third line keeps its own text before the
/// "…". GPUI's clamp filled the third line with the fourth's text. Opened,
/// nothing is clamped; closed again, the same three lines.
#[test]
fn the_clamped_hook_reason_draws_chromium_s_three_lines() {
    let golden: Value = serde_json::from_str(include_str!(
        "../../claudius-gpui-theme/tests/fixtures/clamp_pre_wrap_golden.json"
    ))
    .unwrap();
    let case = golden["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "hook_reason_at_the_chat_width")
        .expect("the hook reason's case");
    let stderr = case["text"].as_str().unwrap();
    let line = |i: usize| {
        let l = &case["lines"][i];
        stderr[l["start"].as_u64().unwrap() as usize..l["end"].as_u64().unwrap() as usize]
            .trim_end_matches('\n')
    };
    let last = case["drawn_last_line"].as_str().expect("Chromium cuts it");
    let chromium = format!("{}\n{}\n{last}", line(0), line(1));
    let mut app = app();
    let (view, cx) = open(&mut app, &failed_hook(stderr));
    assert_eq!(
        reason_text(cx).size.width,
        px(case["width"].as_f64().unwrap() as f32),
        "the golden's width"
    );
    let (uuid, _) = hook_pill(&view, cx);
    let drawn =
        |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).drawn_hook_reason(&uuid));
    assert_eq!(drawn(cx).as_deref(), Some(chromium.as_str()));
    assert_eq!(reason_text(cx).size.height, px(3. * 20.));
    click_hook_toggle(cx);
    assert_eq!(drawn(cx), None, "opened, not clamped");
    assert!(reason_text(cx).size.height > px(3. * 20.));
    click_hook_toggle(cx);
    assert_eq!(drawn(cx), Some(chromium));
}

/// U36c2e: the opened reason is laid out by the closed one's element,
/// unclamped (`wrapped_text(..).pre_wrap()`): a Go trace at the reason's
/// 410 px (golden `hook_reason_with_tabs_at_the_chat_width`) draws every
/// line Chromium's unclamped twin has, its tab-indented paths set at
/// Chromium's 8-column stop (50.4 px; GPUI's own text set them at
/// CoreText's 28 px) and broken after a "-", not after a "/" (U36c2f).
/// Closed, its first three lines, the third cut with "…".
#[test]
fn the_opened_hook_reason_sets_tabs_and_breaks_as_chromium() {
    let golden: Value = serde_json::from_str(include_str!(
        "../../claudius-gpui-theme/tests/fixtures/clamp_pre_wrap_golden.json"
    ))
    .unwrap();
    let case = golden["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "hook_reason_with_tabs_at_the_chat_width")
        .expect("the Go trace's case");
    let stderr = case["text"].as_str().unwrap();
    let lines: Vec<&str> = case["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            stderr[l["start"].as_u64().unwrap() as usize..l["end"].as_u64().unwrap() as usize]
                .trim_end_matches('\n')
        })
        .collect();
    assert_eq!(lines.len(), 8);
    assert_eq!(lines[2], "\t/Users/me/projects/claudius-hooks/pre-tool-");
    let mut app = app();
    let (view, cx) = open(&mut app, &failed_hook(stderr));
    let (uuid, _) = hook_pill(&view, cx);
    let closed = format!(
        "{}\n{}\n{}",
        lines[0],
        lines[1],
        case["drawn_last_line"].as_str().unwrap()
    );
    let read = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let v = view.read(cx);
            (v.drawn_hook_reason(&uuid), v.opened_hook_reason(&uuid))
        })
    };
    let (shut, opened) = read(cx);
    assert_eq!(shut, Some(closed.clone()));
    assert!(opened.is_none(), "closed");
    click_hook_toggle(cx);
    let (shut, opened) = read(cx);
    assert_eq!(shut, None, "opened");
    let opened = opened.expect("the opened reason");
    assert_eq!(opened.text().as_deref(), Some(lines.join("\n").as_str()));
    assert_eq!(reason_text(cx).size.height, px(8. * 20.));
    for (i, l) in lines.iter().enumerate() {
        if l.starts_with('\t') {
            let x = opened.x_for(i, 1).unwrap();
            assert!((x - 50.4).abs() < 1e-3, "line {i}: {x}");
        }
    }
    // The third line char by char, as Chromium set it.
    let start = case["lines"][2]["start"].as_u64().unwrap() as usize;
    for p in case["x"].as_array().unwrap() {
        let (b, want) = (
            p[0].as_u64().unwrap() as usize,
            p[1].as_f64().unwrap() as f32,
        );
        let got = opened.x_for(2, b - start).unwrap();
        assert!(
            (got - want).abs() <= 1. / 32.,
            "byte {b}: {got}, Chromium {want}"
        );
    }
    click_hook_toggle(cx);
    assert_eq!(read(cx).0, Some(closed));
}

/// A wheel turn of `dy` px over the opened reason.
fn wheel_reason(cx: &mut VisualTestContext, dy: f32) {
    let at = bounds(cx, "hook-failure-reason-expanded").center();
    cx.simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    settle(cx);
}

/// U21j1: the opened reason is `max-h-60 overflow-auto`
/// (SystemPill.tsx:330): 240 px with its padding and border, and the
/// rest scrolls inside it.
#[test]
fn the_opened_hook_reason_scrolls_past_15rem() {
    assert_eq!(HOOK_REASON_MAX_H, 240.);
    // Forty lines: 800 px of text.
    let forty: Vec<String> = (1..=40).map(|i| format!("line {i} of the trace")).collect();
    let mut app = app();
    let (_, cx) = open(&mut app, &failed_hook(&forty.join("\n")));
    let under =
        bounds(cx, "hook-failure-pill").bottom() - bounds(cx, "hook-failure-reason").bottom();
    click_hook_toggle(cx);
    let (frame, text) = (bounds(cx, "hook-failure-reason-expanded"), reason_text(cx));
    assert_eq!(text.size.height, px(40. * 20.));
    assert_eq!(frame.size.height, px(240.));
    // `p-2` and the 1 px border.
    assert_eq!(text.origin.y, frame.origin.y + px(9.));
    // U21c2j, `scroll-thin`: the scrollbar's 8 px strip stands inside the
    // border at the right, and the text gives it its width.
    let strip = bounds(cx, "hook-failure-reason-scrollbar");
    assert_eq!(strip.size, size(px(8.), px(238.)));
    assert_eq!(strip.right(), frame.right() - px(1.));
    assert_eq!(strip.top(), frame.top() + px(1.));
    assert_eq!(text.left(), frame.left() + px(9.));
    assert_eq!(text.right() + px(8.), strip.left());
    // The pill ends under the box, not under the text.
    assert_eq!(
        bounds(cx, "hook-failure-pill").bottom() - frame.bottom(),
        under
    );

    wheel_reason(cx, -100.);
    assert_eq!(bounds(cx, "hook-failure-reason-expanded"), frame);
    assert_eq!(bounds(cx, "hook-failure-reason-scrollbar"), strip);
    assert_eq!(reason_text(cx).origin.y, text.origin.y - px(100.));
    wheel_reason(cx, -100_000.);
    // To the end and no further: the last line is whole, above the
    // border, with no more than the padding under it.
    let end = reason_text(cx).bottom();
    assert!(
        end <= frame.bottom() - px(1.) && end >= frame.bottom() - px(9.),
        "the last line ends at {end:?} in {frame:?}"
    );
    wheel_reason(cx, 100_000.);
    assert_eq!(reason_text(cx), text);

    // Closed again it is the three lines, from the top, and it doesn't
    // scroll.
    click_hook_toggle(cx);
    let closed = bounds(cx, "hook-failure-reason");
    assert_eq!(closed.size.height, reason_height(3));
    assert!(!drawn(cx, "hook-failure-reason-scrollbar"));
    assert_eq!(closed.size.width, frame.size.width);
    assert_eq!(closed.origin.x, frame.origin.x);
    assert_eq!(reason_text(cx).size.width, closed.size.width - px(18.));
    let top = reason_text(cx).origin.y;
    assert_eq!(top, closed.origin.y + px(9.));
    let at = closed.center();
    cx.simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(0.), px(-100.))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    settle(cx);
    assert_eq!(reason_text(cx).origin.y, top);

    // Eleven lines fit (220 px and the box's 18): no cap, nothing to scroll.
    let eleven = forty[..11].join("\n");
    let mut app = self::app();
    let (_, cx) = open(&mut app, &failed_hook(&eleven));
    click_hook_toggle(cx);
    let frame = bounds(cx, "hook-failure-reason-expanded");
    assert_eq!(frame.size.height, reason_height(11));
    assert!(!drawn(cx, "hook-failure-reason-scrollbar"));
    assert_eq!(reason_text(cx).size.width, frame.size.width - px(18.));
    let top = reason_text(cx).origin.y;
    wheel_reason(cx, -100.);
    assert_eq!(reason_text(cx).origin.y, top);
    // Twelve do not (240 + 18): the box stops at 240 px.
    let twelve = forty[..12].join("\n");
    let mut app = self::app();
    let (_, cx) = open(&mut app, &failed_hook(&twelve));
    click_hook_toggle(cx);
    assert_eq!(
        bounds(cx, "hook-failure-reason-expanded").size.height,
        px(240.)
    );
    assert!(drawn(cx, "hook-failure-reason-scrollbar"));
}

#[test]
fn a_failed_hook_without_stderr_has_no_reason_and_no_toggle() {
    let mut app = app();
    let (view, cx) = open(&mut app, &failed_hook(""));
    let (_, pill) = hook_pill(&view, cx);
    assert!(
        matches!(&pill, Pill::HookFailure { stderr: None, .. }),
        "{pill:?}"
    );
    assert!(drawn(cx, "hook-failure-pill"));
    assert!(!drawn(cx, "hook-failure-reason"));
    click_hook_toggle(cx);
    assert!(!drawn(cx, "hook-failure-reason"));
    assert!(!drawn(cx, "hook-failure-reason-expanded"));
    assert!(matches!(
        hook_pill(&view, cx).1,
        Pill::HookFailure {
            expanded: false,
            ..
        }
    ));
}

// ---- sdk-update-0.3.214-interrupted-badge ------------------------------

/// The spec's stream: its `ABORTED_SPLIT` after the prelude, or the same
/// split without the flag.
fn cut_short(aborted: bool) -> Vec<EventLine> {
    let mut s = prelude(ready());
    done(&mut s);
    let mut split = json!({
        "type": "assistant", "uuid": "a1", "parent_tool_use_id": null,
        "message": {"id": "msg_1", "model": "claude-sonnet-4-6",
            "content": [{"type": "text",
                "text": "Let me walk through the migration plan. First, we'll need to update the datab"}],
            "usage": {"input_tokens": 40, "output_tokens": 18}}});
    if aborted {
        split["aborted"] = json!(true);
    }
    s.event(json!({"type": "sdk", "at": DEMO_START_MS, "message": split}));
    s.lines()
}

#[test]
fn an_interrupted_reply_carries_the_badge_and_its_title() {
    let mut app = app();
    let (view, cx) = open(&mut app, &cut_short(true));
    // :133-135: the mid-word reply is the row.
    let text = cx.update(|_, cx| format!("{:?}", view.read(cx).transcript().rows));
    assert!(text.contains("update the datab"), "{text}");
    // :137-139: the badge and its text.
    let message = bounds(cx, "assistant-message");
    let badge = bounds(cx, "assistant-aborted-badge");
    assert!(message.contains(&badge.center()), "in the reply's header");
    assert_eq!(ABORTED_BADGE, "Interrupted");
    // :140: its `title`, the tooltip a hover opens.
    assert!(
        ABORTED_TITLE
            .to_lowercase()
            .contains("cut short by an interrupt"),
        "{ABORTED_TITLE}"
    );
    let tooltip: &'static str = format!("tooltip: {ABORTED_TITLE}").leak();
    assert!(!drawn(cx, tooltip), "no tooltip before the hover");
    cx.simulate_mouse_move(badge.center(), None, Modifiers::none());
    settle(cx);
    cx.executor().advance_clock(Duration::from_millis(600));
    settle(cx);
    assert!(drawn(cx, tooltip), "the badge's tooltip");
}

#[test]
fn a_reply_that_finished_has_no_interrupted_badge() {
    let mut app = app();
    let (_, cx) = open(&mut app, &cut_short(false));
    assert!(drawn(cx, "assistant-message"));
    assert!(!drawn(cx, "assistant-aborted-badge"));
}

// ---- cc-parity-2.1.301-compact-transcript-path -------------------------

const SESSION: &str = "aaaaaaaa-bbbb-cccc-dddd-000002301b01";
const PATH: &str =
    "~/.claude/projects/-Users-me-claudius/aaaaaaaa-bbbb-cccc-dddd-000002301b01.jsonl";

fn resumed() -> Value {
    json!({"type": "ready", "sessionId": SESSION, "transcriptPath": PATH})
}

fn boundary(s: &mut Script) {
    s.event(json!({"type": "sdk", "message": {
        "type": "system", "subtype": "compact_boundary", "uuid": "cb-301",
        "compact_metadata": {"trigger": "auto", "pre_tokens": 182_400, "post_tokens": 14_900}}}));
}

fn user_text(s: &mut Script, uuid: &str, text: &str) {
    s.event(json!({"type": "sdk", "message": {
        "type": "user", "uuid": uuid, "parent_tool_use_id": null,
        "message": {"role": "user", "content": [{"type": "text", "text": text}]}}}));
}

fn assistant_text(s: &mut Script, uuid: &str, text: &str) {
    s.event(json!({"type": "sdk", "message": {
        "type": "assistant", "uuid": uuid, "parent_tool_use_id": null,
        "message": {"id": format!("msg_{uuid}"), "model": "claude-sonnet-4-6",
            "content": [{"type": "text", "text": text}]}}}));
}

/// The spec's `AFTER`, without its `replay_done`.
fn after(s: &mut Script) {
    user_text(s, "u-2", "Now add the migration for the new column.");
    assistant_text(
        s,
        "a-2",
        "Added `lib/server/db-migrations/042_add_archived.sql`.",
    );
}

fn compactions(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> Vec<Pill> {
    pills(view, cx)
        .into_iter()
        .map(|(_, p)| p)
        .filter(|p| matches!(p, Pill::Compaction { .. }))
        .collect()
}

fn row_actions(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> Vec<RowAction> {
    cx.update(|_, cx| view.read(cx).row_actions().to_vec())
}

#[test]
fn a_resumed_sessions_compaction_row_says_where_the_earlier_messages_are_saved() {
    let mut s = prelude(resumed());
    boundary(&mut s);
    after(&mut s);
    done(&mut s);
    let mut app = app();
    let (view, cx) = open(&mut app, &s.lines());
    // :57-61: the line, its copy, the path, and the row's own label.
    let line = bounds(cx, "compact-earlier-saved");
    let divider = bounds(cx, "compaction-divider");
    assert!(divider.contains(&line.center()), "{line:?} in {divider:?}");
    assert!(
        EARLIER_SAVED_LEAD.starts_with("Earlier messages aren't loaded in this resumed session"),
        "{EARLIER_SAVED_LEAD}"
    );
    assert_eq!(
        EARLIER_SAVED_LEAD,
        "Earlier messages aren't loaded in this resumed session \u{2014} they're saved in "
    );
    let got = compactions(&view, cx);
    assert_eq!(got.len(), 1, "{got:?}");
    let Pill::Compaction {
        label,
        earlier_saved_in,
        ..
    } = &got[0]
    else {
        unreachable!()
    };
    assert_eq!(label, "Compacted earlier conversation");
    assert_eq!(earlier_saved_in.as_deref(), Some(PATH));
    // The path is drawn in the line (its `title` the same path).
    let path = bounds(cx, "compact-earlier-path");
    assert!(line.contains(&path.center()), "{path:?} in {line:?}");
    assert!(path.size.width > px(300.), "the whole path: {path:?}");
    // SystemPill.tsx:414-424: "View full history" opens the session viewer.
    assert_eq!(EARLIER_HISTORY_LINK, "View full history");
    let link = bounds(cx, "compact-earlier-history-link");
    assert!(line.contains(&link.center()), "{link:?} in {line:?}");
    assert!(row_actions(&view, cx).is_empty());
    cx.simulate_click(link.center(), Modifiers::default());
    settle(cx);
    assert_eq!(
        row_actions(&view, cx),
        [RowAction::Navigate(format!("/sessions/{SESSION}"))]
    );
    // With a workspace id set, the link includes `/<workspaceId>`.
    view.update(cx, |v, cx| v.set_workspace_id(Some("wks_demo".into()), cx));
    settle(cx);
    let link = bounds(cx, "compact-earlier-history-link");
    cx.simulate_click(link.center(), Modifiers::default());
    settle(cx);
    assert_eq!(
        row_actions(&view, cx).last(),
        Some(&RowAction::Navigate(format!(
            "/wks_demo/sessions/{SESSION}"
        )))
    );
    // `encodeURIComponent(sessionId)`.
    assert_eq!(history_href("a b/c"), "/sessions/a%20b%2Fc");
}

#[test]
fn a_long_resumed_session_gets_the_row_once_paging_reaches_the_top() {
    // More turns after the compaction than the reattach window holds: the
    // replay starts below the summary.
    let mut s = prelude(resumed());
    after(&mut s);
    s.event(json!({"type": "replay_done", "hasMoreAbove": true}));
    let lines = s.lines();
    let mut state = replay(&lines);
    {
        let mut app = app();
        let (view, cx) = open_state(&mut app, state.clone(), 900.);
        assert!(compactions(&view, cx).is_empty());
        assert!(!drawn(cx, "compact-earlier-saved"));
    }
    // "Load older" fetches the page that reaches the top (`hasMore: false`).
    let mut env = FixedEnv::new(DEMO_START_MS);
    let fetch = state
        .load_older(&mut env)
        .into_iter()
        .find_map(|e| match e {
            Effect::Fetch(req) => Some(req),
            _ => None,
        })
        .expect("the transcript page's fetch");
    assert!(
        fetch
            .url
            .starts_with(&format!("/api/sessions/{SESSION}/transcript")),
        "{}",
        fetch.url
    );
    let page = json!({"hasMore": false, "messages": [
        {"type": "system", "uuid": "cb-disk-301"},
        {"type": "user", "uuid": "summary-301", "isCompactSummary": true,
         "message": {"role": "user", "content":
            "This session is being continued from a previous conversation that ran out of context."}},
        {"type": "user", "uuid": "u-1",
         "message": {"role": "user", "content": [{"type": "text", "text": "Add an archived flag."}]}},
        {"type": "assistant", "uuid": "a-1",
         "message": {"id": "msg_a-1", "role": "assistant",
            "content": [{"type": "text", "text": "Planning the column."}]}},
    ]});
    let _ = state.fetch_settled(
        fetch.id,
        FetchOutcome::Response {
            status: 200,
            body: page.to_string(),
        },
        &mut env,
    );
    let mut app = app();
    let (view, cx) = open_state(&mut app, state, 900.);
    // :107-110: the older turn is there, and exactly one line with the path.
    let text = cx.update(|_, cx| format!("{:?}", view.read(cx).transcript().rows));
    assert!(text.contains("Planning the column."), "{text}");
    let got = compactions(&view, cx);
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(
        matches!(&got[0], Pill::Compaction { earlier_saved_in: Some(p), .. } if p == PATH),
        "{got:?}"
    );
    assert!(drawn(cx, "compact-earlier-saved"));
    assert!(drawn(cx, "compact-earlier-path"));
}

#[test]
fn a_fresh_sessions_compaction_row_has_no_transcript_line() {
    // No `transcriptPath` on `ready`, and the earlier turns are above the
    // boundary.
    let mut s = prelude(json!({"type": "ready", "sessionId": SESSION}));
    user_text(&mut s, "u-1", "Read the whole repo.");
    assistant_text(&mut s, "a-1", "Done reading.");
    boundary(&mut s);
    after(&mut s);
    done(&mut s);
    let mut app = app();
    let (view, cx) = open(&mut app, &s.lines());
    let got = compactions(&view, cx);
    assert!(
        matches!(
            &got[..],
            [Pill::Compaction { label, earlier_saved_in: None, .. }]
                if label == "Compacted earlier conversation"
        ),
        "{got:?}"
    );
    assert!(drawn(cx, "compaction-divider"));
    assert!(!drawn(cx, "compact-earlier-saved"));
    assert!(!drawn(cx, "compact-earlier-history-link"));
}

#[test]
fn a_live_sessions_boundary_under_its_turns_has_no_line_even_when_resumed() {
    // SystemPill.tsx:375: `!!transcriptPath && !entry.afterMessageUuid`. A
    // resumed session that compacts again keeps the earlier turns above
    // that row.
    let mut s = prelude(resumed());
    user_text(&mut s, "u-1", "Read the whole repo.");
    assistant_text(&mut s, "a-1", "Done reading.");
    boundary(&mut s);
    after(&mut s);
    done(&mut s);
    let mut app = app();
    let (_, cx) = open(&mut app, &s.lines());
    assert!(drawn(cx, "compaction-divider"));
    assert!(!drawn(cx, "compact-earlier-saved"));
}

// ---- cc-parity-2.1.216-context-and-compact (the client half) -----------

/// The spec's `/compact` turn: the `slash_invoked` breadcrumb, then a
/// `result` with no `compact_boundary` between them.
fn compact_turn(result: Value) -> ChatState {
    let mut s = prelude(ready());
    done(&mut s);
    s.event(json!({"type": "sdk", "message": {
        "type": "system", "subtype": "slash_invoked", "uuid": "sys-2", "command": "/compact",
        "args": ""}}));
    s.event(json!({"type": "sdk", "message": result}));
    replay(&s.lines())
}

#[test]
fn a_compact_turn_that_ends_without_a_boundary_leaves_compaction_failed() {
    // :159-174, :180-182: the one error the banner would show.
    let state = compact_turn(json!({
        "type": "result", "uuid": "result-1", "subtype": "error_during_execution",
        "errors": ["compaction summarization failed"],
        "num_turns": 1, "duration_ms": 500, "duration_api_ms": 500}));
    assert_eq!(
        state.errors,
        [json!("Compaction failed: compaction summarization failed")]
    );
    // :198-226: the budget stop is the only error, not a second
    // "Compaction failed".
    let state = compact_turn(json!({
        "type": "result", "uuid": "result-2", "subtype": "error_max_budget_usd",
        "total_cost_usd": 5, "num_turns": 1, "duration_ms": 500, "duration_api_ms": 500}));
    assert_eq!(state.errors.len(), 1, "{:?}", state.errors);
    let only = state.errors[0].as_str().expect("a string");
    assert!(
        only.starts_with("Session stopped: max budget reached"),
        "{only}"
    );
    assert!(!format!("{:?}", state.errors).contains("Compaction failed"));
    // A turn that isn't a `/compact` reports no compaction failure.
    let mut s = prelude(ready());
    done(&mut s);
    s.event(json!({"type": "sdk", "message": {
        "type": "result", "uuid": "result-3", "subtype": "error_during_execution",
        "errors": ["compaction summarization failed"],
        "num_turns": 1, "duration_ms": 500, "duration_api_ms": 500}}));
    let state = replay(&s.lines());
    assert!(
        !format!("{:?}", state.errors).contains("Compaction failed"),
        "{:?}",
        state.errors
    );
}

// ---- cc-parity-2.1.326-rate-limit-reset-and-hook-stop ------------------

/// The view's clock ([`open_state`]'s `set_now`).
const NOW_MS: f64 = DEMO_START_MS + 3_600_000.0;

/// The spec's `RESET_PASSED_AT`: two minutes before the page's clock.
fn reset_passed_at() -> f64 {
    (NOW_MS / 1000.0).floor() - 120.0
}

/// The spec's `rateLimitTranscript()`: a rejected 5-hour limit whose reset
/// has already passed, then the CLI's "You've hit your session limit".
fn limit_reset() -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.event(ready());
    s.event(json!({"type": "sdk", "message": {
        "type": "system", "subtype": "init", "uuid": "sys-init-326r", "model": "claude-sonnet-4-6"}}));
    user_text(&mut s, "u-1", "Finish the settings-loader refactor.");
    done(&mut s);
    s.event(json!({"type": "plan_usage", "subscriptionType": "max",
        "rateLimitsAvailable": false, "rateLimits": null}));
    s.event(json!({"type": "sdk", "message": {
        "type": "rate_limit_event", "uuid": "rl-326", "session_id": "s",
        "rate_limit_info": {"status": "rejected", "rateLimitType": "five_hour",
            "resetsAt": reset_passed_at()}}}));
    assistant_text(
        &mut s,
        "a-hit-326",
        "You've hit your session limit \u{b7} resets 3pm",
    );
    s.lines()
}

/// The names of the drawn links (`<a>`s, by their text).
fn links(cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|window, _| {
        probe::all(window)
            .into_iter()
            .filter(|s| s.role() == Some(Role::Link))
            .filter_map(|s| s.name().map(str::to_owned))
            .collect()
    })
}

/// `RateLimitUpgradeLinks` (RateLimitHitPanel.tsx:56-87), by their text.
const UPGRADE_LINKS: [&str; 3] = [
    "Get more usage",
    "Upgrade your plan",
    "Upgrade to Team plan",
];

#[test]
fn a_usage_limit_whose_reset_has_passed_drops_the_upgrade_hint() {
    let mut app = app();
    let (view, cx) = open(&mut app, &limit_reset());
    // The plan the stream's `plan_usage` names, as claudius-app passes it
    // (U05f's `set_levers`): a Max plan is offered "Get more usage".
    view.update(cx, |v, cx| {
        v.set_levers(
            Levers {
                subscription_type: Some("max".into()),
                ..Levers::default()
            },
            cx,
        )
    });
    settle(cx);
    // :122-124: the panel's notice, in the panel under the hit.
    let panel = bounds(cx, "rate-limit-hit-panel");
    let notice = bounds(cx, "rate-limit-reset-notice");
    assert!(panel.contains(&notice.center()), "{notice:?} in {panel:?}");
    // :126-130: what the view draws at its clock (`rate_limit::hit_panel`):
    // the header stays as history, the notice is the last line's only
    // part, no countdown ("until reset") and no "Out of usage?".
    let hit = cx
        .update(|_, cx| {
            view.read(cx)
                .transcript()
                .rows
                .iter()
                .find_map(|r| match r {
                    Row::Assistant(m) => m.rate_limit_hit.clone(),
                    _ => None,
                })
        })
        .expect("the hit's panel");
    let clock = cx.update(|_, cx| view.read(cx).clock_ms());
    assert_eq!(clock, NOW_MS);
    let p = rate_limit::hit_panel(&hit, clock, false, rate_limit::format_reset_clock);
    assert!(
        matches!(&p.title, HitTitle::Limit { text, .. } if text == "You've hit your 5-hour limit"),
        "{:?}",
        p.title
    );
    assert_eq!(LIMIT_RESET_NOTICE, "This limit has reset.");
    assert_eq!(
        p.next.parts,
        [Part::Muted {
            text: LIMIT_RESET_NOTICE,
            testid: Some("rate-limit-reset-notice"),
        }]
    );
    assert_eq!(p.countdown, None);
    assert_eq!(p.auto_continue, None);
    assert!(!drawn(cx, "rate-limit-hit-countdown"));
    // :133: the rejected pill drops its next steps the same way.
    let pill = bounds(cx, "rate-limit-pill");
    let pill_notice = bounds(cx, "rate-limit-pill-reset-notice");
    assert!(
        pill.contains(&pill_notice.center()),
        "{pill_notice:?} in {pill:?}"
    );
    assert!(!drawn(cx, "rate-limit-pill-countdown"));
    assert!(!drawn(cx, "rate-limit-upgrade"));
    // :136-138: no get-more-usage link, and no upgrade link anywhere.
    assert!(!drawn(cx, "rate-limit-get-more-usage-link"));
    let shown = links(cx);
    for link in UPGRADE_LINKS {
        assert!(!shown.iter().any(|l| l == link), "{link} in {shown:?}");
    }
    // The control: two minutes before the reset the same transcript
    // offers them, in the panel and in the pill.
    view.update(cx, |v, cx| {
        v.set_now(reset_passed_at() * 1000.0 - 120_000.0, cx)
    });
    settle(cx);
    assert!(!drawn(cx, "rate-limit-reset-notice"));
    assert!(!drawn(cx, "rate-limit-pill-reset-notice"));
    assert!(drawn(cx, "rate-limit-get-more-usage-link"));
    let shown = links(cx);
    for link in UPGRADE_LINKS {
        assert!(shown.iter().any(|l| l == link), "{link} in {shown:?}");
    }
    assert_eq!(
        shown.iter().filter(|l| *l == "Upgrade your plan").count(),
        2,
        "the panel's and the pill's: {shown:?}"
    );
}

const HOOK_326_STDERR: &str = "eslint: 2 errors in lib/server/migrate.ts";
const STOP_326: &str = "Stop hook stopped Claude: 3 specs in tests/unit are still failing";

/// The spec's `hookTranscript()`: a failed PostToolUse hook (not one of
/// the lifecycle hooks that always get a pill) and a Stop hook's
/// `system/informational` with `prevent_continuation`.
fn hook_stop() -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.event(ready());
    s.event(json!({"type": "sdk", "message": {
        "type": "system", "subtype": "init", "uuid": "sys-init-326h", "model": "claude-sonnet-4-6"}}));
    user_text(
        &mut s,
        "u-1",
        "Wrap up the migration and stop when the tests pass.",
    );
    assistant_text(
        &mut s,
        "a-1",
        "Migration done \u{2014} handing off to the Stop hook.",
    );
    s.event(json!({"type": "sdk", "message": {
        "type": "system", "subtype": "hook_response", "uuid": "hook-response-326", "hook_id": "h-lint",
        "hook_name": "PostToolUse", "hook_event": "PostToolUse", "output": "", "stdout": "",
        "stderr": HOOK_326_STDERR, "exit_code": 2, "outcome": "error"}}));
    s.event(json!({"type": "sdk", "message": {
        "type": "system", "subtype": "informational", "uuid": "info-stop-326", "session_id": "s",
        "level": "notice", "content": STOP_326, "prevent_continuation": true}}));
    done(&mut s);
    s.lines()
}

#[test]
fn a_hook_that_stops_claude_is_amber_and_a_failed_hook_shows_its_reason() {
    let mut app = app();
    let (view, cx) = open(&mut app, &hook_stop());
    // :146-148: the failed hook's pill, with "exit 2" in it.
    let (uuid, pill) = hook_pill(&view, cx);
    assert_eq!(
        pill,
        Pill::HookFailure {
            label: "Hook PostToolUse \u{2192} error".into(),
            detail: Some("exit 2".into()),
            stderr: Some(Arc::from(HOOK_326_STDERR)),
            expanded: false,
        }
    );
    assert!(drawn(cx, "hook-failure-pill"));
    let toggle = format!("pill-{uuid}");
    let button = cx
        .update(|window, _| probe::find(window, &toggle))
        .expect("the pill's button");
    assert_eq!(
        button.name(),
        Some("Hook PostToolUse \u{2192} error \u{2014} exit 2")
    );
    // :149-151: the reason shows by default, under the pill's line, closed
    // (one line of stderr).
    let pill_box = bounds(cx, "hook-failure-pill");
    let reason = bounds(cx, "hook-failure-reason");
    assert!(
        reason.origin.y > pill_box.origin.y && reason.bottom() <= pill_box.bottom(),
        "under the pill's line: {reason:?} in {pill_box:?}"
    );
    assert_eq!(reason.size.height, reason_height(1));
    assert!(!drawn(cx, "hook-failure-reason-expanded"));
    assert_eq!(button.expanded(), Some(false));
    // :153-160: the Stop hook's line, once: an info row (`data-kind`) with
    // the warning level's amber (`data-info-level="warning"`), the reason
    // in its text and "blocked" beside it.
    let rows: Vec<(SystemEntryKind, Pill)> = cx.update(|_, cx| {
        view.read(cx)
            .transcript()
            .rows
            .iter()
            .filter_map(|r| match r {
                Row::System(s) => Some((s.kind, s.pill.clone())),
                _ => None,
            })
            .collect()
    });
    let stops: Vec<&(SystemEntryKind, Pill)> = rows
        .iter()
        .filter(|(_, p)| format!("{p:?}").contains("Stop hook stopped Claude"))
        .collect();
    assert_eq!(stops.len(), 1, "{rows:?}");
    let (kind, stop) = stops[0];
    assert_eq!(*kind, SystemEntryKind::Info);
    let Pill::Plain {
        icon_tone,
        row_tone,
        label,
        count,
        detail,
        ..
    } = stop
    else {
        panic!("{stop:?}")
    };
    assert_eq!((*icon_tone, *row_tone), (Tone::Amber, Tone::Amber));
    assert_eq!(label, STOP_326);
    assert!(label.contains("3 specs in tests/unit are still failing"));
    assert_eq!(detail.as_deref(), Some("blocked"));
    assert_eq!(count, &None);
    // It is drawn, under the failed hook: the plain pills are the init's
    // "Session ready" (above the hook) and this one, and GPUI keeps the
    // last-drawn bounds of a shared selector.
    let plain: Vec<SystemEntryKind> = rows
        .iter()
        .filter(|(_, p)| matches!(p, Pill::Plain { .. }))
        .map(|(k, _)| *k)
        .collect();
    assert_eq!(plain, [SystemEntryKind::Init, SystemEntryKind::Info]);
    let line = bounds(cx, "pill");
    assert!(
        line.origin.y >= pill_box.bottom(),
        "{line:?} under {pill_box:?}"
    );
}

// ---- cc-parity-2.1.326-stopped-agent-rows (U21o2) ----------------------------

/// `cc-parity-2.1.326-stopped-agent-rows.spec.ts`'s `EVENTS` (:28-158): an
/// Agent call whose subagent finishes a Read, starts a Bash that never
/// gets a result, and is stopped (`task_notification`, `stopped`).
fn stopped_agent() -> Vec<EventLine> {
    let at = |ms: f64| DEMO_START_MS - ms;
    let mut s = prelude(ready());
    done(&mut s);
    s.event(json!({"type": "sdk", "at": at(5_000.), "message": {
        "type": "user", "uuid": "user-sa-1", "parent_tool_use_id": null, "isSynthetic": false,
        "message": {"role": "user", "content": [{"type": "text", "text": "Run the test suite in a subagent."}]}}}));
    s.event(json!({"type": "sdk", "at": at(4_000.), "message": {
        "type": "assistant", "uuid": "assistant-sa-1", "parent_tool_use_id": null,
        "message": {"id": "msg_sa_1", "model": "claude-sonnet-4-6", "content": [
            {"type": "text", "text": "Handing the test run to a subagent."},
            {"type": "tool_use", "id": "toolu_agent_326_1", "name": "Agent", "input": {
                "subagent_type": "general-purpose", "description": "Run the test suite",
                "prompt": "Run the unit tests and report failures."}}],
            "usage": {"input_tokens": 40, "output_tokens": 20}}}}));
    s.event(json!({"type": "sdk", "at": at(3_500.), "message": {
        "type": "system", "subtype": "task_started", "uuid": "sys-task-started-sa", "task_id": "task_sa_1",
        "tool_use_id": "toolu_agent_326_1", "description": "Run the test suite",
        "subagent_type": "general-purpose"}}));
    s.event(json!({"type": "sdk", "at": at(3_000.), "message": {
        "type": "assistant", "uuid": "sub-assistant-sa-1", "parent_tool_use_id": "toolu_agent_326_1",
        "message": {"id": "msg_sub_sa_1", "model": "claude-sonnet-4-6", "content": [
            {"type": "tool_use", "id": "toolu_inner_read_326_1", "name": "Read",
                "input": {"file_path": "/tmp/package.json"}}],
            "usage": {"input_tokens": 20, "output_tokens": 10}}}}));
    s.event(json!({"type": "sdk", "at": at(2_800.), "message": {
        "type": "user", "uuid": "sub-user-sa-1", "parent_tool_use_id": "toolu_agent_326_1",
        "message": {"role": "user", "content": [{"type": "tool_result",
            "tool_use_id": "toolu_inner_read_326_1", "content": "{ \"name\": \"demo\" }"}]}}}));
    s.event(json!({"type": "sdk", "at": at(2_500.), "message": {
        "type": "assistant", "uuid": "sub-assistant-sa-2", "parent_tool_use_id": "toolu_agent_326_1",
        "message": {"id": "msg_sub_sa_2", "model": "claude-sonnet-4-6", "content": [
            {"type": "tool_use", "id": "toolu_inner_bash_326_1", "name": "Bash",
                "input": {"command": "bun run test"}}],
            "usage": {"input_tokens": 20, "output_tokens": 10}}}}));
    s.event(json!({"type": "sdk", "at": at(1_000.), "message": {
        "type": "system", "subtype": "task_notification", "uuid": "sys-task-notification-sa",
        "task_id": "task_sa_1", "tool_use_id": "toolu_agent_326_1", "status": "stopped",
        "summary": "Run the test suite"}}));
    s.lines()
}

/// The Task card of tool call `id`.
fn task_card(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, id: &str) -> TaskCard {
    cx.update(|_, cx| {
        view.read(cx)
            .transcript()
            .rows
            .iter()
            .filter_map(|r| match r {
                Row::Assistant(a) => Some(a.blocks.clone()),
                _ => None,
            })
            .flatten()
            .find_map(|b| match b {
                AssistantBlock::Tool(t) if t.id == id => match t.card.clone() {
                    Card::Task(c) => Some(c),
                    _ => None,
                },
                _ => None,
            })
            .unwrap_or_else(|| panic!("no Task card for {id}"))
    })
}

/// A Task card's subagent calls, in order.
fn inner_calls(t: &TaskCard) -> Vec<CallCard> {
    t.body
        .as_ref()
        .expect("the open card's body")
        .inner
        .iter()
        .flat_map(|m| match m {
            SubMessage::Assistant { blocks, .. } => blocks.clone(),
            SubMessage::User { .. } => Vec::new(),
        })
        .filter_map(|b| match b {
            SubBlock::Tool(c) => Some(*c),
            _ => None,
        })
        .collect()
}

/// The texts the frame pushed (`TranscriptView::a11y_pushed`), as
/// `(key, value, description)` of each node.
fn pushed_texts(
    view: &Entity<TranscriptView>,
    cx: &mut VisualTestContext,
) -> Vec<(String, String, String)> {
    view.read_with(cx, |v, _| v.a11y_pushed())
        .into_iter()
        .flat_map(|p| {
            let key = p.key().to_owned();
            p.plan
                .nodes()
                .iter()
                .map(|n| {
                    (
                        key.clone(),
                        n.value().unwrap_or_default().to_owned(),
                        n.description().unwrap_or_default().to_owned(),
                    )
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// cc-parity-2.1.326-stopped-agent-rows, "a stopped agent's unfinished
/// last command reads Interrupted, not running" (:193-222).
#[test]
fn a_stopped_agents_unfinished_call_reads_interrupted_and_the_finished_one_keeps_its_state() {
    let mut app = app();
    let (view, cx) = open(&mut app, &stopped_agent());
    view.update(cx, |v, cx| v.set_a11y_always(true, cx));
    // :196-198: the Task card, `data-task-status="stopped"`.
    assert!(drawn(cx, "task-toggle"));
    assert_eq!(task_card(&view, cx, "toolu_agent_326_1").status, "stopped");
    // :201-204: open its trail.
    if !drawn(cx, "task-body") {
        let toggle = bounds(cx, "task-toggle");
        cx.simulate_click(toggle.center(), Modifiers::default());
        settle(cx);
    }
    assert!(drawn(cx, "task-body"));
    // :206-207: two calls in the trail.
    let calls = inner_calls(&task_card(&view, cx, "toolu_agent_326_1"));
    let names: Vec<&str> = calls.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Read", "Bash"]);
    // :209-211: the finished Read keeps its completed state.
    assert_eq!(calls[0].status, CallStatus::Ok);
    // :213-222: the Bash is settled as stopped: not "not run", no timer,
    // no pulse.
    assert_eq!(
        calls[1].status,
        CallStatus::Interrupted(SettledToolReason::Stopped)
    );
    assert!(!calls[1].dim(), "data-not-run is not set");
    assert_eq!(calls[1].timer(), None);
    // As drawn: the `tool-call-interrupted` badge is inside the Bash card
    // (and the frame pushes one, below); the Read card has its check
    // mark; nothing pulses or counts.
    let read = bounds(cx, "tool-call:Read");
    let bash = bounds(cx, "tool-call:Bash");
    let badge = bounds(cx, "tool-call-interrupted");
    assert!(
        bash.contains(&badge.center()) && !read.contains(&badge.center()),
        "{badge:?} in Bash {bash:?}, not Read {read:?}"
    );
    let ok = bounds(cx, "tool-call-ok");
    assert!(read.contains(&ok.center()), "{ok:?} in Read {read:?}");
    assert!(!drawn(cx, "tool-call-pulse"));
    // The badge's text and its `title` (:218-220), as the frame pushed
    // them: "Interrupted · agent stopped", described by the title.
    let texts = pushed_texts(&view, cx);
    let interrupted: Vec<_> = texts
        .iter()
        .filter(|(k, _, _)| k.ends_with("/status:interrupted"))
        .collect();
    assert_eq!(interrupted.len(), 1, "{texts:?}");
    assert_eq!(interrupted[0].1, "Interrupted \u{b7} agent stopped");
    assert!(
        interrupted[0].2.contains("agent was stopped"),
        "{interrupted:?}"
    );
    assert!(
        !texts.iter().any(|(k, _, _)| k.contains("/status:elapsed")),
        "no elapsed timer"
    );
    // The `title` is the badge's tooltip.
    let title = SettledToolReason::Stopped.title();
    let tooltip: &'static str = Box::leak(format!("tooltip: {title}").into_boxed_str());
    assert!(!drawn(cx, tooltip));
    cx.simulate_mouse_move(badge.center(), None, Modifiers::default());
    settle(cx);
    cx.executor().advance_clock(Duration::from_millis(600));
    settle(cx);
    assert!(drawn(cx, tooltip), "the title on hover");
}

// ---- cc-parity-2.1.247-peer-message-collapse (U21o2) -------------------------

/// The spec's `peerRecord` (:187-210): a peer message read back from disk,
/// `is_meta`, queued (the raw envelope) or idle (the "Another Claude
/// session sent a message:" one), with its `origin`.
fn peer_record(uuid: &str, at: f64, name: &str, sock: &str, body: &str, queued: bool) -> Value {
    let envelope = format!(
        "<cross-session-message from=\"uds:{sock}\" from-name=\"{name}\" from-mode=\"bypass\">\n{body}\n</cross-session-message>"
    );
    let content = if queued {
        envelope
    } else {
        format!("Another Claude session sent a message:\n{envelope}")
    };
    let mut message = json!({
        "type": "user", "uuid": uuid, "session_id": SESSION, "parent_tool_use_id": null,
        "is_meta": true, "timestamp": "2026-02-25T06:13:30.000Z",
        "message": {"role": "user", "content": content},
        "origin": {"kind": "peer", "from": format!("uds:{sock}"), "name": name, "fromMode": "bypass", "body": body},
    });
    if queued {
        message["isQueuedCommand"] = json!(true);
    }
    json!({"type": "sdk", "at": at, "message": message})
}

fn peer_reply(uuid: &str, at: f64, text: &str) -> Value {
    json!({"type": "sdk", "at": at, "message": {
        "type": "assistant", "uuid": uuid, "parent_tool_use_id": null,
        "message": {"id": format!("msg_{uuid}"), "model": "claude-sonnet-4-6",
            "content": [{"type": "text", "text": text}], "usage": {"input_tokens": 1, "output_tokens": 1}}}})
}

/// cc-parity-2.1.247-peer-message-collapse, "peer messages replayed from
/// disk after a tab switch still render (both delivery shapes)"
/// (:182-260): the spec's replay, its two peer records and three replies.
#[test]
fn peer_messages_replayed_from_disk_render_in_both_delivery_shapes() {
    let mut app = app();
    let t = 1_772_000_000_000.0;
    let mut s = prelude(ready());
    s.event(peer_reply("r-1", t, "Working on the bench harness."));
    s.event(peer_record(
        "peer-queued",
        t + 10_000.,
        "compliance-benchmark-7b",
        "/tmp/cc-socks/4757.sock",
        "FYI: new private lane cases/.\nPlease stay out of it.",
        true,
    ));
    s.event(peer_reply(
        "r-2",
        t + 20_000.,
        "Noted \u{2014} staying out of cases/.",
    ));
    s.event(peer_record(
        "peer-idle",
        t + 30_000.,
        "compliance-benchmark-07",
        "/tmp/cc-socks/3974.sock",
        "node@22 is fixed.",
        false,
    ));
    s.event(peer_reply(
        "r-3",
        t + 40_000.,
        "Thanks, re-running with node@22.",
    ));
    done(&mut s);
    let (view, cx) = open(&mut app, &s.lines());
    view.update(cx, |v, cx| v.set_a11y_always(true, cx));
    settle(cx);
    // :251: the last reply is there.
    let texts = pushed_texts(&view, cx);
    assert!(
        texts
            .iter()
            .any(|(_, v, _)| v.contains("Thanks, re-running with node@22.")),
        "{texts:?}"
    );
    // :253-256: two peer rows, in order, each its one-line preview (the
    // header's button is named by the preview it draws).
    let headers: Vec<(f32, String)> = cx.update(|window, _| {
        probe::all(window)
            .into_iter()
            // The headers (`peer-<uuid>`), not the sender links beside
            // them (`peer-open-<uuid>`, U21p5).
            .filter(|n| {
                n.path
                    .last()
                    .is_some_and(|id| id.starts_with("peer-") && !id.starts_with("peer-open-"))
            })
            .map(|n| {
                (
                    n.bounds.map_or(0., |b| f32::from(b.origin.y)),
                    n.name().unwrap_or_default().to_owned(),
                )
            })
            .collect()
    });
    let mut headers = headers;
    headers.sort_by(|a, b| a.0.total_cmp(&b.0));
    let names: Vec<&str> = headers.iter().map(|(_, n)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "Message from compliance-benchmark-7b: FYI: new private lane cases/.",
            "Message from compliance-benchmark-07: node@22 is fixed.",
        ]
    );
    // :258-259: the raw envelope never leaks into the transcript: no text
    // the frame draws, and no row's text, has it.
    for needle in [
        "cross-session-message",
        "Another Claude session sent a message",
    ] {
        assert!(
            !texts.iter().any(|(_, v, _)| v.contains(needle)),
            "{needle} drawn: {texts:?}"
        );
        assert!(
            !names.iter().any(|n| n.contains(needle)),
            "{needle} in a header"
        );
    }
    // The bodies are collapsed (:166): the second line isn't drawn.
    assert!(
        !texts
            .iter()
            .any(|(_, v, _)| v.contains("Please stay out of it.")),
        "{texts:?}"
    );
}
