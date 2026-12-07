//! CSS `letter-spacing` for one line of text (U14c2, U13g3): Tailwind's
//! `tracking-wide` (`--tracking-wide: 0.025em`) and `tracking-wider`
//! (`0.05em`) on the pages' upper-cased labels.
//!
//! GPUI's text style has no letter-spacing, so [`Tracked`] shapes the line
//! as GPUI's own text does (the inherited font, size, weight and color) and
//! paints each glyph itself, moved right by the spacing once for every
//! character before it. Like Chromium, the spacing also follows the last
//! character, so the box is `shaped width + n × spacing` wide (rounded up,
//! as GPUI's text box is). Kerning stays; a character is a `char` (the
//! labels are ASCII, where that is CSS's typographic character unit).
//! The line doesn't wrap or truncate: it is for short labels.

use gpui_kit::{
    App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement, LayoutId,
    LineLayout, Pixels, ShapedLine, SharedString, Style, Window, point,
};

/// `tracking-wide`: `0.025em`.
pub const TRACKING_WIDE: f32 = 0.025;

/// `tracking-wider`: `0.05em`.
pub const TRACKING_WIDER: f32 = 0.05;

/// The spacing `em` (a fraction of the font size) is at `font_size`.
pub fn letter_spacing(font_size: Pixels, em: f32) -> Pixels {
    font_size * em
}

/// The tracked line's width: its shaped width plus the spacing after each
/// of its `chars` characters.
pub fn tracked_width(shaped: Pixels, chars: usize, spacing: Pixels) -> Pixels {
    shaped + spacing * chars as f32
}

/// How far right the glyph of the character at byte `index` of `text`
/// moves: the spacing once for each character before it.
pub fn glyph_shift(text: &str, index: usize, spacing: Pixels) -> Pixels {
    let before = text
        .char_indices()
        .take_while(|(at, _)| *at < index)
        .count();
    spacing * before as f32
}

/// Where each glyph of `line` (shaped from `text`) paints, from the
/// line's left edge, in paint order: its shaped x plus [`glyph_shift`].
pub fn glyph_xs(line: &LineLayout, text: &str, spacing: Pixels) -> Vec<Pixels> {
    line.runs
        .iter()
        .flat_map(|run| run.glyphs.iter())
        .map(|glyph| glyph.position.x + glyph_shift(text, glyph.index, spacing))
        .collect()
}

/// One line of `text` with `em` letter-spacing ([`tracked`]).
pub struct Tracked {
    text: SharedString,
    em: f32,
}

/// `text` with `letter-spacing: {em}em`, in the inherited text style.
pub fn tracked(text: impl Into<SharedString>, em: f32) -> Tracked {
    Tracked {
        text: text.into(),
        em,
    }
}

/// What [`Tracked`]'s layout hands its paint.
pub struct TrackedLayout {
    line: ShapedLine,
    font_size: Pixels,
    spacing: Pixels,
    line_height: Pixels,
}

impl Element for Tracked {
    type RequestLayoutState = TrackedLayout;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, TrackedLayout) {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        // As GPUI's text element sizes its lines.
        let line_height = window.pixel_snap(
            style
                .line_height
                .to_pixels(font_size.into(), window.rem_size()),
        );
        let run = style.to_run(self.text.len());
        let line = window
            .text_system()
            .shape_line(self.text.clone(), font_size, &[run], None);
        let spacing = letter_spacing(font_size, self.em);
        let width = tracked_width(line.width, self.text.chars().count(), spacing).ceil();
        let mut box_style = Style::default();
        box_style.size.width = width.into();
        box_style.size.height = line_height.into();
        box_style.flex_shrink = 0.;
        let id = window.request_layout(box_style, [], cx);
        (
            id,
            TrackedLayout {
                line,
                font_size,
                spacing,
                line_height,
            },
        )
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _: &mut TrackedLayout,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut TrackedLayout,
        _: &mut (),
        window: &mut Window,
        _cx: &mut App,
    ) {
        let color = window.text_style().color;
        let line = &layout.line;
        // GPUI's `paint_line`: the line box centres the font's ascent and
        // descent, and a glyph's origin is on the baseline.
        let padding_top = (layout.line_height - line.ascent - line.descent) / 2.;
        let baseline = bounds.origin.y + padding_top + line.ascent;
        let mut xs = glyph_xs(line, &self.text, layout.spacing).into_iter();
        for run in &line.runs {
            for glyph in &run.glyphs {
                let x = bounds.origin.x + xs.next().unwrap_or_default();
                let at = point(x, baseline + glyph.position.y);
                let _ = if glyph.is_emoji {
                    window.paint_emoji(at, run.font_id, glyph.id, layout.font_size)
                } else {
                    window.paint_glyph(at, run.font_id, glyph.id, layout.font_size, color)
                };
            }
        }
    }
}

impl IntoElement for Tracked {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}
