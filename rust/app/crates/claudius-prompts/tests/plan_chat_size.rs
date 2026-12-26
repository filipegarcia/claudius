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
use claudius_gpui_theme::thin_scroll::THIN_PX;
use claudius_prompts::view::PlanView;
use claudius_prompts::view::style::{Colors, h};
use claudius_prompts::{ChatPrompts, FixturePrompts, PromptTarget};
use claudius_theme::chat::{ChatSize, TEXT_MAX_PX, TEXT_MIN_PX};
use gpui::{
    Bounds, Context, Entity, InteractiveElement as _, IntoElement, Modifiers, MouseButton,
    ParentElement as _, Pixels, Render, ScrollDelta, ScrollEvent, ScrollSource, SharedString,
    Styled as _, TestAppContext, TestDispatcher, TouchPhase, VisualTestContext, Window, div, point,
    px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::Focusable as _;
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
        col_full: false,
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
    // At 1280 px hanging spaces let both 14 and 15 px fit in 18
    // lines. Use a narrower preview to distinguish the old fixed size.
    let width = 960.;
    let md = paragraph();
    let mut app = app();
    let inner = text_width(&mut app, &md, width);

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

    let (host, cx) = open(&mut app, pending(&md), width);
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
            col_full: false,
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

// ---- U21c2m: the body under the header, and the editor's height -----------

/// [`open`] in a `1280 x height` window, with the host (to reach the view).
fn open_host_at(
    app: &mut TestAppContext,
    fixture: Arc<FixturePrompts>,
    height: f32,
) -> (Entity<Host>, &mut VisualTestContext) {
    let (host, cx) = open(app, fixture, 1280.);
    cx.simulate_resize(size(px(1280.), px(height)));
    settle(cx);
    (host, cx)
}

fn plan_view(host: &Entity<Host>, cx: &gpui::App) -> Entity<PlanView> {
    let plan = host.read(cx).prompts.overlays.read(cx).plan().cloned();
    plan.expect("the plan shows")
}

/// A wheel turn of `dy` at `at`.
fn wheel(cx: &mut VisualTestContext, at: gpui::Point<Pixels>, dy: f32) {
    cx.simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    settle(cx);
}

/// A drag of the box `selector` from its center, `dy` down (up when
/// negative), in four moves.
fn drag_by(cx: &mut VisualTestContext, selector: &'static str, dy: f32) {
    let from = bounds(cx, selector).center();
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    for step in 1..=4 {
        let at = from + point(px(0.), px(dy * step as f32 / 4.));
        cx.simulate_mouse_move(at, Some(MouseButton::Left), Modifiers::none());
        settle(cx);
    }
    cx.simulate_mouse_up(
        from + point(px(0.), px(dy)),
        MouseButton::Left,
        Modifiers::none(),
    );
    settle(cx);
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let at = bounds(cx, selector).center();
    cx.simulate_click(at, Modifiers::none());
    settle(cx);
}

/// The overlay's boxes, top to bottom.
struct Parts {
    panel: Bounds<Pixels>,
    header: Bounds<Pixels>,
    note: Bounds<Pixels>,
    /// The preview or the editor.
    middle: Bounds<Pixels>,
    /// The inline feedback row (hidden while editing, CC 2.1.341).
    feedback: Option<Bounds<Pixels>>,
    footer: Bounds<Pixels>,
    /// The body's thin scrollbar, drawn while it scrolls.
    bar: Option<Bounds<Pixels>>,
}

impl Parts {
    /// What the body holds: the note, the preview or editor, the feedback row
    /// (when not editing), and the footer.
    fn content(&self) -> Pixels {
        self.note.size.height
            + self.middle.size.height
            + self.feedback.map_or(px(0.), |f| f.size.height)
            + self.footer.size.height
    }
}

fn parts(cx: &mut VisualTestContext, middle: &'static str) -> Parts {
    Parts {
        panel: bounds(cx, "plan-overlay-panel"),
        header: bounds(cx, "plan-overlay-header"),
        note: bounds(cx, "plan-overlay-note"),
        middle: bounds(cx, middle),
        feedback: cx.debug_bounds("plan-feedback-row"),
        footer: bounds(cx, "plan-overlay-footer"),
        bar: cx.debug_bounds("plan-overlay-body-scrollbar"),
    }
}

/// The panel's `border` (Overlay.tsx:152).
const BORDER: f32 = 1.;

/// A plan far under the preview's 70vh in any window tried.
const SHORT: &str = "One step: rename the module.";

/// U21c2m: everything under the overlay's header is one scroll box
/// (`min-h-0 flex-1 overflow-auto scroll-thin`, Overlay.tsx:188). In a
/// window too short for the note, the 70vh preview and the footer under
/// the 88vh panel's header, the three scroll together: the preview keeps
/// its 70vh (it was shrunk to fit), the body's 8 px scrollbar stands at
/// the panel's right inside its border and narrows them, and the footer,
/// out of view at first, is reached by scrolling, the header staying put.
#[test]
fn a_short_window_scrolls_the_overlay_s_body_under_its_header() {
    let long = vec![paragraph(); 7].join("\n\n");
    let h = 700.;
    let mut app = app();
    let t = pending(&long);
    let (host, cx) = open_host_at(&mut app, t.clone(), h);
    let p = parts(cx, "plan-overlay-preview");
    assert_eq!(p.panel.top(), px(PlanView::TOP_VH * h));
    assert_eq!(p.panel.size.height, px(PlanView::PANEL_MAX_VH * h));
    assert_eq!(p.middle.size.height, px(PlanView::PREVIEW_MAX_VH * h));
    assert_eq!(p.header.top(), p.panel.top() + px(BORDER));
    // The parts are Chromium's heights (headless, the compiled
    // globals.css): 63.5, 33.5 and 59 px.
    assert_eq!(p.header.size.height, px(63.5));
    assert_eq!(p.note.size.height, px(33.5));
    assert_eq!(p.footer.size.height, px(59.));
    // The scroll box runs from the header to the panel's bottom border.
    let bar = p.bar.expect("the body scrolls");
    assert_eq!(bar.top(), p.header.bottom());
    assert_eq!(bar.bottom(), p.panel.bottom() - px(BORDER));
    assert_eq!(bar.right(), p.panel.right() - px(BORDER));
    assert_eq!(bar.size.width, px(THIN_PX));
    // Its width comes off the content's.
    let inner = p.panel.size.width - px(2. * BORDER);
    assert_eq!(p.note.size.width, inner - px(THIN_PX));
    assert_eq!(p.middle.size.width, inner - px(THIN_PX));
    assert_eq!(p.footer.size.width, inner - px(THIN_PX));
    // The note, the preview, the feedback row, and the footer are stacked from
    // the header, and the footer starts out below the panel's bottom.
    assert_eq!(p.note.top(), p.header.bottom());
    assert_eq!(p.middle.top(), p.note.bottom());
    let fb = p.feedback.expect("feedback row");
    assert_eq!(fb.top(), p.middle.bottom());
    assert_eq!(p.footer.top(), fb.bottom());
    assert!(p.footer.bottom() > p.panel.bottom(), "{:?}", p.footer);
    let overflow = p.content() - bar.size.height;
    assert!(overflow > px(0.));
    let max = cx.read(|cx| plan_view(&host, cx).read(cx).body_scroll().max_offset().y);
    assert_eq!(max, overflow);

    // A wheel turn over the note scrolls the body to its end: the footer
    // sits on the panel's bottom border, the rest moved up with it.
    wheel(cx, p.note.center(), -2000.);
    let q = parts(cx, "plan-overlay-preview");
    assert_eq!(q.panel, p.panel);
    assert_eq!(q.header, p.header);
    assert_eq!(q.bar, p.bar);
    assert_eq!(q.footer.bottom(), p.panel.bottom() - px(BORDER));
    assert_eq!(q.note.top(), p.note.top() - overflow);
    assert_eq!(
        q.middle,
        Bounds::new(p.middle.origin - point(px(0.), overflow), p.middle.size)
    );
    // And the footer's buttons take a click there.
    click(cx, "plan-overlay-accept");
    let posts = t.posts();
    assert_eq!(posts.len(), 1, "{posts:?}");
    assert!(posts[0].0.ends_with("/plan"), "{posts:?}");
    assert!(cx.debug_bounds("plan-overlay").is_none());
}

/// Whether the body scrolls is `header + note + 70vh + footer` against
/// the 88vh panel: with Chromium's 63.5 / 33.5 / 59 px parts, in windows
/// of 877 px and less (it scrolls 2 px at 870, none at 880). In a taller
/// window nothing scrolls: no scrollbar, the panel just holds its parts,
/// the footer on its bottom border, the content the panel's full width,
/// and a wheel turn moves nothing. A short plan doesn't scroll in a short
/// window either.
#[test]
fn the_body_scrolls_only_when_the_panel_can_t_hold_it() {
    let long = vec![paragraph(); 7].join("\n\n");
    let mut seen = (false, false);
    for h in [650., 800., 850., 870., 880., 890., 900., 1000., 1500.] {
        let mut app = app();
        let (_, cx) = open_host_at(&mut app, pending(&long), h);
        let p = parts(cx, "plan-overlay-preview");
        assert_eq!(p.middle.size.height, px(0.7 * h), "{h}");
        let whole = p.header.size.height + p.content() + px(2. * BORDER);
        let scrolls = whole > px(PlanView::PANEL_MAX_VH * h);
        assert_eq!(p.bar.is_some(), scrolls, "in a {h} px window: {whole:?}");
        if scrolls {
            seen.0 = true;
            // 88vh, snapped to the 2x window's half pixels.
            let off = (p.panel.size.height - px(PlanView::PANEL_MAX_VH * h)).abs();
            assert!(off <= px(0.5), "{h}: {:?}", p.panel);
            // The footer passes the scroll box's end.
            assert!(p.footer.bottom() > p.panel.bottom() - px(BORDER), "{h}");
            continue;
        }
        seen.1 = true;
        assert_eq!(p.panel.size.height, whole, "{h}");
        assert_eq!(p.footer.bottom(), p.panel.bottom() - px(BORDER));
        assert_eq!(p.middle.size.width, p.panel.size.width - px(2. * BORDER));
        wheel(cx, p.note.center(), -500.);
        assert_eq!(bounds(cx, "plan-overlay-footer"), p.footer, "{h}");
    }
    assert_eq!(seen, (true, true), "both sides of the threshold were tried");
    // Where the body starts to scroll with the 89 px feedback row (U43a):
    // Chromium's 1280 px card scrolls in windows under 1371 px.
    for (h, scrolls) in [(1360., true), (1380., false)] {
        let mut app = app();
        let (_, cx) = open_host_at(&mut app, pending(&long), h);
        assert_eq!(
            parts(cx, "plan-overlay-preview").bar.is_some(),
            scrolls,
            "{h}"
        );
    }

    let mut app = app();
    let (_, cx) = open_host_at(&mut app, pending(SHORT), 650.);
    let p = parts(cx, "plan-overlay-preview");
    assert!(p.middle.size.height < px(100.));
    assert!(p.bar.is_none());
    assert_eq!(p.footer.bottom(), p.panel.bottom() - px(BORDER));
}

/// U21c2m: the editor is `max-h-[70vh] min-h-[55vh] resize-y`
/// (PlanOverlay.tsx:91), its `py-4` inside: 55vh until the browser's
/// corner drags it, then held between 55 and 70vh, in any window. A drag
/// starts from the height drawn (Chromium's resizer works from the laid-out
/// box), the dragged height outlives a window resize (it is the inline
/// `height`, which `min-h` / `max-h` hold), and a new textarea (after
/// "Discard edits" or a minimize) starts at 55vh again.
#[test]
fn the_plan_editor_is_55vh_and_drags_up_to_70vh() {
    for h in [700., 1000.] {
        let (min, max) = (0.55 * h, 0.7 * h);
        let mut app = app();
        let (host, cx) = open_host_at(&mut app, pending(SHORT), h);
        click(cx, "plan-overlay-edit");
        let editor = |cx: &mut VisualTestContext| bounds(cx, "plan-overlay-editor");
        assert_eq!(editor(cx).size.height, px(min), "{h}");
        // The resizer: Chromium's 15 px corner, at the box's bottom right
        // (the textarea has no border).
        let corner = bounds(cx, "plan-overlay-editor-resize");
        assert_eq!(corner.size, size(px(15.), px(15.)));
        assert_eq!(corner.bottom_right(), editor(cx).bottom_right());
        assert!(cx.debug_bounds("plan-overlay-body-scrollbar").is_none());

        drag_by(cx, "plan-overlay-editor-resize", 30.);
        assert_eq!(editor(cx).size.height, px(min + 30.), "{h}");
        drag_by(cx, "plan-overlay-editor-resize", 600.);
        assert_eq!(editor(cx).size.height, px(max), "{h}");
        // From the 70vh drawn, not from where the pointer went.
        drag_by(cx, "plan-overlay-editor-resize", -40.);
        assert_eq!(editor(cx).size.height, px(max - 40.), "{h}");
        drag_by(cx, "plan-overlay-editor-resize", -600.);
        assert_eq!(editor(cx).size.height, px(min), "{h}");
        let dragged = cx.read(|cx| plan_view(&host, cx).read(cx).editor_dragged());
        assert!(dragged.is_some_and(|d| d < min), "{dragged:?}");

        // At 70vh the editor overfills a 700 px window's panel: the body
        // scrolls (Chromium: 33.5 + 490 + 59 px under a 551 px box).
        drag_by(cx, "plan-overlay-editor-resize", 600.);
        assert_eq!(editor(cx).size.height, px(max), "{h}");
        let p = parts(cx, "plan-overlay-editor");
        let whole = p.header.size.height + p.content() + px(2. * BORDER);
        assert_eq!(
            p.bar.is_some(),
            whole > px(PlanView::PANEL_MAX_VH * h),
            "{h}"
        );
        assert_eq!(p.bar.is_some(), h == 700., "{h}");
        drag_by(cx, "plan-overlay-editor-resize", -600.);

        // "Discard edits" unmounts the textarea; "Edit" makes a new one.
        drag_by(cx, "plan-overlay-editor-resize", 20.);
        assert_eq!(editor(cx).size.height, px(min + 20.), "{h}");
        click(cx, "plan-overlay-discard");
        click(cx, "plan-overlay-edit");
        assert_eq!(editor(cx).size.height, px(min), "{h}");
        // So does the pill.
        drag_by(cx, "plan-overlay-editor-resize", 20.);
        click(cx, "plan-overlay-minimize");
        click(cx, "plan-overlay-restore");
        assert_eq!(editor(cx).size.height, px(min), "{h}");
    }

    // The dragged height is the inline `height`: a window resize holds it
    // to the new 55-70vh, and gives it back.
    let mut app = app();
    let (_, cx) = open_host_at(&mut app, pending(SHORT), 1000.);
    click(cx, "plan-overlay-edit");
    drag_by(cx, "plan-overlay-editor-resize", 30.);
    let editor = |cx: &mut VisualTestContext| bounds(cx, "plan-overlay-editor").size.height;
    assert_eq!(editor(cx), px(580.));
    cx.simulate_resize(size(px(1280.), px(700.)));
    settle(cx);
    assert_eq!(editor(cx), px(490.));
    cx.simulate_resize(size(px(1280.), px(1500.)));
    settle(cx);
    assert_eq!(editor(cx), px(825.));
    cx.simulate_resize(size(px(1280.), px(1000.)));
    settle(cx);
    assert_eq!(editor(cx), px(580.));
}

/// A minimize and restore mounts a new `Overlay`: its body starts at the
/// top again.
#[test]
fn a_restored_overlay_s_body_starts_at_the_top() {
    let long = vec![paragraph(); 7].join("\n\n");
    let mut app = app();
    let (host, cx) = open_host_at(&mut app, pending(&long), 700.);
    let note = bounds(cx, "plan-overlay-note");
    wheel(cx, note.center(), -2000.);
    let offset = |cx: &mut VisualTestContext| {
        cx.read(|cx| plan_view(&host, cx).read(cx).body_scroll().offset().y)
    };
    assert!(offset(cx) < px(0.));
    assert_ne!(bounds(cx, "plan-overlay-note"), note);
    click(cx, "plan-overlay-minimize");
    click(cx, "plan-overlay-restore");
    assert_eq!(offset(cx), px(0.));
    assert_eq!(bounds(cx, "plan-overlay-note"), note);
}

// ---- U43a: the inline feedback row (CC 2.1.341) ---------------------------

/// The plan card's `plan-feedback-row` (PlanOverlay.tsx:158-186) as
/// Chromium lays it out (`rust/scripts/plan-editor-clip.test.mjs`: the
/// static card, class for class, at 1280 x 800 and 1000 x 700, with and
/// without auto mode, the same each time). `border-t px-4 pt-3` and no
/// bottom padding: the label (`mb-1 block text-[10px]`) 13 px down, 15
/// tall; the `rows={2}` textarea (`p-2 text-xs`, a 1 px border) 32 px
/// down, 50 tall; then the 7 px the row's line box descends below the
/// inline-block textarea: 89 px. Typed feedback shows the hint (`pb-1
/// text-[10px]`) right there, 89 px down and 19 tall: 108. So the long
/// plan's body scrolls Chromium's 103 / 121 px, 122 / 140 with the hint.
/// The native row was 96 px (a 56 px textarea, 8 px of bottom padding, the
/// hint padded above), scrolling 110 / 128.
#[test]
fn the_feedback_row_is_chromium_s_89_px() {
    let long = vec![paragraph(); 7].join("\n\n");
    for (w, h, scroll) in [(1280., 800., 103.), (1000., 700., 121.)] {
        let mut app = app();
        let (host, cx) = open(&mut app, pending(&long), w);
        cx.simulate_resize(size(px(w), px(h)));
        settle(cx);
        let max = |cx: &mut VisualTestContext| {
            cx.read(|cx| plan_view(&host, cx).read(cx).body_scroll().max_offset().y)
        };
        // A part's top in the row and its height.
        let place = |cx: &mut VisualTestContext, selector: &'static str| {
            let (row, part) = (bounds(cx, "plan-feedback-row"), bounds(cx, selector));
            (part.top() - row.top(), part.size.height)
        };
        let row = bounds(cx, "plan-feedback-row");
        assert_eq!(row.size.height, px(89.), "{w}x{h}");
        assert_eq!(row.top(), bounds(cx, "plan-overlay-preview").bottom());
        assert_eq!(bounds(cx, "plan-overlay-footer").top(), row.bottom());
        assert_eq!(place(cx, "plan-feedback-label"), (px(13.), px(15.)));
        assert_eq!(place(cx, "plan-feedback"), (px(32.), px(50.)));
        assert!(cx.debug_bounds("plan-feedback-accept-hint").is_none());
        assert_eq!(max(cx), px(scroll), "{w}x{h}");

        let input = cx.read(|cx| plan_view(&host, cx).read(cx).feedback_input());
        let input = input.expect("the feedback box");
        cx.update(|window, cx| window.focus(&input.focus_handle(cx), cx));
        cx.simulate_keystrokes("k e e p");
        settle(cx);
        assert_eq!(bounds(cx, "plan-feedback-row").size.height, px(108.));
        assert_eq!(place(cx, "plan-feedback-label"), (px(13.), px(15.)));
        assert_eq!(place(cx, "plan-feedback"), (px(32.), px(50.)));
        assert_eq!(
            place(cx, "plan-feedback-accept-hint"),
            (px(89.), px(19.)),
            "{w}x{h}"
        );
        assert_eq!(max(cx), px(scroll + 19.), "{w}x{h}");
    }
}

