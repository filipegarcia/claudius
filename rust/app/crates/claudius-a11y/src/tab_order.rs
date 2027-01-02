//! A Tab stop in its document place when it is drawn over others (U22e2a1).
//!
//! In a browser the Tab order is the DOM order, whatever is drawn on top:
//! the transcript's pinned prompt is one element that sticks to the top of
//! the list (`sticky top-0`, MessageList.tsx:687), so stuck its buttons
//! still come where its row is, after the rows above it and before the
//! rows below. GPUI orders stops by paint order, and an element drawn over
//! others is painted after them. Its tab groups don't help: a group's stops
//! sort after every ungrouped stop beside it.
//!
//! The vendored gpui-pre has an anchor for it (`Window::tab_stop_anchor`,
//! `Window::with_tab_stop_anchor`): [`tab_anchor`] wraps the element where
//! the stops belong and takes the anchor when it is painted, and
//! [`at_tab_anchor`] wraps the element drawn on top and paints it at that
//! anchor. Both lay their child out and paint it as is. A screen reader
//! reads the overlay at that place too (GF935), where both are in the same
//! node.
//!
//! ```ignore
//! let slot = TabSlot::default(); // kept by the view, cleared each frame
//! list_row.map(|row| tab_anchor(&slot, row));
//! overlay.map(|copy| at_tab_anchor(&slot, copy));
//! ```

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::{
    A11yPlace, AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, Pixels, TabStopAnchor, Window,
};

/// Where an overlay's Tab stops go this frame: the place of the first
/// [`tab_anchor`] painted since the last [`TabSlot::clear`].
#[derive(Clone, Default)]
pub struct TabSlot {
    stops: Rc<Cell<Option<TabStopAnchor>>>,
    nodes: Rc<Cell<Option<A11yPlace>>>,
}

impl TabSlot {
    /// Forgets the last frame's place: call it before the frame's
    /// [`tab_anchor`]s paint (in `render`).
    pub fn clear(&self) {
        self.stops.set(None);
        self.nodes.set(None);
    }

    /// Whether a [`tab_anchor`] has been painted since the last clear.
    pub fn is_set(&self) -> bool {
        self.stops.get().is_some()
    }
}

/// `child`, taking the Tab order's place of its first stop into `slot`
/// when it paints, unless an earlier [`tab_anchor`] took it this frame.
pub fn tab_anchor(slot: &TabSlot, child: impl IntoElement) -> TabAnchor {
    TabAnchor {
        child: child.into_any_element(),
        slot: slot.clone(),
        at: false,
    }
}

/// `child`, its Tab stops at `slot`'s place (where they're painted when no
/// [`tab_anchor`] has painted this frame).
pub fn at_tab_anchor(slot: &TabSlot, child: impl IntoElement) -> TabAnchor {
    TabAnchor {
        child: child.into_any_element(),
        slot: slot.clone(),
        at: true,
    }
}

/// [`tab_anchor`] or [`at_tab_anchor`].
pub struct TabAnchor {
    child: AnyElement,
    slot: TabSlot,
    /// Paints at the slot's anchor, instead of setting it.
    at: bool,
}

impl IntoElement for TabAnchor {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for TabAnchor {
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
        let nodes = &self.slot.nodes;
        if self.at {
            window.with_a11y_place(nodes.get(), |window| self.child.prepaint(window, cx));
        } else {
            // A list can lay its rows out again in the same draw.
            if !nodes.get().is_some_and(|p| window.holds_a11y_place(p)) {
                nodes.set(window.a11y_place());
            }
            self.child.prepaint(window, cx);
        }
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
        if self.at {
            let anchor = self.slot.stops.get();
            window.with_tab_stop_anchor(anchor, |window| self.child.paint(window, cx));
        } else {
            if !self.slot.is_set() {
                self.slot.stops.set(Some(window.tab_stop_anchor()));
            }
            self.child.paint(window, cx);
        }
    }
}
