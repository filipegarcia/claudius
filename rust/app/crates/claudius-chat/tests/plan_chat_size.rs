//! U21c2, `cc-parity-2.1.300-plan-chat-size` (its first test): the
//! transcript's plan preview follows Settings → Chat size
//! (`text-[length:var(--chat-text)] leading-7`, ToolCall.tsx:398-406), as
//! the replies around it do, and the drafted report beside it does not
//! (`text-sm leading-6`, ToolCall.tsx:413).
//!
//! A headless GPUI window has no computed style to read, so the font size
//! is read off the layout: a paragraph that wraps takes a number of lines
//! that depends on its font size, and the preview must be exactly as tall
//! as the same markdown drawn in a reference box of the same width at
//! `--chat-text`. Each test first checks that the reference heights of the
//! sizes it uses all differ, so a preview stuck at any one size fails.
//!
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use claudius_chat::fixture::{self, DEMO_START_MS, EventLine};
use claudius_chat::script::Script;
use claudius_chat::view::{
    FEEDBACK_LEADING, FEEDBACK_TEXT, PLAN_LEADING, PLAN_LEADING_2XL, PREVIEW_MAX_H, PROMPT_LEADING,
    PROMPT_LEADING_2XL, REPLY_LEADING, REPLY_LEADING_2XL,
};
use claudius_chat::{TranscriptChange, TranscriptSource, TranscriptView};
use claudius_client::state::ChatState;
use claudius_gpui_theme::ThemeName;
use claudius_gpui_theme::thin_scroll::THIN_PX;
use claudius_theme::chat::{ChatSize, TEXT_MAX_PX, TEXT_MIN_PX};
use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use gpui::{
    Bounds, Context, Entity, InteractiveElement as _, IntoElement, Modifiers, ParentElement as _,
    Pixels, Render, ScrollDelta, ScrollEvent, ScrollSource, SharedString, Styled as _,
    TestAppContext, TestDispatcher, TouchPhase, VisualTestContext, Window, div, point, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::component::text::TextView;
use serde_json::json;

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

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = bounds(cx, selector);
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

/// The window's height: every row shows, whatever the size.
const TALL: f32 = 6000.;

fn open<'a>(
    app: &'a mut TestAppContext,
    lines: &[EventLine],
    width: f32,
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    let state = fixture::replay("s", lines);
    let source: Arc<dyn TranscriptSource> = Arc::new(Source(Mutex::new(state)));
    let (view, cx) = app.add_window_view(|_, cx| {
        let mut v = TranscriptView::new(source, "s", ThemeName::Dark, cx);
        v.set_now(DEMO_START_MS + 3_600_000.0, cx);
        v
    });
    cx.simulate_resize(size(px(width), px(TALL)));
    settle(cx);
    (view, cx)
}

fn set_size(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, size: ChatSize) {
    cx.update(|_, cx| view.update(cx, |v, cx| v.set_chat_size(size, cx)));
    settle(cx);
}

/// The same markdown in a box `width` wide at `text` / `leading`.
struct Reference {
    md: SharedString,
    width: Pixels,
    text: f32,
    leading: f32,
}

impl Render for Reference {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(
            div()
                .debug_selector(|| "reference".into())
                .w(self.width)
                .text_size(px(self.text))
                .line_height(px(self.leading))
                .child(TextView::markdown("reference-md", self.md.clone()).w_full()),
        )
    }
}

/// How tall `md` is in a box `width` wide at `text` / `leading`.
fn reference(app: &mut TestAppContext, md: &str, width: Pixels, text: f32, leading: f32) -> Pixels {
    let md = SharedString::from(md.to_owned());
    let (_, cx) = app.add_window_view(|_, _| Reference {
        md,
        width,
        text,
        leading,
    });
    cx.simulate_resize(size(px(3000.), px(TALL)));
    settle(cx);
    bounds(cx, "reference").size.height
}

/// One paragraph, long enough that each tested size wraps it into a
/// different number of lines.
fn paragraph() -> String {
    "Move the settings reader into its own module and keep the old export for one release. "
        .repeat(16)
        .trim_end()
        .to_owned()
}

fn user(text: f64) -> ChatSize {
    ChatSize {
        col_rem: None,
        col_full: false,
        text_px: Some(text),
    }
}

