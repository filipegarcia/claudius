//! `overflow-y-auto scroll-thin` (app/globals.css:231-242) for a box GPUI
//! draws: a box that scrolls up and down and, while its content is taller
//! than it, shows the stylesheet's tight scrollbar.
//!
//! ```css
//! .scroll-thin::-webkit-scrollbar { width: 8px; height: 8px; }
//! .scroll-thin::-webkit-scrollbar-thumb { background: var(--border); border-radius: 4px; }
//! .scroll-thin::-webkit-scrollbar-thumb:hover { background: color-mix(…) }
//! ```
//!
//! A scrollbar styled this way is not an overlay: it stands inside the
//! box's border, at its right edge, and takes its [`THIN_PX`] from the
//! content's width, so the text wraps that much narrower while the box
//! scrolls. There is no track. The thumb's colours are the theme's
//! `scrollbar_thumb` and `scrollbar_thumb_hover`, which `colors.rs` maps
//! from the same two rules.
//!
//! `overflow-auto scroll-thin` ([`thin_scroll`]) scrolls sideways too: a
//! second scrollbar stands at the box's bottom edge and takes its
//! [`THIN_PX`] from the content's height, and the two leave the corner
//! they meet in empty. The browser makes the viewport that much smaller;
//! here the box keeps its size and its padding grows, so the scrollbars'
//! strips are painted with the box's own background (give it an opaque
//! one) to cover the content that passes under them.
//!
//! GPUI knows whether a box scrolls only once it is laid out. So
//! [`ThinScroll`] reads the last frame's answer from the box's scroll
//! handle, and asks for one more frame when this frame's layout gives
//! another.
//!
//! A box in an `overflow-hidden rounded-* border` container
//! ([`ThinScroll::clip_to`]) has its thumbs clipped to the container's
//! curve, as Chromium clips them, where they run into its corners (U21c2z).

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarHandle, ScrollbarMode};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Bounds, ContentMask, DefiniteLength, DispatchPhase, Div, ElementId,
    HitboxBehavior, Hsla, InteractiveElement as _, IntoElement, IsZero as _, MouseMoveEvent,
    ParentElement as _, Pixels, Point, RenderOnce, ScrollEvent, ScrollHandle, SharedString, Size,
    Stateful, StatefulInteractiveElement as _, Styled, Window, canvas, div, fill, point, px, size,
};

use crate::reveal::Scrolled;

/// `.scroll-thin::-webkit-scrollbar { width: 8px }`.
pub const THIN_PX: f32 = 8.;

/// `.scroll-thin::-webkit-scrollbar-thumb { border-radius: 4px }`.
pub const THIN_RADIUS_PX: f32 = 4.;

type ScrollerWrap = Box<dyn FnOnce(Stateful<Div>, &ScrollHandle) -> AnyElement>;

/// A box that is `overflow-y-auto scroll-thin`: see [`thin_scroll_y`].
#[derive(IntoElement)]
pub struct ThinScroll {
    id: ElementId,
    frame: Div,
    body: Div,
    border: f32,
    bar_selector: Option<SharedString>,
    handle: Option<ScrollHandle>,
    /// `overflow-auto`: the box scrolls sideways too.
    sideways: bool,
    /// The curve of the rounded container the thumbs are clipped to: its
    /// padding box's corner radius.
    clip_radius: Option<f32>,
    /// Optional wrapper around the scrolling `Stateful<Div>` (after `.id`,
    /// `.on_scroll`, `.overflow_*_scroll`, and `.track_scroll(&handle)`).
    wrap_scroller: Option<ScrollerWrap>,
}

/// `body` as an `overflow-y-auto scroll-thin` box: it scrolls up and down
/// (give it its `max_h`), and draws the thin scrollbar while it does.
///
/// `id` is the box's element id, and must be the box's own among all the
/// boxes drawn (it keys the scroll position). The box is drawn inside a
/// frame of its size: a margin of the box goes on the frame
/// ([`ThinScroll::frame`]), and a border's width is told with
/// [`ThinScroll::border`], so the scrollbar stands inside it.
pub fn thin_scroll_y(id: impl Into<ElementId>, body: Div) -> ThinScroll {
    ThinScroll {
        id: id.into(),
        frame: div(),
        body,
        border: 0.,
        bar_selector: None,
        handle: None,
        sideways: false,
        clip_radius: None,
        wrap_scroller: None,
    }
}

/// `body` as an `overflow-auto scroll-thin` box: [`thin_scroll_y`] that
/// scrolls sideways too, with a second thin scrollbar at its bottom edge
/// while its content is wider than it.
///
/// [`ThinScroll::bar_selector`] names the vertical strip, and the
/// horizontal one is that name with `-x`.
pub fn thin_scroll(id: impl Into<ElementId>, body: Div) -> ThinScroll {
    ThinScroll {
        sideways: true,
        ..thin_scroll_y(id, body)
    }
}

