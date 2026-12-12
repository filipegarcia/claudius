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
use claudius_chat::view::{FEEDBACK_LEADING, FEEDBACK_TEXT, PLAN_LEADING};
use claudius_chat::{TranscriptChange, TranscriptSource, TranscriptView};
use claudius_client::state::ChatState;
use claudius_gpui_theme::ThemeName;
use claudius_theme::chat::{ChatSize, TEXT_MAX_PX, TEXT_MIN_PX};
use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use gpui::{
    Bounds, Context, Entity, InteractiveElement as _, IntoElement, Modifiers, ParentElement as _,
    Pixels, Render, SharedString, Styled as _, TestAppContext, TestDispatcher, VisualTestContext,
    Window, div, px, size,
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
    let mut wanted = Vec::new();
    for (_, text) in sizes {
        wanted.push(reference(&mut app, &md, inner, text, PLAN_LEADING));
    }
    assert!(
        all_differ(&wanted),
        "each size wraps differently: {wanted:?}"
    );

    let (view, cx) = open(&mut app, &lines, 900.);
    click(cx, "tool-toggle:ExitPlanMode");
    for ((size, text), wanted) in sizes.into_iter().zip(wanted) {
        set_size(&view, cx, size);
        assert_eq!(cx.read(|cx| view.read(cx).chat_size()), size);
        let preview = bounds(cx, "tool-call-plan-preview");
        assert_eq!(
            preview.size.height,
            wanted + px(2. * PAD_Y),
            "the preview at {text} px"
        );
        // The text size doesn't move the box's width: the reference's.
        assert_eq!(preview.size.width - px(2. * PAD_X), inner);
    }
}

/// With no saved size the stylesheet's fluid tier applies: at a 2000 px
/// window `--chat-text` is `clamp(1.0625rem, 0.6rem + 0.5vw, 1.75rem)`,
/// 19.6 px, and `--chat-col` is `clamp(60rem, 32rem + 30vw, 96rem)`,
/// 1112 px (globals.css:152-155).
#[test]
fn the_automatic_size_of_a_wide_window_reaches_the_plan_preview() {
    let md = paragraph();
    let lines = plan_turn(&md);
    let mut app = app();
    let inner = text_width(&mut app, &lines, 2000.);
    let fluid = reference(&mut app, &md, inner, 19.6, PLAN_LEADING);
    let small = reference(&mut app, &md, inner, 14., PLAN_LEADING);
    let saved = reference(&mut app, &md, inner, 26., PLAN_LEADING);
    assert!(all_differ(&[fluid, small, saved]));

    let (view, cx) = open(&mut app, &lines, 2000.);
    click(cx, "tool-toggle:ExitPlanMode");
    assert_eq!(bounds(cx, "assistant-message").size.width, px(1112.));
    assert_eq!(
        bounds(cx, "tool-call-plan-preview").size.height,
        fluid + px(2. * PAD_Y)
    );
    // A saved size wins at every width (the inline variable on `<html>`).
    set_size(&view, cx, user(26.));
    assert_eq!(
        bounds(cx, "tool-call-plan-preview").size.height,
        saved + px(2. * PAD_Y)
    );
}

/// The rows under the plan keep their place under it: a new size lays the
/// list out again.
#[test]
fn a_new_size_moves_the_rows_below_the_plan() {
    let md = paragraph();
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
        assert_eq!(
            bounds(cx, "tool-call-feedback-draft").size.height,
            fixed + px(2. * PAD_Y),
            "at {size:?}"
        );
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
    let (auto, large) = heights(
        "ExitPlanMode",
        json!({"plan": code}),
        "tool-call-plan-preview",
    );
    let grew = f32::from(large - auto);
    assert!((grew - 6. * 0.86 * 1.5).abs() < 0.75, "grew by {grew} px");

    let (auto, large) = heights(
        "SendFeedback",
        json!({"title": "", "details": code}),
        "tool-call-feedback-draft",
    );
    assert_eq!(auto, large);
}
