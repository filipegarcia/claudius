//! A virtual list (`gpui::list`) the keyboard can use (GF627, GF614).
//!
//! GPUI draws only a list's rows on screen. Left alone, a field or a button
//! loses the focus as its row scrolls away, Tab ends at the last row drawn,
//! nothing scrolls a control Tab focuses into view, and the Page keys do
//! nothing. [`ListRows`] holds the `ListState` and a focus handle for each
//! of its rows, so its owner splices and resets the list through it:
//!
//! - a row that holds the focus stays drawn, out of sight, while it is
//!   scrolled away ([`ListRows::row`] puts the handle around the row);
//! - while a row holds the focus, the rows next to those on screen are drawn
//!   too, so Tab goes on to them ([`ListRows::follow_focus`]), and what it
//!   focuses is scrolled into view as in a [`crate::FocusScroll`] area;
//! - Page Up, Page Down, Home and End scroll it ([`ListRows::scroll_key`]).

use std::cell::Cell;
use std::ops::{Deref, Range};
use std::rc::Rc;

use gpui_kit::{
    AnyElement, App, Bounds, Element, ElementId, FocusHandle, GlobalElementId, InspectorElementId,
    IntoElement, KeyDownEvent, LayoutId, ListOffset, ListState, Pixels, Window, px,
};

use crate::scroll;
use crate::scroller::page_step;

/// A list's state and its rows' focus handles: see the [module docs](self).
/// It reads as the `ListState`; a change in the number of rows goes through
/// [`Self::splice`] and [`Self::reset`], which shadow the list's own.
pub struct ListRows {
    list: ListState,
    focus: Vec<FocusHandle>,
    /// What is drawn over the list's top: a reveal keeps clear of it.
    covered: Rc<Cell<Pixels>>,
}

impl Deref for ListRows {
    type Target = ListState;

    fn deref(&self) -> &ListState {
        &self.list
    }
}

impl ListRows {
    /// `list`, which has no rows yet.
    pub fn new(list: ListState) -> Self {
        Self {
            list,
            focus: Vec::new(),
            covered: Rc::default(),
        }
    }

    /// The list's state, as `gpui::list` takes it.
    pub fn state(&self) -> &ListState {
        &self.list
    }

    /// `ListState::splice`.
    pub fn splice(&mut self, old: Range<usize>, count: usize, cx: &App) {
        let new: Vec<_> = (0..count).map(|_| cx.focus_handle()).collect();
        self.list
            .splice_focusable(old.clone(), new.iter().cloned().map(Some));
        let len = self.focus.len();
        self.focus.splice(old.start.min(len)..old.end.min(len), new);
    }

    /// `ListState::reset`.
    pub fn reset(&mut self, count: usize, cx: &App) {
        self.list.reset(0);
        self.focus.clear();
        self.splice(0..0, count, cx);
    }

    /// Row `ix` as the list draws it.
    pub fn row(&self, ix: usize, child: impl IntoElement) -> ListRow {
        ListRow {
            child: child.into_any_element(),
            focus: self.focus.get(ix).cloned(),
            place: ListPlace {
                list: self.list.clone(),
                ix,
                row: Bounds::default(),
                covered: self.covered.clone(),
            },
        }
    }

    /// How much of the list's top the element drawn over it covers, for that
    /// element to say as it is laid out.
    pub fn covered(&self) -> Rc<Cell<Pixels>> {
        self.covered.clone()
    }

    /// Call it as the owner draws: notes whether a row holds the focus.
    pub fn follow_focus(&self, window: &Window, cx: &App) {
        let inside = self.focus.iter().any(|f| f.contains_focused(window, cx));
        self.list.draw_neighbors(inside);
    }

    /// Scrolls the list for Page Up, Page Down, Home or End; whether the key
    /// was one of them. A text field's keys are its own.
    pub fn scroll_key(&self, event: &KeyDownEvent, window: &Window) -> bool {
        let key = &event.keystroke;
        let m = &key.modifiers;
        if m.shift || m.control || m.alt || m.platform {
            return false;
        }
        if window.context_stack().iter().any(|c| c.contains("Input")) {
            return false;
        }
        // No further than the rows the list has measured around it.
        let page = page_step(self.list.viewport_bounds().size.height).min(px(760.));
        match key.key.as_str() {
            "pageup" => {
                self.list.pause_following_tail();
                self.list.scroll_by(-page);
            }
            "pagedown" => self.list.scroll_by(page),
            "home" => self.list.scroll_to(ListOffset::default()),
            "end" => self.list.scroll_to(ListOffset {
                item_ix: self.list.item_count(),
                offset_in_item: px(0.),
            }),
            _ => return false,
        }
        true
    }
}

/// Where a control in a list's row is, for a reveal.
#[derive(Clone)]
pub(crate) struct ListPlace {
    list: ListState,
    ix: usize,
    /// The row as painted.
    row: Bounds<Pixels>,
    covered: Rc<Cell<Pixels>>,
}

impl ListPlace {
    /// Scrolls `target`, in the row, into the list by the least; the part of
    /// it that shows then.
    pub(crate) fn reveal(&self, mut target: Bounds<Pixels>, window: &mut Window) -> Bounds<Pixels> {
        let mut view = self.list.viewport_bounds();
        let top = (view.top() + self.covered.get()).min(view.bottom());
        view.size.height = view.bottom() - top;
        view.origin.y = top;
        // A focused row that is scrolled away is painted after the others,
        // not in its place.
        let in_place = self.row.top() < view.top()
            || self
                .list
                .bounds_for_item(self.ix)
                .is_some_and(|b| (b.top() - self.row.top()).abs() < px(1.));
        if !in_place {
            let inset = target.top() - self.row.top();
            self.list.pause_following_tail();
            self.list.scroll_to(ListOffset {
                item_ix: self.ix,
                offset_in_item: (inset - self.covered.get()).max(px(0.)),
            });
            window.refresh();
            target.origin.y = view.top();
            return target.intersect(&view);
        }
        let by = scroll::nearest(target.top(), target.bottom(), view.top(), view.bottom());
        if by != px(0.) {
            self.list.pause_following_tail();
            self.list.scroll_by(-by);
            window.refresh();
            target.origin.y += by;
        }
        target.intersect(&view)
    }
}

/// A list's row with its focus handle: [`ListRows::row`]. Laid out and drawn
/// as its child. The handle is no focus target: a press in the row still
/// goes to the focusable element it is in.
pub struct ListRow {
    child: AnyElement,
    focus: Option<FocusHandle>,
    place: ListPlace,
}

impl IntoElement for ListRow {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for ListRow {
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
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(focus) = &self.focus {
            window.set_focus_handle(focus, cx);
        }
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.place.row = bounds;
        let _area = scroll::enter_list(self.place.clone());
        self.child.paint(window, cx);
    }
}