/// The spec's transcript (:72-103): a prompt, a reply with an
/// ExitPlanMode call whose plan is `plan` and its result; then a later
/// reply with a Read call (a row below the plan's).
fn plan_turn(plan: &str) -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready();
    s.user("Plan how to split the settings loader.");
    s.text("msg_1", "Here's the plan.");
    s.tool(
        "msg_1",
        "toolu_plan_300",
        "ExitPlanMode",
        json!({"plan": plan}),
    );
    s.tool_result("toolu_plan_300", "User approved the plan.", false);
    s.tool(
        "msg_2",
        "toolu_read",
        "Read",
        json!({"file_path": "/repo/lib/server/settings.ts"}),
    );
    s.tool_result("toolu_read", "export {}", false);
    s.replay_done();
    s.lines()
}

/// The preview's box: `px-3 py-2` (ToolCall.tsx:403, :413).
const PAD_X: f32 = 12.;
const PAD_Y: f32 = 8.;

/// A preview's box around a text `text` tall: its `py-2`, up to
/// `max-h-96` (ToolCall.tsx:403, :413), where it scrolls. So a font size
/// is read off the text inside the box (`tool-call-plan-text`,
/// `tool-call-feedback-text`), which is laid out whole.
fn boxed(text: Pixels) -> Pixels {
    (text + px(2. * PAD_Y)).min(px(PREVIEW_MAX_H))
}

fn height(cx: &mut VisualTestContext, selector: &'static str) -> Pixels {
    bounds(cx, selector).size.height
}

fn all_differ(heights: &[Pixels]) -> bool {
    heights
        .iter()
        .enumerate()
        .all(|(i, a)| heights[i + 1..].iter().all(|b| a != b))
}

/// The opened preview's text width at a window `width` wide.
fn text_width(app: &mut TestAppContext, lines: &[EventLine], width: f32) -> Pixels {
    let (_, cx) = open(app, lines, width);
    click(cx, "tool-toggle:ExitPlanMode");
    bounds(cx, "tool-call-plan-preview").size.width - px(2. * PAD_X)
}

#[test]
fn the_plan_preview_is_as_large_as_the_chat_size_says() {
    let md = paragraph();
    let lines = plan_turn(&md);
    let mut app = app();
    let inner = text_width(&mut app, &lines, 900.);

    // Auto below the fluid tier is 14 px (`--chat-text: 0.875rem`), then the
    // spec's 20 px (:30), the setting's bounds (13 and 48, chat-size.ts
    // `CHAT_SIZE_BOUNDS`) and a size in between.
    let sizes = [
        (ChatSize::default(), 14.0_f32),
        (user(20.), 20.),
        (user(TEXT_MIN_PX), 13.),
        (user(17.), 17.),
        (user(TEXT_MAX_PX), 48.),
    ];
    // U21c2j: a text too tall for the box (`max-h-96`) at the box's whole
    // width scrolls, and the `scroll-thin` scrollbar takes 8 px from its
    // width: it is laid out that much narrower.
    let mut wanted = Vec::new();
    let mut scrolling = Vec::new();
    for (_, text) in sizes {
        let whole = reference(&mut app, &md, inner, text, PLAN_LEADING);
        let scrolls = whole + px(2. * PAD_Y) > px(PREVIEW_MAX_H);
        scrolling.push(scrolls);
        wanted.push(if scrolls {
            let narrow = reference(&mut app, &md, inner - px(THIN_PX), text, PLAN_LEADING);
            assert!(narrow >= whole);
            narrow
        } else {
            whole
        });
    }
    assert!(
        all_differ(&wanted),
        "each size wraps differently: {wanted:?}"
    );
    assert_eq!(scrolling, [false, true, false, true, true]);

    let (view, cx) = open(&mut app, &lines, 900.);
    click(cx, "tool-toggle:ExitPlanMode");
    for ((size, text), wanted) in sizes.into_iter().zip(wanted) {
        set_size(&view, cx, size);
        assert_eq!(cx.read(|cx| view.read(cx).chat_size()), size);
        let preview = bounds(cx, "tool-call-plan-preview");
        assert_eq!(
            height(cx, "tool-call-plan-text"),
            wanted,
            "the preview at {text} px"
        );
        assert_eq!(preview.size.height, boxed(wanted));
        // The text size doesn't move the box's width: the reference's.
        assert_eq!(preview.size.width - px(2. * PAD_X), inner);
        let scrolls = scrolling[sizes.iter().position(|s| s.1 == text).unwrap()];
        assert_eq!(
            cx.debug_bounds("tool-call-plan-scrollbar").is_some(),
            scrolls,
            "the scrollbar at {text} px"
        );
    }
}

