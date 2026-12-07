//! The preview pane's sideways scroll (U08p). The TS pane is
//! `overflow-y-auto`, and CSS Overflow 3 §3.1 makes `visible` on the other
//! axis compute to `auto`: content wider than the canvas (a long `<pre>`
//! line, a wide table, a fixed-width box) overflows the white box and the
//! pane scrolls sideways, with `.scroll-thin`'s 8 px scrollbar.
//!
//! gpui sizes a scroll container's content from its direct children's
//! boxes, and the canvas is as wide as the pane whatever overflows it. So
//! [`ExtentProbe`] measures what the browser's scrollable overflow holds:
//! every box in the canvas reports its children's laid-out bounds after
//! prepaint ([`ExtentProbe::listen`]), [`Probe`] (a pass-through wrapper
//! around the canvas) keeps the rightmost edge, from the canvas's left, as
//! [`ExtentProbe::extent`]; the pane gives a zero-height spacer the width
//! that makes gpui's scroll width the browser's ([`spacer_width`]), so
//! gpui's own scrolling (wheel, trackpad, a horizontal delta) reaches it. A
//! changed extent redraws once (the spacer is laid out before anything is
//! measured).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui_kit::{
    AnyElement, App, Bounds, Div, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, Pixels, Window,
};

/// The canvas's horizontal extent, measured each frame.
#[derive(Clone, Default)]
pub struct ExtentProbe {
    /// The rightmost child edge seen this frame (window px).
    right: Rc<Cell<f32>>,
    /// Last frame's extent (px from the canvas's left) and its width.
    extent: Rc<Cell<(f32, f32)>>,
    /// Whether a redraw for a changed extent is on its way.
    pending: Rc<RefCell<bool>>,
}

impl ExtentProbe {
    /// How wide the canvas's content is, from its left edge (at least the
    /// canvas): the scroll width the pane gives its spacer.
    pub fn extent(&self) -> f32 {
        self.extent.get().0
    }

    /// Whether the pane (end padding `pad`) scrolls sideways and draws its
    /// scrollbar: the content reaches past its padding box.
    pub fn overflows(&self, pad: f32) -> bool {
        let (extent, width) = self.extent.get();
        extent > width + pad + 0.5
    }

    /// The pane's spacer width ([`spacer_width`]) for its end padding `pad`.
    pub fn spacer(&self, pad: f32) -> f32 {
        let (extent, width) = self.extent.get();
        spacer_width(extent, width, pad)
    }

    /// `el` reporting its children's bounds after they prepaint.
    pub fn listen(&self, el: Div) -> Div {
        let right = self.right.clone();
        el.on_children_prepainted(move |bounds, _, _| {
            for b in bounds {
                right.set(right.get().max(f32::from(b.origin.x + b.size.width)));
            }
        })
    }

    /// `canvas` (the white box), measured by this probe.
    pub fn wrap(&self, canvas: AnyElement) -> Probe {
        Probe {
            probe: self.clone(),
            child: canvas,
        }
    }

    /// Takes this frame's measure for a canvas at `bounds`; `true` when it
    /// changed.
    fn settle(&self, bounds: Bounds<Pixels>) -> bool {
        let left = f32::from(bounds.origin.x);
        let width = f32::from(bounds.size.width);
        let extent = scroll_extent(self.right.get() - left, width);
        let changed = {
            let (e, w) = self.extent.get();
            (e - extent).abs() > 0.01 || (w - width).abs() > 0.01
        };
        self.extent.set((extent, width));
        changed
    }
}

/// The scroll width for content reaching `content` px from the canvas's
/// left edge in a canvas `width` px wide: the farther of the two (the
/// browser's scrollable overflow is the box's own border box joined with
/// what overflows it, CSS Overflow 3 §2.2).
pub fn scroll_extent(content: f32, width: f32) -> f32 {
    content.max(width)
}

