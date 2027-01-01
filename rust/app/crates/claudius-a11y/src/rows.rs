//! A long list in a scroll area builds only the rows in and near its view.
//!
//! GPUI lays out and paints every child of a scrolling `div` in each draw,
//! a caret blink's included. Its own lists (`uniform_list`, `list`) build
//! only what shows, but they are the scroll area themselves: they know
//! nothing of [`crate::held_row`], of a header above the rows or of Tab's
//! reveal. [`LongList`] is a part of the area's content. Rows out of view
//! are empty boxes as high as they are, so the area scrolls as before; each
//! row's height has to be known without building it.
//!
//! - **A list of [`ALL`] rows or fewer is built whole.** A screen reader
//!   then finds each row, as on the web.
//! - **The row with the keyboard focus, its neighbours and both ends are
//!   always built**: the focus stays when the list scrolls away from it, and
//!   Tab enters the list at its real first or last row.
//! - **Rows that come or go above the view** ([`Rows::held`]) move the
//!   scroll offset in the draw that shows them ([`crate::hold`]); the list
//!   builds the rows of the place the area will have then. When it is wrong
//!   about that, it asks for another draw.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::base::TextSelection;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Div, Element, ElementId, EntityId, FocusHandle,
    GlobalElementId, InspectorElementId, IntoElement, LayoutId, ParentElement as _, Pixels,
    ScrollHandle, SharedString, Styled as _, Window, div, px,
};

use crate::hold::held_row;

/// The longest list that is built whole.
pub const ALL: usize = 200;
/// The rows built on each side of the one with the focus: Tab can move on
/// before the view follows it.
const NEAR_FOCUS: usize = 3;
/// Draws asked for in a row because the view showed an unbuilt row.
const TRIES: u8 = 3;

thread_local! {
    static BUILT: Cell<usize> = const { Cell::new(0) };
}

/// How many rows this thread's long lists have built (tests).
#[doc(hidden)]
pub fn built() -> usize {
    BUILT.with(Cell::get)
}

/// Counts rows that another list of this size built (tests).
#[doc(hidden)]
pub fn count(rows: usize) {
    BUILT.with(|n| n.set(n.get() + rows));
}

/// A list's rows: what names each one and how high it is. Made once for as
/// long as they stay the same.
#[derive(Debug)]
pub struct Rows {
    keys: Vec<SharedString>,
    /// Where each row starts, and where the last one ends.
    tops: Vec<Pixels>,
    held: bool,
    always: Option<usize>,
}

impl Default for Rows {
    fn default() -> Self {
        Rows::new([])
    }
}

impl Rows {
    pub fn new(rows: impl IntoIterator<Item = (SharedString, Pixels)>) -> Self {
        let (mut keys, mut tops, mut at) = (Vec::new(), vec![px(0.)], px(0.));
        for (key, height) in rows {
            at += height;
            keys.push(key);
            tops.push(at);
        }
        Rows {
            keys,
            tops,
            held: false,
            always: None,
        }
    }

    /// They keep their place while others come and go ([`held_row`]).
    pub fn held(mut self) -> Self {
        self.held = true;
        self
    }

    /// Row `i` is always built: the widest one, which the others take their
    /// width from.
    pub fn always(mut self, i: usize) -> Self {
        self.always = Some(i);
        self
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    fn height(&self, i: usize) -> Pixels {
        self.tops[i + 1] - self.tops[i]
    }

    /// The rows that show between `top` and `bottom`.
    fn between(&self, top: Pixels, bottom: Pixels) -> Range<usize> {
        let n = self.len();
        let start = self.tops[1..].partition_point(|&end| end <= top).min(n);
        let end = self.tops[..n].partition_point(|&t| t < bottom);
        start..end.max(start)
    }

    /// How far down the row to hold moved since `old`, with `top` to
    /// `bottom` of the old rows on screen: [`crate::hold`]'s rule.
    fn moved(&self, old: &Rows, top: Pixels, bottom: Pixels) -> Pixels {
        let now: HashMap<&SharedString, usize> =
            self.keys.iter().enumerate().map(|(i, k)| (k, i)).collect();
        let by = |i: usize| now.get(&old.keys[i]).map(|&n| self.tops[n] - old.tops[i]);
        let shown = old.between(top, bottom);
        shown
            .clone()
            .find_map(by)
            .or_else(|| (0..shown.start).rev().find_map(by))
            .or_else(|| (shown.end..old.len()).find_map(by))
            .unwrap_or_default()
    }
}

#[derive(Default)]
struct Kept {
    rows: Rc<Rows>,
    /// Where the list starts in the area's content.
    top: Pixels,
    /// What the last draw built.
    built: Vec<Range<usize>>,
    /// The built rows' own handles, to tell which one the focus is in.
    focus: Vec<(usize, FocusHandle)>,
    tries: u8,
}

/// A long list's place on screen, kept by its view from draw to draw: see
/// the [module docs](self).
#[derive(Clone, Default)]
pub struct LongList(Rc<RefCell<Kept>>);

impl LongList {
    /// The rows in and near the view of the area that scrolls by `scroll`,
    /// each made by `row`, and the room the others take.
    pub fn draw<V: 'static>(
        &self,
        rows: &Rc<Rows>,
        scroll: &ScrollHandle,
        window: &mut Window,
        cx: &mut Context<V>,
        mut row: impl FnMut(usize, &mut Context<V>) -> AnyElement,
    ) -> LongRows {
        let built = self.to_build(rows, scroll, window, cx);
        let els = built
            .iter()
            .cloned()
            .flatten()
            .map(|i| row(i, cx))
            .collect();
        self.place(rows, scroll, built, els, cx.entity_id(), cx)
    }