// ---- U21c2r: the editor's look; U21c2s: the note's word wrapping ----------

/// The plan in `samples::plan`, which the editor opens on.
fn sample_plan() -> Arc<FixturePrompts> {
    let t = FixturePrompts::new("s1");
    t.update(|s| s.permission_mode = Some(json!("plan")));
    t.event(claudius_prompts::target::samples::plan("plan-1"));
    t
}

/// U21c2r: the TS textarea is the editor box itself (PlanOverlay.tsx:91):
/// no border, its text 16 px in from the box's edges (`px-4 py-4`), 12 px
/// Geist Mono (`font-mono text-xs`) on `leading-relaxed` lines, and
/// `bg-[var(--panel)]` turning `--panel-2` while it has the focus. In
/// Chromium's 1280 x 800 page the box is the body's full 1022 px, 98 px
/// under the panel's top, 440 px (55vh) tall. (It was a bordered input,
/// its text 27 px in, at 14 px.)
#[test]
fn the_plan_editor_is_the_box_itself() {
    let mut app = app();
    let (host, cx) = open_host_at(&mut app, sample_plan(), 800.);
    cx.update(|_, cx| {
        plan_view(&host, cx).update(cx, |v, cx| v.set_auto_mode_available(false, cx));
    });
    settle(cx);
    click(cx, "plan-overlay-edit");
    let panel = bounds(cx, "plan-overlay-panel");
    let editor = bounds(cx, "plan-overlay-editor");
    assert_eq!(editor.origin - panel.origin, point(px(BORDER), px(98.)));
    assert_eq!(editor.size, size(px(1022.), px(440.)));

    let state = cx.read(|cx| plan_view(&host, cx).read(cx).editor().expect("the editor"));
    let (first, ten, line) = cx.read(|cx| {
        let s = state.read(cx);
        (
            s.range_to_bounds(&(0..1)).expect("drawn"),
            s.range_to_bounds(&(0..10)).expect("drawn"),
            s.line_height(),
        )
    });
    // The first character's box: 16 px in and 16 px down.
    assert_eq!(
        first.origin - editor.origin,
        point(px(PlanView::EDITOR_INSET), px(PlanView::EDITOR_INSET))
    );
    // 12 px Geist Mono: 0.6 em, 7.2 px a character.
    assert_eq!(PlanView::EDITOR_TEXT, 12.);
    assert!((f32::from(ten.size.width) - 72.).abs() < 0.01, "{ten:?}");
    // `leading-relaxed` is 1.625 x 12 = 19.5 px, kept fractional (U21c2t:
    // GPUI rounded the input's line height to 20).
    assert_eq!(PlanView::EDITOR_LEADING * PlanView::EDITOR_TEXT, 19.5);
    assert_eq!(line, Some(px(19.5)));

    // `focus:bg-[var(--panel-2)]`: the box's colour follows the focus.
    let c = Colors::of(ThemeName::Dark);
    let shown = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            let v = plan_view(&host, cx);
            let focused = v.read(cx).editor_focused(window, cx);
            (focused, PlanView::editor_background(&c, focused))
        })
    };
    assert_eq!(shown(cx), (true, h(c.panel_2)));
    cx.update(|window, cx| window.blur(cx));
    settle(cx);
    assert_eq!(shown(cx), (false, h(c.panel)));
    // A click in the box gives it back.
    click(cx, "plan-overlay-editor");
    assert_eq!(shown(cx), (true, h(c.panel_2)));
}

