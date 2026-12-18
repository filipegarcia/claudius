//! A compact text field (U16d1): Tailwind's `border px-2 py-1 text-xs` box
//! around a gpui-kit `Input` or `Textarea`, as the AdminPanel's fields are
//! (AdminPanel.tsx:388, :450, :477, :488, :494, :546, :677, :684, :764).
//! The browser's box is a 1 px border, 4 px above and below a 16 px line
//! (`text-xs`: 12 px on `line-height: 1rem`) and 8 px either side: 26 px
//! tall for one line, `rows * 16 + 10` for a `<textarea rows>`.
//!
//! gpui-kit's fields are taller by default (a 32 px box, 20 px lines, 8 px
//! and 10 px of padding of their own). Two traps:
//! - `Input::h` is the *multi-line* height and does nothing to a one-line
//!   field: the box's height is `Styled::h`;
//! - a `Textarea`'s editor pads its text by its `Size` (`xsmall`: 0 above
//!   and below, 4 px either side), which no style overrides.
//!
//! So both fields are made `xsmall` (4 px either side, none above or
//! below), with a 16 px line and 12 px text, and [`frame`] adds the
//! border, 4 px above and below and the other 4 px either side. Only
//! geometry is set here: the frame's colours, rounding and font are the
//! caller's.
//!
//! Self-contained (gpui-kit only), so another page's crate can copy it.

use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, Textarea};
use gpui_kit::{Div, Styled, px};

/// `text-xs`'s size.
pub(crate) const TEXT: f32 = 12.;
/// `text-xs`'s line (`line-height: 1rem`).
pub(crate) const LINE: f32 = 16.;
/// `py-1`.
const PAD_Y: f32 = 4.;
/// `px-2`, less the 4 px an `xsmall` field pads its text by.
const PAD_X: f32 = 8. - 4.;

/// The box around a field: a 1 px border, `py-1`, and the rest of `px-2`.
pub(crate) fn frame(d: Div) -> Div {
    d.border_1().px(px(PAD_X)).py(px(PAD_Y))
}

/// A one-line field: 12 px text on its 16 px line, no box of its own.
pub(crate) fn line(input: Input) -> Input {
    let input = input
        .appearance(false)
        .xsmall()
        .text_size(px(TEXT))
        .line_height(px(LINE));
    // Not `Input::h`: see the module docs.
    Styled::h(input, px(LINE))
}

/// A `rows`-line field (`<textarea rows>`): 12 px text on 16 px lines, no
/// box of its own.
pub(crate) fn area(textarea: Textarea, rows: u8) -> Textarea {
    textarea
        .appearance(false)
        .xsmall()
        .text_size(px(TEXT))
        .line_height(px(LINE))
        .h(px(LINE * f32::from(rows)))
}
