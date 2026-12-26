//! U21c2s: the prompt cards' header lines, against headless Chromium.
//!
//! A card's header is a caps line (`text-[11px] uppercase`, which sets no
//! line height: the page's `line-height: 1.5`, 16.5 px) over a `mt-0.5
//! text-sm` title (20 px): the plan overlay's (Overlay.tsx:166-168), the
//! permission card's (PermissionPrompt.tsx:158-192) and the MCP
//! elicitation card's (McpElicitationPrompt.tsx:114-131). In the two cards
//! the caps sit in a `flex items-center` row with `text-[9px] py-0.5`
//! pills, 19.5 px tall, which make the row that tall. `caps` also draws the
//! `text-[10px]` labels: the deny feedback's, the link's "Opens", the ask's
//! question header and its preview's label, 15 px lines.
//!
//! The numbers are Chromium's (a static page with the TS's DOM and classes
//! over the compiled globals.css and the bundled Geist), each box's top
//! from its card's top. Natively the caps were 14 px and the titles GPUI's
//! 22.5 px: a header without pills was Chromium's 63.5 px with both lines
//! off, and one with a pill (16 px natively) 1 px short.
//!
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use claudius_prompts::target::samples;
use claudius_prompts::{ChatPrompts, FixturePrompts, PromptTarget};
use gpui::{
    Bounds, Context, IntoElement, Modifiers, ParentElement as _, Pixels, Render, Styled as _,
    TestAppContext, TestDispatcher, VisualTestContext, Window, div, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

struct Host {
    prompts: ChatPrompts,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .child(div().flex_1())
            .child(self.prompts.inline.clone())
            .child(self.prompts.overlays.clone())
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

/// The cards over `events`, in Chromium's 1280 x 800 page.
fn open<'a>(app: &'a mut TestAppContext, events: &[Value]) -> &'a mut VisualTestContext {
    let t = FixturePrompts::new("s1");
    t.update(|s| s.permission_mode = Some(json!("plan")));
    for e in events {
        t.event(e.clone());
    }
    let target: Arc<dyn PromptTarget> = t;
    let (_, cx) = app.add_window_view(|_, cx| Host {
        prompts: ChatPrompts::new(target, ThemeName::Dark, cx),
    });
    cx.simulate_resize(size(px(1280.), px(800.)));
    settle(cx);
    cx
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

/// A box's top from its card's top, and its height.
fn line(cx: &mut VisualTestContext, card: &'static str, selector: &'static str) -> (f32, f32) {
    let card = bounds(cx, card);
    let b = bounds(cx, selector);
    (f32::from(b.top() - card.top()), f32::from(b.size.height))
}

/// `(selector, top, height)` from Chromium, checked against the card.
#[track_caller]
fn assert_lines(cx: &mut VisualTestContext, card: &'static str, want: &[(&'static str, f32, f32)]) {
    for &(selector, top, height) in want {
        assert_eq!(
            line(cx, card, selector),
            (top, height),
            "{selector} (top, height) in {card}"
        );
    }
}

/// The plan overlay (Chromium: `ExitPlanMode` at 13 px, 16.5 tall; the
/// title at 31.5, 20 tall; the header 63.5 under the panel's 1 px border).
#[test]
fn the_plan_overlay_s_header_lines_are_chromium_s() {
    let mut app = app();
    let cx = open(&mut app, &[samples::plan("plan-1")]);
    assert_lines(
        cx,
        "plan-overlay-panel",
        &[
            ("plan-overlay-header", 1., 63.5),
            ("plan-overlay-caps", 13., 16.5),
            ("plan-overlay-title", 31.5, 20.),
        ],
    );
    // The minimize button stays at the header's top (`p-1` + `h-4`).
    let header = bounds(cx, "plan-overlay-header");
    let minimize = bounds(cx, "plan-overlay-minimize");
    assert_eq!(minimize.top() - header.top(), px(12.));
    assert_eq!(minimize.size.height, px(24.));
}

