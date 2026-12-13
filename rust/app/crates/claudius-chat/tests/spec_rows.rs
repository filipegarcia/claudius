//! U21j: three Playwright specs' transcript assertions on the drawn rows, in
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
//!   (or the budget stop alone) in the session's errors. Nothing native
//!   draws that list yet (`session-error`, U26).
//!
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_a11y::probe;
use claudius_chat::fixture::{self, DEMO_START_MS, EventLine};
use claudius_chat::rows::{Pill, Row};
use claudius_chat::script::Script;
use claudius_chat::view::{
    ABORTED_BADGE, ABORTED_TITLE, EARLIER_HISTORY_LINK, EARLIER_SAVED_LEAD, HOOK_REASON_LINES,
    HOOK_REASON_MAX_H, RowAction, history_href,
};
use claudius_chat::{TranscriptChange, TranscriptSource, TranscriptView};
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
