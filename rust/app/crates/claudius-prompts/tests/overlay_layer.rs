//! U21c2q: the plan overlay's frame is `fixed inset-0 flex items-start
//! justify-center px-4 pt-[8vh]` around a panel `width: min(1024px, 92vw);
//! max-height: 88vh` (Overlay.tsx:137-149): a row, so the panel's height
//! is its own up to 88vh of the window, never what its layer leaves under
//! the 8vh, and its width is 92 % of the window's, not of the layer's
//! padded box. The app draws the layer over the whole window
//! (claudius-app's `prompt_layer`); here it is put in a smaller box, a
//! pane 100 px down and 10 px in from a 1000 x 800 window's corner, 320 px
//! tall and 980 wide, so the two rules show. macOS (the CoreText text
//! system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use claudius_prompts::view::PlanView;
use claudius_prompts::{ChatPrompts, FixturePrompts, PromptTarget};
use gpui::{
    Bounds, Context, IntoElement, ParentElement as _, Pixels, Render, Styled as _, TestAppContext,
    TestDispatcher, VisualTestContext, Window, div, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

/// The pane's corner and size in a 1000 x 800 window.
const LEFT: f32 = 10.;
const TOP: f32 = 100.;
const PANE: (f32, f32) = (980., 320.);

/// The overlays in a pane smaller than the window.
struct Host {
    prompts: ChatPrompts,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().relative().child(
            div()
                .absolute()
                .left(px(LEFT))
                .top(px(TOP))
                .w(px(PANE.0))
                .h(px(PANE.1))
                .child(self.prompts.overlays.clone()),
        )
    }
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

fn pending(md: &str) -> Arc<FixturePrompts> {
    let t = FixturePrompts::new("s1");
    t.update(|s| s.permission_mode = Some(json!("plan")));
    t.event(json!({
        "type": "plan_approval_request",
        "requestId": "req-plan-300",
        "toolUseId": "toolu_plan_300",
        "plan": md,
    }));
    t
}

#[test]
fn the_plan_panel_keeps_its_88vh_and_92vw_in_a_smaller_layer() {
    let para =
        "Move the settings reader into its own module and keep the old export for one release. "
            .repeat(30);
    let long = [para.trim_end(); 9].join("\n\n");
    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    let target: Arc<dyn PromptTarget> = pending(&long);
    let (_, cx) = app.add_window_view(|_, cx| Host {
        prompts: ChatPrompts::new(target, ThemeName::Dark, cx),
    });
    let (w, h) = (1000., 800.);
    cx.simulate_resize(size(px(w), px(h)));
    settle(cx);

    let layer = bounds(cx, "plan-overlay");
    assert_eq!(layer.size, size(px(PANE.0), px(PANE.1)));
    let panel = bounds(cx, "plan-overlay-panel");
    // 88vh of the window: 704 px, though the layer has 320 - 64 under the
    // 8vh (a column shrank it to that).
    assert_eq!(panel.size.height, px(PlanView::PANEL_MAX_VH * h));
    assert!(panel.bottom() > layer.bottom(), "{panel:?} {layer:?}");
    // 92vw of the window (under the 1024 cap): 920 px, which the layer's
    // 948 px padded box holds (92 % of that box, 872.16, was the width).
    assert_eq!(panel.size.width, px(0.92 * w));
    // Centred in its layer, 8vh under its top: the layer is the host's to
    // place, and the app gives it the window.
    assert_eq!(panel.top(), layer.top() + px(PlanView::TOP_VH * h));
    assert_eq!(panel.center().x, layer.center().x);
}