impl ThinScroll {
    /// Styles the frame around the box: where its margins go.
    pub fn frame(mut self, style: impl FnOnce(Div) -> Div) -> Self {
        self.frame = style(self.frame);
        self
    }

    /// The width of the box's border, which the scrollbar stays inside.
    ///
    /// Note (gpui-pre 0.3.12): GPUI's `div` scroll layout computes
    /// `scroll_max` from `content_size + padding - bounds.size` without
    /// adding border widths, so a scrolling `body` with its own border stops
    /// two border widths short of its end. Putting the border, radius and
    /// background on [`ThinScroll::frame`] (with `overflow_hidden()` and
    /// `body`'s `max_h` reduced by `2 * border`) avoids that shortfall.
    pub fn border(mut self, width: f32) -> Self {
        self.border = width;
        self
    }

    /// A debug selector for the scrollbar's strip, drawn only while the
    /// box scrolls.
    pub fn bar_selector(mut self, selector: impl Into<SharedString>) -> Self {
        self.bar_selector = Some(selector.into());
        self
    }

    /// Uses `handle` instead of a keyed handle owned by `ThinScroll` (when
    /// the caller needs to read or drive the scroll offset itself).
    pub fn handle(mut self, handle: ScrollHandle) -> Self {
        self.handle = Some(handle);
        self
    }

    /// The box stands in an `overflow-hidden rounded-* border` container
    /// (the plan panel, Overlay.tsx:152, whose body is this box) with
    /// corners of `radius` and a `border` wide border. Chromium clips the
    /// container's children to its padding box's curve, `radius - border`
    /// about the same centre, and the scrollbar's thumb with them: a thumb
    /// that runs into the container's corner (at the end of its track) is
    /// cut on the curve, its own 4 px corners kept wherever they are the
    /// tighter.
    ///
    /// GPUI's content mask is a rectangle (gpui-pre 0.3.12's
    /// `Style::overflow_mask` keeps no radii) and gpui-component's
    /// `Scrollbar` paints its thumb as one quad of its own radius, so here
    /// the thumb is painted by the box: gpui-component's scrollbar keeps
    /// the pointer (hover, drag, clicks on the track) with a transparent
    /// thumb, and the box paints the thumb where it put it, in the colour
    /// its state gives, clipped to `radius` about the content mask it is
    /// painted under (the container's padding box). Away from the corners
    /// that is gpui-component's own quad, pixel for pixel.
    ///
    /// The mask is the container's padding box only while nothing outside
    /// the container cuts it. An outer scroller (the transcript, the
    /// pinned prompt's `max-h-[20vh]`) that cuts the container cuts the
    /// mask with a straight edge, and Chromium cuts the thumb square there,
    /// on its whole track (U21c2z1). So only the mask's corners that the
    /// scrollbar's strip runs into on both sides are curved: for a box
    /// that ends at the container's bottom (the plan body; the Bash
    /// output, UserMessage.tsx:372), its bottom ones, and its top ones
    /// only if it starts at the container's top. A box whose strip stops
    /// short of the container's edge by less than the curve isn't cut
    /// there (no caller has one).
    pub fn clip_to(mut self, radius: f32, border: f32) -> Self {
        self.clip_radius = Some((radius - border).max(0.));
        self
    }

    /// Wraps the scrolling `Stateful<Div>` (after `.id`, `.on_scroll`,
    /// `.overflow_*_scroll()`, and `.track_scroll(&handle)`) into the element
    /// placed inside the frame. Lets downstream crates attach accessibility
    /// wrappers (e.g. `claudius_a11y`'s `scroll_focus_into_view` +
    /// `keyboard_scroll`) to the actual scrolling element without coupling
    /// `claudius-gpui-theme` to `claudius-a11y`.
    pub fn wrap_scroller(
        mut self,
        wrap: impl FnOnce(Stateful<Div>, &ScrollHandle) -> AnyElement + 'static,
    ) -> Self {
        self.wrap_scroller = Some(Box::new(wrap));
        self
    }
}

/// One thumb's pointer state, as gpui-component's `Scrollbar` keeps it for
/// its own thumb (gpui-base 0.10 `ScrollbarStateInner`), for a thumb
/// [`ThinScroll`] paints itself.
#[derive(Clone, Default)]
struct ThumbState {
    /// The pointer was on the thumb at its last move (`hovered_on_thumb`).
    hovered: Rc<Cell<bool>>,
    /// The thumb is being dragged (`dragged_axis`): the scrollbar's
    /// `start_drag` / `end_drag` calls on its handle, [`Watched`].
    dragging: Rc<Cell<bool>>,
}

