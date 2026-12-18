//! Where the open list goes (U37c): Chromium's placement of a `<select>`'s
//! popup, after Blink's `picker_common.js` (`adjustWindowRect`,
//! `_getAvailableVerticalSpace`, `_adjustWindowRectVertically`,
//! `_adjustWindowRectHorizontally`), which the popup's `list_picker.js`
//! (`fixWindowSize_`) calls with `allowOverlapWithAnchor = false`:
//!
//! - below the trigger when it fits there; above it when it doesn't fit
//!   below and there is more room above (`windowRect.height >
//!   availableSpaceBelow && availableSpaceBelow < availableSpaceAbove`);
//! - as tall as its options (up to [`crate::Look::list_max_height`]) but no
//!   taller than the room on its side, so it scrolls rather than run off
//!   the window or cover the trigger (`windowRect.height =
//!   Math.min(windowRect.height, availableSpace…)`);
//! - lined up with the trigger's left edge, or with its right edge when the
//!   left-aligned list runs off the right and the right-aligned one doesn't
//!   run off the left (`rightAlignedX`).
//!
//! The room is the window's: Chromium's popup is a window of its own, kept
//! inside the screen's available area, while this list is drawn inside the
//! app's window. Last, as gpui's `anchored()` snaps an overflowing element
//! back in (gpui-pre 0.3.12 `src/elements/anchored.rs:266-282`), the list is
//! kept inside the window; for a trigger that is itself on screen that
//! changes nothing.
//!
//! Not gpui's `anchored()`: `Anchored::attach(target, corner)`
//! (`anchored.rs:64-75`, `:186-231`) flips a dropdown from below its button
//! to above by the same rule (the side that overflows less), but it lays its
//! children out before it knows the room (`request_layout`, `:124-146`), so
//! it can't cap the list's height; it slides a list that still overflows
//! back into the window over the trigger instead (`:277-282`); and its
//! `target` is in window coordinates, which a view's `render` only knows
//! from the frame before. [`Placed`] reads the trigger's box and the
//! window's size in prepaint, caps the list, lays it out as its own root and
//! prepaints it where [`place`] says, in the same frame.

use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, Edges, Element, ElementId, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, Pixels, Point, Position, Size, Style, Styled,
    Window, point, px,
};

/// Where the list goes and how tall it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// The list's top-left corner, in window coordinates.
    pub origin: Point<Pixels>,
    /// Its height: its own, or the room on its side if that is less.
    pub height: Pixels,
    /// Whether it went above the trigger.
    pub above: bool,
}

/// The room above and below `trigger` in a window of `window`'s size, less
/// the `gap` between the trigger and the list, each between 0 and the
/// window's height (Blink's `_getAvailableVerticalSpace`).
pub fn room(trigger: Bounds<Pixels>, window: Size<Pixels>, gap: Pixels) -> (Pixels, Pixels) {
    let clamp = |r: Pixels| r.max(px(0.)).min(window.height);
    (
        clamp(trigger.top() - gap),
        clamp(window.height - trigger.bottom() - gap),
    )
}

/// Where a list of size `list` (its height as its options make it, up to
/// its max) goes for `trigger` in a window of `window`'s size, `gap` away
/// from the trigger. See the module docs.
pub fn place(
    trigger: Bounds<Pixels>,
    list: Size<Pixels>,
    window: Size<Pixels>,
    gap: Pixels,
) -> Place {
    let (above_room, below_room) = room(trigger, window, gap);
    let above = list.height > below_room && below_room < above_room;
    let (height, y) = if above {
        let height = list.height.min(above_room);
        (height, trigger.top() - gap - height)
    } else {
        let height = list.height.min(below_room);
        (height, trigger.bottom() + gap)
    };
    let mut x = trigger.left();
    let right_aligned = trigger.right() - list.width;
    if x + list.width > window.width && right_aligned >= px(0.) {
        x = right_aligned;
    }
    // Inside the window (`anchored()`'s snap): the right edge, then the
    // left one, which wins for a list wider than the window.
    let x = x.min(window.width - list.width).max(px(0.));
    let y = y.min(window.height - height).max(px(0.));
    Place {
        origin: point(x, y),
        height,
        above,
    }
}

