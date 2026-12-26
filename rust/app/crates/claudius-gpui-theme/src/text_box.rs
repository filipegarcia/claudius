//! A TS text box (`<input>`) for gpui-component's single-line `Input`
//! (U21p13n).
//!
//! gpui-component's `Input::h` sets the height of a multi-line input only
//! (gpui-component 0.10, `input/input.rs:314`) and hides `Styled::h`, so
//! `Input::new(..).h(px(N))` on a single-line box did nothing: the box kept
//! its size's 32 px (`input_h`), 10 px and 8 px of padding and a 20 px line
//! (`1.25rem`). A [`TextBox`] is a TS box's face, size, line and padding,
//! and draws an `Input` two ways:
//!
//! - [`TextBox::bare`]: the `Input` alone, one line tall, with no frame and
//!   no padding of its own, for a box the page draws around it (the TS's
//!   `<div>` or `<label>` holding a bare `<input>`, or an `<input>`'s border
//!   and padding drawn by a `div` frame);
//! - [`TextBox::framed`]: the `Input` drawn as the TS's `<input>`, with a
//!   1 px border, the radius, the padding, the line and the face.
//!
//! A box is its border, its padding and its line. `text-xs` and `text-sm`
//! set a 16 px and a 20 px line (Tailwind v4's unitless `calc(1 / 0.75)`
//! and `calc(1.25 / 0.875)`); `text-[11px]` sets only the size and inherits
//! the page's 1.5 (preflight's `html { line-height: 1.5 }`). Headless
//! Chromium over the TS's markup gives each page's box
//! (`rust/scripts/text-inputs-chromium.test.mjs`). GPUI lays a line out at
//! a whole pixel (`TextStyle::line_height_in_pixels`): a 16.5 px line is 17,
//! centred in the box's 16.5.
//!
//! A `<select>` with a box's classes draws its text on Geist's `normal`
//! line whatever `line-height` says, a pixel above and below it, and 4 px
//! further in ([`TextBox::select_line`], [`SELECT_INNER_Y`],
//! [`SELECT_INNER_X`], [`TextBox::select_height`]), for the pages'
//! `claudius_select::Look`s: at `text-xs` 2 px taller than the box.
//!
//! A disabled box (`disabled:opacity-*`) dims as a whole
//! ([`TextBox::framed_or_disabled`]).
//!
//! The Settings page's boxes (claudius-app's `settings::text_box`, U21p13l)
//! are drawn through this model too (U21p13n2).

use gpui_kit::component::input::Input;
use gpui_kit::{Hsla, Styled, px};

use crate::fonts;

/// A TS text box's look.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextBox {
    /// `font-mono` (Geist Mono), else the UI face (Geist).
    pub mono: bool,
    /// The font size, px.
    pub size: f32,
    /// The line height, px.
    pub line: f32,
    /// `px-*`, px.
    pub pad_x: f32,
    /// `py-*`, px.
    pub pad_y: f32,
    /// The corners, px: `rounded-md` (6), `rounded` / `rounded-sm` (4).
    pub radius: f32,
}

impl TextBox {
    /// `text-xs`: 12 px on a 16 px line, unpadded, `rounded-md`.
    pub const XS: TextBox = TextBox {
        mono: false,
        size: 12.,
        line: 16.,
        pad_x: 0.,
        pad_y: 0.,
        radius: 6.,
    };
    /// `text-sm`: 14 px on a 20 px line.
    pub const SM: TextBox = TextBox {
        size: 14.,
        line: 20.,
        ..TextBox::XS
    };
    /// `text-[11px]`: 11 px on the page's 1.5 line, 16.5 px.
    pub const PX11: TextBox = TextBox {
        size: 11.,
        line: 16.5,
        ..TextBox::XS
    };
    /// `text-[10px]`: 10 px on the page's 1.5 line, 15 px.
    pub const PX10: TextBox = TextBox {
        size: 10.,
        line: 15.,
        ..TextBox::XS
    };

    /// The same box in `font-mono`.
    pub const fn mono(self) -> TextBox {
        TextBox { mono: true, ..self }
    }

