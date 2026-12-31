//! Brings one piece of text into view through every scroll box around it
//! (`scrollRangeIntoView`, `lib/client/find-in-transcript.ts`).
//!
//! While a view waits for its text it draws [`opens`] before its content.
//! The text then reports where it stands as it is prepainted ([`report`]),
//! each [`crate::thin_scroll::ThinScroll`] around it scrolls and moves the
//! report on, innermost out, and the view reads what is left with [`take`].
//! With no view waiting nothing is reported and no box moves.

use std::cell::Cell;

use gpui_kit::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, ScrollHandle, Styled as _, Window, canvas, point, px,
};

/// Where the text stands, in the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub bounds: Bounds<Pixels>,
    /// What the boxes around it leave visible.
    pub clip: Bounds<Pixels>,
    /// A box scrolled for it, so it is drawn at `bounds` in the next frame.
    pub moved: bool,
}

thread_local! {
    static WANTED: Cell<bool> = const { Cell::new(false) };
    static HIT: Cell<Option<Hit>> = const { Cell::new(None) };
}

/// Drawn before the content of a view that waits for its text.
pub fn opens() -> impl IntoElement {
    canvas(
        |_, _, _| {
            WANTED.set(true);
            HIT.set(None);
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_0()
}

/// What the content since [`opens`] reported; ends the wait.
pub fn take() -> Option<Hit> {
    WANTED.set(false);
    HIT.take()
}

pub fn wanted() -> bool {
    WANTED.get()
}

/// The text is laid out at `bounds`. Called while prepainting.
pub fn report(bounds: Bounds<Pixels>, window: &Window) {
    if wanted() {
        HIT.set(Some(Hit {
            bounds,
            clip: window.content_mask().bounds,
            moved: false,
        }));
    }
}

/// How far to scroll so `start..start + len` is inside a view of `size` at
/// `view`: none when it is, else to its centre.
fn centred(start: Pixels, len: Pixels, view: Pixels, size: Pixels) -> Option<Pixels> {
    (start < view || start + len > view + size).then(|| start - view - (size - len) / 2.)
}

/// A scroll box's content, which scrolls `handle` for a [`report`] inside.
pub(crate) struct Scrolled {
    pub child: AnyElement,
    pub handle: ScrollHandle,
}

impl Scrolled {
    fn reveal(&self, mut hit: Hit) -> Hit {
        let (view, max, old) = (
            self.handle.bounds(),
            self.handle.max_offset(),
            self.handle.offset(),
        );
        let b = hit.bounds;
        let mut new = old;
        if max.y > px(0.)
            && let Some(by) = centred(b.top(), b.size.height, view.top(), view.size.height)
        {
            new.y = (old.y - by).clamp(-max.y, px(0.));
        }
        if max.x > px(0.)
            && let Some(by) = centred(b.left(), b.size.width, view.left(), view.size.width)
        {
            new.x = (old.x - by).clamp(-max.x, px(0.));
        }
        if new != old {
            self.handle.set_offset(new);
            hit.bounds.origin += point(new.x - old.x, new.y - old.y);
            hit.moved = true;
        }
        hit
    }
}

impl IntoElement for Scrolled {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Scrolled {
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
        // Only what is inside this box moves it.
        let before = HIT.take();
        self.child.prepaint(window, cx);
        HIT.set(HIT.take().map(|hit| self.reveal(hit)).or(before));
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