/// The width of the spacer that gives the pane (end padding `pad`) the
/// browser's scroll width for content reaching `extent` px from the left
/// of a canvas `width` px wide. CSS Overflow 3 §2.2: a scroll container's
/// scrollable overflow is its padding box, its in-flow children's margin
/// boxes with its end padding after them (the canvas), and what overflows
/// those children (a line, a wide box) with no padding after it. gpui pads
/// after its children's boxes, so the spacer stops `pad` short of the
/// overflow (never narrower than the canvas). As Chromium measures it: a
/// 1500 px box in a 459.5 px pane scrolls 1069 px (16 + 13 + 1500 − 459.5,
/// rounded).
pub fn spacer_width(extent: f32, width: f32, pad: f32) -> f32 {
    (extent - pad).max(width)
}

/// The canvas, passed through, measured by its [`ExtentProbe`] after it
/// prepaints.
pub struct Probe {
    probe: ExtentProbe,
    child: AnyElement,
}

impl IntoElement for Probe {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for Probe {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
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
        self.probe.right.set(f32::MIN);
        self.child.prepaint(window, cx);
        if self.probe.settle(bounds) && !*self.probe.pending.borrow() {
            // The spacer was laid out with last frame's extent: one more
            // frame (a refresh asked for while drawing is dropped).
            *self.probe.pending.borrow_mut() = true;
            let pending = self.probe.pending.clone();
            window.defer(cx, move |window, _| {
                *pending.borrow_mut() = false;
                window.refresh();
            });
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
        self.child.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scroll_extent_is_the_canvas_or_what_overflows_it() {
        // CSS Overflow 3 §2.2: the box's own border box joined with its
        // descendants' overflow.
        assert_eq!(scroll_extent(300.0, 480.0), 480.0);
        assert_eq!(scroll_extent(900.5, 480.0), 900.5);
        // Nothing seen (an empty canvas): the canvas.
        assert_eq!(scroll_extent(f32::MIN, 480.0), 480.0);
    }

    #[test]
    fn overflow_past_the_canvas_gets_no_end_padding() {
        // CSS Overflow 3 §2.2 (Chromium: the pane's end padding follows the
        // canvas's box, not what overflows it).
        assert_eq!(spacer_width(1513.0, 427.5, 16.0), 1497.0);
        assert_eq!(spacer_width(440.0, 427.5, 16.0), 427.5);
        assert_eq!(spacer_width(427.5, 427.5, 16.0), 427.5);
        assert_eq!(spacer_width(f32::MIN, 427.5, 16.0), 427.5);
    }

    #[test]
    fn a_probe_overflows_only_past_the_canvas() {
        let p = ExtentProbe::default();
        let at = |x: f32, w: f32| Bounds {
            origin: gpui_kit::point(gpui_kit::px(x), gpui_kit::px(0.)),
            size: gpui_kit::size(gpui_kit::px(w), gpui_kit::px(10.)),
        };
        p.right.set(10.0 + 300.0);
        assert!(p.settle(at(10.0, 480.0)), "a first measure is a change");
        assert_eq!(p.extent(), 480.0);
        assert!(!p.overflows(16.0));
        assert_eq!(p.spacer(16.0), 480.0);
        p.right.set(10.0 + 480.4);
        assert!(p.settle(at(10.0, 480.0)));
        assert!(!p.overflows(0.0), "within half a pixel");
        // Into the pane's end padding: still inside its padding box.
        p.right.set(10.0 + 496.0);
        assert!(p.settle(at(10.0, 480.0)));
        assert!(!p.overflows(16.0));
        assert!(p.overflows(0.0));
        assert_eq!(p.spacer(16.0), 480.0);
        p.right.set(10.0 + 700.0);
        assert!(p.settle(at(10.0, 480.0)));
        assert_eq!(p.extent(), 700.0);
        assert!(p.overflows(16.0));
        assert_eq!(p.spacer(16.0), 684.0);
        // The same again: no change, no redraw.
        p.right.set(10.0 + 700.0);
        assert!(!p.settle(at(10.0, 480.0)));
        // The canvas moved (scrolled) but the content didn't change.
        p.right.set(-50.0 + 700.0);
        assert!(!p.settle(at(-50.0, 480.0)));
    }
}
