//! A scroll area keeps the rows on screen in place while its content
//! changes above them (GF633).
//!
//! A browser does this by itself ("scroll anchoring"): once a box is
//! scrolled, content that comes or goes above what it shows moves the
//! scroll offset by as much, so nothing slides under the pointer. GPUI's
//! `div` keeps the offset in plain pixels, so a list that refreshes by
//! itself would put another row under a pointer that is about to click.
//!
//! A page wraps each row in [`held_row`] with a key that names the row
//! from one frame to the next. The scroll area around it
//! ([`crate::FocusScroll::scroll_focus_into_view`] or
//! [`crate::A11yExtra::keyboard_scroll`]) does the rest.
//!
//! **In the frame that draws the change.** GPUI lays the whole window out
//! before it prepaints any of it, so in the area's prepaint the new place
//! of every row is known (`Window::layout_bounds`) and nothing has been
//! placed yet. The area compares them with the last frame's, moves its
//! offset by what the first row on screen moved, and only then prepaints
//! its element, which places the rows and their hitboxes with that offset.
//! No frame shows or takes a click on the rows in the wrong place, and no
//! other frame is asked for.
//!
//! **Which row.** The first one, whole or cut, that the last frame's layout
//! shows at the offset the area has now. If it is gone, the next one on
//! screen that is still there, then the nearest one above, then the nearest
//! below. A row can change its own height: its top is what stays. When the
//! rows that are left changed their order (two tasks that trade places),
//! no single one of them says what happened above: the area moves by what
//! most of those on screen moved, and stays if there is no such move.
//!
//! **The offset is moved, not restored**, so whatever else moved it since
//! the last frame counts in full: a wheel, a Tab's reveal, the page itself.
//! A keyboard scroll in progress goes on, its end moved by as much. A page
//! that asks for the bottom or for an item (`ScrollHandle::scroll_to_bottom`,
//! `scroll_to_item`) gets it: GPUI applies those after this.
//!
//! **At its very top the area stays there**, as in the browser: new rows
//! show, and push the others down.
//!
//! What it does not do:
//! - content that comes or goes between the first row on screen and the
//!   pointer still moves what is under the pointer, as in the browser;
//! - content that isn't in a [`held_row`] is never the one held: a page
//!   leaves out a box that grows by itself (a list inside the area with a
//!   scroll of its own), so that what follows it stays put.

use std::cell::RefCell;
use std::collections::HashMap;

use gpui_kit::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, ScrollHandle, SharedString, Window, point, px,
};

use crate::scroller::Glide;

/// Less than this is no move (GPUI rounds a scroll's range to 0.01 px).
const STILL: Pixels = px(0.01);

/// The rows laid out in one frame inside one area, in order.
pub(crate) type Marks = Vec<(SharedString, LayoutId)>;

thread_local! {
    /// The rows of the innermost scroll area being laid out.
    static MARKS: RefCell<Option<Marks>> = const { RefCell::new(None) };
}

/// Runs `layout`, which lays an area's element out: its result, and the
/// rows laid out inside it that are in no area nested in it.
pub(crate) fn collect<R>(layout: impl FnOnce() -> R) -> (R, Marks) {
    let around = MARKS.with(|m| m.borrow_mut().replace(Marks::new()));
    let result = layout();
    let marks = MARKS.with(|m| std::mem::replace(&mut *m.borrow_mut(), around));
    (result, marks.unwrap_or_default())
}

/// Where a row is in its area's content (0: the content's top).
#[derive(Clone, Debug, PartialEq)]
struct Row {
    key: SharedString,
    top: Pixels,
    bottom: Pixels,
}

/// The last frame's rows and the area's own box.
#[derive(Debug, Default)]
struct Seen {
    rows: Vec<Row>,
    /// Whose rows they are ([`crate::A11yExtra::held_rows_of`]).
    owner: Option<SharedString>,
    /// The area's top in the window.
    top: Pixels,
    height: Pixels,
}

/// What an area keeps from frame to frame to hold its rows.
#[derive(Debug, Default)]
pub(crate) struct Hold(RefCell<Seen>);

/// How an area holds its rows.
#[derive(Clone, Debug, Default)]
pub(crate) struct Holding {
    /// [`crate::A11yExtra::held_rows_of`].
    pub owner: Option<SharedString>,
    /// [`crate::A11yExtra::hold_in_window`].
    pub in_window: bool,
}