    /// The same box with `px-*` / `py-*` padding, px.
    pub const fn pad(self, x: f32, y: f32) -> TextBox {
        TextBox {
            pad_x: x,
            pad_y: y,
            ..self
        }
    }

    /// The same box with other corners, px.
    pub const fn radius(self, radius: f32) -> TextBox {
        TextBox { radius, ..self }
    }

    /// The border box's height: a 1 px border, the padding and the line.
    pub const fn height(self) -> f32 {
        2. * BORDER + 2. * self.pad_y + self.line
    }

    /// The line of a `<select>` with this box's classes: Chromium draws a
    /// menu list's text on the face's `normal` line whatever `line-height`
    /// says, its ascent and its descent each rounded to a pixel. Geist and
    /// Geist Mono are 1005 / 295 units in 1000 with no gap: 16 px at 12 px
    /// (as `text-xs`'s line), 14 at 11, 13 at 10, 18 at 14.
    pub const fn select_line(self) -> f32 {
        round(self.size * GEIST_ASCENT) + round(self.size * GEIST_DESCENT)
    }

    /// The height of a `<select>` with this box's classes: its border, its
    /// padding, its [`line`](Self::select_line) and [`SELECT_INNER_Y`] above
    /// and below the line.
    pub const fn select_height(self) -> f32 {
        2. * BORDER + 2. * self.pad_y + self.select_line() + 2. * SELECT_INNER_Y
    }

    /// `input` alone, for a box the page draws: no frame (its appearance
    /// off), no padding, one line tall, in this box's face, size and line.
    pub fn bare(self, input: Input) -> Input {
        // `Styled::h`: `Input::h` is the multi-line height.
        let input = Styled::h(input.appearance(false), px(self.line))
            .p_0()
            .text_size(px(self.size))
            .line_height(px(self.line));
        self.face(input)
    }

    /// `input` drawn as the TS's `<input>`: this box's height, padding,
    /// corners, face, size and line, its 1 px border in `border` and its
    /// fill `bg`.
    pub fn framed(self, input: Input, border: Hsla, bg: Hsla) -> Input {
        let input = Styled::h(input, px(self.height()))
            .px(px(self.pad_x))
            .py(px(self.pad_y))
            .text_size(px(self.size))
            .line_height(px(self.line))
            .rounded(px(self.radius))
            .border_color(border)
            .bg(bg);
        self.face(input)
    }

    /// [`Self::framed`] as `disabled={disabled}` with `disabled:opacity-*`
    /// (`opacity`, T07b2d6h), its text `fg`. Disabled, the `Input` takes its
    /// own flag: no typing, no paste, no Enter, no mouse press (it sets the
    /// state's flag from it on every draw, so `InputState::set_disabled`
    /// alone doesn't hold), leaves the Tab order (T07b2d6f) and marks its
    /// editor's AccessKit node disabled (U21d1b). The box dims as a whole:
    /// its fill and border at `opacity`, and its text, which the `Input`
    /// already draws at half its alpha, made up to `opacity`. (GPUI has no
    /// group opacity: each part is drawn at `opacity` over what is under it,
    /// as a dimmed `div().opacity(..)` button's are. The placeholder,
    /// [`crate::PLACEHOLDER`]'s half of the text colour, dims with the text,
    /// to `opacity` of preflight's, as Chromium's (U43a2); a prefix the
    /// `Input` draws is halved by gpui-component, so a page draws its icon
    /// outside the box.)
    pub fn framed_or_disabled(
        self,
        input: Input,
        border: Hsla,
        bg: Hsla,
        fg: Hsla,
        disabled: bool,
        opacity: f32,
    ) -> Input {
        let input = self.framed(input, border, bg).disabled(disabled);
        if !disabled {
            return input;
        }
        input
            .bg(bg.opacity(opacity))
            .border_color(border.opacity(opacity))
            .text_color(fg.opacity(opacity / DISABLED_TEXT))
    }

    fn face(self, input: Input) -> Input {
        input.font_family(if self.mono { fonts::MONO } else { fonts::SANS })
    }
}

/// `v` to the nearest pixel (halves up; `v` is positive).
const fn round(v: f32) -> f32 {
    (v + 0.5) as i32 as f32
}