/// With no saved size the stylesheet's fluid tier applies: at a 2000 px
/// window `--chat-text` is `clamp(1.0625rem, 0.6rem + 0.5vw, 1.75rem)`,
/// 19.6 px, and `--chat-col` is `clamp(60rem, 32rem + 30vw, 96rem)`,
/// 1112 px (globals.css:152-155). A window that wide is past `2xl`, so
/// the line height is `2xl:leading-8`.
#[test]
fn the_automatic_size_of_a_wide_window_reaches_the_plan_preview() {
    let md = paragraph();
    let lines = plan_turn(&md);
    let mut app = app();
    let inner = text_width(&mut app, &lines, 2000.);
    let fluid = reference(&mut app, &md, inner, 19.6, PLAN_LEADING_2XL);
    let small = reference(&mut app, &md, inner, 14., PLAN_LEADING_2XL);
    let saved = reference(&mut app, &md, inner, 26., PLAN_LEADING_2XL);
    assert!(all_differ(&[fluid, small, saved]));

    let (view, cx) = open(&mut app, &lines, 2000.);
    click(cx, "tool-toggle:ExitPlanMode");
    assert_eq!(bounds(cx, "assistant-message").size.width, px(1112.));
    assert_eq!(height(cx, "tool-call-plan-text"), fluid);
    // A saved size wins at every width (the inline variable on `<html>`).
    set_size(&view, cx, user(26.));
    assert_eq!(height(cx, "tool-call-plan-text"), saved);
}

/// The rows under the plan keep their place under it: a new size lays the
/// list out again.
#[test]
fn a_new_size_moves_the_rows_below_the_plan() {
    // Short enough to stay under the preview's `max-h-96` at 20 px.
    let md = paragraph()[..347].to_owned();
    let mut app = app();
    let (view, cx) = open(&mut app, &plan_turn(&md), 900.);
    click(cx, "tool-toggle:ExitPlanMode");
    let gap = |cx: &mut VisualTestContext| {
        let plan = bounds(cx, "tool-call:ExitPlanMode");
        let read = bounds(cx, "tool-call:Read");
        (plan.size.height, read.origin.y - plan.bottom())
    };
    let (small, before) = gap(cx);
    // The view asks for a new frame once per new size.
    let notified = Rc::new(Cell::new(0));
    let n = notified.clone();
    let _watch = cx.update(|_, cx| cx.observe(&view, move |_, _| n.set(n.get() + 1)));
    set_size(&view, cx, user(20.));
    assert_eq!(notified.get(), 1);
    set_size(&view, cx, user(20.));
    assert_eq!(notified.get(), 1, "the same size again changes nothing");
    let (large, after) = gap(cx);
    assert!(large > small, "the card grew: {small:?} to {large:?}");
    assert_eq!(after, before, "the next row sits as far under the card");
    set_size(&view, cx, ChatSize::default());
    assert_eq!(gap(cx), (small, before));
}

/// A reply of one paragraph (no card).
fn reply_turn(text: &str) -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready();
    s.text("msg_1", text);
    s.replay_done();
    s.lines()
}

/// The replies read the same value (`text-[length:var(--chat-text)]
/// leading-7`, AssistantMessage.tsx:137), and the column its `--chat-col`
/// (`max-w-[var(--chat-col)]`, MessageList.tsx:633).
#[test]
fn the_replies_and_the_column_follow_the_chat_size() {
    let md = paragraph();
    let lines = reply_turn(&md);
    let mut app = app();
    let width = {
        let (_, cx) = open(&mut app, &lines, 900.);
        bounds(cx, "assistant-message").size.width
    };
    // 48rem (`--chat-col`'s default below the fluid tier).
    assert_eq!(width, px(768.));
    let at = |app: &mut TestAppContext, text: f32| reference(app, &md, width, text, 28.);
    let (h14, h20) = (at(&mut app, 14.), at(&mut app, 20.));
    assert_ne!(h14, h20);

    let (view, cx) = open(&mut app, &lines, 900.);
    let auto = bounds(cx, "assistant-message").size.height;
    set_size(&view, cx, user(20.));
    assert_eq!(
        bounds(cx, "assistant-message").size.height,
        auto - h14 + h20
    );
    assert_eq!(bounds(cx, "assistant-message").size.width, px(768.));

    // The column: 40rem, and the setting's minimum (36rem).
    for (rem, wide) in [(40., 640.), (36., 576.)] {
        set_size(
            &view,
            cx,
            ChatSize {
                col_rem: Some(rem),
                col_full: false,
                text_px: None,
            },
        );
        assert_eq!(bounds(cx, "assistant-message").size.width, px(wide));
    }
}

