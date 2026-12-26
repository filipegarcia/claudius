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
//!
//! The box model is the app's shared one (U21p13n2): each look is a
//! [`claudius_gpui_theme::text_box::TextBox`] preset with this page's
//! padding, and [`TextBox::input`] / [`TextBox::input_or_disabled`] draw it
//! through that type's `framed` / `framed_or_disabled`. What is the page's
//! own is the presets and the fill (`--panel` or `--panel-2`).

use claudius_gpui_theme::text_box::TextBox as Shared;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::{Entity, Hsla};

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
    pub const MONO_XS: TextBox = TextBox::of(Shared::XS.mono().pad(8., 6.));
    /// `px-2 py-1 font-mono text-[11px]`: 26.5 px. The Environment boxes
    /// (page.tsx:1024-1051), "Other"'s add row (:1805), the model picker's
    /// ids (:2098), the pricing rates' models (:2282) and the auto-compact
    /// field (:2417, :2510-2517, :2593).
    pub const MONO_11: TextBox = TextBox::of(Shared::PX11.mono().pad(8., 4.));
    /// `px-2 py-1 text-[11px]`: 26.5 px. The model picker's labels
    /// (page.tsx:2105).
    pub const SANS_11: TextBox = TextBox::of(Shared::PX11.pad(8., 4.));
    /// `px-1.5 py-1 font-mono text-[10px]`: 25 px. The pricing multiplier
    /// and the rates' prices (page.tsx:2192, :2245).
    pub const MONO_10: TextBox = TextBox::of(Shared::PX10.mono().pad(6., 4.));
    /// `px-2 py-1 font-mono text-xs`: 26 px. The custom thresholds
    /// (RateLimitWarningSection.tsx:94, ContextWarningSection.tsx:88).
    pub const MONO_XS_TIGHT: TextBox = TextBox::of(Shared::XS.mono().pad(8., 4.));
    /// `px-2 py-1 text-xs`: 26 px. The import's rename box
    /// (ImportHealDialog.tsx:282), and the header's search box with its own
    /// `pl-8 pr-7` (page.tsx:301, U21p13o).
    pub const SANS_XS_TIGHT: TextBox = TextBox::of(Shared::XS.pad(8., 4.));

    /// The page's look of a shared box, on `bg-[var(--panel-2)]`.
    const fn of(b: Shared) -> TextBox {
        TextBox {
            mono: b.mono,
            size: b.size,
            line: b.line,
            pad_x: b.pad_x,
            pad_y: b.pad_y,
            on_panel: false,
        }
    }

    /// The shared box this look is: its face, size, line and padding, and
    /// `rounded-md`.
    pub const fn shared(self) -> Shared {
        Shared {
            mono: self.mono,
            size: self.size,
            line: self.line,
            pad_x: self.pad_x,
            pad_y: self.pad_y,
            radius: RADIUS,
        }
    }

    /// The same box on `bg-[var(--panel)]`.
    pub const fn panel(self) -> TextBox {
        TextBox {
            on_panel: true,
            ..self
        }
    }

    /// The border box's height: border, padding and line.
    pub fn height(self) -> f32 {
        self.shared().height()
    }

    /// `state`'s `Input` as this box ([`Shared::framed`]). Its line is
    /// GPUI's, rounded to a whole pixel (`TextStyle::line_height_in_pixels`):
    /// 16.5 px draws as 17, centred in the box's 16.5, so the text sits a
    /// quarter pixel higher than Chromium's.
    pub fn input(self, state: &Entity<InputState>, c: &Colors) -> Input {
        self.shared()
            .framed(Input::new(state), c.border, self.surface(c))
    }

    /// [`Self::input`] as `disabled={disabled}` with `disabled:opacity-*`
    /// (`opacity`, T07b2d6h), [`Shared::framed_or_disabled`]: no typing,
    /// paste, Enter or press; still a Tab stop (T07b2d6f); the fill, the
    /// border and the text at `opacity`.
    pub fn input_or_disabled(
        self,
        state: &Entity<InputState>,
        c: &Colors,
        disabled: bool,
        opacity: f32,
    ) -> Input {
        self.shared().framed_or_disabled(
            Input::new(state),
            c.border,
            self.surface(c),
            c.foreground,
            disabled,
            opacity,
        )
    }

    /// `bg-[var(--panel)]` or `bg-[var(--panel-2)]`.
    fn surface(self, c: &Colors) -> Hsla {
        if self.on_panel { c.panel } else { c.panel_2 }
    }
}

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

    /// U21p13n2: each look is the app's shared box (the same model the
    /// other pages' boxes are drawn through), with this page's padding and
    /// `rounded-md`; its fill stays the page's.
    #[test]
    fn each_look_is_a_shared_box() {
        let looks = [
            (TextBox::MONO_XS, Shared::XS.mono().pad(8., 6.)),
            (TextBox::MONO_11, Shared::PX11.mono().pad(8., 4.)),
            (TextBox::SANS_11, Shared::PX11.pad(8., 4.)),
            (TextBox::MONO_10, Shared::PX10.mono().pad(6., 4.)),
            (TextBox::MONO_XS_TIGHT, Shared::XS.mono().pad(8., 4.)),
            (TextBox::SANS_XS_TIGHT, Shared::XS.pad(8., 4.)),
        ];
        for (look, shared) in looks {
            assert_eq!(look.shared(), shared.radius(6.), "{look:?}");
            assert_eq!(look.panel().shared(), look.shared(), "{look:?}");
            assert_eq!(look.height(), shared.height(), "{look:?}");
        }
    }
}