impl Hold {
    /// Moves `handle` by what the row it holds moved since the last frame,
    /// before the area at `bounds` is prepainted, and keeps this frame's
    /// rows for the next one.
    pub(crate) fn keep(
        &self,
        marks: Marks,
        how: &Holding,
        handle: &ScrollHandle,
        glide: &Glide,
        bounds: Bounds<Pixels>,
        window: &mut Window,
    ) {
        if marks.is_empty() && self.0.borrow().rows.is_empty() {
            return;
        }
        let rows = marks
            .into_iter()
            .map(|(key, id)| {
                let row = window.layout_bounds(id);
                Row {
                    key,
                    top: row.top() - bounds.top(),
                    bottom: row.bottom() - bounds.top(),
                }
            })
            .collect();
        let now = Seen {
            rows,
            owner: how.owner.clone(),
            top: bounds.top(),
            height: bounds.size.height,
        };
        let last = self.0.replace(now);
        let now = self.0.borrow();
        if last.owner != now.owner {
            return;
        }
        // Where the area is in the last frame's layout. A wheel can leave
        // the offset past either end until the next prepaint clamps it.
        let offset = handle.offset();
        let at = (-offset.y).clamp(px(0.), handle.max_offset().y.max(px(0.)));
        if at <= px(0.) {
            return;
        }
        let Some(mut moved) = moved(&last.rows, &now.rows, at, at + last.height) else {
            return;
        };
        if how.in_window {
            moved += now.top - last.top;
        }
        if moved.abs() < STILL {
            return;
        }
        handle.set_offset(point(offset.x, -(at + moved)));
        glide.shift_down(f32::from(moved));
    }
}

/// How far the row to hold moved down from `old` to `new`, with `top` to
/// `bottom` of the old content on screen: `None` when there is none.
fn moved(old: &[Row], new: &[Row], top: Pixels, bottom: Pixels) -> Option<Pixels> {
    if old == new {
        return (!old.is_empty()).then_some(px(0.));
    }
    let now: HashMap<&SharedString, (usize, Pixels)> = new
        .iter()
        .enumerate()
        .map(|(i, r)| (&r.key, (i, r.top)))
        .collect();
    let by = |r: &Row| now.get(&r.key).map(|(_, now)| *now - r.top);
    let above = |r: &&Row| r.bottom <= top;
    let below = |r: &&Row| r.top >= bottom;
    let on_screen = || old.iter().filter(|r| !above(r) && !below(r));
    let left = || on_screen().filter_map(by);
    if !old
        .iter()
        .filter_map(|r| now.get(&r.key).map(|(i, _)| *i))
        .is_sorted()
    {
        // Following a row to its new place would move all the others.
        return shared(left());
    }
    left()
        .next()
        .or_else(|| old.iter().rev().filter(above).find_map(by))
        // Only in the place of one that was on screen.
        .or_else(|| {
            on_screen()
                .next()
                .and(old.iter().filter(below).find_map(by))
        })
}

/// What most of the rows moved: nothing, when no move is the most common
/// one. `None` for no rows.
fn shared(moves: impl Iterator<Item = Pixels>) -> Option<Pixels> {
    let mut counts: Vec<(Pixels, usize)> = Vec::new();
    for by in moves {
        match counts.iter_mut().find(|(m, _)| (*m - by).abs() < STILL) {
            Some((_, n)) => *n += 1,
            None => counts.push((by, 1)),
        }
    }
    let most = counts.iter().map(|(_, n)| *n).max()?;
    let mut top = counts.iter().filter(|(_, n)| *n == most);
    let first = top.next().map(|(by, _)| *by)?;
    Some(if top.next().is_some() { px(0.) } else { first })
}

/// A row that keeps its place in the scroll area around it while the
/// content above it changes: see the [module docs](self). Made by
/// [`held_row`].
///
/// It adds no layout node, no element id and no accessibility node: it is
/// laid out and drawn as its child. Outside a scroll area it does nothing.
pub struct HeldRow {
    key: SharedString,
    child: AnyElement,
}