impl ThumbState {
    /// `.scroll-thin::-webkit-scrollbar-thumb:hover` while hovered or
    /// dragged (thin_bar's `thumb_hover` and `thumb_active`).
    fn color(&self, thumb: Hsla, hover: Hsla) -> Hsla {
        if self.dragging.get() || self.hovered.get() {
            hover
        } else {
            thumb
        }
    }
}

/// The box's scroll handle as the scrollbar sees it, telling `dragging`
/// when a drag of the thumb starts and ends.
#[derive(Clone)]
struct Watched {
    handle: ScrollHandle,
    reserved: Pixels,
    dragging: Option<Rc<Cell<bool>>>,
}

impl ScrollbarHandle for Watched {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        ScrollbarHandle::viewport_bounds(&self.handle)
    }

    fn offset(&self) -> Point<Pixels> {
        ScrollbarHandle::offset(&self.handle)
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        ScrollbarHandle::set_offset(&self.handle, offset);
    }

    fn content_size(&self) -> Size<Pixels> {
        // viewport_from_layout measures the shortened strip. Remove the
        // matching padding from content too, so content minus strip is
        // exactly GPUI's scroll range for painting, clicks and drags.
        let content = ScrollbarHandle::content_size(&self.handle);
        size(
            content.width - self.reserved,
            content.height - self.reserved,
        )
    }

    fn start_drag(&self) {
        if let Some(dragging) = &self.dragging {
            dragging.set(true);
        }
    }

    fn end_drag(&self) {
        if let Some(dragging) = &self.dragging {
            dragging.set(false);
        }
    }
}

/// Where gpui-component's `Scrollbar` (`viewport_from_layout`, no inset, a
/// [`THIN_PX`] least length: [`thin_bar`]) puts its thumb, as gpui-base
/// 0.10's `ThumbGeometry` does: `track` is the scrollbar's box (its
/// hitbox's bounds, whole: a content mask clips the hitbox but not the
/// bounds it measures), which is also the viewport it measures; `content`
/// and `offset` come from the strip's [`Watched`] handle (`content_size` and
/// `offset`). None while the content fits.
fn thumb_bounds(
    track: Bounds<Pixels>,
    vertical: bool,
    offset: Point<Pixels>,
    content: Size<Pixels>,
) -> Option<Bounds<Pixels>> {
    let thin = px(THIN_PX);
    let (container, content, position) = if vertical {
        (track.size.height, content.height, offset.y)
    } else {
        (track.size.width, content.width, offset.x)
    };
    if content <= container {
        return None;
    }
    let length = (container / content * container).max(thin).min(container);
    let travel = container - length;
    let extent = content - container;
    let (origin, bar) = if vertical {
        (
            track.origin.y,
            point(track.origin.x + track.size.width - thin, track.origin.y),
        )
    } else {
        (
            track.origin.x,
            point(track.origin.x, track.origin.y + track.size.height - thin),
        )
    };
    // In gpui-base's order of operations (the bar's box, its start along
    // it, the thumb anchored at the bar's top right or bottom left), so
    // the thumb lands on the same floats as the scrollbar's own.
    let start = origin + (-position / extent).clamp(0., 1.) * travel - origin;
    Some(if vertical {
        Bounds {
            origin: point(bar.x + thin - thin, bar.y + start),
            size: size(thin, length),
        }
    } else {
        Bounds {
            origin: point(bar.x + start, bar.y + thin - thin),
            size: size(length, thin),
        }
    })
}

/// Which quad paints a run of a clipped thumb's pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    /// The thumb's own rounded box.
    Thumb,
    /// The container's padding box, rounded on its curve.
    Clip,
}

/// GPUI's signed distance (window px, negative inside) from `(x, y)` to a
/// box with all four corners of `radius` (gpui-pre 0.3.12 `quad_sdf_impl`).
fn quad_sdf(b: Bounds<Pixels>, radius: f32, x: f32, y: f32) -> f32 {
    let (l, t) = (f32::from(b.origin.x), f32::from(b.origin.y));
    let (hw, hh) = (f32::from(b.size.width) / 2., f32::from(b.size.height) / 2.);
    let cx = (x - (l + hw)).abs() - hw + radius;
    let cy = (y - (t + hh)).abs() - hh + radius;
    if radius == 0. {
        return cx.max(cy);
    }
    cx.max(0.).hypot(cy.max(0.)) + cx.max(cy).min(0.) - radius
}

/// GPUI's coverage of a device pixel whose centre is `sdf` window px from
/// a quad's edge, at `scale` device px per window px.
fn coverage(sdf: f32, scale: f32) -> f32 {
    (0.5 - sdf * scale).clamp(0., 1.)
}

