//! `pre` / `pre-wrap` text as Chromium lays it out and paints it (U36c2j,
//! U36c2n): [`tab_text`] / [`TabText`].
//!
//! GPUI's `StyledText` draws a line after the text's last `\n` (and,
//! before the vendored gpui-pre's U36c2r and U36c2k, set a tab at
//! CoreText's stop, every 28 px, and wrapped by UAX #14 alone, after a `/`
//! before a letter, say). [`TabText`] is the drop-in that draws what
//! Chromium draws in a `white-space: pre` or `pre-wrap` box, on
//! [`crate::clamp`]'s pieces:
//! - each hard line is shaped whole with its [`HighlightStyle`] runs,
//!   then, in a wrapping box (the parent's `white-space: normal`, GPUI's
//!   counterpart of `pre-wrap`), broken where Blink breaks it
//!   ([`wrap_line_by`] over [`break_opportunities`], U36c2f), trailing
//!   spaces and tabs hanging; a `white-space: nowrap` parent is `pre`:
//!   every line whole, however wide;
//! - a tab goes to the next stop of `tab-size: 8`, counted from its visual
//!   line's start ([`line_advance`] for the wrap, [`set_tabs`]'s
//!   [`DrawnLine`] pieces for the paint, U36c2e), with or without a tab
//!   the text takes the same path (no `StyledText` fast path);
//! - the text's last `\n` makes no line (a blank line before it is one),
//!   in `pre` too (`pre_wrap_text_golden.json`'s
//!   `pre_wrap_a_final_break_makes_no_line`, U36c2i);
//! - a run with no break opportunity that doesn't fit stays whole and
//!   overflows (`overflow-wrap: normal`), and the element reports its
//!   widest line, so an `overflow-x: auto` box scrolls sideways; with
//!   [`TabText::break_words`] (`overflow-wrap: break-word`, Tailwind's
//!   `break-words`) such a run breaks between graphemes instead
//!   ([`wrap_line_breaking_words`]);
//! - a highlight's background is painted under its characters and spaces
//!   but not under its tabs, over the inline text's content area
//!   (`ascent + descent`, centered vertically in `line_height`, U36c2v), as
//!   Chromium paints a `::highlight()` (the find bar's, TranscriptSearch.tsx;
//!   `pre_wrap_text_golden.json`'s `highlights`): [`paint_line`] clips each
//!   piece's backgrounds at its tab, the clip snapped to a device pixel.
//!
//! The element is a leaf: it wraps at the width its parent offers, so a
//! box that should scroll an overflowing line sideways must not stretch it
//! (`items_start` in a column). A later pass that hands the reported width
//! back, as a fixed width or as the width on offer, keeps the layout (it
//! would otherwise wrap again at the overflowing line's width).
//!
//! [`break_opportunities`]: crate::clamp::break_opportunities
//! [`line_advance`]: crate::clamp::line_advance

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::{
    App, AvailableSpace, Bounds, ContentMask, Element, ElementId, GlobalElementId, HighlightStyle,
    InspectorElementId, IntoElement, LayoutId, Pixels, Point, SharedString, Size, Style, TextAlign,
    TextRun, TextStyle, WhiteSpace, Window, point, px, size,
};
use icu_segmenter::GraphemeClusterSegmenter;

use crate::clamp::{DrawnLine, break_opportunities, line_advance, set_tabs, wrap_line_by};
use crate::reveal;

/// Creates a [`TabText`]: `text` in the parent's text style, laid out and
/// painted as Chromium does in a `pre` / `pre-wrap` box.
pub fn tab_text(text: impl Into<SharedString>) -> TabText {
    TabText::new(text)
}

/// A drop-in for GPUI's `StyledText` in `pre` / `pre-wrap` / code boxes
/// (see the module doc).
pub struct TabText {
    text: SharedString,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    /// The bytes to bring into view ([`crate::reveal`]).
    reveal: Option<Range<usize>>,
    break_words: bool,
    no_wrap: bool,
    layout: TabTextLayout,
}