/// Wraps a row of a list that changes by itself:
///
/// ```ignore
/// .children(files.map(|f| held_row(format!("file-{}", f.path), row(f))))
/// ```
///
/// `key` names the row in its scroll area from one frame to the next, and
/// no other row there: what the row is about, never its position.
pub fn held_row(key: impl Into<SharedString>, child: impl IntoElement) -> HeldRow {
    HeldRow {
        key: key.into(),
        child: child.into_any_element(),
    }
}

impl IntoElement for HeldRow {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for HeldRow {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let id = self.child.request_layout(window, cx);
        MARKS.with(|m| {
            if let Some(marks) = m.borrow_mut().as_mut() {
                marks.push((self.key.clone(), id));
            }
        });
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rows one under the other: `(key, height)`.
    fn rows(of: &[(&'static str, f32)]) -> Vec<Row> {
        let mut y = px(0.);
        of.iter()
            .map(|(key, height)| {
                let top = y;
                y += px(*height);
                Row {
                    key: (*key).into(),
                    top,
                    bottom: y,
                }
            })
            .collect()
    }

    /// [`moved`], with 40 px of the old rows on screen from `at` on.
    fn by(old: &[(&'static str, f32)], new: &[(&'static str, f32)], at: f32) -> Option<f32> {
        moved(&rows(old), &rows(new), px(at), px(at + 40.)).map(f32::from)
    }

    const OLD: [(&str, f32); 5] = [("a", 10.), ("b", 30.), ("c", 20.), ("d", 50.), ("e", 10.)];

    #[test]
    fn it_is_what_the_first_row_on_screen_moved() {
        // `b` is cut by the top edge: it is the first one.
        let new = [("a", 10.), ("x", 7.), ("b", 30.), ("y", 9.), ("c", 20.)];
        assert_eq!(by(&OLD, &new, 25.), Some(7.));
        // `b` ends where the view starts: `c` is.
        assert_eq!(by(&OLD, &new, 40.), Some(16.));
        assert_eq!(by(&OLD, &OLD, 25.), Some(0.));
        // Removed above, and a row above that grew.
        assert_eq!(by(&OLD, &OLD[1..], 25.), Some(-10.));
        assert_eq!(by(&OLD, &[("a", 26.), ("b", 30.)], 25.), Some(16.));
    }

    #[test]
    fn a_row_that_is_gone_leaves_it_to_the_next_one() {
        // On screen: b, c and the start of d.
        assert_eq!(by(&OLD, &[("a", 10.), ("c", 20.)], 25.), Some(-30.));
        assert_eq!(by(&OLD, &[("d", 50.)], 25.), Some(-60.));
        // None of them is left: the nearest above, else below.
        assert_eq!(
            by(&OLD, &[("x", 5.), ("a", 10.), ("e", 10.)], 25.),
            Some(5.)
        );
        assert_eq!(by(&OLD, &[("e", 10.)], 25.), Some(-110.));
        assert_eq!(by(&OLD, &[("z", 10.)], 25.), None);
        assert_eq!(by(&OLD, &[], 25.), None);
        assert_eq!(by(&[], &OLD, 25.), None);
        assert_eq!(by(&[], &[], 25.), None);
        // No row was on screen (`e` is below it): none takes its place.
        let old = [Row {
            key: "e".into(),
            top: px(90.),
            bottom: px(100.),
        }];
        let new = [Row {
            key: "e".into(),
            top: px(120.),
            bottom: px(130.),
        }];
        assert_eq!(moved(&old, &new, px(5.), px(45.)), None);
    }

    #[test]
    fn rows_in_another_order_move_it_by_what_most_of_them_moved() {
        // On screen: b, c, d. `b` and `a` traded places, 5 px came in.
        let old = [("a", 10.), ("b", 20.), ("c", 9.), ("d", 50.)];
        let new = [("x", 5.), ("b", 20.), ("a", 10.), ("c", 9.), ("d", 50.)];
        assert_eq!(by(&old, &new, 15.), Some(5.));
        // Each one moved by another length: it stays.
        let new = [("d", 50.), ("c", 9.), ("b", 20.), ("a", 10.)];
        assert_eq!(by(&old, &new, 15.), Some(0.));
        // Only `b` on screen: it is the one to follow.
        let old = [("a", 10.), ("b", 80.)];
        assert_eq!(by(&old, &[("b", 80.), ("a", 10.)], 20.), Some(-10.));
    }
}
