//! GF930: what a very long reply costs at each draw. The nodes of 3,000
//! paragraphs are realized over a `TextView`'s own layout, and the lists as
//! long as the block are counted: a handful, not one per paragraph.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use claudius_a11y::block::{A11yNode, Kind, encode};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Context, IntoElement, ParentElement as _, Render, Styled as _, TestAppContext,
    TestDispatcher, VisualTestContext, Window, canvas, div, point, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::accesskit;
use gpui_kit::base::text::{TextView, collect_text_geometry};
use gpui_kit::component::Root;

#[path = "../../claudius-composer/tests/support/big_copies.rs"]
mod big_copies;

const BLOCKS: usize = 3_000;

/// Draws the paragraphs and realizes their nodes over the layout.
struct Long {
    /// Matched blocks, and lists as long as the block.
    seen: Rc<Cell<(usize, usize)>>,
}

impl Render for Long {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let seen = self.seen.clone();
        let text = |i: usize| format!("Paragraph {i}.");
        div().size_full().child(canvas(
            move |_, window, cx| {
                let md = (0..BLOCKS).map(text).collect::<Vec<_>>().join("\n\n");
                let mut view = div()
                    .w(px(400.))
                    .child(TextView::markdown("long", md))
                    .into_any_element();
                let space = size(px(400.).into(), gpui::AvailableSpace::MinContent);
                view.layout_as_root(space, window, cx);
                let (_, layouts) = collect_text_geometry(|| {
                    view.prepaint_at(point(px(0.), px(0.)), window, cx);
                });
                let [layout] = &layouts[..] else { return };
                let nodes: Vec<_> = (0..BLOCKS)
                    .map(|i| A11yNode::new(Kind::Paragraph, text(i)))
                    .collect();
                let plan = encode(&nodes);
                let ids: Vec<_> = (0..plan.len() as u64).map(accesskit::NodeId).collect();
                let mut out = Vec::new();
                // A node's bounds alone are 32 bytes.
                let lists = big_copies::of_at_least(32 * plan.len(), || {
                    out = plan.realize_laid_out(&ids, &[], None, layout, &mut |i, r| {
                        accesskit::NodeId((1_000_000 + i * 1_000 + r) as u64)
                    });
                });
                seen.set((out.len() - plan.len(), lists));
            },
            |_, _, _, _| {},
        ))
    }
}

#[test]
fn a_long_reply_allocates_one_list_for_its_bounds() {
    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    let seen = Rc::new(Cell::default());
    let s = seen.clone();
    let (_, cx): (_, &mut VisualTestContext) = app.add_window_view(|window, cx| {
        let long = cx.new(|_| Long { seen: s });
        Root::new(long, window, cx)
    });
    // Without a reader connected the view keeps no layout.
    cx.simulate_a11y_activation();
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    let (runs, lists) = seen.get();
    assert!(runs >= BLOCKS, "every paragraph has its text run: {runs}");
    // The nodes, their bounds and the runs, which grow by doubling.
    assert!(lists < 40, "{lists} lists as long as the block");
}