impl TabText {
    /// Creates a new [`TabText`] from `text`.
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            highlights: Vec::new(),
            reveal: None,
            break_words: false,
            no_wrap: false,
            layout: TabTextLayout::default(),
        }
    }

    /// Applies highlight styles over byte ranges of the text, as
    /// `StyledText::with_highlights` does (later ones over earlier ones
    /// where they overlap).
    pub fn with_highlights(
        mut self,
        highlights: impl IntoIterator<Item = (Range<usize>, HighlightStyle)>,
    ) -> Self {
        self.highlights.extend(highlights);
        self
    }

    /// Reports where `range` is laid out while a view waits for it
    /// ([`crate::reveal`]).
    pub fn reveal(mut self, range: Option<Range<usize>>) -> Self {
        self.reveal = range;
        self
    }

    /// The box is `overflow-wrap: break-word` (Tailwind's `break-words`): a
    /// run with no break opportunity that doesn't fit its line breaks
    /// between graphemes ([`wrap_line_breaking_words`]) instead of
    /// overflowing whole.
    pub fn break_words(mut self) -> Self {
        self.break_words = true;
        self
    }

    /// The box is `white-space: pre` (a `<pre>` with no `whitespace-*`
    /// class): every line whole, however wide, its tabs at Chromium's
    /// stops. Equivalent to placing the element in a `whitespace_nowrap`
    /// parent.
    pub fn no_wrap(mut self) -> Self {
        self.no_wrap = true;
        self
    }

    /// Lays out into `layout` instead of a fresh [`TabTextLayout`] (for
    /// callers and tests that pass a handle in before layout).
    pub fn with_layout(mut self, layout: TabTextLayout) -> Self {
        self.layout = layout;
        self
    }

    /// Handle to the layout of the last frame (tests and geometry).
    pub fn layout(&self) -> &TabTextLayout {
        &self.layout
    }
}

/// What a [`TabText`] laid out on its last layout pass.
#[derive(Clone, Default)]
pub struct TabTextLayout(Rc<RefCell<Option<Laid>>>);

struct Laid {
    /// The text, its visual lines' byte ranges (the white space a soft
    /// wrap leaves hanging kept at the end of its line, a hard line's `\n`
    /// in none), and each one as drawn.
    text: SharedString,
    lines: Vec<Range<usize>>,
    drawn: Vec<DrawnLine>,
    line_height: Pixels,
    /// The width it wrapped at (`None`: each line whole).
    wrap_width: Option<Pixels>,
    size: Size<Pixels>,
    origin: Option<Point<Pixels>>,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
}

impl TabTextLayout {
    /// The visual lines' text joined by `'\n'`. `None` before the first
    /// layout.
    pub fn text(&self) -> Option<String> {
        let laid = self.0.borrow();
        let l = laid.as_ref()?;
        Some(
            l.lines
                .iter()
                .map(|r| &l.text[r.clone()])
                .collect::<Vec<_>>()
                .join("\n"),
        )
    }

    /// The visual lines' byte ranges in the text, top to bottom.
    pub fn lines(&self) -> Option<Vec<Range<usize>>> {
        Some(self.0.borrow().as_ref()?.lines.clone())
    }

    /// Number of laid-out visual lines. `None` before the first layout.
    pub fn line_count(&self) -> Option<usize> {
        Some(self.0.borrow().as_ref()?.lines.len())
    }

    /// The advance of visual line `line` in px, its tabs at their stops.
    /// `None` before layout or past the lines.
    pub fn line_width(&self, line: usize) -> Option<f32> {
        let laid = self.0.borrow();
        Some(f32::from(laid.as_ref()?.drawn.get(line)?.width()))
    }

    /// X position (px from line start, before `text-align`) of byte `index`
    /// of visual line `line` (an index into that line). `None` before
    /// layout or past the lines.
    pub fn x_for(&self, line: usize, index: usize) -> Option<f32> {
        let laid = self.0.borrow();
        let l = laid.as_ref()?.drawn.get(line)?;
        Some(f32::from(l.x_for_index(index)))
    }

