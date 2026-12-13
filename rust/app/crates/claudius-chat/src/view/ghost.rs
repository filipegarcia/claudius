//! An element that keeps its child's place and nothing else (U22e2).
//!
//! While the pinned prompt sticks, the copy over the list stands in for
//! the row under it: the web moves one element (`sticky top-0`,
//! MessageList.tsx:687), the native list draws a second one. The row has
//! to keep its height, or the list would jump, but drawn a second time
//! its buttons would be a second set of Tab stops and its roles a second
//! set of accessibility nodes, all of them invisible.
//!
//! gpui-pre 0.3.12 registers a control's tab stop, hitbox and
//! accessibility node in its prepaint and paint (`div.rs`,
//! `window/a11y.rs`), whatever its opacity or visibility. So [`Ghost`]
//! lays its child out and then neither prepaints nor paints it: the child
//! takes its room and is otherwise not there.

use gpui_kit::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, Window,
};

/// `child`'s layout without `child`.
pub(super) struct Ghost(AnyElement);

/// `child` laid out but never drawn: no pixels, no hitbox, no Tab stop,
/// no accessibility node.
pub(super) fn ghost(child: impl IntoElement) -> Ghost {
    Ghost(child.into_any_element())
}

impl IntoElement for Ghost {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Ghost {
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
        (self.0.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }
}