/// The note's lines in Chromium, for the panel a window `width` wide gives
/// natively (the TS's `92vw` is taken from the layer's content box here,
/// U21c2q, so each was measured at the native panel's width): the text
/// after the icon's 18 px on the first line, the rest from the left edge.
const NOTE_LINES: &[(bool, f32, &[&str])] = &[
    (
        false,
        1280.,
        &[
            "Claude has produced a plan. Accepting will switch this session to acceptEdits so the agent can execute it.",
        ],
    ),
    // A 559 px panel.
    (
        false,
        640.,
        &[
            "Claude has produced a plan. Accepting will switch this session to acceptEdits so the agent can",
            "execute it.",
        ],
    ),
    (
        false,
        560.,
        &[
            "Claude has produced a plan. Accepting will switch this session to acceptEdits so",
            "the agent can execute it.",
        ],
    ),
    (
        false,
        440.,
        &[
            "Claude has produced a plan. Accepting will switch this session",
            "to acceptEdits so the agent can execute it.",
        ],
    ),
    // A 361 px panel: the first sentence alone would wrap.
    (
        false,
        424.,
        &[
            "Claude has produced a plan. Accepting will switch this",
            "session to acceptEdits so the agent can execute it.",
        ],
    ),
    (
        true,
        1280.,
        &[
            "Claude has produced a plan. Accepting will switch this session to acceptEdits so the agent can execute it. \u{00B7} Editing \u{2014} your changes ship to the SDK as the tool's effective input.",
        ],
    ),
    (
        true,
        1000.,
        &[
            "Claude has produced a plan. Accepting will switch this session to acceptEdits so the agent can execute it. \u{00B7} Editing \u{2014} your changes ship to the SDK as the tool's",
            "effective input.",
        ],
    ),
    // The span's dot stays on the sentence's line (no break after "it.").
    (
        true,
        700.,
        &[
            "Claude has produced a plan. Accepting will switch this session to acceptEdits so the agent can execute it. \u{00B7}",
            "Editing \u{2014} your changes ship to the SDK as the tool's effective input.",
        ],
    ),
    (
        true,
        560.,
        &[
            "Claude has produced a plan. Accepting will switch this session to acceptEdits so",
            "the agent can execute it. \u{00B7} Editing \u{2014} your changes ship to the SDK as the tool's effective",
            "input.",
        ],
    ),
    (
        true,
        400.,
        &[
            "Claude has produced a plan. Accepting will switch this",
            "session to acceptEdits so the agent can execute it. \u{00B7}",
            "Editing \u{2014} your changes ship to the SDK as the tool's",
            "effective input.",
        ],
    ),
];