/// Geist's (and Geist Mono's) ascent and descent per pixel of font size
/// (`hhea`: 1005 and -295 in 1000 units, no line gap).
const GEIST_ASCENT: f32 = 1.005;
const GEIST_DESCENT: f32 = 0.295;

/// How much of its text colour's alpha gpui-base's input keeps while
/// disabled (`base/element.rs`: `color.opacity(0.5)`).
const DISABLED_TEXT: f32 = 0.5;

/// `border`: 1 px.
const BORDER: f32 = 1.;

/// What Chromium adds inside a `<select>`'s padding above and below its
/// line (U13f5): `px-2 py-1.5 text-xs` is 32 px against an `<input>`'s 30,
/// the text a pixel lower. Its line is `normal` whatever `line-height`
/// says ([`TextBox::select_line`]: 16 px for Geist at 12 px,
/// `claudius_select::Spec::line_height`).
pub const SELECT_INNER_Y: f32 = 1.;

/// What Chromium adds before a `<select>`'s text inside its padding
/// (U37c4): at `px-2` the text starts 13 px in against an `<input>`'s 9
/// (`claudius_select::Spec::text_inset`).
pub const SELECT_INNER_X: f32 = 4.;

#[cfg(test)]
mod tests {
    use super::*;

    /// The heights headless Chromium gives the TS's boxes
    /// (`rust/scripts/text-inputs-chromium.test.mjs`).
    #[test]
    fn each_box_is_as_tall_as_chromium_draws_the_ts_s() {
        // `py-1 pl-8 pr-7 text-xs` (the pages' searches), `px-2 py-1
        // font-mono text-xs`.
        assert_eq!(TextBox::XS.pad(8., 4.).height(), 26.);
        // `px-2 py-1.5 font-mono text-xs` (the forms' fields).
        assert_eq!(TextBox::XS.mono().pad(8., 6.).height(), 30.);
        // `px-2 py-1.5 text-sm`, `px-3 py-1.5 text-sm`.
        assert_eq!(TextBox::SM.pad(8., 6.).height(), 34.);
        // `px-2 py-1 font-mono text-sm` (the cost limits).
        assert_eq!(TextBox::SM.mono().pad(8., 4.).height(), 30.);
        // `px-2 py-0.5 text-xs` (a session's rename, find in file).
        assert_eq!(TextBox::XS.pad(8., 2.).height(), 22.);
        // `rounded px-2 py-1 text-[11px]` (the to-do rows).
        let todo = TextBox::PX11.pad(8., 4.).radius(4.);
        assert_eq!((todo.height(), todo.radius), (26.5, 4.));
        assert_eq!((TextBox::XS.mono().mono, TextBox::SM.mono), (true, false));
    }

    /// A form's `<select>` beside its fields, as Chromium draws the TS's
    /// (the MCP scope, the schedule's effort; the Usage kind).
    #[test]
    fn a_select_is_two_pixels_taller_than_its_field() {
        assert_eq!(TextBox::XS.pad(8., 6.).select_height(), 32.);
        assert_eq!(TextBox::XS.pad(8., 4.).select_height(), 28.);
        // `px-1.5 py-1 text-xs` (the plugins' marketplace kind).
        assert_eq!(TextBox::XS.pad(6., 4.).select_height(), 28.);
    }

    /// A select's line is Geist's `normal` whatever the box's line, as
    /// Chromium draws one at each size (`text-inputs-chromium.test.mjs`):
    /// `px-1.5 py-1 text-[11px]` (a plugin's enum option) is 26 px on a
    /// 14 px line, not its `<input>` twin's 26.5 plus 2.
    #[test]
    fn a_select_s_line_is_the_face_s_normal_line() {
        let lines = [9., 10., 11., 12., 13., 14., 16.].map(|size| {
            TextBox {
                size,
                ..TextBox::XS
            }
            .select_line()
        });
        assert_eq!(lines, [12., 13., 14., 16., 17., 18., 21.]);
        assert_eq!(TextBox::PX11.pad(6., 4.).select_height(), 26.);
        assert_eq!(TextBox::SM.pad(8., 6.).select_height(), 34.);
        assert_eq!(TextBox::PX10.mono().pad(6., 4.).height(), 25.);
    }
}
