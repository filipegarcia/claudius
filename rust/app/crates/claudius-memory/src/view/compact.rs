//! A compact text field (U13f4): Tailwind's `rounded-md border px-2 py-1.5
//! text-xs` box around a gpui-kit `Input` or `Textarea`, as the Memory
//! page's form fields are (page.tsx:495, :505, :518, :661, :670, :699,
//! :918, :1007), and the search's `py-1 pl-8 pr-7 text-xs`
//! (page.tsx:53). The browser's box is a 1 px border around its padding
//! and a 16 px line (`text-xs`: 12 px on `line-height: 1rem`): 30 px tall
//! for a form field, 26 px for the search. The type `<select>`s (:481,
//! :686) have the same classes but are 32 px: Chromium draws a select's
//! line `normal` and adds 1 px above and below it (U13f5, `type_look` in
//! `view.rs`). The textareas are `font-mono
//! text-[11px] leading-5` (page.tsx:530, :708, :935, :1016): 11 px text
//! on 20 px lines, `rows * 20 + 14` px for a `<textarea rows>` (Chromium:
//! 114 px for `rows={5}`, 134 px for `rows={6}`).
//!
//! A copy of claudius-community's `view/compact.rs` (U16d1), with the
//! padding, the text size and the line as parameters. gpui-kit's fields
//! are taller by default (a 32 px box, 20 px lines, 8 px and 10 px of
//! padding of their own). Two traps:
//! - `Input::h` is the *multi-line* height and does nothing to a one-line
//!   field: the box's height is `Styled::h`;
//! - a field's editor pads its text by its `Size` (`xsmall`: 0 above and
//!   below, 4 px either side), which no style overrides.
//!
//! So every field is made `xsmall` (4 px either side, none above or
//! below), and [`frame`] adds the border, the padding above and below,
//! and the rest of the padding either side. Only geometry is set here:
//! the frame's colours, rounding and font are the caller's.
//!
//! Self-contained (gpui-kit only), so another page's crate can copy it.

use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, Textarea};
use gpui_kit::{Div, Styled, px};

/// `text-xs`'s size.
pub(crate) const TEXT: f32 = 12.;
/// `text-xs`'s line (`line-height: 1rem`).
pub(crate) const LINE: f32 = 16.;
/// What an `xsmall` field pads its text by, either side.
pub(crate) const KIT_PAD_X: f32 = 4.;

/// A field box's padding, Tailwind's (gpui-kit's share comes off in
/// [`frame`]).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pad {
    pub(crate) left: f32,
    pub(crate) right: f32,
    pub(crate) y: f32,
}

impl Pad {
    /// `px-2 py-1.5`: the form fields.
    pub(crate) const FORM: Pad = Pad {
        left: 8.,
        right: 8.,
        y: 6.,
    };
    /// `py-1 pl-8 pr-7`: the search.
    pub(crate) const SEARCH: Pad = Pad {
        left: 32.,
        right: 28.,
        y: 4.,
    };

    /// The box's height around one `text-xs` line: the border, the
    /// padding and the line.
    pub(crate) const fn height(self) -> f32 {
        1. + self.y + LINE + self.y + 1.
    }
}

/// The box around a field: a 1 px border, `pad`'s above and below, and
/// the rest of `pad`'s either side.
pub(crate) fn frame(d: Div, pad: Pad) -> Div {
    d.border_1()
        .pl(px(pad.left - KIT_PAD_X))
        .pr(px(pad.right - KIT_PAD_X))
        .py(px(pad.y))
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

/// A textarea: `size` px text on `line` px lines, no box of its own;
/// `rows` lines tall (`<textarea rows>`), or as tall as its box.
pub(crate) fn area(textarea: Textarea, size: f32, line: f32, rows: Option<u8>) -> Textarea {
    let textarea = textarea
        .appearance(false)
        .xsmall()
        .text_size(px(size))
        .line_height(px(line));
    match rows {
        Some(rows) => textarea.h(px(line * f32::from(rows))),
        None => textarea.h_full(),
    }
}