    /// Where the last frame put the part of `range` on its first line, in
    /// the window.
    pub fn bounds_of(&self, range: &Range<usize>) -> Option<Bounds<Pixels>> {
        let origin = self.origin()?;
        let lines = self.lines()?;
        let ix = lines.iter().rposition(|l| l.start <= range.start)?;
        let (line, len) = (&lines[ix], lines[ix].len());
        let x = |at: usize| self.x_for(ix, (at.max(line.start) - line.start).min(len));
        let (left, right) = (x(range.start)?, x(range.end)?);
        let height = self.0.borrow().as_ref()?.line_height;
        Some(Bounds {
            origin: origin + point(px(left), height * ix as f32),
            size: size(px((right - left).max(1.)), height),
        })
    }

    /// The width the last layout wrapped at (`Some(None)` when each line was
    /// laid out whole; `None` before the first layout).
    pub fn wrap_width(&self) -> Option<Option<Pixels>> {
        Some(self.0.borrow().as_ref()?.wrap_width)
    }

    /// The size the last layout reported: its widest line (rounded up)
    /// by its lines' height.
    pub fn size(&self) -> Option<Size<Pixels>> {
        Some(self.0.borrow().as_ref()?.size)
    }

    /// Where the last frame put the text's top left, in the window.
    /// `None` before it is drawn.
    pub fn origin(&self) -> Option<Point<Pixels>> {
        self.0.borrow().as_ref()?.origin
    }

    /// The highlights the last layout drew, as the element was given them:
    /// byte ranges in the text and their styles. `None` before the first
    /// layout.
    pub fn highlights(&self) -> Option<Vec<(Range<usize>, HighlightStyle)>> {
        Some(self.0.borrow().as_ref()?.highlights.clone())
    }
}

/// What the box lays out of `text`: Chromium makes no line after the
/// text's last `\n`, in `pre` and `pre-wrap`, so it is dropped; a blank
/// line before it stays a line ("three\n\n" is "three" and a blank line).
pub fn laid_out(text: &str) -> &str {
    text.strip_suffix('\n').unwrap_or(text)
}

/// Builds `TextRun`s covering `slice_range` of the full text, merging `base`
/// with any overlapping `highlights`.
pub fn runs_for_slice(
    slice_range: Range<usize>,
    base: &TextStyle,
    highlights: &[(Range<usize>, HighlightStyle)],
) -> Vec<TextRun> {
    if slice_range.is_empty() {
        return Vec::new();
    }
    if highlights.is_empty() {
        return vec![base.to_run(slice_range.len())];
    }
    let mut pts = Vec::with_capacity(2 + highlights.len() * 2);
    pts.push(slice_range.start);
    pts.push(slice_range.end);
    for (r, _) in highlights {
        let s = r.start.max(slice_range.start);
        let e = r.end.min(slice_range.end);
        if s < e {
            pts.push(s);
            pts.push(e);
        }
    }
    pts.sort_unstable();
    pts.dedup();
    let mut out = Vec::with_capacity(pts.len().saturating_sub(1));
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let mut style = base.clone();
        for (r, hl) in highlights {
            if r.start <= a && b <= r.end {
                style = style.highlight(*hl);
            }
        }
        out.push(style.to_run(b - a));
    }
    out
}

