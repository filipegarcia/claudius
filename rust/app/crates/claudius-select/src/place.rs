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
//! The window is its [`area`] (U37c2): the viewport less the [`frame`] a
//! window drawn with client-side decorations (Linux: Wayland, X11) pads its
//! content by for its shadow, `Window::client_inset` on each edge that isn't
//! tiled against the screen, as gpui-component's `window_border` pads it and
//! gpui-base's `Positioner` keeps popups off it. A server-decorated window
//! (macOS, Windows, and Linux when the compositor draws the frame) has no
//! frame, so its area is its viewport.
//!
//! Not gpui's `anchored()`: `Anchored::attach(target, corner)`
//! (`anchored.rs:64-75`, `:186-231`) flips a dropdown from below its button
//! to above by the same rule (the side that overflows less), but it lays its
//! children out before it knows the room (`request_layout`, `:124-146`), so
//! it can't cap the list's height; it slides a list that still overflows
//! back into the window over the trigger instead (`:277-282`); and its
//! `target` is in window coordinates, which a view's `render` only knows
//! from the frame before. [`Placed`] reads the trigger's box and the
//! window's area in prepaint, caps the list, lays it out as its own root and
//! prepaints it where [`place`] says, in the same frame.

use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, Decorations, Edges, Element, ElementId,
    GlobalElementId, InspectorElementId, IntoElement, LayoutId, Pixels, Point, Position, Size,
    Style, Styled, Window, point, px,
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

/// The part of a window's viewport that is frame rather than content, per
/// side (U37c2): a client-decorated window's `client_inset` (`None`: 0) on
/// each edge not tiled against the screen, nothing for a server-decorated
/// one. gpui-base's `Positioner` (`frame_insets`) and gpui-component's
/// `window_border` (`client_frame_insets`) take the same rule; neither is
/// public.
pub fn frame(decorations: Decorations, client_inset: Option<Pixels>) -> Edges<Pixels> {
    let inset = client_inset.unwrap_or(px(0.));
    match decorations {
        Decorations::Server => Edges::default(),
        Decorations::Client { tiling } => Edges {
            top: if tiling.top { px(0.) } else { inset },
            right: if tiling.right { px(0.) } else { inset },
            bottom: if tiling.bottom { px(0.) } else { inset },
            left: if tiling.left { px(0.) } else { inset },
        },
    }
}

/// The part of a viewport of size `viewport` the list may cover: all of it
/// less its `frame` (never less than nothing).
pub fn area(viewport: Size<Pixels>, frame: Edges<Pixels>) -> Bounds<Pixels> {
    let origin = point(frame.left, frame.top);
    let width = (viewport.width - frame.left - frame.right).max(px(0.));
    let height = (viewport.height - frame.top - frame.bottom).max(px(0.));
    Bounds::new(origin, Size { width, height })
}

/// `window`'s [`area`]: its viewport less the [`frame`] its decorations and
/// `Window::client_inset` give it.
pub fn window_area(window: &Window) -> Bounds<Pixels> {
    area(
        window.viewport_size(),
        frame(window.window_decorations(), window.client_inset()),
    )
}

/// The room above and below `trigger` in the window's `area` (its
/// [`area`], in window coordinates), less the `gap` between the trigger
/// and the list, each between 0 and the area's height (Blink's
/// `_getAvailableVerticalSpace`).
pub fn room(trigger: Bounds<Pixels>, area: Bounds<Pixels>, gap: Pixels) -> (Pixels, Pixels) {
    let clamp = |r: Pixels| r.max(px(0.)).min(area.size.height);
    (
        clamp(trigger.top() - gap - area.top()),
        clamp(area.bottom() - trigger.bottom() - gap),
    )
}

/// Where a list of size `list` (its height as its options make it, up to
/// its max) goes for `trigger` in the window's `area`, `gap` away from the
/// trigger. See the module docs.
pub fn place(
    trigger: Bounds<Pixels>,
    list: Size<Pixels>,
    area: Bounds<Pixels>,
    gap: Pixels,
) -> Place {
    let (above_room, below_room) = room(trigger, area, gap);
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
    if x + list.width > area.right() && right_aligned >= area.left() {
        x = right_aligned;
    }
    // Inside the area (`anchored()`'s snap): the right edge, then the left
    // one, which wins for a list wider than the area.
    let x = x.min(area.right() - list.width).max(area.left());
    let y = y.min(area.bottom() - height).max(area.top());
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
    area: Bounds<Pixels>,
    gap: Pixels,
    max: Pixels,
) -> Pixels {
    let (above, below) = room(trigger, area, gap);
    max.min(above.max(below))
}

type ListBuilder<E> = Box<dyn FnOnce(&mut Window, &mut App) -> E>;

/// The open list, placed for the trigger by [`place`] each frame. Its own
/// box fills the select's (`relative`) root, which is the trigger's box; in
/// prepaint it gives the list the trigger's width and a max height of
/// [`layout_cap`] in the [`window_area`], lays it out as its own root and
/// prepaints it at [`place`]'s origin. Drawn inside a `deferred`, over the page.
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
        let area = window_area(window);
        let cap = layout_cap(trigger, area, self.gap, self.max_height);
        let mut list = list.w(trigger.size.width).max_h(cap).into_any_element();
        let size = list.layout_as_root(
            Size {
                width: AvailableSpace::Definite(area.size.width),
                height: AvailableSpace::MaxContent,
            },
            window,
            cx,
        );
        let at = place(trigger, size, area, self.gap);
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
