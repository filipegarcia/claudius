//! U21c2k: the plan approval overlay's preview is `overflow-y-auto
//! scroll-thin` (PlanOverlay.tsx:98). A plan taller than the preview's
//! `max-h-[70vh]` shows the stylesheet's 8 px scrollbar at the preview's
//! right edge, and one that fits shows none.
//!
//! Headless layout (the thumb's pixels are read in
//! `claudius-chat/tests/thin_scroll_pixels.rs`, on the same helper).
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use claudius_gpui_theme::thin_scroll::THIN_PX;
use claudius_prompts::target::samples;
use claudius_prompts::{ChatPrompts, FixturePrompts, PromptTarget};
use gpui::{
    Bounds, Context, IntoElement, Modifiers, ParentElement as _, Pixels, Render, ScrollDelta,
    ScrollEvent, ScrollSource, Styled as _, TestAppContext, TestDispatcher, TouchPhase,
    VisualTestContext, Window, div, point, px, size,
};
use gpui_apple::AppleTextSystem;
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
    for _ in 0..4 {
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

/// The overlay over a pending plan `md`, in a 1280 x `height` window.
fn open<'a>(app: &'a mut TestAppContext, md: &str, height: f32) -> &'a mut VisualTestContext {
    let t = FixturePrompts::new("s1");
    t.update(|s| s.permission_mode = Some(json!("plan")));
    t.event(json!({
        "type": "plan_approval_request",
        "requestId": "req-plan-300",
        "toolUseId": "toolu_plan_300",
        "plan": md,
    }));
    let target: Arc<dyn PromptTarget> = t;
    let (_, cx) = app.add_window_view(|_, cx| Host {
        prompts: ChatPrompts::new(target, ThemeName::Dark, cx),
    });
    cx.simulate_resize(size(px(1280.), px(height)));
    settle(cx);
    cx
}

fn paragraph() -> String {
    "Move the settings reader into its own module and keep the old export for one release. "
        .repeat(30)
        .trim_end()
        .to_owned()
}

#[test]
fn a_plan_taller_than_the_preview_shows_the_thin_scrollbar() {
    let long = vec![paragraph(); 9].join("\n\n");
    let mut app = app();
    let cx = open(&mut app, &long, 800.);
    let preview = bounds(cx, "plan-overlay-preview");
    assert_eq!(preview.size.height, px(0.7 * 800.), "it scrolls");
    let bar = bounds(cx, "plan-overlay-preview-scrollbar");
    assert_eq!(bar.size, size(px(THIN_PX), preview.size.height));
    assert_eq!(bar.right(), preview.right());
    assert_eq!(bar.top(), preview.top());

    // The wheel scrolls the plan under it: the strip and the box stay.
    cx.simulate_event(ScrollEvent {
        position: preview.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-120.))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    settle(cx);
    assert_eq!(bounds(cx, "plan-overlay-preview"), preview);
    assert_eq!(bounds(cx, "plan-overlay-preview-scrollbar"), bar);
}

#[test]
fn a_plan_that_fits_shows_no_scrollbar() {
    let mut app = app();
    let cx = open(&mut app, "One step: rename the module.", 800.);
    let preview = bounds(cx, "plan-overlay-preview");
    assert!(preview.size.height < px(0.7 * 800.));
    assert!(cx.debug_bounds("plan-overlay-preview-scrollbar").is_none());
}

#[test]
fn the_long_plan_sample_passes_70vh_and_shows_the_thin_scrollbar() {
    let t = FixturePrompts::new("s1");
    assert!(samples::seed(&t, "plan-mode,plan-long").is_empty());
    let target: Arc<dyn PromptTarget> = t;
    let mut app = app();
    let (_, cx) = app.add_window_view(|_, cx| Host {
        prompts: ChatPrompts::new(target, ThemeName::Dark, cx),
    });
    // `prompt_shots.rs` draws in a 1280 x 800 window.
    cx.simulate_resize(size(px(1280.), px(800.)));
    settle(cx);
    let preview = bounds(cx, "plan-overlay-preview");
    assert_eq!(preview.size.height, px(0.7 * 800.));
    let bar = bounds(cx, "plan-overlay-preview-scrollbar");
    assert_eq!(bar.size, size(px(THIN_PX), preview.size.height));
    assert_eq!(bar.right(), preview.right());

    // In a taller window the same sample exceeds 70vh of 800 px.
    cx.simulate_resize(size(px(1280.), px(3000.)));
    settle(cx);
    assert!(bounds(cx, "plan-overlay-preview").size.height > px(0.7 * 800.));
}
