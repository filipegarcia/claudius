//! CSS `letter-spacing` (U14c2, U13g3, T07b2d2): Tailwind's
//! `tracking-tight` (`--tracking-tight: -0.025em`), `tracking-wide`
//! (`0.025em`) and `tracking-wider` (`0.05em`).
//!
//! GPUI's text style has no letter-spacing, so [`Tracked`] shapes the line
//! as GPUI's own text does (the inherited font, size, weight and color) and
//! paints each glyph itself, moved right by the spacing once for every
//! character before it. Like Chromium, the spacing also follows the last
//! character, so the box is `shaped width + n × spacing` wide (rounded up,
//! as GPUI's text box is). Kerning stays; a character is a `char` (the
//! labels are ASCII, where that is CSS's typographic character unit).
//! The line doesn't wrap or truncate: it is for short labels.
//!
//! [`tracked_text`] is the same text in lines that wrap, as Chromium sets
//! a `letter-spacing` paragraph (T07b2d2; measured in headless Chromium by
//! `rust/scripts/tracking-chromium.test.mjs`):
//! - a line breaks where Chromium may ([`crate::clamp::break_opportunities`])
//!   and holds what fits ([`tracked_lines`]): each character's advance plus
//!   the spacing, the last character's included; a space that ends a line
//!   hangs, its spacing with it;
//! - each line is shaped on its own, with the common ligatures off
//!   ([`spaced_features`]: Blink drops `liga` and `clig` when the spacing
//!   isn't 0, so Geist's `ff` and `fi` are two glyphs);
//! - `text-align` places each line by its width, the spacing after its
//!   last character included;
//! - the box is a CSS `fit-content` box: as wide as its widest line
//!   (rounded up) on one line, and as the width it wraps at on more;
//! - white space collapses, as in `white-space: normal`.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{
    App, AvailableSpace, Bounds, Element, ElementId, FontFeatures, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, LineLayout, Pixels, ShapedLine, SharedString, Size,
    Style, TextAlign, WhiteSpace, Window, point, px,
};

use crate::clamp::{collapse_white_space, wrap_line_by};

