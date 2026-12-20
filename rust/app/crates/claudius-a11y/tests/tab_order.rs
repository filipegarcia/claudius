//! `tab_anchor` / `at_tab_anchor` (U22e2a1), over the vendored gpui-pre's
//! `Window::tab_stop_anchor`: an overlay painted after a column of buttons
//! takes its Tab stops to the place of the anchored button, as the DOM
//! order would put a sticky element; with no anchor painted, its stops stay
//! where it is painted; a reused (cached) paint keeps the order.

use std::cell::Cell;
use std::rc::Rc;

use claudius_a11y::tab_order::{TabSlot, at_tab_anchor, tab_anchor};
use gpui::{
    AnyView, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StyleRefinement, Styled as _, TestAppContext, VisualTestContext,
    Window, div, prelude::FluentBuilder as _, px, size,
};

/// A column `a`, `b`, `c` and an overlay `x`, `y` drawn over it (painted
/// last), whose stops go before the anchored button.
struct Column {
    slot: TabSlot,
    /// Which of `a`, `b`, `c` are wrapped in `tab_anchor` (the first
    /// painted wins).
    anchored: [bool; 3],
    stops: Vec<FocusHandle>,
    renders: Rc<Cell<usize>>,
}

const NAMES: [&str; 5] = ["a", "b", "c", "x", "y"];

impl Column {
    fn new(anchored: [bool; 3], renders: Rc<Cell<usize>>, cx: &mut Context<Self>) -> Self {
        Self {
            slot: TabSlot::default(),
            anchored,
            stops: (0..5).map(|_| cx.focus_handle().tab_stop(true)).collect(),
            renders,
        }
    }
}

fn button(id: &'static str, focus: &FocusHandle) -> impl IntoElement {
    div()
        .id(id)
        .track_focus(focus)
        .w(px(80.))
        .h(px(24.))
        .child(id)
}

impl Render for Column {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.renders.set(self.renders.get() + 1);
        self.slot.clear();
        let mut column = div().flex().flex_col();
        for (i, name) in NAMES[..3].iter().enumerate() {
            let b = button(name, &self.stops[i]).into_any_element();
            column = column.child(match self.anchored[i] {
                true => tab_anchor(&self.slot, b).into_any_element(),
                false => b,
            });
        }
        let overlay = div()
            .absolute()
            .top_0()
            .left_0()
            .flex()
            .child(button(NAMES[3], &self.stops[3]))
            .child(button(NAMES[4], &self.stops[4]));
        div()
            .relative()
            .size_full()
            .child(column)
            .child(at_tab_anchor(&self.slot, overlay))
    }
}

/// `before`, `extra` (when shown), the column (cached or not), `after`.
struct Page {
    before: FocusHandle,
    extra: FocusHandle,
    show_extra: bool,
    after: FocusHandle,
    column: Entity<Column>,
    cached: bool,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let column: AnyView = self.column.clone().into();
        let column = match self.cached {
            true => column
                .cached(StyleRefinement::default().w(px(300.)).h(px(100.)))
                .into_any_element(),
            false => div()
                .w(px(300.))
                .h(px(100.))
                .child(column)
                .into_any_element(),
        };
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(button("before", &self.before))
            // Out of the flow, so the cached column keeps its bounds.
            .when(self.show_extra, |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .right_0()
                        .child(button("extra", &self.extra)),
                )
            })
            .child(column)
            .child(button("after", &self.after))
    }
}

struct Stage {
    cx: VisualTestContext,
    page: Entity<Page>,
    column: Entity<Column>,
    renders: Rc<Cell<usize>>,
}

impl Stage {
    fn open(anchored: [bool; 3], cached: bool) -> Self {
        let mut app = TestAppContext::single();
        let renders = Rc::new(Cell::new(0));
        let r = renders.clone();
        let (page, cx) = app.add_window_view(|_, cx| {
            let column = cx.new(|cx| Column::new(anchored, r, cx));
            Page {
                before: cx.focus_handle().tab_stop(true),
                extra: cx.focus_handle().tab_stop(true),
                show_extra: false,
                after: cx.focus_handle().tab_stop(true),
                column,
                cached,
            }
        });
        let mut cx = cx.clone();
        cx.simulate_resize(size(px(400.), px(300.)));
        cx.run_until_parked();
        let column = cx.update(|_, cx| page.read(cx).column.clone());
        Self {
            cx,
            page,
            column,
            renders,
        }
    }

    /// The stops' names, from no focus, `count` presses of Tab (or of
    /// Shift-Tab).
    fn walk(&mut self, count: usize, back: bool) -> Vec<&'static str> {
        let (page, column) = (self.page.clone(), self.column.clone());
        self.cx.update(|window, cx| {
            window.blur(cx);
            let mut names = Vec::new();
            for _ in 0..count {
                match back {
                    true => window.focus_prev(cx),
                    false => window.focus_next(cx),
                }
                let focused = window.focused(cx).expect("a stop is focused");
                let p = page.read(cx);
                let c = column.read(cx);
                let name = if focused == p.before {
                    "before"
                } else if focused == p.extra {
                    "extra"
                } else if focused == p.after {
                    "after"
                } else {
                    let i = c
                        .stops
                        .iter()
                        .position(|s| *s == focused)
                        .expect("a known stop");
                    NAMES[i]
                };
                names.push(name);
            }
            names
        })
    }
}

#[test]
fn the_overlay_s_stops_go_before_the_anchored_button() {
    let mut stage = Stage::open([false, true, false], false);
    assert_eq!(
        stage.walk(7, false),
        ["before", "a", "x", "y", "b", "c", "after"]
    );
    assert_eq!(
        stage.walk(7, true),
        ["after", "c", "b", "y", "x", "a", "before"]
    );
}

#[test]
fn the_first_anchor_painted_wins() {
    let mut stage = Stage::open([false, true, true], false);
    assert_eq!(
        stage.walk(7, false),
        ["before", "a", "x", "y", "b", "c", "after"]
    );
    let mut stage = Stage::open([true, true, true], false);
    assert_eq!(
        stage.walk(7, false),
        ["before", "x", "y", "a", "b", "c", "after"]
    );
}

#[test]
fn with_no_anchor_painted_the_overlay_s_stops_stay_where_it_paints() {
    let mut stage = Stage::open([false; 3], false);
    assert_eq!(
        stage.walk(7, false),
        ["before", "a", "b", "c", "x", "y", "after"]
    );
}

#[test]
fn a_reused_paint_keeps_the_order() {
    let mut stage = Stage::open([false, false, true], true);
    let order = ["before", "a", "b", "x", "y", "c", "after"];
    assert_eq!(stage.walk(7, false), order);
    // Only the page redraws, with one more stop before the column: the
    // cached column's paint is reused, its stops replayed one place later,
    // and the anchor moves with them.
    // (The walk's focus moves refresh the whole window once.)
    stage.cx.update(|window, cx| window.draw(cx).clear(cx));
    let drawn = stage.renders.get();
    let page = stage.page.clone();
    stage.cx.update(|window, cx| {
        page.update(cx, |p, cx| {
            p.show_extra = true;
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    assert_eq!(
        stage.renders.get(),
        drawn,
        "the column was not rendered again"
    );
    assert_eq!(
        stage.walk(8, false),
        ["before", "extra", "a", "b", "x", "y", "c", "after"]
    );
}