    /// [`Self::draw`] of text rows, in an element of its own. While the
    /// window has a selection of text every row is built, as the selected
    /// text is read from the rows.
    pub fn draw_texts(
        &self,
        rows: &Rc<Rows>,
        scroll: &ScrollHandle,
        window: &mut Window,
        cx: &mut App,
        row: impl FnMut(usize) -> AnyElement,
    ) -> LongRows {
        let built = if TextSelection::has_selection(window, cx) {
            std::iter::once(0..rows.len()).collect()
        } else {
            self.to_build(rows, scroll, window, cx)
        };
        let els = built.iter().cloned().flatten().map(row).collect();
        self.place(rows, scroll, built, els, window.current_view(), cx)
    }

    fn place(
        &self,
        rows: &Rc<Rows>,
        scroll: &ScrollHandle,
        built: Vec<Range<usize>>,
        els: Vec<AnyElement>,
        view: EntityId,
        cx: &mut App,
    ) -> LongRows {
        let mut els = els.into_iter();
        let whole = rows.len() <= ALL;
        let (mut child, mut at, mut focus) = (div().min_w_full(), 0, Vec::new());
        let room = |d: Div, from: usize, to: usize| {
            let height = rows.tops[to] - rows.tops[from];
            if from < to {
                d.child(div().h(height))
            } else {
                d
            }
        };
        for range in &built {
            child = room(child, at, range.start);
            for (i, el) in range.clone().zip(&mut els) {
                let handle = (!whole).then(|| cx.focus_handle());
                focus.extend(handle.clone().map(|h| (i, h)));
                let el = div().h(rows.height(i)).child(el);
                let el = Followed {
                    child: el.into_any_element(),
                    focus: handle,
                };
                child = match rows.held {
                    true => child.child(held_row(rows.keys[i].clone(), el)),
                    false => child.child(el),
                };
            }
            at = range.end;
        }
        child = room(child, at, rows.len());
        count(built.iter().map(ExactSizeIterator::len).sum());
        let mut kept = self.0.borrow_mut();
        kept.rows = rows.clone();
        kept.built = built;
        kept.focus = focus;
        LongRows {
            child: child.into_any_element(),
            list: self.clone(),
            scroll: scroll.clone(),
            view,
        }
    }

    /// Row `key`'s top and bottom in the window, built or not. `None` for
    /// one that isn't in the list.
    pub fn bounds_of(&self, key: &str, scroll: &ScrollHandle) -> Option<(Pixels, Pixels)> {
        let kept = self.0.borrow();
        let i = kept.rows.keys.iter().position(|k| k == key)?;
        let top = scroll.bounds().top() + scroll.offset().y + kept.top;
        Some((top + kept.rows.tops[i], top + kept.rows.tops[i + 1]))
    }

    fn to_build(
        &self,
        rows: &Rc<Rows>,
        scroll: &ScrollHandle,
        window: &Window,
        cx: &App,
    ) -> Vec<Range<usize>> {
        let n = rows.len();
        if n <= ALL {
            return std::iter::once(0..n).collect();
        }
        let kept = self.0.borrow();
        let height = match scroll.bounds().size.height {
            h if h > px(0.) => h,
            // Not drawn yet.
            _ => window.viewport_size().height,
        };
        let mut top = -scroll.offset().y - kept.top;
        if rows.held && scroll.offset().y < px(0.) && !Rc::ptr_eq(rows, &kept.rows) {
            top += rows.moved(&kept.rows, top, top + height);
        }
        let top = top.min(rows.tops[n] - height).max(px(0.));
        let mut out = vec![rows.between(top - height, top + height + height)];
        out.extend([0..1, n - 1..n]);
        out.extend(rows.always.map(|i| i..i + 1));
        let focused = kept
            .focus
            .iter()
            .find(|(_, h)| h.contains_focused(window, cx));
        if let Some((i, _)) = focused
            && let Some(key) = kept.rows.keys.get(*i)
            && let Some(i) = match Rc::ptr_eq(rows, &kept.rows) {
                true => Some(*i),
                false => rows.keys.iter().position(|k| k == key),
            }
        {
            out.push(i.saturating_sub(NEAR_FOCUS)..(i + NEAR_FOCUS + 1).min(n));
        }
        joined(out)
    }
}