/// The drafted report under a SendFeedback call is `text-sm leading-6` at
/// every chat size (ToolCall.tsx:413): it doesn't read `--chat-text`.
#[test]
fn the_drafted_report_keeps_its_size() {
    let details = paragraph();
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready();
    s.tool(
        "msg_1",
        "toolu_fb",
        "SendFeedback",
        json!({"title": "Settings", "details": details}),
    );
    s.replay_done();
    let lines = s.lines();
    // What the card shows: the bold title, then the details.
    let md = format!("**Settings**\n\n{details}");

    let mut app = app();
    let inner = {
        let (_, cx) = open(&mut app, &lines, 900.);
        click(cx, "tool-toggle:SendFeedback");
        bounds(cx, "tool-call-feedback-draft").size.width - px(2. * PAD_X)
    };
    let fixed = reference(&mut app, &md, inner, FEEDBACK_TEXT, FEEDBACK_LEADING);
    let as_chat = reference(&mut app, &md, inner, 20., FEEDBACK_LEADING);
    let as_reply = reference(&mut app, &md, inner, FEEDBACK_TEXT, PLAN_LEADING);
    assert!(all_differ(&[fixed, as_chat, as_reply]));
    assert_eq!((FEEDBACK_TEXT, FEEDBACK_LEADING), (14., 24.));

    let (view, cx) = open(&mut app, &lines, 900.);
    click(cx, "tool-toggle:SendFeedback");
    for size in [ChatSize::default(), user(20.)] {
        set_size(&view, cx, size);
        assert_eq!(height(cx, "tool-call-feedback-text"), fixed, "at {size:?}");
        assert_eq!(height(cx, "tool-call-feedback-draft"), boxed(fixed));
    }
}

/// One tool call, opened; the height of the box `selector` at the
/// automatic size and at 20 px.
fn heights(name: &str, input: serde_json::Value, selector: &'static str) -> (Pixels, Pixels) {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready();
    s.tool("msg_1", "toolu_1", name, input);
    s.replay_done();
    let mut app = app();
    let (view, cx) = open(&mut app, &s.lines(), 900.);
    let toggle: &'static str = Box::leak(format!("tool-toggle:{name}").into_boxed_str());
    click(cx, toggle);
    let auto = bounds(cx, selector).size.height;
    set_size(&view, cx, user(20.));
    (auto, bounds(cx, selector).size.height)
}

/// A fenced block in the plan is `text-[0.86em]` of the chat text
/// (CodeBlock.tsx:177) at 1.5 line height, so its one line grows by
/// 6 px x 0.86 x 1.5 from 14 px to 20 px; in a drafted report it stays.
#[test]
fn a_plan_s_code_block_scales_with_the_chat_size_and_a_report_s_does_not() {
    assert_eq!(PLAN_LEADING, 28.);
    let code = "```\nlet settings = read();\n```";
    let (auto, large) = heights("ExitPlanMode", json!({"plan": code}), "tool-call-plan-text");
    let grew = f32::from(large - auto);
    assert!((grew - 6. * 0.86 * 1.5).abs() < 0.75, "grew by {grew} px");

    let (auto, large) = heights(
        "SendFeedback",
        json!({"title": "", "details": code}),
        "tool-call-feedback-text",
    );
    assert_eq!(auto, large);
}

/// A saved column and text size, so that only the breakpoint moves when
/// the window crosses 1536 px (the automatic sizes change there too).
fn pinned() -> ChatSize {
    ChatSize {
        col_rem: Some(48.),
        col_full: false,
        text_px: Some(20.),
    }
}