/// Which corners of the content mask `clip` are the container's (top
/// left, top right, bottom right, bottom left): those where the
/// scrollbar's strip `strip` runs to the mask's edge on both sides, within
/// half a device pixel at `scale`. Where the mask cuts the strip, that
/// edge is an outer scroller's, not the container's curve.
fn containers_corners(strip: Bounds<Pixels>, clip: Bounds<Pixels>, scale: f32) -> [bool; 4] {
    let meets = |a: Pixels, b: Pixels| (f32::from(a) - f32::from(b)).abs() * scale < 0.5;
    let left = meets(strip.left(), clip.left());
    let top = meets(strip.top(), clip.top());
    let right = meets(strip.right(), clip.right());
    let bottom = meets(strip.bottom(), clip.bottom());
    [top && left, top && right, bottom && right, bottom && left]
}

/// The thumb `thumb` (corners `radius`) clipped to `clip` rounded by
/// `clip_radius` (window px) at its `corners` ([`containers_corners`]),
/// painted at `scale`: each device pixel takes the smaller coverage of the
/// two shapes, so the content mask of each returned box (whole device
/// pixels) says which quad paints there. Only the pixels in those corners'
/// squares can take the clip's; None when none does (the thumb is then its
/// own quad, as gpui-component paints it).
///
/// Chromium multiplies the two coverages; the smaller one is the same
/// wherever one shape covers the pixel whole, which is everywhere but the
/// pixel or two where the two curves cross.
fn clipped_thumb(
    thumb: Bounds<Pixels>,
    radius: f32,
    clip: Bounds<Pixels>,
    clip_radius: f32,
    corners: [bool; 4],
    scale: f32,
) -> Option<Vec<(Bounds<Pixels>, Shape)>> {
    let (cw, ch) = (f32::from(clip.size.width), f32::from(clip.size.height));
    let cr = clip_radius.min(cw / 2.).min(ch / 2.);
    if cr <= 0. || !corners.contains(&true) {
        return None;
    }
    let [top_left, top_right, bottom_right, bottom_left] = corners;
    let (cl, ct) = (f32::from(clip.origin.x), f32::from(clip.origin.y));
    let (cright, cbottom) = (cl + cw, ct + ch);
    let x0 = (f32::from(thumb.origin.x) * scale).floor() as i32;
    let x1 = (f32::from(thumb.right()) * scale).ceil() as i32;
    let y0 = (f32::from(thumb.origin.y) * scale).floor() as i32;
    let y1 = (f32::from(thumb.bottom()) * scale).ceil() as i32;
    let device = |d: i32| px(d as f32 / scale);
    let span = |a: i32, b: i32, row: i32| Bounds {
        origin: point(device(a), device(row)),
        size: size(device(b) - device(a), device(row + 1) - device(row)),
    };
    let mut out: Vec<(Bounds<Pixels>, Shape)> = Vec::new();
    // The first row of the run of rows the thumb paints alone.
    let mut plain_from: Option<i32> = None;
    let mut clipped = false;
    for row in y0..y1 {
        let y = (row as f32 + 0.5) / scale;
        let (top, bottom) = (y < ct + cr, y > cbottom - cr);
        let mut runs: Vec<(i32, i32, Shape)> = Vec::new();
        for col in x0..x1 {
            let x = (col as f32 + 0.5) / scale;
            let (left, right) = (x < cl + cr, x > cright - cr);
            let corner = (top && left && top_left)
                || (top && right && top_right)
                || (bottom && right && bottom_right)
                || (bottom && left && bottom_left);
            let shape = if corner
                && coverage(quad_sdf(clip, cr, x, y), scale)
                    < coverage(quad_sdf(thumb, radius, x, y), scale)
            {
                Shape::Clip
            } else {
                Shape::Thumb
            };
            match runs.last_mut() {
                Some((_, end, s)) if *s == shape => *end = col + 1,
                _ => runs.push((col, col + 1, shape)),
            }
        }
        if runs.iter().all(|r| r.2 == Shape::Thumb) {
            plain_from.get_or_insert(row);
            continue;
        }
        clipped = true;
        if let Some(from) = plain_from.take() {
            out.push((
                Bounds {
                    origin: point(device(x0), device(from)),
                    size: size(device(x1) - device(x0), device(row) - device(from)),
                },
                Shape::Thumb,
            ));
        }
        out.extend(runs.into_iter().map(|(a, b, s)| (span(a, b, row), s)));
    }
    if !clipped {
        return None;
    }
    if let Some(from) = plain_from {
        out.push((
            Bounds {
                origin: point(device(x0), device(from)),
                size: size(device(x1) - device(x0), device(y1) - device(from)),
            },
            Shape::Thumb,
        ));
    }
    Some(out)
}