/// [`wrap_line_by`] for an `overflow-wrap: break-word` box: where one
/// hard line of `text` breaks at `wrap` wide. A run between two break
/// opportunities ([`break_opportunities`]) moves to the next line when it
/// doesn't fit after what the line holds; alone on its line and still too
/// wide, it breaks after its last grapheme that fits (at least its first),
/// and what is left starts the next line, where the text after it may
/// follow (CSS Text 3: break-word breaks "if there are no
/// otherwise-acceptable break points in the line"; measured in
/// `pre_wrap_text_golden.json`'s break-word cases). Trailing spaces and
/// tabs hang, as in [`wrap_line_by`]. `advance(range)` is `text[range]`'s
/// width set as a line that starts at `range.start` ([`line_advance`]).
///
/// [`break_opportunities`]: crate::clamp::break_opportunities
/// [`line_advance`]: crate::clamp::line_advance
pub fn wrap_line_breaking_words(
    text: &str,
    wrap: f32,
    advance: impl Fn(Range<usize>) -> f32,
) -> Vec<(Range<usize>, f32)> {
    let graphemes: Vec<usize> = GraphemeClusterSegmenter::new().segment_str(text).collect();
    let mut out = Vec::new();
    let mut start = 0;
    // The last break opportunity the current line can end at.
    let mut fits: Option<usize> = None;
    let ink_end = |from: usize, to: usize| -> usize {
        from + text[from..to].trim_end_matches([' ', '\t', '\r']).len()
    };
    let width = |from: usize, to: usize| advance(from..ink_end(from, to));
    for b in break_opportunities(text) {
        if width(start, b) <= wrap {
            fits = Some(b);
            continue;
        }
        if let Some(end) = fits {
            out.push((start..end, width(start, end)));
            start = end;
        }
        loop {
            if width(start, b) <= wrap {
                fits = Some(b);
                break;
            }
            // The run alone is too wide: its last grapheme that fits, or
            // its first.
            let inner = graphemes.iter().copied().filter(|&g| g > start && g < b);
            let cut = inner
                .clone()
                .take_while(|&g| width(start, g) <= wrap)
                .last()
                .or_else(|| inner.clone().next());
            match cut {
                Some(g) => {
                    out.push((start..g, width(start, g)));
                    start = g;
                }
                // One grapheme wider than the line: it overflows.
                None => {
                    out.push((start..b, width(start, b)));
                    start = b;
                    fits = None;
                    break;
                }
            }
        }
    }
    if start < text.len() || out.is_empty() {
        out.push((start..text.len(), width(start, text.len())));
    }
    out
}

/// The font the text is laid out in.
struct Font {
    style: TextStyle,
    size: Pixels,
    line_height: Pixels,
    /// The space's advance (a tab's stops); 0 for a text with no tab.
    space: f32,
}

/// How the lines break: `wrap` wide (`None`: each line whole), with
/// `overflow-wrap: break-word` or not.
#[derive(Clone, Copy)]
struct Wrap {
    width: Option<Pixels>,
    break_words: bool,
}

/// Lays `text` out: its visual lines, each one drawn, and the size.
fn lay_out(
    text: &str,
    highlights: &[(Range<usize>, HighlightStyle)],
    font: &Font,
    wrap: Wrap,
    window: &mut Window,
) -> (Vec<Range<usize>>, Vec<DrawnLine>, Size<Pixels>) {
    let ts = window.text_system().clone();
    let shape = |s: &str, range: Range<usize>| {
        ts.shape_line(
            SharedString::from(s.to_owned()),
            font.size,
            &runs_for_slice(range, &font.style, highlights),
            None,
        )
    };
    let mut lines = Vec::new();
    let mut drawn = Vec::new();
    let mut size: Size<Pixels> = Size::default();
    let mut at = 0;
    for hard in laid_out(text).split('\n') {
        let range = at..at + hard.len();
        at = range.end + 1;
        let whole = shape(hard, range.clone());
        let x = |i: usize| f32::from(whole.x_for_index(i));
        let advance = |r: Range<usize>| line_advance(hard, r, x, font.space);
        let visual = match wrap.width.map(f32::from) {
            None => vec![(0..hard.len(), advance(0..hard.len()))],
            Some(w) if wrap.break_words => wrap_line_breaking_words(hard, w, advance),
            Some(w) => wrap_line_by(hard, w, advance),
        };
        for (r, width) in visual {
            let abs = range.start + r.start..range.start + r.end;
            size.width = size.width.max(px(width));
            size.height += font.line_height;
            let shaped = if r == (0..hard.len()) {
                whole.clone()
            } else {
                shape(&hard[r], abs.clone())
            };
            drawn.push(set_tabs(shaped, font.space));
            lines.push(abs);
        }
    }
    size.width = size.width.ceil();
    (lines, drawn, size)
}