/// A prompt of one paragraph and a reply of one paragraph.
fn prompt_and_reply(prompt: &str, reply: &str) -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready();
    s.user(prompt);
    s.text("msg_1", reply);
    s.replay_done();
    s.lines()
}

/// U21c2b: `leading-7 2xl:leading-8` on a reply (AssistantMessage.tsx:137)
/// and on the plan preview (ToolCall.tsx:403), and `leading-6
/// 2xl:leading-7` on a prompt (UserMessage.tsx:305-309). Tailwind's `2xl`
/// is `width >= 96rem`: a 1535 px window has the smaller line height, a
/// 1536 px one the larger, with the same text at the same width.
#[test]
fn the_line_heights_grow_at_the_2xl_breakpoint() {
    assert_eq!((REPLY_LEADING, REPLY_LEADING_2XL), (28., 32.));
    assert_eq!((PLAN_LEADING, PLAN_LEADING_2XL), (28., 32.));
    assert_eq!((PROMPT_LEADING, PROMPT_LEADING_2XL), (24., 28.));
    let md = paragraph();
    let prompt = "Split the settings loader, and keep the old export for one release. ".repeat(5);
    let prompt = prompt.trim_end();
    let mut app = app();

    // A reply and a prompt, at each side of the breakpoint.
    let lines = prompt_and_reply(prompt, &md);
    let mut seen = Vec::new();
    for width in [1535., 1536., 2000.] {
        let (view, cx) = open(&mut app, &lines, width);
        set_size(&view, cx, pinned());
        seen.push((
            bounds(cx, "assistant-message").size,
            bounds(cx, "user-bubble").size,
        ));
    }
    let (reply_w, bubble_w) = (seen[0].0.width, seen[0].1.width);
    assert_eq!(reply_w, px(768.));
    // The bubble's `px-4` and its 1 px border.
    let prompt_w = bubble_w - px(2. * 16. + 2.);
    let reply = |app: &mut TestAppContext, leading| reference(app, &md, reply_w, 20., leading);
    let (r28, r32) = (reply(&mut app, 28.), reply(&mut app, 32.));
    let asked = |app: &mut TestAppContext, leading| reference(app, prompt, prompt_w, 20., leading);
    let (p24, p28) = (asked(&mut app, 24.), asked(&mut app, 28.));
    assert!(r32 > r28 && p28 > p24);
    // The prompt wraps: more than one line moves.
    assert!(p28 - p24 > px(4.), "the prompt is {p24:?} tall");

    let [below, at, above] = [seen[0], seen[1], seen[2]];
    assert_eq!(at.0.width, reply_w);
    assert_eq!(at.1.width, bubble_w);
    assert_eq!(at.0.height - below.0.height, r32 - r28, "the reply");
    assert_eq!(at.1.height - below.1.height, p28 - p24, "the prompt");
    assert_eq!(above, at, "every width from 1536 px");
    // The prompt's own rows, not the reply's: a one-line prompt's bubble is
    // shorter by the other lines at `leading-6`, and at `leading-7` from
    // the breakpoint.
    let short = "Split it.";
    for (width, leading, long) in [(1535., 24., below.1.height), (1536., 28., at.1.height)] {
        let bubble = {
            let (view, cx) = open(&mut app, &prompt_and_reply(short, &md), width);
            set_size(&view, cx, pinned());
            bounds(cx, "user-bubble").size.height
        };
        let one = reference(&mut app, short, prompt_w, 20., leading);
        assert_eq!(one, px(leading), "one line");
        let all = reference(&mut app, prompt, prompt_w, 20., leading);
        assert_eq!(long - bubble, all - one, "the prompt at {width} px");
    }

    // The plan preview.
    let lines = plan_turn(&md);
    let inner = {
        let (view, cx) = open(&mut app, &lines, 1535.);
        set_size(&view, cx, pinned());
        click(cx, "tool-toggle:ExitPlanMode");
        bounds(cx, "tool-call-plan-preview").size.width - px(2. * PAD_X)
    };
    let (h28, h32) = (
        reference(&mut app, &md, inner, 20., PLAN_LEADING),
        reference(&mut app, &md, inner, 20., PLAN_LEADING_2XL),
    );
    assert!(h32 > h28);
    for (width, wanted) in [(1535., h28), (1536., h32), (2000., h32), (900., h28)] {
        let (view, cx) = open(&mut app, &lines, width);
        set_size(&view, cx, pinned());
        click(cx, "tool-toggle:ExitPlanMode");
        let preview = bounds(cx, "tool-call-plan-preview");
        assert_eq!(preview.size.width - px(2. * PAD_X), inner);
        assert_eq!(
            height(cx, "tool-call-plan-text"),
            wanted,
            "the preview in a {width} px window"
        );
        assert_eq!(preview.size.height, boxed(wanted));
    }

    // A window dragged across the breakpoint is laid out again.
    let (view, cx) = open(&mut app, &lines, 1400.);
    set_size(&view, cx, pinned());
    click(cx, "tool-toggle:ExitPlanMode");
    let height = |cx: &mut VisualTestContext| height(cx, "tool-call-plan-text");
    assert_eq!(height(cx), h28);
    cx.simulate_resize(size(px(1600.), px(TALL)));
    settle(cx);
    assert_eq!(height(cx), h32);
    cx.simulate_resize(size(px(1400.), px(TALL)));
    settle(cx);
    assert_eq!(height(cx), h28);
}

