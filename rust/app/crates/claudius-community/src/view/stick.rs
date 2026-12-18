//! Stick to the bottom (U16a1): the pinning of MessageList.tsx:72-110 and
//! DMThread.tsx:39-62, from the list's real scroll offset and its
//! content's laid-out size.
//!
//! The TS keeps an intent, "bottom" or "reading":
//! - on each `scroll` event of the list, unless its own pin was under
//!   250 ms ago, the intent is "bottom" when `scrollHeight - clientHeight
//!   - scrollTop < 80`, else "reading" (MessageList.tsx:93-101);
//! - a `ResizeObserver` on the content (it fires once when it starts
//!   observing, then on each change of the content's size) pins the list
//!   to its bottom while the intent is "bottom", and notes the time
//!   (`pinIfBottom`, :86-91).
//!
//! Here, with [`Stick::list`] around the scrolling element and
//! [`Stick::content`] around its one child:
//! - the observer: the window lays every element out before any is
//!   prepainted, so the list reads the content's size there
//!   (`Window::layout_bounds`), before its own prepaint; a new size (the
//!   first one too) asks the list for its bottom
//!   (`ScrollHandle::scroll_to_bottom`), which that same prepaint applies
//!   with the new content's height;
//! - the `scroll` event: [`Stick::scrolled`], which the list calls after
//!   its prepaint, once the offset is clamped to the content. A change of
//!   `scrollTop` since the last frame is one, as only a change fires
//!   `scroll`, and a browser fires it at most once a frame: whatever moved
//!   the offset (a wheel or trackpad, a Tab's reveal, which both redraw,
//!   the list's own pin, a content or a window that clamps it);
//! - `performance.now()` is the executor's clock (a test's fake one).
//!
//! A remount (the page, the list coming back from a DM thread, a thread
//! opening) is [`Stick::reset`]: a new observer, the intent "bottom".

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, ScrollHandle, Size, Window,
};

/// `distance < 80` is "bottom".
pub(crate) const THRESHOLD: f32 = 80.;

/// A `scroll` event this soon after a pin is the pin's own.
pub(crate) const QUIET: Duration = Duration::from_millis(250);

#[derive(Default)]
struct State {
    /// The intent is "reading" (`intentRef.current !== "bottom"`).
    reading: bool,
    /// The content's size as last observed.
    seen: Option<Size<Pixels>>,
    /// `lastPinAt`.
    pinned_at: Option<Instant>,
    /// `scrollTop` as last seen: a `scroll` event is a change of it.
    top: Option<Pixels>,
    /// The content's layout node in the frame being drawn.
    content: Option<LayoutId>,
}

/// One list's intent, observer and last pin: see the module docs.
#[derive(Clone, Default)]
pub(crate) struct Stick(Rc<RefCell<State>>);

impl Stick {
    /// The list mounts again: the intent "bottom", nothing observed yet.
    pub(crate) fn reset(&self) {
        *self.0.borrow_mut() = State::default();
    }

    /// `onScroll`, if the list's offset (`handle`'s, clamped) moved.
    fn scrolled(&self, handle: &ScrollHandle, now: Instant) {
        // Clamped already: by the prepaint before this call.
        let max = handle.max_offset().y;
        let top = -handle.offset().y;
        let mut s = self.0.borrow_mut();
        if s.top == Some(top) {
            return;
        }
        s.top = Some(top);
        if s.pinned_at
            .is_some_and(|t| now.saturating_duration_since(t) < QUIET)
        {
            return;
        }
        s.reading = f32::from(max - top) >= THRESHOLD;
    }

    /// The list's one child, whose size is observed.
    pub(crate) fn content(&self, child: impl IntoElement) -> Content {
        Content {
            stick: self.clone(),
            child: child.into_any_element(),
        }
    }

    /// The scrolling element, which scrolls through `handle` (it must track
    /// it) and has [`Self::content`] as its one child.
    pub(crate) fn list(&self, handle: &ScrollHandle, child: impl IntoElement) -> List {
        List {
            stick: self.clone(),
            handle: handle.clone(),
            child: child.into_any_element(),
        }
    }
}

/// See [`Stick::content`]. Laid out and drawn as its child.
pub(crate) struct Content {
    stick: Stick,
    child: AnyElement,
}

/// See [`Stick::list`]. Laid out and drawn as its child.
pub(crate) struct List {
    stick: Stick,
    handle: ScrollHandle,
    child: AnyElement,
}

impl IntoElement for Content {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl IntoElement for List {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Content {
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
        self.stick.0.borrow_mut().content = Some(id);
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

impl Element for List {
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
        // A layout node lives one frame: only this frame's content counts.
        self.stick.0.borrow_mut().content = None;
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
        let now = cx.background_executor().now();
        let content = self.stick.0.borrow_mut().content.take();
        if let Some(id) = content {
            // The ResizeObserver: the whole window is laid out already.
            let size = window.layout_bounds(id).size;
            let mut s = self.stick.0.borrow_mut();
            if s.seen != Some(size) {
                s.seen = Some(size);
                if !s.reading {
                    self.handle.scroll_to_bottom();
                    s.pinned_at = Some(now);
                }
            }
        }
        self.child.prepaint(window, cx);
        // The offset this prepaint pinned or clamped.
        self.stick.scrolled(&self.handle, now);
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