/// The thumb of the scrollbar standing in this canvas's box (the strip),
/// painted by [`ThinScroll`] for a box in a rounded container
/// ([`ThinScroll::clip_to`]), its padding box's curve `clip_radius`:
/// where gpui-component's scrollbar puts it ([`thumb_bounds`]), in the
/// colour its state gives, clipped to the container's curve
/// ([`clipped_thumb`]).
fn thumb_painter(
    handle: Watched,
    vertical: bool,
    state: ThumbState,
    clip_radius: f32,
    (thumb, hover): (Hsla, Hsla),
) -> impl IntoElement {
    canvas(
        move |bounds, window, _| {
            // The scrollbar's hitbox, and its track: its box, whole, as
            // gpui-base measures it, under the cut of an outer scroller too
            // (Chromium's thumb keeps to its whole track there).
            let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
            let content = ScrollbarHandle::content_size(&handle);
            let at = thumb_bounds(bounds, vertical, handle.offset(), content);
            (hitbox, at)
        },
        move |bounds, (hitbox, at), window, cx| {
            let Some(at) = at else { return };
            // The scrollbar's hover of its thumb, updated where it updates
            // its own: on each move of the pointer, ahead of it (it stops a
            // drag's moves from going further, in either phase).
            let view = window.current_view();
            let hovered = state.hovered.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                let on = hitbox.is_hovered(window) && at.contains(&e.position);
                if hovered.replace(on) != on {
                    cx.notify(view);
                }
            });
            let color = state.color(thumb, hover);
            // gpui-component's `clamp_thumb_radius`, and its square thumb
            // under a theme without radii.
            let radius = if cx.theme().radius.is_zero() {
                0.
            } else {
                THIN_RADIUS_PX
                    .min(f32::from(at.size.width) / 2.)
                    .min(f32::from(at.size.height) / 2.)
            };
            let clip = window.content_mask().bounds;
            let scale = window.scale_factor();
            let corners = containers_corners(bounds, clip, scale);
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                let Some(runs) = clipped_thumb(at, radius, clip, clip_radius, corners, scale)
                else {
                    window.paint_quad(fill(at, color).corner_radii(px(radius)));
                    return;
                };
                for (mask, shape) in runs {
                    let quad = match shape {
                        Shape::Thumb => fill(at, color).corner_radii(px(radius)),
                        Shape::Clip => {
                            let r = clip_radius
                                .min(f32::from(clip.size.width) / 2.)
                                .min(f32::from(clip.size.height) / 2.);
                            fill(clip, color).corner_radii(px(r))
                        }
                    };
                    window.with_content_mask(Some(ContentMask { bounds: mask }), |window| {
                        window.paint_quad(quad);
                    });
                }
            });
        },
    )
    .absolute()
    .size_full()
}

/// Which ways the box `handle` tracks had more content than room when it
/// was last laid out: down, and (for an `overflow-auto` box) sideways.
fn overflows(handle: &ScrollHandle, sideways: bool) -> (bool, bool) {
    let max = handle.max_offset();
    (max.y > px(0.), sideways && max.x > px(0.))
}

/// Whether a wheel turn of `delta` moved (or had room to move) a scroll box
/// whose offset *after* GPUI's built-in scroll listener ran is `after` and
/// whose maximum scroll offset is `max`.
///
/// GPUI's `div` scroll listener (`gpui/src/elements/div.rs`) updates
/// `scroll_offset` without calling `cx.stop_propagation()`, so a wheel turn
/// over a nested scroll box otherwise scrolls both the box and any enclosing
/// scroll container (such as the transcript `List`). Calling
/// `cx.stop_propagation()` when this returns `true` keeps the wheel inside
/// the box while it has room to move, and lets it chain to the parent once
/// the box is already at its end (matching CSS `overscroll-behavior: auto`).
pub fn consumed_scroll(
    after: Point<Pixels>,
    max: Point<Pixels>,
    delta: Point<Pixels>,
    sideways: bool,
) -> bool {
    let mut dx = if sideways { delta.x } else { px(0.) };
    let mut dy = if !delta.y.is_zero() {
        delta.y
    } else if !sideways {
        delta.x
    } else {
        px(0.)
    };
    if !dx.is_zero() && !dy.is_zero() {
        if dx.abs() > dy.abs() {
            dy = px(0.);
        } else {
            dx = px(0.);
        }
    }
    let can_move = |after_axis: Pixels, max_axis: Pixels, d: Pixels| -> bool {
        if max_axis <= px(0.) || d.is_zero() {
            return false;
        }
        let before = after_axis - d;
        (d < px(0.) && before > -max_axis) || (d > px(0.) && before < px(0.))
    };
    can_move(after.y, max.y, dy) || (sideways && can_move(after.x, max.x, dx))
}

/// `pad`, a padding of the box, in pixels (`0` when it has none).
fn pad_px(pad: Option<DefiniteLength>, window: &Window) -> Pixels {
    match pad {
        Some(DefiniteLength::Absolute(pad)) => pad.to_pixels(window.rem_size()),
        _ => px(0.),
    }
}

thread_local! {
    static HAS_BARS: Cell<bool> = const { Cell::new(false) };
}