/// The drafted report has no `2xl:` class (`text-sm leading-6`,
/// ToolCall.tsx:413): the same height at each side of the breakpoint.
#[test]
fn the_drafted_report_has_no_2xl_line_height() {
    let details = paragraph();
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready();
    s.tool(
        "msg_1",
        "toolu_fb",
        "SendFeedback",
        json!({"title": "Settings", "details": details}),
    );
    s.replay_done();
    let lines = s.lines();
    let mut app = app();
    let mut heights = Vec::new();
    for width in [1535., 1536.] {
        let (view, cx) = open(&mut app, &lines, width);
        set_size(&view, cx, pinned());
        click(cx, "tool-toggle:SendFeedback");
        heights.push(bounds(cx, "tool-call-feedback-text").size);
    }
    assert_eq!(heights[0], heights[1]);
}

/// A wheel turn of `dy` px over the box `selector`.
fn wheel(cx: &mut VisualTestContext, selector: &'static str, dy: f32) {
    let at = bounds(cx, selector).center();
    cx.simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    settle(cx);
}

/// What a capped preview must do, for the box `outer` around the text
/// `inner`: the box stops at 24rem, the card ends under the box and not
/// under the text, and the wheel moves the text inside the box, down to
/// its last line and no further, and back. Returns what the card draws
/// under the box.
///
/// U21c2j: it is `scroll-thin` too. The scrollbar's 8 px strip `bar`
/// stands at the box's right edge, as tall as the box, and the text is
/// that much narrower: `px-3`, the text, `px-3`, the strip.
fn scrolls_in_its_box(
    cx: &mut VisualTestContext,
    outer: &'static str,
    inner: &'static str,
    card: &'static str,
    bar: &'static str,
) -> Pixels {
    let (frame, text) = (bounds(cx, outer), bounds(cx, inner));
    assert!(text.size.height > px(PREVIEW_MAX_H), "the text is long");
    assert_eq!(frame.size.height, px(PREVIEW_MAX_H), "max-h-96");
    assert_eq!(text.origin.y, frame.origin.y + px(PAD_Y));
    let strip = bounds(cx, bar);
    assert_eq!(strip.size, size(px(THIN_PX), px(PREVIEW_MAX_H)));
    assert_eq!(strip.right(), frame.right());
    assert_eq!(strip.top(), frame.top());
    assert_eq!(text.left(), frame.left() + px(PAD_X));
    assert_eq!(text.right() + px(PAD_X), strip.left());
    // The card ends under the box, not under the text.
    let card_bottom = bounds(cx, card).bottom();
    assert!(card_bottom < text.bottom());

    wheel(cx, outer, -100.);
    assert_eq!(bounds(cx, outer), frame, "the box stays");
    assert_eq!(bounds(cx, bar), strip, "and its scrollbar");
    assert_eq!(bounds(cx, inner).origin.y, text.origin.y - px(100.));
    // To the end: the last line and the bottom padding, no further.
    wheel(cx, outer, -100_000.);
    let end = bounds(cx, inner);
    assert_eq!(end.bottom() + px(PAD_Y), frame.bottom());
    assert_eq!(end.size, text.size);
    wheel(cx, outer, 100_000.);
    assert_eq!(bounds(cx, inner), text, "and back to the top");
    card_bottom - frame.bottom()
}