/// A drawn line as Chromium's word list reads it: the no-break spaces of
/// the icon's and the span's gaps as one space, the ends trimmed.
fn words(line: &str) -> String {
    line.split([' ', '\u{00A0}'])
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// U21c2s: the note is inline text (PlanOverlay.tsx:65-73), so in a panel
/// too narrow for it the browser breaks it between words, mid-sentence; it
/// was flex-wrapped pieces, which moved the whole first sentence, the
/// `<code>` and the rest to lines of their own. Drawn as one run of text it
/// wraps where Chromium's does, at each width tried, whether or not the
/// editing span is there, and the note is as tall: 16.5 px a line. The
/// first line starts after the icon's 18 px (`h-3.5 w-3.5 mr-1`), the
/// others at the note's padding, under the icon, as in Chromium.
#[test]
fn the_plan_note_wraps_word_by_word() {
    for &(editing, panel_window, want) in NOTE_LINES {
        // NOTE_LINES' widths were chosen when the panel was 92 % of the
        // window less the layer's 16 px padding each side; since U21c2q it
        // is 92vw of the window, so the same panel (Chromium's measured
        // note width) comes from a window 32 px narrower.
        let width = panel_window - 32.;
        let mut app = app();
        let (host, cx) = open(&mut app, sample_plan(), width);
        cx.update(|_, cx| {
            plan_view(&host, cx).update(cx, |v, cx| v.set_auto_mode_available(false, cx));
        });
        // Tall enough that the body doesn't scroll (its bar would narrow
        // the note).
        cx.simulate_resize(size(px(width), px(1400.)));
        settle(cx);
        if editing {
            click(cx, "plan-overlay-edit");
        }
        assert!(cx.debug_bounds("plan-overlay-body-scrollbar").is_none());
        let note = bounds(cx, "plan-overlay-note");
        let layout = cx.read(|cx| plan_view(&host, cx).read(cx).note_layout());
        let layout = layout.expect("the note is drawn");
        let wrapped = layout.wrapped_text();
        let got: Vec<String> = wrapped.split('\n').map(words).collect();
        assert_eq!(got, want, "editing {editing}, a {width} px window");
        // 8 + 16.5 a line + 8, and the border.
        let lines = want.len() as f32;
        assert_eq!(note.size.height, px(17. + 16.5 * lines), "{width}");

        // Where the lines start: the text's first word 18 px after the
        // padding's 16, the next line's at the padding.
        let first_word = wrapped.find('C').expect("the sentence");
        let at = layout.position_for_index(first_word).expect("laid out");
        let dx = f32::from(at.x - note.left());
        assert!((dx - 34.).abs() < 0.01, "the first word at {dx}");
        assert_eq!(at.y - note.top(), px(8.));
        // The editing span's `ml-2`: Chromium's sentence ends 577.11 px
        // into the note and the span's dot starts 8 px on, at 585.11.
        let dot = wrapped.find('\u{00B7}');
        if let Some(dot) = dot.filter(|&d| !wrapped[..d].contains('\n')) {
            let at = layout.position_for_index(dot).expect("laid out");
            let dx = f32::from(at.x - note.left());
            assert!((dx - 585.11).abs() < 0.25, "the span's dot at {dx}");
        }
        if want.len() > 1 {
            // The second line's first character (`wrapped_text` adds the
            // newline before it; the layout's indexes don't count it) is
            // the one at the padding's edge, half a pixel in.
            let second = wrapped.find('\n').expect("two lines");
            let edge = note.origin + point(px(16.5), px(8. + 16.5 + 8.));
            assert_eq!(layout.index_for_position(edge), Ok(second), "{width}");
            assert_eq!(&wrapped[second + 1..second + 2], &want[1][..1]);
        }
        // The icon over the indent: 16 px in, 10.08 down (snapped to 10).
        let icon = bounds(cx, "plan-overlay-note-icon");
        assert_eq!(icon.origin - note.origin, point(px(16.), px(10.)));
        assert_eq!(icon.size, size(px(14.), px(14.)));
    }
}