/// Whether the scroll box being built is a [`ThinScroll`]'s, which draws its
/// own scrollbars.
pub fn has_bars() -> bool {
    HAS_BARS.get()
}

/// The thin scrollbar of a plain scroll box that `handle` scrolls, to draw
/// over its right (or bottom) edge: it takes no room from the content, so the
/// box lays out as it does without one (GF617). `selector` names it in tests.
pub fn overlay_bar(
    handle: &ScrollHandle,
    vertical: bool,
    selector: impl FnOnce() -> String,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let (bar, id) = if vertical {
        (Scrollbar::vertical(handle), "overlay-bar")
    } else {
        (Scrollbar::horizontal(handle), "overlay-bar-x")
    };
    let bar = thin_bar(
        bar,
        id.into(),
        theme.scrollbar_thumb,
        theme.scrollbar_thumb_hover,
    );
    div()
        .relative()
        .size_full()
        .debug_selector(selector)
        .child(bar)
        .into_any_element()
}

/// A scrollbar with the stylesheet's thumb and no track.
fn thin_bar(bar: Scrollbar, id: ElementId, thumb: Hsla, hover: Hsla) -> Scrollbar {
    bar.id(id)
        .viewport_from_layout()
        .mode(ScrollbarMode::Always)
        .styles(|s| {
            s.track(|t| t.bg(gpui_kit::transparent_black()).width(px(THIN_PX)))
                .thumb(|t| {
                    t.bg(thumb)
                        .width(px(THIN_PX))
                        .inset(px(0.))
                        .radius(px(THIN_RADIUS_PX))
                        .min_length(px(THIN_PX))
                })
                .thumb_hover(|t| t.bg(hover))
                .thumb_active(|t| t.bg(hover))
        })
}

impl RenderOnce for ThinScroll {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let handle = match self.handle {
            Some(handle) => handle,
            None => window
                .use_keyed_state((self.id.clone(), "thin-scroll"), cx, |_, _| {
                    ScrollHandle::default()
                })
                .read(cx)
                .clone(),
        };
        let sideways = self.sideways;
        let scrolls = overflows(&handle, sideways);
        let (down, across) = scrolls;
        let (thumb, hover) = (cx.theme().scrollbar_thumb, cx.theme().scrollbar_thumb_hover);
        let border = px(self.border);
        let thin = px(THIN_PX);

