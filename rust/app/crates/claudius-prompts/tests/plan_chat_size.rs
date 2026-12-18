//! U21c2, `cc-parity-2.1.300-plan-chat-size` (its second test): the plan
//! approval overlay's preview follows Settings → Chat size
//! (`text-[length:var(--chat-text)] leading-7`, PlanOverlay.tsx:94-99).
//!
//! A headless GPUI window has no computed style to read, so the font size
//! is read off the layout: the preview must be exactly as tall as the same
//! markdown drawn in a reference box of the same width at `--chat-text`,
//! and each test first checks that the sizes it uses give reference boxes
//! of different heights (the paragraph wraps differently), so a preview
//! stuck at any one size fails.
//!
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use claudius_prompts::view::PlanView;
use claudius_prompts::{ChatPrompts, FixturePrompts, PromptTarget};
use claudius_theme::chat::{ChatSize, TEXT_MAX_PX, TEXT_MIN_PX};
use gpui::{
    Bounds, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Render, SharedString, Styled as _, TestAppContext, TestDispatcher, VisualTestContext, Window,
    div, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::component::text::TextView;
use serde_json::json;

/// The chat route's pane: the modal layer over it.
struct Host {
    prompts: ChatPrompts,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .relative()
            .child(self.prompts.overlays.clone())
    }
}

/// The same markdown in a box `width` wide at `text` px and `leading`.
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

/// Tall enough that the preview's `max-h` never cuts the paragraph.
const TALL: f32 = 6000.;

fn open(
    app: &mut TestAppContext,
    fixture: Arc<FixturePrompts>,
    width: f32,
) -> (Entity<Host>, &mut VisualTestContext) {
    let target: Arc<dyn PromptTarget> = fixture;
    let (host, cx) = app.add_window_view(|_, cx| Host {
        prompts: ChatPrompts::new(target, ThemeName::Dark, cx),
    });
    cx.simulate_resize(size(px(width), px(TALL)));
    settle(cx);
    (host, cx)
}

/// [`open`] in a window `height` tall.
fn open_at(
    app: &mut TestAppContext,
    fixture: Arc<FixturePrompts>,
    height: f32,
) -> &mut VisualTestContext {
    let (_, cx) = open(app, fixture, 1280.);
    cx.simulate_resize(size(px(1280.), px(height)));
    settle(cx);
    cx
}

fn reference(app: &mut TestAppContext, md: &str, width: Pixels, text: f32) -> Pixels {
    reference_at(app, md, width, text, PlanView::LEADING)
}

/// How tall `md` is in a box `width` wide at `text` / `leading`.
fn reference_at(
    app: &mut TestAppContext,
    md: &str,
    width: Pixels,
    text: f32,
    leading: f32,
) -> Pixels {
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

fn set_size(host: &Entity<Host>, cx: &mut VisualTestContext, size: ChatSize) {
    cx.update(|_, cx| {
        let overlays = host.read(cx).prompts.overlays.clone();
        overlays.update(cx, |v, cx| v.set_chat_size(size, cx));
    });
    settle(cx);
}

/// One paragraph, long enough that each tested size wraps it into a
/// different number of lines.
fn paragraph() -> String {
    "Move the settings reader into its own module and keep the old export for one release. "
        .repeat(30)
        .trim_end()
        .to_owned()
}

/// The spec's `plan_approval_request` (:137-142), its plan `md`.
fn request(md: &str) -> serde_json::Value {
    json!({
        "type": "plan_approval_request",
        "requestId": "req-plan-300",
        "toolUseId": "toolu_plan_300",
        "plan": md,
    })
}

fn pending(md: &str) -> Arc<FixturePrompts> {
    let t = FixturePrompts::new("s1");
    t.update(|s| s.permission_mode = Some(json!("plan")));
    t.event(request(md));
    t
}

fn user(text: f64) -> ChatSize {
    ChatSize {
        col_rem: None,
        text_px: Some(text),
    }
}

/// The preview's `px-4 py-4` (PlanOverlay.tsx:98).
const PAD: f32 = 16.;

fn all_differ(heights: &[Pixels]) -> bool {
    heights
        .iter()
        .enumerate()
        .all(|(i, a)| heights[i + 1..].iter().all(|b| a != b))
}

/// The preview's text width in a window `width` wide.
fn text_width(app: &mut TestAppContext, md: &str, width: f32) -> Pixels {
    let (_, cx) = open(app, pending(md), width);
    bounds(cx, "plan-overlay-preview").size.width - px(2. * PAD)
}

#[test]
fn the_plan_overlay_s_preview_is_as_large_as_the_chat_size_says() {
    assert_eq!(PlanView::LEADING, 28.);
    let md = paragraph();
    let mut app = app();
    let inner = text_width(&mut app, &md, 1280.);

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
        wanted.push(reference(&mut app, &md, inner, text));
    }
    assert!(
        all_differ(&wanted),
        "each size wraps differently: {wanted:?}"
    );
    // The size it used to be drawn at, whatever the setting.
    let old = reference(&mut app, &md, inner, 15.);

    let (host, cx) = open(&mut app, pending(&md), 1280.);
    for ((size, text), wanted) in sizes.into_iter().zip(wanted) {
        set_size(&host, cx, size);
        let shown = cx.read(|cx| {
            let plan = host.read(cx).prompts.overlays.read(cx).plan().cloned();
            plan.expect("the plan shows").read(cx).chat_size()
        });
        assert_eq!(shown, size);
        let preview = bounds(cx, "plan-overlay-preview");
        assert_eq!(
            preview.size.height,
            wanted + px(2. * PAD),
            "the preview at {text} px"
        );
        assert_eq!(preview.size.width - px(2. * PAD), inner);
        if text == 14. {
            assert_ne!(preview.size.height, old + px(2. * PAD), "not 15 px");
        }
    }
}