impl Element for TabText {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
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
        let style = window.text_style();
        let size = style.font_size.to_pixels(window.rem_size());
        let line_height =
            window.pixel_snap(style.line_height.to_pixels(size.into(), window.rem_size()));
        // A tab's stops are eight of the font's spaces (U36c2e).
        let space = if self.text.contains('\t') {
            let space = window.text_system().shape_line(
                SharedString::new_static(" "),
                size,
                &[style.to_run(1)],
                None,
            );
            f32::from(space.width())
        } else {
            0.
        };
        // `white-space: nowrap` (or `no_wrap()`) is `pre`; GPUI's `normal` is
        // `pre-wrap` here (the text keeps its spaces and breaks either way).
        let wraps = !self.no_wrap && style.white_space == WhiteSpace::Normal;
        let font = Font {
            style,
            size,
            line_height,
            space,
        };
        let text = self.text.clone();
        let highlights = self.highlights.clone();
        let break_words = self.break_words;
        let slot = self.layout.0.clone();
        // Reset any previous frame's layout on a reused handle so changes to
        // text, highlights, or wrap mode are never masked by the intra-frame
        // echo/same cache below.
        *slot.borrow_mut() = None;
        let id =
            window.request_measured_layout(Style::default(), move |known, available, window, _| {
                let offered = match available.width {
                    AvailableSpace::Definite(w) => Some(w),
                    _ => None,
                };
                if let Some(c) = slot.borrow().as_ref() {
                    // Our own width handed back as a fixed one or as the
                    // width on offer (a column's `items_start` lays its
                    // item out again at the width it reported), the same
                    // offer again, or no wrap at all: the layout stands.
                    let echoed = known.width.or(offered) == Some(c.size.width);
                    let same = known.width.is_none() && offered == c.wrap_width;
                    if echoed || same || !wraps {
                        return c.size;
                    }
                }
                let width = known.width.or(offered).filter(|_| wraps);
                let wrap = Wrap { width, break_words };
                let (lines, drawn, size) = lay_out(&text, &highlights, &font, wrap, window);
                *slot.borrow_mut() = Some(Laid {
                    text: text.clone(),
                    lines,
                    drawn,
                    line_height: font.line_height,
                    wrap_width: width,
                    size,
                    origin: None,
                    highlights: highlights.clone(),
                });
                size
            });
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
        if let Some(laid) = self.layout.0.borrow_mut().as_mut() {
            laid.origin = Some(bounds.origin);
        }
        if let Some(range) = &self.reveal
            && let Some(at) = self.layout.bounds_of(range)
        {
            reveal::report(at, window);
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let laid = self.layout.0.borrow();
        let Some(l) = laid.as_ref() else {
            return;
        };
        let align = window.text_style().text_align;
        let mut origin = bounds.origin;
        for line in &l.drawn {
            // A line is aligned whole, as `ShapedLine::paint` aligns one.
            let free = bounds.size.width - line.width();
            let offset = match align {
                TextAlign::Left => px(0.),
                TextAlign::Center => free / 2.,
                TextAlign::Right => free,
            };
            paint_line(
                line,
                origin + point(offset, px(0.)),
                l.line_height,
                window,
                cx,
            );
            origin.y += l.line_height;
        }
    }
}