/// U21c2c: `max-h-96 overflow-y-auto` on the plan preview
/// (ToolCall.tsx:403): a long plan scrolls in a 384 px box instead of
/// growing the card, and a short one keeps its own height.
#[test]
fn a_long_plan_scrolls_in_a_box_of_24rem() {
    assert_eq!(PREVIEW_MAX_H, 384.);
    // Under the fold size (4096 bytes): no "Show more".
    let md = format!("{}\n\n{}", paragraph(), paragraph());
    assert!(md.len() < 4096);
    let mut app = app();
    let (view, cx) = open(&mut app, &plan_turn(&md), 900.);
    click(cx, "tool-toggle:ExitPlanMode");
    let under = scrolls_in_its_box(
        cx,
        "tool-call-plan-preview",
        "tool-call-plan-text",
        "tool-call:ExitPlanMode",
        "tool-call-plan-scrollbar",
    );
    // The row under the card keeps its place when the text grows.
    let read = bounds(cx, "tool-call:Read").origin.y;
    set_size(&view, cx, user(20.));
    assert_eq!(bounds(cx, "tool-call-plan-preview").size.height, px(384.));
    assert_eq!(bounds(cx, "tool-call:Read").origin.y, read);

    // A short plan: its own height, and nothing to scroll.
    let md = "Split the loader.";
    let (_, cx) = open(&mut app, &plan_turn(md), 900.);
    click(cx, "tool-toggle:ExitPlanMode");
    let (frame, text) = (
        bounds(cx, "tool-call-plan-preview"),
        bounds(cx, "tool-call-plan-text"),
    );
    assert_eq!(frame.size.height, text.size.height + px(2. * PAD_Y));
    assert!(frame.size.height < px(100.));
    // No scrollbar, and the text has the box's whole width.
    assert!(cx.debug_bounds("tool-call-plan-scrollbar").is_none());
    assert_eq!(text.size.width, frame.size.width - px(2. * PAD_X));
    // The card under the box (its result) is the same in both.
    assert_eq!(
        bounds(cx, "tool-call:ExitPlanMode").bottom() - frame.bottom(),
        under
    );
    wheel(cx, "tool-call-plan-preview", -100.);
    assert_eq!(bounds(cx, "tool-call-plan-text").origin.y, text.origin.y);
}

/// The drafted report has the same cap (ToolCall.tsx:413).
#[test]
fn a_long_drafted_report_scrolls_in_a_box_of_24rem() {
    let details = format!("{}\n\n{}", paragraph(), paragraph());
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready();
    s.tool(
        "msg_1",
        "toolu_fb",
        "SendFeedback",
        json!({"title": "Settings", "details": details}),
    );
    s.replay_done();
    let mut app = app();
    let (_, cx) = open(&mut app, &s.lines(), 900.);
    click(cx, "tool-toggle:SendFeedback");
    let under = scrolls_in_its_box(
        cx,
        "tool-call-feedback-draft",
        "tool-call-feedback-text",
        "tool-call:SendFeedback",
        "tool-call-feedback-scrollbar",
    );
    // Its caption's `mt-1` and one line, on the column's 28px (U21p11g),
    // the section's `pb-2` and the card's border: 41px, as
    // rust/scripts/tool-cards-layout.test.mjs measures the TS card.
    assert_eq!(under, px(41.), "{under:?} under the box");

    // A short report: no scrollbar, the whole width.
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready();
    s.tool(
        "msg_1",
        "toolu_fb",
        "SendFeedback",
        json!({"title": "Settings", "details": "The slider jumps."}),
    );
    s.replay_done();
    let (_, cx) = open(&mut app, &s.lines(), 900.);
    click(cx, "tool-toggle:SendFeedback");
    assert!(cx.debug_bounds("tool-call-feedback-scrollbar").is_none());
    assert_eq!(
        bounds(cx, "tool-call-feedback-text").size.width,
        bounds(cx, "tool-call-feedback-draft").size.width - px(2. * PAD_X)
    );
}