/// The height to lay the list out at, before [`place`] picks its side: its
/// own max, or the larger room if that is less. Whichever side `place`
/// then picks, the list so laid out fits there as it is (`place`'s height
/// is the list's), so one layout is enough.
pub fn layout_cap(
    trigger: Bounds<Pixels>,
    window: Size<Pixels>,
    gap: Pixels,
    max: Pixels,
) -> Pixels {
    let (above, below) = room(trigger, window, gap);
    max.min(above.max(below))
}

type ListBuilder<E> = Box<dyn FnOnce(&mut Window, &mut App) -> E>;

/// The open list, placed for the trigger by [`place`] each frame. Its own
/// box fills the select's (`relative`) root, which is the trigger's box; in
/// prepaint it gives the list the trigger's width and a max height of
/// [`layout_cap`], lays it out as its own root and prepaints it at
/// [`place`]'s origin. Drawn inside a `deferred`, over the page.
pub struct Placed<E> {
    list: Option<ListBuilder<E>>,
    max_height: Pixels,
    gap: Pixels,
    next_frame: bool,
    drawn: Option<AnyElement>,
}

impl<E> Placed<E> {
    /// Ask for another frame once this one is drawn (the view that drew
    /// the list renders again): the list's scroll to its active option
    /// needs one, the first time it opens.
    pub fn next_frame(mut self, next_frame: bool) -> Placed<E> {
        self.next_frame = next_frame;
        self
    }
}

/// `list` placed for its select's trigger, at most `max_height` tall,
/// `gap` away from the trigger.
pub fn placed<E>(list: E, max_height: Pixels, gap: Pixels) -> Placed<E>
where
    E: Styled + IntoElement + 'static,
{
    placed_with(move |_, _| list, max_height, gap)
}

/// Like [`placed`], building the list in `prepaint` with access to `Window`
/// and `App` (e.g. to check whether the list's focus handle is focused before
/// setting `aria_active_descendant`).
pub fn placed_with<E>(
    list: impl FnOnce(&mut Window, &mut App) -> E + 'static,
    max_height: Pixels,
    gap: Pixels,
) -> Placed<E>
where
    E: Styled + IntoElement + 'static,
{
    Placed {
        list: Some(Box::new(list)),
        max_height,
        gap,
        next_frame: false,
        drawn: None,
    }
}

impl<E> Element for Placed<E>
where
    E: Styled + IntoElement + 'static,
{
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
        _id: Option<&GlobalElementId>,
        _inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        // `absolute inset-0`: the select's root, i.e. the trigger.
        let style = Style {
            position: Position::Absolute,
            inset: Edges::all(px(0.).into()),
            ..Style::default()
        };
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector: Option<&InspectorElementId>,
        trigger: Bounds<Pixels>,
        _layout: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(build) = self.list.take() else {
            return;
        };
        let list = build(window, cx);
        let viewport = window.viewport_size();
        let cap = layout_cap(trigger, viewport, self.gap, self.max_height);
        let mut list = list.w(trigger.size.width).max_h(cap).into_any_element();
        let size = list.layout_as_root(
            Size {
                width: AvailableSpace::Definite(viewport.width),
                height: AvailableSpace::MaxContent,
            },
            window,
            cx,
        );
        let at = place(trigger, size, viewport, self.gap);
        list.prepaint_at(at.origin, window, cx);
        self.drawn = Some(list);
        if self.next_frame {
            window.request_animation_frame();
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _layout: &mut (),
        _prepaint: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(list) = self.drawn.as_mut() {
            list.paint(window, cx);
        }
    }
}

impl<E> IntoElement for Placed<E>
where
    E: Styled + IntoElement + 'static,
{
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}