impl IntoElement for TabText {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

/// Vertical `(top_offset, height)` of a `::highlight()` band inside a
/// `line_height` line box (U36c2v): Chromium paints a `::highlight()` over
/// the inline text's content area (`ascent + descent`), centered vertically
/// in `line_height`, matching how `ShapedLine::paint` centers the glyphs.
/// Falls back to `(0, line_height)` when `ascent + descent` is non-positive
/// or at least `line_height`.
pub fn highlight_band(line_height: Pixels, ascent: Pixels, descent: Pixels) -> (Pixels, Pixels) {
    let content = ascent + descent;
    if content <= px(0.) || content >= line_height {
        return (px(0.), line_height);
    }
    let top = (line_height - content) / 2.;
    (top, content)
}

/// Paints one visual line at `at`: the backgrounds of its highlights, then
/// its glyphs, each piece at its x (U36c2i, U36c2n, U36c2v). Highlight
/// backgrounds cover the text's content area (`highlight_band`:
/// `ascent + descent`, centered in `line_height`) rather than the full line
/// box, matching Chromium's `::highlight()`. A piece before a tab paints its
/// backgrounds only up to the tab: Chromium paints a `::highlight()` under
/// the characters and spaces of a match but not under its tabs (measured,
/// `pre_wrap_text_golden.json`'s `highlights`), and CoreText's own tab would
/// run on past the next piece's stop. `ShapedLine::paint` draws no
/// background, so each piece paints its own first. claudius-chat's
/// `PreWrapText` paints its lines with it too.
pub fn paint_line(
    line: &DrawnLine,
    at: Point<Pixels>,
    line_height: Pixels,
    window: &mut Window,
    cx: &mut App,
) {
    let pieces = line.pieces();
    for (k, (x, _, piece)) in pieces.iter().enumerate() {
        let (band_top, band_height) = highlight_band(line_height, piece.ascent, piece.descent);
        let o = at + point(*x, band_top);
        if k + 1 == pieces.len() {
            piece
                .paint_background(o, band_height, TextAlign::Left, None, window, cx)
                .ok();
            continue;
        }
        // Snapped as a quad's edge is (to the nearest device pixel): a
        // content mask covers whole device pixels, so an unsnapped edge
        // would let the tab's own background show a pixel wide. Keep the
        // vertical mask at the full line box so top/bottom quad edges snap
        // identically to unmasked pieces.
        let tab_x = window.pixel_snap(o.x + piece.x_for_index(piece.len() - 1));
        let before = Bounds::from_corners(point(o.x, at.y), point(tab_x, at.y + line_height));
        window.with_content_mask(Some(ContentMask { bounds: before }), |window| {
            piece
                .paint_background(o, band_height, TextAlign::Left, None, window, cx)
                .ok();
        });
    }
    for (x, _, piece) in pieces {
        piece
            .paint(
                at + point(*x, px(0.)),
                line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            )
            .ok();
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::Hsla;

    use super::*;

    #[test]
    fn runs_for_slice_no_highlights_returns_single_run() {
        let base = TextStyle::default();
        let runs = runs_for_slice(0..5, &base, &[]);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].len, 5);
    }

    #[test]
    fn runs_for_slice_empty_returns_empty() {
        let base = TextStyle::default();
        assert!(runs_for_slice(3..3, &base, &[]).is_empty());
    }