/// `tracking-tight`: `-0.025em`.
pub const TRACKING_TIGHT: f32 = -0.025;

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
        // A keyboard scroller's name from contents (U22k2d1m10).
        window.record_laid_out_text(&self.text);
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
        bounds: Bounds<Pixels>,
        _: &mut TrackedLayout,
        window: &mut Window,
        _cx: &mut App,
    ) {
        window.place_a11y_text(&self.text, bounds);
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

/// `features` with the common ligatures off (`liga`, `clig`), as Blink
/// shapes text whose letter-spacing isn't 0 (CSS Text 3: no optional
/// ligatures between spaced letters). A setting `features` has for either
/// stays.
pub fn spaced_features(features: &FontFeatures) -> FontFeatures {
    let mut list = features.tag_value_list().to_vec();
    for tag in ["liga", "clig"] {
        if !list.iter().any(|(t, _)| t == tag) {
            list.push((tag.into(), 0));
        }
    }
    FontFeatures(Arc::new(list))
}

/// The lines `text` (white space collapsed) breaks into at `wrap` px wide
/// (`None`: one line), with `spacing` after each character: each line's
/// byte range (keeping the space a break leaves at its end) and its width
/// without that space. `shaped(s)` is the shaped width of `s` set on a
/// line of its own. Chromium's breaks ([`wrap_line_by`]), the advance of
/// a line its shaped width plus the spacing once per character.
pub fn tracked_lines(
    text: &str,
    wrap: Option<f32>,
    spacing: f32,
    shaped: impl Fn(&str) -> f32,
) -> Vec<(Range<usize>, f32)> {
    if text.is_empty() {
        return Vec::new();
    }
    wrap_line_by(text, wrap.unwrap_or(f32::INFINITY), |r| {
        let s = &text[r];
        shaped(s) + spacing * s.chars().count() as f32
    })
}

/// How far right each glyph of `line` (shaped from `text`) moves, in paint
/// order: the spacing once for each character drawn left of it. A glyph's
/// characters are its cluster's (from its byte to the next glyph's), and
/// every glyph of a cluster moves as its first: in left-to-right text
/// that is [`glyph_shift`]; in right-to-left text the characters after it.
pub fn visual_shifts(line: &LineLayout, text: &str, spacing: Pixels) -> Vec<Pixels> {
    let glyphs: Vec<(Pixels, usize)> = line
        .runs
        .iter()
        .flat_map(|run| run.glyphs.iter())
        .map(|g| (g.position.x, g.index))
        .collect();
    let mut starts: Vec<usize> = glyphs.iter().map(|g| g.1).collect();
    starts.sort_unstable();
    starts.dedup();
    let chars = |k: usize| {
        let end = starts.get(k + 1).copied().unwrap_or(text.len());
        text.get(starts[k]..end).map_or(0, |s| s.chars().count())
    };
    let mut order: Vec<usize> = (0..glyphs.len()).collect();
    order.sort_by(|&a, &b| f32::from(glyphs[a].0).total_cmp(&f32::from(glyphs[b].0)));
    let mut before: Vec<Option<usize>> = vec![None; starts.len()];
    let mut seen = 0;
    for i in order {
        let k = starts.partition_point(|&s| s < glyphs[i].1);
        if before[k].is_none() {
            before[k] = Some(seen);
            seen += chars(k);
        }
    }
    glyphs
        .iter()
        .map(|g| {
            let k = starts.partition_point(|&s| s < g.1);
            spacing * before[k].unwrap_or(0) as f32
        })
        .collect()
}

/// `text` with `letter-spacing: {em}em` in lines that wrap, in the
/// inherited text style (see the module docs).
pub fn tracked_text(text: impl Into<SharedString>, em: f32) -> TrackedText {
    TrackedText {
        text: text.into(),
        em,
        drawn: TrackedDrawn::default(),
    }
}

/// The [`tracked_text`] element.
pub struct TrackedText {
    text: SharedString,
    em: f32,
    drawn: TrackedDrawn,
}

impl TrackedText {
    /// What the element laid out last: a handle a view can keep past the
    /// frame.
    pub fn drawn(&self) -> &TrackedDrawn {
        &self.drawn
    }
}

/// What a [`TrackedText`] laid out on its last layout.
#[derive(Clone, Default)]
pub struct TrackedDrawn(Rc<RefCell<Option<TrackedLines>>>);

impl TrackedDrawn {
    /// Each line's text (without the space a break leaves) and its width,
    /// the spacing after its last character included. `None` before the
    /// first layout.
    pub fn lines(&self) -> Option<Vec<(String, f32)>> {
        self.0.borrow().as_ref().map(|l| {
            l.lines
                .iter()
                .map(|line| (line.shaped.text.to_string(), f32::from(line.width)))
                .collect()
        })
    }
}

struct TrackedLine {
    shaped: ShapedLine,
    width: Pixels,
    shifts: Vec<Pixels>,
}

struct TrackedLines {
    lines: Vec<TrackedLine>,
    font_size: Pixels,
    line_height: Pixels,
}

impl Element for TrackedText {
    type RequestLayoutState = ();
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
        _cx: &mut App,
    ) -> (LayoutId, ()) {
        // A keyboard scroller's name from contents (U22k2d1m10).
        window.record_laid_out_text(&self.text);
        let mut style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        // As GPUI's text element sizes its lines.
        let line_height = window.pixel_snap(
            style
                .line_height
                .to_pixels(font_size.into(), window.rem_size()),
        );
        if self.em != 0. {
            style.font_features = spaced_features(&style.font_features);
        }
        let collapsed = collapse_white_space(&self.text);
        let text = if collapsed == self.text.as_ref() {
            self.text.clone()
        } else {
            SharedString::from(collapsed)
        };
        let spacing = letter_spacing(font_size, self.em);
        let drawn = self.drawn.clone();
        let id = window.request_measured_layout(
            Style::default(),
            move |known, available, window, _cx| {
                let width = known.width.or(match available.width {
                    AvailableSpace::Definite(w) => Some(w),
                    _ => None,
                });
                let wrap = width.filter(|_| style.white_space == WhiteSpace::Normal);
                let ts = window.text_system().clone();
                let shape = |s: &str| {
                    ts.shape_line(
                        SharedString::from(s.to_owned()),
                        font_size,
                        &[style.to_run(s.len())],
                        None,
                    )
                };
                let ranges = tracked_lines(&text, wrap.map(f32::from), f32::from(spacing), |s| {
                    f32::from(shape(s).width)
                });
                let mut widest = px(0.);
                let lines: Vec<TrackedLine> = ranges
                    .into_iter()
                    .map(|(r, w)| {
                        let body = text[r].trim_end_matches(' ');
                        let shaped = shape(body);
                        let shifts = visual_shifts(&shaped, body, spacing);
                        widest = widest.max(px(w));
                        TrackedLine {
                            shaped,
                            width: px(w),
                            shifts,
                        }
                    })
                    .collect();
                // `fit-content`: the widest line, or the whole width once
                // the text wraps.
                let mut box_width = widest.ceil();
                if lines.len() > 1
                    && let Some(w) = wrap
                {
                    box_width = box_width.max(w);
                }
                let size = Size {
                    width: box_width,
                    height: line_height * lines.len() as f32,
                };
                drawn.0.replace(Some(TrackedLines {
                    lines,
                    font_size,
                    line_height,
                }));
                size
            },
        );
        (id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        _cx: &mut App,
    ) {
        window.place_a11y_text(&self.text, bounds);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        _cx: &mut App,
    ) {
        let state = self.drawn.0.borrow();
        let Some(l) = state.as_ref() else {
            return;
        };
        let style = window.text_style();
        let mut top = bounds.origin.y;
        for line in &l.lines {
            let free = bounds.size.width - line.width;
            let offset = match style.text_align {
                TextAlign::Left => px(0.),
                TextAlign::Center => free / 2.,
                TextAlign::Right => free,
            };
            let shaped = &line.shaped;
            // GPUI's `paint_line`, as [`Tracked`] paints.
            let padding_top = (l.line_height - shaped.ascent - shaped.descent) / 2.;
            let baseline = top + padding_top + shaped.ascent;
            let mut shifts = line.shifts.iter();
            for run in &shaped.runs {
                for glyph in &run.glyphs {
                    let shift = shifts.next().copied().unwrap_or_default();
                    let x = bounds.origin.x + offset + glyph.position.x + shift;
                    let at = point(x, baseline + glyph.position.y);
                    let _ = if glyph.is_emoji {
                        window.paint_emoji(at, run.font_id, glyph.id, l.font_size)
                    } else {
                        window.paint_glyph(at, run.font_id, glyph.id, l.font_size, style.color)
                    };
                }
            }
            top += l.line_height;
        }
    }
}

impl IntoElement for TrackedText {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}
