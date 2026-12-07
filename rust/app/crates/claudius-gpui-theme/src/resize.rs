//! CSS `resize: vertical` (Tailwind's `resize-y`) for a box GPUI draws
//! (U13g3): the browser's resizer in the box's bottom-right corner, which
//! a drag moves to change the box's height.
//!
//! What every page with such a box shares:
//! - [`Heights`]: each box's dragged height and the press in flight, which
//!   the page keeps (a remount, which resets the browser's textarea,
//!   starts a new one);
//! - [`resized_height`]: the height a drag gives, `start + dy`, never under
//!   [`RESIZE_MIN_PX`] (Chromium's floor for a user resize; no ceiling);
//! - [`resizer`]: the corner itself, [`RESIZER_PX`] square, with the
//!   vertical-resize cursor, blocking the mouse from the editor under it,
//!   and starting a [`ResizeY`] drag that draws nothing under the pointer
//!   ([`NoDragPreview`]); the page's `on_drag_move::<ResizeY>` follows it,
//!   wherever the pointer goes;
//! - [`grip`]: Chromium's resizer drawing (`DrawPlatformResizerImage`): two
//!   diagonal strokes, each dark (black at 60 %) with a light one (white at
//!   60 %) a pixel under it, so it shows on any background.

use gpui_kit::{
    App, AppContext as _, Context, CursorStyle, Div, ElementId, InteractiveElement as _,
    IntoElement, ParentElement as _, PathBuilder, Render, Stateful,
    StatefulInteractiveElement as _, Styled, Window, canvas, div, hsla, point, px,
};

/// The least height a drag leaves (Chromium's
/// `kDefaultMinimumHeightForResizing`, the border box).
pub const RESIZE_MIN_PX: f32 = 15.;

/// The resizer's corner: the scrollbar's thickness, 15 px.
pub const RESIZER_PX: f32 = 15.;

/// The height a drag `dy` pixels down (up when negative) gives a box that
/// was `start` high when the drag began.
pub fn resized_height(start: f32, dy: f32) -> f32 {
    (start + dy).max(RESIZE_MIN_PX)
}

/// A page's resizable boxes: the height each was dragged to (none until
/// the first drag: the box's own height), and the press that started the
/// drag in flight.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Heights {
    dragged: Vec<Option<f32>>,
    /// The box, the pointer's y and the box's height at the press.
    press: Option<(usize, f32, f32)>,
}

impl Heights {
    /// Box `ix`'s height: the dragged one, else `default`.
    pub fn height(&self, ix: usize, default: f32) -> f32 {
        self.dragged.get(ix).copied().flatten().unwrap_or(default)
    }

    /// A press on box `ix`'s resizer at `y`, the box `default` high unless
    /// dragged before.
    pub fn press(&mut self, ix: usize, y: f32, default: f32) {
        self.press = Some((ix, y, self.height(ix, default)));
    }

    /// The pointer at `y` during the drag: the pressed box's new height.
    /// False when nothing is pressed or the height stays the same.
    pub fn drag(&mut self, y: f32) -> bool {
        let Some((ix, y0, h0)) = self.press else {
            return false;
        };
        let next = resized_height(h0, y - y0);
        if self.dragged.len() <= ix {
            self.dragged.resize(ix + 1, None);
        }
        let changed = self.dragged[ix] != Some(next);
        self.dragged[ix] = Some(next);
        changed
    }

    /// The press is over (the button came up).
    pub fn release(&mut self) {
        self.press = None;
    }
}

/// A resize drag in flight (the page's [`Heights`] knows which box).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResizeY;

/// What GPUI draws under the pointer during a [`ResizeY`] drag: nothing.
pub struct NoDragPreview;

impl Render for NoDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// The two strokes of Chromium's resizer in a `size` square at the origin,
/// as `(from, to)` pairs: the dark ones, then the light ones a pixel under.
pub fn grip_strokes(size: f32) -> [((f32, f32), (f32, f32)); 4] {
    let s = size.floor();
    let half = (s / 2.).floor();
    let three_q = (s * 3. / 4.).floor();
    // `edge_offset`: one device-independent pixel.
    let e = 1.;
    let p0 = (s - e, half);
    let p1 = (half, s - e);
    let p2 = (s - e, three_q);
    let p3 = (three_q, s - e);
    [
        (p0, p1),
        (p2, p3),
        ((p0.0, p0.1 + e), (p1.0 + e, p1.1)),
        ((p2.0, p2.1 + e), (p3.0 + e, p3.1)),
    ]
}

/// Chromium's resizer drawing, filling its box.
pub fn grip() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |bounds, _, window, _| {
            let strokes = grip_strokes(f32::from(bounds.size.width));
            let dark = hsla(0., 0., 0., 0.6);
            let light = hsla(0., 0., 1., 0.6);
            for (i, (from, to)) in strokes.iter().enumerate() {
                let mut b = PathBuilder::stroke(px(1.));
                b.move_to(bounds.origin + point(px(from.0), px(from.1)));
                b.line_to(bounds.origin + point(px(to.0), px(to.1)));
                if let Ok(path) = b.build() {
                    window.paint_path(path, if i < 2 { dark } else { light });
                }
            }
        },
    )
    .size_full()
}

/// A box's resizer, found by tests as `selector` (also its element id):
/// put it in the box (which must be `relative`), over whatever the box
/// holds, and record the press ([`Heights::press`]) in its mouse-down.
pub fn resizer(selector: impl Into<String>) -> Stateful<Div> {
    let selector: String = selector.into();
    let sel = selector.clone();
    div()
        .id(ElementId::Name(selector.into()))
        .debug_selector(move || sel.clone())
        .absolute()
        .right_0()
        .bottom_0()
        .size(px(RESIZER_PX))
        .cursor(CursorStyle::ResizeUpDown)
        .occlude()
        .child(grip())
        .on_drag(ResizeY, |_, _, _, cx: &mut App| cx.new(|_| NoDragPreview))
}