        let mut body = self.body;
        if down {
            // The scrollbar's width comes off the content's.
            let pad = pad_px(body.style().padding.right, window);
            body = body.pr(pad + thin);
        }
        if across {
            // And the sideways one's height off the content's.
            let pad = pad_px(body.style().padding.bottom, window);
            body = body.pb(pad + thin);
        }
        // An `overflow-auto` box's content passes under the strips (its
        // lines don't wrap): they are painted with the box's background.
        let cover = body.style().background.clone().filter(|_| sideways);
        // Where the two meet neither goes: the corner stays empty.
        let corner_size = if down && across { thin } else { px(0.) };
        // In a rounded container the box paints the thumbs itself
        // (`clip_to`): the scrollbars' own are transparent.
        let painted = self.clip_radius.map(|radius| {
            let states = window
                .use_keyed_state((self.id.clone(), "thin-scroll-thumbs"), cx, |_, _| {
                    (ThumbState::default(), ThumbState::default())
                })
                .read(cx)
                .clone();
            (radius, states)
        });
        let clear = gpui_kit::transparent_black();
        let watched = |vertical: bool| Watched {
            handle: handle.clone(),
            reserved: corner_size + border * 2.,
            dragging: painted
                .as_ref()
                .map(|(_, (y, x))| if vertical { y } else { x }.dragging.clone()),
        };
        let scrollbar = |vertical: bool, id: ElementId| {
            let handle = watched(vertical);
            let bar = if vertical {
                Scrollbar::vertical(&handle)
            } else {
                Scrollbar::horizontal(&handle)
            };
            if painted.is_some() {
                thin_bar(bar, id, clear, clear)
            } else {
                thin_bar(bar, id, thumb, hover)
            }
        };
        // Before the scrollbar in its strip: the painter's pointer listener
        // sees each move first, as gpui-component's own hover update does
        // (its listener stops a drag's moves in either phase), and the
        // scrollbar's transparent thumb lies over the painted one.
        let painter = |vertical: bool| {
            painted.as_ref().map(|(radius, (y, x))| {
                let state = if vertical { y } else { x }.clone();
                thumb_painter(watched(vertical), vertical, state, *radius, (thumb, hover))
            })
        };
        let bar = down.then(|| {
            let selector = self.bar_selector.clone();
            div()
                .absolute()
                .top(border)
                .right(border)
                .bottom(border + corner_size)
                .w(thin)
                .when_some(cover.clone(), |d, bg| d.bg(bg))
                .when_some(selector, |d, s| d.debug_selector(move || s.to_string()))
                .children(painter(true))
                .child(scrollbar(true, (self.id.clone(), "thin-scrollbar").into()))
        });
        let bar_x = across.then(|| {
            let selector = self.bar_selector.clone();
            div()
                .absolute()
                .left(border)
                .right(border + corner_size)
                .bottom(border)
                .h(thin)
                .when_some(cover.clone(), |d, bg| d.bg(bg))
                .when_some(selector, |d, s| d.debug_selector(move || format!("{s}-x")))
                .children(painter(false))
                .child(scrollbar(
                    false,
                    (self.id.clone(), "thin-scrollbar-x").into(),
                ))
        });
        let corner = (down && across).then(|| {
            div()
                .absolute()
                .right(border)
                .bottom(border)
                .size(thin)
                .when_some(cover, |d, bg| d.bg(bg))
        });
        // After the box is laid out: a frame that drew the wrong answer
        // is followed by one that draws the right one.
        let check = canvas(
            {
                let handle = handle.clone();
                move |_, window, _| {
                    if overflows(&handle, sideways) != scrolls {
                        window.request_animation_frame();
                    }
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0();
        let body = body.id(self.id).on_scroll({
            let handle = handle.clone();
            move |event: &ScrollEvent, window, cx| {
                let delta = event.delta.pixel_delta(window.line_height());
                if consumed_scroll(handle.offset(), handle.max_offset(), delta, sideways) {
                    cx.stop_propagation();
                }
            }
        });
        let body = match sideways {
            true => body.overflow_scroll(),
            false => body.overflow_y_scroll(),
        };
        let body = body.track_scroll(&handle);
        let body = match self.wrap_scroller {
            Some(wrap) => {
                // It draws its own bars, here.
                let was = HAS_BARS.replace(true);
                let body = wrap(body, &handle);
                HAS_BARS.set(was);
                body
            }
            None => body.into_any_element(),
        };
        let body = Scrolled {
            child: body,
            handle,
        };
        self.frame
            .relative()
            .child(body)
            .children(bar)
            .children(bar_x)
            .children(corner)
            .child(check)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds {
            origin: point(px(x), px(y)),
            size: size(px(w), px(h)),
        }
    }

    /// gpui-base 0.10's `ThumbGeometry` (no inset, an 8 px least length):
    /// a 100 px track over 400 px of content has a 25 px thumb that
    /// travels 75 px over the 300 px of scroll.
    #[test]
    fn the_thumb_is_where_the_scrollbar_puts_it() {
        let down = rect(10., 20., 8., 100.);
        let tall = size(px(8.), px(400.));
        assert_eq!(
            thumb_bounds(down, true, point(px(0.), px(0.)), tall),
            Some(rect(10., 20., 8., 25.))
        );
        assert_eq!(
            thumb_bounds(down, true, point(px(0.), px(-300.)), tall),
            Some(rect(10., 95., 8., 25.))
        );
        // Past the ends, it stays at them.
        assert_eq!(
            thumb_bounds(down, true, point(px(0.), px(-900.)), tall),
            Some(rect(10., 95., 8., 25.))
        );
        // Content that fits draws none; a thumb under 8 px is 8.
        assert_eq!(
            thumb_bounds(down, true, Point::default(), size(px(8.), px(100.))),
            None
        );
        let thin = thumb_bounds(down, true, Point::default(), size(px(8.), px(10_000.)));
        assert_eq!(thin.map(|t| t.size.height), Some(px(THIN_PX)));
        // Sideways: along the bottom of its strip.
        let across = rect(10., 20., 100., 8.);
        assert_eq!(
            thumb_bounds(
                across,
                false,
                point(px(-150.), px(0.)),
                size(px(400.), px(8.))
            ),
            Some(rect(47.5, 20., 25., 8.))
        );
    }

    /// Only a thumb that runs into a corner of the clip is cut, by runs of
    /// whole device pixels that tile its device box: the rows above the
    /// corner in one piece, then each row's runs, the clip's quad past
    /// the thumb's own curve.
    #[test]
    fn a_thumb_is_cut_only_in_the_clips_corners() {
        let clip = rect(0., 0., 200., 100.);
        let all = [true; 4];
        let mid = rect(192., 40., 8., 20.);
        assert_eq!(clipped_thumb(mid, 4., clip, 11., all, 2.), None);
        let end = rect(192., 80., 8., 20.);
        assert_eq!(
            clipped_thumb(end, 4., clip, 0., all, 2.),
            None,
            "a square clip"
        );
        let runs = clipped_thumb(end, 4., clip, 11., all, 2.).expect("cut at the bottom right");
        let (first, shape) = runs[0];
        assert_eq!(shape, Shape::Thumb);
        assert_eq!(
            (first.left(), first.top(), first.right()),
            (px(192.), px(80.), px(200.))
        );
        assert!(first.bottom() >= px(89.), "{first:?}");
        assert!(runs.iter().any(|r| r.1 == Shape::Clip));
        let area: f32 = runs
            .iter()
            .map(|(b, _)| f32::from(b.size.width) * f32::from(b.size.height))
            .sum();
        assert_eq!(area, 8. * 20.);
        for (b, _) in &runs {
            for v in [b.left(), b.top(), b.right(), b.bottom()] {
                assert_eq!((f32::from(v) * 2.).fract(), 0., "{b:?}");
            }
        }
        // The thumb's own bottom-left curve is the tighter there: its own
        // quad; past the clip's curve at the far right, the clip's.
        let at = |x: f32, y: f32| {
            runs.iter()
                .find(|(b, _)| b.contains(&point(px(x), px(y))))
                .map(|r| r.1)
        };
        assert_eq!(at(192.25, 99.75), Some(Shape::Thumb));
        assert_eq!(at(199.75, 94.25), Some(Shape::Clip));
    }

    /// U21c2z1: only the mask's corners the strip runs into on both sides
    /// are the container's. A strip the mask cuts (an outer scroller's
    /// edge across it) or that stops short of the mask's edge (the
    /// header above the box; the other bar's 8 px) meets no curve there.
    #[test]
    fn only_the_corners_the_strip_runs_into_are_curved() {
        let clip = rect(0., 0., 200., 100.);
        // The vertical strip of a box under a header, at the bottom right.
        let down = rect(192., 30., 8., 70.);
        assert_eq!(
            containers_corners(down, clip, 2.),
            [false, false, true, false]
        );
        // Within half a device pixel it still meets the edge; one off, not.
        let near = rect(192., 30., 8., 70.2);
        assert_eq!(
            containers_corners(near, clip, 2.),
            [false, false, true, false]
        );
        let short = rect(192., 30., 8., 69.5);
        assert_eq!(containers_corners(short, clip, 2.), [false; 4]);
        // An outer scroller's edge at 80 cuts the strip and the mask.
        let cut = rect(0., 0., 200., 80.);
        assert_eq!(containers_corners(down, cut, 2.), [false; 4]);
        // A box at the container's top meets both right corners.
        let whole = rect(192., 0., 8., 100.);
        assert_eq!(
            containers_corners(whole, clip, 2.),
            [false, true, true, false]
        );
        // The sideways strip, 8 px short of the right (both bars).
        let across = rect(0., 92., 192., 8.);
        assert_eq!(
            containers_corners(across, clip, 2.),
            [false, false, false, true]
        );

        // A thumb at the end of a cut strip is its own quad.
        let end = rect(192., 72., 8., 8.);
        assert_eq!(clipped_thumb(end, 4., cut, 11., [false; 4], 2.), None);
        // Only a curved corner cuts: the bottom right one, not the top
        // right one, cuts a thumb at the bottom.
        let end = rect(192., 80., 8., 20.);
        let top_right = [false, true, false, false];
        assert_eq!(clipped_thumb(end, 4., clip, 11., top_right, 2.), None);
        let bottom_right = [false, false, true, false];
        assert_eq!(
            clipped_thumb(end, 4., clip, 11., bottom_right, 2.),
            clipped_thumb(end, 4., clip, 11., [true; 4], 2.)
        );
    }

    #[test]
    fn consumed_scroll_stops_while_moving_and_chains_at_ends() {
        let max = point(px(100.), px(200.));
        // At top (0): wheel down moves the box, wheel up is at the end.
        assert!(consumed_scroll(
            point(px(0.), px(-40.)),
            max,
            point(px(0.), px(-40.)),
            false
        ));
        assert!(!consumed_scroll(
            point(px(0.), px(40.)),
            max,
            point(px(0.), px(40.)),
            false
        ));
        // At bottom (-200): wheel down is at the end, wheel up moves the box.
        assert!(!consumed_scroll(
            point(px(0.), px(-240.)),
            max,
            point(px(0.), px(-40.)),
            false
        ));
        assert!(consumed_scroll(
            point(px(0.), px(-160.)),
            max,
            point(px(0.), px(40.)),
            false
        ));
        // Sideways box: horizontal wheel moves while not at end, chains at end.
        assert!(consumed_scroll(
            point(px(-30.), px(0.)),
            max,
            point(px(-30.), px(0.)),
            true
        ));
        assert!(!consumed_scroll(
            point(px(-130.), px(0.)),
            max,
            point(px(-30.), px(0.)),
            true
        ));
        // Non-overflowing box never consumes scroll.
        assert!(!consumed_scroll(
            point(px(0.), px(-40.)),
            point(px(0.), px(0.)),
            point(px(0.), px(-40.)),
            true
        ));
    }
}