    #[test]
    fn runs_for_slice_splits_across_tab_and_preserves_colors() {
        let base = TextStyle::default();
        let hl_color = Hsla {
            h: 0.5,
            s: 0.8,
            l: 0.5,
            a: 1.0,
        };
        let bg_color = Hsla {
            h: 0.1,
            s: 0.9,
            l: 0.6,
            a: 1.0,
        };
        let hl = HighlightStyle {
            color: Some(hl_color),
            background_color: Some(bg_color),
            ..Default::default()
        };
        // Full text: "ab\tcd" (len 5), highlight covers "b\tc" (1..4).
        let runs = runs_for_slice(0..5, &base, &[(1..4, hl)]);
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[0].len, 1);
        assert_eq!(runs[0].background_color, None);
        assert_eq!(runs[1].len, 3);
        assert_eq!(runs[1].color, hl_color);
        assert_eq!(runs[1].background_color, Some(bg_color));
        assert_eq!(runs[2].len, 1);
        assert_eq!(runs[2].background_color, None);
    }

    #[test]
    fn runs_for_slice_clamps_highlights_to_subslice() {
        let base = TextStyle::default();
        let bg = Hsla {
            h: 0.2,
            s: 0.5,
            l: 0.5,
            a: 1.0,
        };
        let hl = HighlightStyle {
            background_color: Some(bg),
            ..Default::default()
        };
        // Highlight spans 2..10, slice is 4..8.
        let runs = runs_for_slice(4..8, &base, &[(2..10, hl)]);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].len, 4);
        assert_eq!(runs[0].background_color, Some(bg));
    }

    /// U36c2n: the text's last `\n` makes no line, in `pre` and `pre-wrap`;
    /// a blank line before it is one.
    #[test]
    fn the_last_newline_makes_no_line() {
        assert_eq!(laid_out("one\ntwo\n"), "one\ntwo");
        assert_eq!(laid_out("one\ntwo\n\n"), "one\ntwo\n");
        assert_eq!(laid_out("one\n   "), "one\n   ");
        assert_eq!(laid_out("\n"), "");
        assert_eq!(laid_out("one"), "one");
    }

    /// A monospace pen: every byte 1 wide.
    fn mono(text: &str, wrap: f32) -> Vec<&str> {
        wrap_line_breaking_words(text, wrap, |r| r.len() as f32)
            .into_iter()
            .map(|(r, _)| &text[r])
            .collect()
    }

    /// U36c2n: `overflow-wrap: break-word`. A run too wide for any line
    /// breaks after its last grapheme that fits, what is left starts the
    /// next line and the text after it follows there; a run that fits on
    /// a line of its own moves there whole first; spaces hang.
    #[test]
    fn break_word_breaks_a_run_only_when_it_fits_no_line() {
        assert_eq!(mono("aaaaaaaaaaaa bb", 5.), ["aaaaa", "aaaaa", "aa bb"]);
        assert_eq!(mono("xx aaaaaaaaaaaa", 5.), ["xx ", "aaaaa", "aaaaa", "aa"]);
        assert_eq!(mono("xx aaaa", 5.), ["xx ", "aaaa"]);
        assert_eq!(mono("aaaaa     bb", 5.), ["aaaaa     ", "bb"]);
        // Blink's breaker first: after the `-`, then between graphemes.
        assert_eq!(mono("aaa-bbbbbbbbbb", 6.), ["aaa-", "bbbbbb", "bbbb"]);
        // No break after a `/` (U36c2f): the path breaks at the edge.
        assert_eq!(mono("/usr/lib/x", 4.), ["/usr", "/lib", "/x"]);
        // A grapheme is never split: "e" + U+0301 is one.
        let accent = "e\u{301}e\u{301}e\u{301}";
        assert_eq!(
            wrap_line_breaking_words(accent, 3., |r| r.len() as f32)
                .into_iter()
                .map(|(r, _)| r)
                .collect::<Vec<_>>(),
            [0..3, 3..6, 6..9]
        );
        // A grapheme wider than the line takes a line of its own.
        assert_eq!(mono("abc", 0.5), ["a", "b", "c"]);
        assert_eq!(mono("", 5.), [""]);
    }

    /// Without break-word ([`wrap_line_by`]) the same run overflows whole.
    #[test]
    fn without_break_word_a_run_overflows_whole() {
        let lines = wrap_line_by("aaaaaaaaaaaa bb", 5., |r| r.len() as f32);
        assert_eq!(lines, [(0..13, 12.), (13..15, 2.)]);
    }

    /// U36c2v: `highlight_band` centers `ascent + descent` in `line_height`,
    /// falling back to the full line box when `ascent + descent` is
    /// non-positive or at least `line_height`.
    #[test]
    fn highlight_band_centers_content_and_falls_back_cleanly() {
        // 28 px line with 18.2 px content area -> 4.9 px top/bottom inset.
        let (top, height) = highlight_band(px(28.), px(14.0), px(4.2));
        assert!((f32::from(top) - 4.9).abs() < 1e-4, "top={top:?}");
        assert!((f32::from(height) - 18.2).abs() < 1e-4, "height={height:?}");

        // Equal to line_height -> full line box.
        assert_eq!(highlight_band(px(18.), px(14.), px(4.)), (px(0.), px(18.)));

        // Taller than line_height -> clamped to full line box.
        assert_eq!(highlight_band(px(16.), px(14.), px(5.)), (px(0.), px(16.)));

        // Zero or negative content height -> full line box.
        assert_eq!(highlight_band(px(28.), px(0.), px(0.)), (px(0.), px(28.)));
        assert_eq!(highlight_band(px(28.), px(-1.), px(0.)), (px(0.), px(28.)));
    }
}
