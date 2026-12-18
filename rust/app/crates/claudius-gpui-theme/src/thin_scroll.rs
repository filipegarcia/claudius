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

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, DefiniteLength, Div, ElementId, Hsla, InteractiveElement as _, IntoElement, IsZero as _,
    ParentElement as _, Pixels, Point, RenderOnce, ScrollEvent, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled, Window, canvas, div, px,
};

/// `.scroll-thin::-webkit-scrollbar { width: 8px }`.
pub const THIN_PX: f32 = 8.;

/// `.scroll-thin::-webkit-scrollbar-thumb { border-radius: 4px }`.
pub const THIN_RADIUS_PX: f32 = 4.;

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
fn consumed_scroll(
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
        let (short_y, short_x) = match (down, across) {
            (true, true) => (thin, thin),
            _ => (px(0.), px(0.)),
        };
        let bar = down.then(|| {
            let selector = self.bar_selector.clone();
            div()
                .absolute()
                .top(border)
                .right(border)
                .bottom(border + short_y)
                .w(thin)
                .when_some(cover.clone(), |d, bg| d.bg(bg))
                .when_some(selector, |d, s| d.debug_selector(move || s.to_string()))
                .child(thin_bar(
                    Scrollbar::vertical(&handle),
                    (self.id.clone(), "thin-scrollbar").into(),
                    thumb,
                    hover,
                ))
        });
        let bar_x = across.then(|| {
            let selector = self.bar_selector.clone();
            div()
                .absolute()
                .left(border)
                .right(border + short_x)
                .bottom(border)
                .h(thin)
                .when_some(cover.clone(), |d, bg| d.bg(bg))
                .when_some(selector, |d, s| d.debug_selector(move || format!("{s}-x")))
                .child(thin_bar(
                    Scrollbar::horizontal(&handle),
                    (self.id.clone(), "thin-scrollbar-x").into(),
                    thumb,
                    hover,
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
        self.frame
            .relative()
            .child(body.track_scroll(&handle))
            .children(bar)
            .children(bar_x)
            .children(corner)
            .child(check)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::point;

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