/// The permission card: without a pill the caps row is the caps' line;
/// the queue count's pill (and the subagent's) makes it 19.5 px, the caps
/// centered on it, and pushes the summary down 3 px. The deny panel's
/// `text-[10px]` label is 15 px.
#[test]
fn the_permission_card_s_header_lines_are_chromium_s() {
    let mut app = app();
    let cx = open(&mut app, &[samples::permission_bash("p1")]);
    assert!(cx.debug_bounds("permission-queue-count").is_none());
    assert_lines(
        cx,
        "permission-modal",
        &[
            ("permission-header", 1., 63.5),
            ("permission-icon", 15., 28.),
            ("permission-caps-row", 13., 16.5),
            ("permission-caps", 13., 16.5),
            ("permission-summary", 31.5, 20.),
        ],
    );
    // The deny panel's label.
    let toggle = bounds(cx, "permission-deny-toggle").center();
    cx.simulate_click(toggle, Modifiers::none());
    settle(cx);
    assert_eq!(
        bounds(cx, "permission-deny-label").size.height,
        px(15.),
        "Optional feedback for Claude"
    );

    // Three in the queue: "1 of 3".
    let mut app = self::app();
    let cx = open(
        &mut app,
        &[
            samples::permission_bash("p1"),
            samples::permission_edit("p2"),
            samples::permission_bash("p3"),
        ],
    );
    let pill = &[
        ("permission-header", 1., 66.5),
        ("permission-icon", 15., 28.),
        ("permission-caps-row", 13., 19.5),
        ("permission-caps", 14.5, 16.5),
        ("permission-queue-count", 13., 19.5),
        ("permission-summary", 34.5, 20.),
    ];
    assert_lines(cx, "permission-modal", pill);

    // A subagent's ask, second in the queue: both pills, the same lines.
    let mut app = self::app();
    let cx = open(
        &mut app,
        &[
            samples::permission_edit("p2"),
            samples::permission_bash("p3"),
        ],
    );
    assert_lines(cx, "permission-modal", pill);
    assert_eq!(
        line(cx, "permission-modal", "permission-agent-badge"),
        (13., 19.5)
    );
}

/// The MCP elicitation card always has its server's pill: the caps row is
/// 19.5 px, the caps at 14.5, the heading at 34.5; the link's "Opens" is a
/// 15 px `text-[10px]` line.
#[test]
fn the_elicitation_card_s_header_lines_are_chromium_s() {
    let want = &[
        ("mcp-elicitation-header", 1., 66.5),
        ("mcp-elicitation-icon", 15., 28.),
        ("mcp-elicitation-caps-row", 13., 19.5),
        ("mcp-elicitation-caps", 14.5, 16.5),
        ("mcp-elicitation-server", 13., 19.5),
        ("mcp-elicitation-heading", 34.5, 20.),
    ];
    let mut app = app();
    let cx = open(&mut app, &[samples::elicitation_form("e1")]);
    assert_lines(cx, "mcp-elicitation-modal", want);

    // Two in the queue: the count's pill beside the server's.
    let mut app = self::app();
    let cx = open(
        &mut app,
        &[
            samples::elicitation_form("e1"),
            samples::elicitation_form("e2"),
        ],
    );
    assert_lines(cx, "mcp-elicitation-modal", want);
    assert_eq!(
        line(cx, "mcp-elicitation-modal", "mcp-elicitation-queue-count"),
        (13., 19.5)
    );

    let mut app = self::app();
    let cx = open(&mut app, &[samples::elicitation_url("e3", Some("el-3"))]);
    assert_lines(cx, "mcp-elicitation-modal", want);
    assert_eq!(bounds(cx, "mcp-elicitation-opens").size.height, px(15.));
}