/// The ranges in order, those that touch as one.
fn joined(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_by_key(|r| r.start);
    let mut out: Vec<Range<usize>> = Vec::new();
    for r in ranges.into_iter().filter(|r| !r.is_empty()) {
        match out.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

/// A row that says whether the focus is in it. It takes no focus itself.
struct Followed {
    child: AnyElement,
    focus: Option<FocusHandle>,
}

/// What [`LongList::draw`] makes.
pub struct LongRows {
    child: AnyElement,
    list: LongList,
    scroll: ScrollHandle,
    view: EntityId,
}

impl LongRows {
    /// Keeps where the list is, and asks for another draw when a row in view
    /// wasn't built.
    fn placed(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let area = self.scroll.bounds();
        let mut kept = self.list.0.borrow_mut();
        kept.top = bounds.top() - area.top() - self.scroll.offset().y;
        let shown = kept
            .rows
            .between(area.top() - bounds.top(), area.bottom() - bounds.top());
        let all = shown.is_empty()
            || kept
                .built
                .iter()
                .any(|r| r.start <= shown.start && shown.end <= r.end);
        if all {
            kept.tries = 0;
        } else if kept.tries < TRIES {
            kept.tries += 1;
            let view = self.view;
            window.defer(cx, move |_, cx| cx.notify(view));
        }
    }
}

macro_rules! drawn_as_its_child {
    ($name:ident, $before:expr) => {
        impl IntoElement for $name {
            type Element = Self;

            fn into_element(self) -> Self {
                self
            }
        }

        impl Element for $name {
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
                (self.child.request_layout(window, cx), ())
            }

            fn prepaint(
                &mut self,
                _: Option<&GlobalElementId>,
                _: Option<&InspectorElementId>,
                bounds: Bounds<Pixels>,
                _: &mut (),
                window: &mut Window,
                cx: &mut App,
            ) {
                let before: fn(&Self, Bounds<Pixels>, &mut Window, &mut App) = $before;
                before(self, bounds, window, cx);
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
    };
}

drawn_as_its_child!(Followed, |this, _, window, cx| {
    if let Some(h) = &this.focus {
        window.set_focus_handle(h, cx);
    }
});
drawn_as_its_child!(LongRows, |this, bounds, window, cx| {
    this.placed(bounds, window, cx);
});

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(keys: &[&'static str]) -> Rows {
        Rows::new(keys.iter().map(|k| (SharedString::from(*k), px(20.))))
    }

    #[test]
    fn the_rows_between_are_those_that_show() {
        let r = rows(&["a", "b", "c", "d"]);
        assert_eq!(r.between(px(0.), px(20.)), 0..1);
        assert_eq!(r.between(px(19.), px(41.)), 0..3);
        assert_eq!(r.between(px(20.), px(40.)), 1..2);
        assert_eq!(r.between(px(-50.), px(0.)), 0..0);
        assert_eq!(r.between(px(80.), px(200.)), 4..4);
        assert_eq!(Rows::default().between(px(0.), px(9.)), 0..0);
    }

    #[test]
    fn the_first_row_on_screen_says_how_far_they_moved() {
        let old = rows(&["a", "b", "c", "d"]);
        let new = rows(&["x", "a", "y", "b", "c"]);
        assert_eq!(new.moved(&old, px(25.), px(65.)), px(40.));
        // `c` is gone, then `d` is: the next one, the one before.
        assert_eq!(rows(&["a", "d"]).moved(&old, px(40.), px(80.)), px(-40.));
        assert_eq!(rows(&["x", "a"]).moved(&old, px(40.), px(80.)), px(20.));
        assert_eq!(rows(&["z"]).moved(&old, px(40.), px(80.)), px(0.));
    }

    #[test]
    fn ranges_that_touch_are_one() {
        assert_eq!(joined(vec![5..9, 0..1, 1..3, 8..12, 4..4]), [0..3, 5..12]);
    }
}
