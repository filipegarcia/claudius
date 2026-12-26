//! The Settings page's text boxes (U21p13l). The TS's `<input>`s are
//! `rounded-md border border-[var(--border)] bg-[var(--panel-2)]` boxes with
//! their own padding, size and face; gpui-component's default `Input` is a
//! 32 px box in the UI face with its own padding and line. A [`TextBox`]
//! draws an `Input` as the TS's box: a 1 px border, the 6 px radius, the
//! padding, the size and the line, and the face.
//!
//! A box's height is its border, its padding and its line. `text-xs` sets a
//! 16 px line (Tailwind v4's unitless `calc(1 / 0.75)`); `text-[11px]` and
//! `text-[10px]` set only the size and inherit the page's 1.5 (preflight's
//! `html { line-height: 1.5 }`: no ancestor of these boxes sets another).
//! Headless Chromium over the TS's markup and the compiled globals.css
//! (`rust/scripts/settings-inputs-chromium.test.mjs`) gives each height
//! below.

use claudius_gpui_theme::fonts;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::{Entity, Hsla, Styled, px};

use crate::ui::Colors;

/// One of the TS's text-box looks.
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
    /// `bg-[var(--panel)]` (the Environment rows' values) rather than
    /// `bg-[var(--panel-2)]`.
    pub on_panel: bool,
}

impl TextBox {
    /// `px-2 py-1.5 font-mono text-xs`: 30 px. Model & UI, Memory and
    /// Worktree's fields (page.tsx:617-785), "Other"'s number and text rows
    /// (:1702, :1717) and the catalog's text and number fields (:1866).
    pub const MONO_XS: TextBox = TextBox {
        mono: true,
        size: 12.,
        line: 16.,
        pad_x: 8.,
        pad_y: 6.,
        on_panel: false,
    };
    /// `px-2 py-1 font-mono text-[11px]`: 26.5 px. The Environment boxes
    /// (page.tsx:1024-1051), "Other"'s add row (:1805), the model picker's
    /// ids (:2098), the pricing rates' models (:2282) and the auto-compact
    /// field (:2417, :2510-2517, :2593).
    pub const MONO_11: TextBox = TextBox {
        mono: true,
        size: 11.,
        line: 16.5,
        pad_x: 8.,
        pad_y: 4.,
        on_panel: false,
    };
    /// `px-2 py-1 text-[11px]`: 26.5 px. The model picker's labels
    /// (page.tsx:2105).
    pub const SANS_11: TextBox = TextBox {
        mono: false,
        ..TextBox::MONO_11
    };
    /// `px-1.5 py-1 font-mono text-[10px]`: 25 px. The pricing multiplier
    /// and the rates' prices (page.tsx:2192, :2245).
    pub const MONO_10: TextBox = TextBox {
        mono: true,
        size: 10.,
        line: 15.,
        pad_x: 6.,
        pad_y: 4.,
        on_panel: false,
    };
    /// `px-2 py-1 font-mono text-xs`: 26 px. The custom thresholds
    /// (RateLimitWarningSection.tsx:94, ContextWarningSection.tsx:88).
    pub const MONO_XS_TIGHT: TextBox = TextBox {
        mono: true,
        size: 12.,
        line: 16.,
        pad_x: 8.,
        pad_y: 4.,
        on_panel: false,
    };
    /// `px-2 py-1 text-xs`: 26 px. The import's rename box
    /// (ImportHealDialog.tsx:282), and the header's search box with its own
    /// `pl-8 pr-7` (page.tsx:301, U21p13o).
    pub const SANS_XS_TIGHT: TextBox = TextBox {
        mono: false,
        ..TextBox::MONO_XS_TIGHT
    };

    /// The same box on `bg-[var(--panel)]`.
    pub const fn panel(self) -> TextBox {
        TextBox {
            on_panel: true,
            ..self
        }
    }

    /// The border box's height: border, padding and line.
    pub fn height(self) -> f32 {
        2. * BORDER + 2. * self.pad_y + self.line
    }

    /// `state`'s `Input` as this box. Its line is GPUI's, rounded to a whole
    /// pixel (`TextStyle::line_height_in_pixels`): 16.5 px draws as 17,
    /// centred in the box's 16.5, so the text sits a quarter pixel higher
    /// than Chromium's.
    pub fn input(self, state: &Entity<InputState>, c: &Colors) -> Input {
        // `Input::h` is the multi-line height: a single-line box takes its
        // height from the style, as the size's `input_h` does.
        let input = Styled::h(Input::new(state), px(self.height()))
            .px(px(self.pad_x))
            .py(px(self.pad_y))
            .text_size(px(self.size))
            .line_height(px(self.line))
            .rounded(px(RADIUS))
            .border_color(c.border)
            .bg(self.surface(c));
        if self.mono {
            input.font_family(fonts::MONO)
        } else {
            input
        }
    }

    /// [`Self::input`] as `disabled={disabled}` with `disabled:opacity-*`
    /// (`opacity`, T07b2d6h). Disabled, the `Input` takes its own flag: no
    /// typing, no paste, no Enter, no mouse press (it sets the state's flag
    /// from it on every draw, so `InputState::set_disabled` alone doesn't
    /// hold). It stays a Tab stop (T07b2d6f), and its editor's AccessKit
    /// node isn't marked disabled. The box dims as a whole: its surface
    /// and border at `opacity`, and its text, which the `Input` already
    /// draws at half its alpha, made up to `opacity`. (GPUI has no group
    /// opacity: each part is drawn at `opacity` over what is under it, as a
    /// dimmed `div().opacity(..)` button's are. The placeholder stays the
    /// `Input`'s muted colour at half, U43a2.)
    pub fn input_or_disabled(
        self,
        state: &Entity<InputState>,
        c: &Colors,
        disabled: bool,
        opacity: f32,
    ) -> Input {
        let input = self.input(state, c).disabled(disabled);
        if !disabled {
            return input;
        }
        input
            .bg(self.surface(c).opacity(opacity))
            .border_color(c.border.opacity(opacity))
            .text_color(c.foreground.opacity(opacity / DISABLED_TEXT))
    }

    /// `bg-[var(--panel)]` or `bg-[var(--panel-2)]`.
    fn surface(self, c: &Colors) -> Hsla {
        if self.on_panel { c.panel } else { c.panel_2 }
    }
}

/// How much of its text colour's alpha gpui-base's input keeps while
/// disabled (`base/element.rs`: `color.opacity(0.5)`).
const DISABLED_TEXT: f32 = 0.5;

/// `border`: 1 px.
const BORDER: f32 = 1.;
/// `rounded-md`: 6 px.
const RADIUS: f32 = 6.;

#[cfg(test)]
mod tests {
    use super::*;

    /// The heights headless Chromium gives the TS's boxes
    /// (`rust/scripts/settings-inputs-chromium.test.mjs`).
    #[test]
    fn each_box_is_as_tall_as_chromium_draws_the_ts_s() {
        assert_eq!(TextBox::MONO_XS.height(), 30.);
        assert_eq!(TextBox::MONO_11.height(), 26.5);
        assert_eq!(TextBox::SANS_11.height(), 26.5);
        assert_eq!(TextBox::MONO_10.height(), 25.);
        assert_eq!(TextBox::MONO_XS_TIGHT.height(), 26.);
        assert_eq!(TextBox::SANS_XS_TIGHT.height(), 26.);
        const { assert!(!TextBox::SANS_11.mono && !TextBox::SANS_XS_TIGHT.mono) };
        assert!(TextBox::MONO_11.panel().on_panel);
    }
}