/// A plan that arrives after the size was set starts at that size.
#[test]
fn a_plan_shown_later_starts_at_the_saved_size() {
    let md = paragraph();
    let mut app = app();
    let inner = text_width(&mut app, &md, 1280.);
    let (h14, h20) = (
        reference(&mut app, &md, inner, 14.),
        reference(&mut app, &md, inner, 20.),
    );
    assert_ne!(h14, h20);

    let fixture = FixturePrompts::new("s1");
    let (host, cx) = open(&mut app, fixture.clone(), 1280.);
    assert!(cx.debug_bounds("plan-overlay-preview").is_none());
    set_size(&host, cx, user(20.));
    fixture.event(request(&md));
    settle(cx);
    assert_eq!(
        bounds(cx, "plan-overlay-preview").size.height,
        h20 + px(2. * PAD)
    );
    // And back to automatic.
    set_size(&host, cx, ChatSize::default());
    assert_eq!(
        bounds(cx, "plan-overlay-preview").size.height,
        h14 + px(2. * PAD)
    );
}

/// With no saved size the stylesheet's fluid tier applies: at a 2000 px
/// window `--chat-text` is `clamp(1.0625rem, 0.6rem + 0.5vw, 1.75rem)`,
/// 19.6 px (globals.css:152-155); a saved size wins there too. A window
/// that wide is past `2xl`: the line height is `2xl:leading-8`.
#[test]
fn the_automatic_size_of_a_wide_window_reaches_the_plan_overlay() {
    let md = paragraph();
    let mut app = app();
    let inner = text_width(&mut app, &md, 2000.);
    let wide = PlanView::LEADING_2XL;
    let fluid = reference_at(&mut app, &md, inner, 19.6, wide);
    let small = reference_at(&mut app, &md, inner, 14., wide);
    let saved = reference_at(&mut app, &md, inner, 26., wide);
    assert!(all_differ(&[fluid, small, saved]));

    let (host, cx) = open(&mut app, pending(&md), 2000.);
    assert_eq!(
        bounds(cx, "plan-overlay-preview").size.height,
        fluid + px(2. * PAD)
    );
    set_size(&host, cx, user(26.));
    assert_eq!(
        bounds(cx, "plan-overlay-preview").size.height,
        saved + px(2. * PAD)
    );
}

/// U21c2b: `leading-7 2xl:leading-8` (PlanOverlay.tsx:98). Tailwind's
/// `2xl` is `width >= 96rem`: the preview's lines are 28 px in a 1535 px
/// window and 32 px from 1536 px, with the same saved text size.
#[test]
fn the_plan_overlay_s_line_height_grows_at_the_2xl_breakpoint() {
    assert_eq!((PlanView::LEADING, PlanView::LEADING_2XL), (28., 32.));
    let md = paragraph();
    let mut app = app();
    for (width, leading) in [(1535., 28.), (1536., 32.), (2000., 32.), (1280., 28.)] {
        let inner = {
            let (host, cx) = open(&mut app, pending(&md), width);
            set_size(&host, cx, user(20.));
            bounds(cx, "plan-overlay-preview").size.width - px(2. * PAD)
        };
        let wanted = reference_at(&mut app, &md, inner, 20., leading);
        let other = reference_at(&mut app, &md, inner, 20., 60. - leading);
        assert_ne!(wanted, other);
        let (host, cx) = open(&mut app, pending(&md), width);
        set_size(&host, cx, user(20.));
        assert_eq!(
            bounds(cx, "plan-overlay-preview").size.height,
            wanted + px(2. * PAD),
            "in a {width} px window"
        );
    }

    // A window dragged across the breakpoint is laid out again.
    let mut inner_at = |width: f32| {
        let (host, cx) = open(&mut app, pending(&md), width);
        set_size(&host, cx, user(20.));
        bounds(cx, "plan-overlay-preview").size.width - px(2. * PAD)
    };
    let (narrow, wide) = (inner_at(1400.), inner_at(1600.));
    let h28 = reference_at(&mut app, &md, narrow, 20., 28.);
    let h32 = reference_at(&mut app, &md, wide, 20., 32.);
    let (host, cx) = open(&mut app, pending(&md), 1400.);
    set_size(&host, cx, user(20.));
    let height = |cx: &mut VisualTestContext| bounds(cx, "plan-overlay-preview").size.height;
    assert_eq!(height(cx), h28 + px(2. * PAD));
    cx.simulate_resize(size(px(1600.), px(TALL)));
    settle(cx);
    assert_eq!(height(cx), h32 + px(2. * PAD));
    cx.simulate_resize(size(px(1400.), px(TALL)));
    settle(cx);
    assert_eq!(height(cx), h28 + px(2. * PAD));
}