/// The ask's `text-[10px]` caps (AskUserQuestionPrompt.tsx:462, 759) are
/// 15 px lines, as in Chromium (they were 14).
#[test]
fn the_ask_s_caps_labels_are_15_px_lines() {
    let mut app = app();
    let cx = open(&mut app, &[samples::ask_preview("a1")]);
    assert_eq!(bounds(cx, "ask-question-header").size.height, px(15.));
    assert_eq!(bounds(cx, "ask-preview-label").size.height, px(15.));

    // "Your answer" (AskUserQuestionPrompt.tsx:716-719): a `text-[10px]`
    // caps line beside an `h-3` icon, a 15 px row in Chromium. The answer
    // box is `p-4` + 15 + `mb-2` down the right pane, the question header
    // `pt-4` down the left column beside it: 23 px apart.
    let mut app = self::app();
    let cx = open(&mut app, &[samples::ask_two("a2")]);
    let other = bounds(cx, "ask-option-other");
    cx.simulate_click(other.center(), Modifiers::none());
    settle(cx);
    let header = bounds(cx, "ask-question-header");
    let input = bounds(cx, "ask-other-input");
    assert_eq!(f32::from(input.top() - header.top()), 23.);
}

/// U43a3: the caps' `tracking-wide`, 0.025em after each letter in lines
/// that wrap, as Chromium sets them (`rust/scripts/tracking-chromium.test.mjs`,
/// the TS's markup): the permission card's "PERMISSION REQUIRED" is
/// 128.66 px (123.43 untracked) and the elicitation card's "MCP SERVER
/// REQUEST" 125.55 (120.6), each box that rounded up; a long option's
/// "Preview · {label}" is 432.52 px tracked (414.02 untracked), so in the
/// preview pane's 427.5 px it wraps before "FILTERS": two 15 px lines.
/// The cards under the app's root text style (claudius-app's `ui.rs`:
/// Geist, the body's `font-family: var(--font-sans)`).
struct GeistHost {
    prompts: ChatPrompts,
}

impl Render for GeistHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .font_family(claudius_gpui_theme::fonts::SANS)
            .child(div().flex_1())
            .child(self.prompts.inline.clone())
            .child(self.prompts.overlays.clone())
    }
}

/// [`open`] in Geist.
fn open_in_geist<'a>(app: &'a mut TestAppContext, events: &[Value]) -> &'a mut VisualTestContext {
    let t = FixturePrompts::new("s1");
    t.update(|s| s.permission_mode = Some(json!("plan")));
    for e in events {
        t.event(e.clone());
    }
    let target: Arc<dyn PromptTarget> = t;
    let (_, cx) = app.add_window_view(|_, cx| GeistHost {
        prompts: ChatPrompts::new(target, ThemeName::Dark, cx),
    });
    cx.simulate_resize(size(px(1280.), px(800.)));
    settle(cx);
    cx
}

#[test]
fn the_caps_are_tracked_wide_in_lines_that_wrap() {
    let mut app = app();
    let cx = open_in_geist(&mut app, &[samples::permission_bash("p1")]);
    let caps = bounds(cx, "permission-caps");
    assert_eq!(
        (f32::from(caps.size.width), f32::from(caps.size.height)),
        (129., 16.5)
    );

    let mut app = self::app();
    let cx = open_in_geist(&mut app, &[samples::elicitation_form("e1")]);
    let caps = bounds(cx, "mcp-elicitation-caps");
    assert_eq!(
        (f32::from(caps.size.width), f32::from(caps.size.height)),
        (126., 16.5)
    );

    let mut ask = samples::ask_preview("a1");
    ask["questions"][0]["options"][0]["label"] =
        json!("Compact table with sortable columns, a pinned header and filters");
    let mut app = self::app();
    let cx = open_in_geist(&mut app, &[ask]);
    let label = bounds(cx, "ask-preview-label");
    assert_eq!(
        (f32::from(label.size.width), f32::from(label.size.height)),
        (427.5, 30.)
    );
}