/// U21c2i: the preview is `max-h-[70vh] overflow-y-auto`
/// (PlanOverlay.tsx:98): a plan longer than that stops at 0.7 of the
/// window's height, whatever the height, and a shorter one is as tall as
/// its text. (It stopped at 0.6.)
#[test]
fn the_plan_overlay_s_preview_stops_at_70vh() {
    assert_eq!(PlanView::PREVIEW_MAX_VH, 0.7);
    let long = vec![paragraph(); 7].join("\n\n");
    let preview = |cx: &mut VisualTestContext| bounds(cx, "plan-overlay-preview").size.height;
    for height in [1000., 1500., 2000.] {
        let mut app = app();
        let cx = open_at(&mut app, pending(&long), height);
        assert_eq!(preview(cx), px(0.7 * height), "in a {height} px window");
        // The panel around it fits the window under the overlay's 8vh.
        let overlay = bounds(cx, "plan-overlay");
        assert_eq!(overlay.size.height, px(height));
        assert!(bounds(cx, "plan-overlay-preview").bottom() < px(0.96 * height));
    }
    // The same plan in a window tall enough for it is not cut, and a short
    // plan is its own height in a short window.
    let mut app = app();
    let (_, cx) = open(&mut app, pending(&long), 1280.);
    let whole = preview(cx);
    assert!(
        whole > px(2000. * 0.7) && whole < px(TALL * 0.7),
        "{whole:?}"
    );
    let short = paragraph();
    let mut app = self::app();
    let (_, cx) = open(&mut app, pending(&short), 1280.);
    let own = preview(cx);
    let mut app = self::app();
    let cx = open_at(&mut app, pending(&short), 1000.);
    assert_eq!(preview(cx), own);
    assert!(own < px(700.));
}

/// U21c2a: the inline ask's column (`AskView` in `AskMode::Inline`) follows
/// `ChatSize::col_rem` both when already shown and when an ask arrives
/// after `set_chat_size`.
#[test]
fn inline_ask_column_follows_chat_size() {
    struct InlineHost {
        prompts: ChatPrompts,
    }
    impl Render for InlineHost {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.prompts.inline.clone())
        }
    }

    let ask_event = |id: &str| {
        json!({
            "type": "ask_user_question",
            "requestId": id,
            "toolUseId": format!("toolu_{id}"),
            "questions": [{
                "question": "Which layout?",
                "header": "Layout",
                "options": [
                    { "label": "Cards", "description": "" },
                    { "label": "List", "description": "" }
                ],
                "multiSelect": false
            }]
        })
    };

    let mut app = app();
    let fx = FixturePrompts::new("s1");
    fx.event(ask_event("a1"));
    let target: Arc<dyn PromptTarget> = fx.clone();
    let (host, cx) = app.add_window_view(|_, cx| InlineHost {
        prompts: ChatPrompts::new(target, ThemeName::Dark, cx),
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    settle(cx);

    let card_width = |cx: &mut VisualTestContext| bounds(cx, "ask-user-question").size.width;
    assert_eq!(card_width(cx), px(768.));

    let set_col = |cx: &mut VisualTestContext, col_rem: Option<f64>| {
        let size = ChatSize {
            col_rem,
            text_px: None,
        };
        cx.update(|_, cx| {
            let prompts = host.read(cx).prompts.clone();
            prompts.set_chat_size(size, cx);
        });
        settle(cx);
    };

    set_col(cx, Some(40.));
    assert_eq!(card_width(cx), px(640.));

    set_col(cx, Some(60.));
    assert_eq!(card_width(cx), px(960.));

    // A new ask arriving after `set_chat_size` starts at the saved column width.
    fx.event(ask_event("a2"));
    settle(cx);
    assert_eq!(card_width(cx), px(960.));

    // Reset to Auto.
    set_col(cx, None);
    assert_eq!(card_width(cx), px(768.));
}
