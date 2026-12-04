//! `white-space: pre-wrap` as Chromium lays it out (U06f): each line of
//! the text wraps at its line-break opportunities (UAX #14, the ICU
//! segmenter GPUI's own wrapper uses), trailing spaces hang, and a run
//! with no opportunity that doesn't fit stays whole and overflows
//! (`overflow-wrap: normal`), so its `overflow-auto` box scrolls
//! sideways. GPUI's wrapper breaks inside such a run instead.
//!
//! [`PreWrapText`] is a leaf element: it wraps at the width its parent
//! offers and reports its widest line, so the parent must not stretch it
//! (`items_start` in a column): a scroll box then takes the overflowing
//! line as its content width. A later pass that hands the reported width
//! back as a fixed width keeps the layout.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::{
    App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId, HighlightStyle,
    InspectorElementId, IntoElement, LayoutId, Pixels, Point, ShapedLine, SharedString, Size,
    TextAlign, TextRun, TextStyle, Window, point, px,
};
use icu_segmenter::LineSegmenter;

/// Where one line of `text` breaks at `wrap` wide: the byte ranges of its
/// visual lines (the breaking spaces kept at the end of the line before)
/// and each one's width without them. `x(i)` is the pen position at byte
/// `i` (`0` at `0`). An empty line is one empty visual line.
pub fn wrap_line(text: &str, wrap: f32, x: impl Fn(usize) -> f32) -> Vec<(Range<usize>, f32)> {
    let mut out = Vec::new();
    let mut start = 0;
    // The last break opportunity the current line can end at.
    let mut fits: Option<usize> = None;
    let ink_end = |from: usize, to: usize| -> usize {
        let trimmed = text[from..to].trim_end_matches([' ', '\t']).len();
        from + trimmed
    };
    let width = |from: usize, to: usize| x(ink_end(from, to)) - x(from);
    let segmenter = LineSegmenter::new_for_non_complex_scripts(Default::default());
    for b in segmenter.segment_str(text).filter(|&b| b > 0) {
        if width(start, b) <= wrap {
            fits = Some(b);
            continue;
        }
        if let Some(end) = fits {
            out.push((start..end, width(start, end)));
            start = end;
        }
        // Alone on its line and still too wide: it overflows.
        if width(start, b) > wrap {
            out.push((start..b, width(start, b)));
            start = b;
            fits = None;
        } else {
            fits = Some(b);
        }
    }
    if start < text.len() || out.is_empty() {
        out.push((start..text.len(), width(start, text.len())));
    }
    out
}

/// The runs of `text` styled `base`, with `highlights` (sorted, not
/// overlapping) over it.
fn runs(
    text: &str,
    base: &TextStyle,
    highlights: &[(Range<usize>, HighlightStyle)],
) -> Vec<TextRun> {
    let mut out = Vec::new();
    let mut ix = 0;
    for (range, style) in highlights {
        if range.start > ix {
            out.push(base.to_run(range.start - ix));
        }
        out.push(base.clone().highlight(*style).to_run(range.len()));
        ix = range.end;
    }
    if ix < text.len() {
        out.push(base.to_run(text.len() - ix));
    }
    out
}

/// The part of `runs` (over the whole text) that covers `range`.
fn slice_runs(runs: &[TextRun], range: Range<usize>) -> Vec<TextRun> {
    let mut out = Vec::new();
    let mut at = 0;
    for run in runs {
        let (start, end) = (at, at + run.len);
        at = end;
        let (s, e) = (start.max(range.start), end.min(range.end));
        if s < e {
            out.push(TextRun {
                len: e - s,
                ..run.clone()
            });
        }
    }
    out
}

/// The laid-out text: its visual lines, the width they wrapped at, and
/// the size it reported.
#[derive(Clone, Debug, Default)]
pub struct PreWrapLayout {
    /// Byte ranges of the visual lines, top to bottom.
    pub lines: Vec<Range<usize>>,
    pub wrap_width: Option<Pixels>,
    pub size: Size<Pixels>,
}

struct Inner {
    layout: PreWrapLayout,
    shaped: Vec<ShapedLine>,
    line_height: Pixels,
    origin: Option<Point<Pixels>>,
}

/// A handle on a [`PreWrapText`]'s last layout (the tests read it).
#[derive(Clone, Default)]
pub struct PreWrapHandle(Rc<RefCell<Option<Inner>>>);

impl PreWrapHandle {
    pub fn layout(&self) -> Option<PreWrapLayout> {
        self.0.borrow().as_ref().map(|i| i.layout.clone())
    }
}

/// `white-space: pre-wrap` text in the window's text style, with
/// `highlights` (sorted, not overlapping) over it.
pub struct PreWrapText {
    text: SharedString,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    handle: PreWrapHandle,
}

impl PreWrapText {
    pub fn new(text: impl Into<SharedString>) -> Self {
        PreWrapText {
            text: text.into(),
            highlights: Vec::new(),
            handle: PreWrapHandle::default(),
        }
    }

    pub fn with_highlights(mut self, highlights: Vec<(Range<usize>, HighlightStyle)>) -> Self {
        self.highlights = highlights;
        self
    }

    /// Lays out into `handle` (a test reads the lines back).
    pub fn with_handle(mut self, handle: PreWrapHandle) -> Self {
        self.handle = handle;
        self
    }
}

/// Lays `text` out at `wrap` wide (`None`: each line whole).
fn lay_out(
    text: &SharedString,
    runs: &[TextRun],
    font_size: Pixels,
    line_height: Pixels,
    wrap: Option<Pixels>,
    window: &mut Window,
) -> (PreWrapLayout, Vec<ShapedLine>) {
    let ts = window.text_system().clone();
    let mut lines = Vec::new();
    let mut shaped = Vec::new();
    let mut size: Size<Pixels> = Size::default();
    let mut at = 0;
    for hard in text.split('\n') {
        let range = at..at + hard.len();
        at = range.end + 1;
        let whole = ts.shape_line(
            SharedString::from(hard.to_owned()),
            font_size,
            &slice_runs(runs, range.clone()),
            None,
        );
        let visual = match wrap {
            Some(w) => wrap_line(hard, f32::from(w), |i| f32::from(whole.x_for_index(i))),
            None => vec![(0..hard.len(), f32::from(whole.x_for_index(hard.len())))],
        };
        for (r, width) in visual {
            let abs = range.start + r.start..range.start + r.end;
            size.width = size.width.max(px(width));
            size.height += line_height;
            shaped.push(if r == (0..hard.len()) {
                whole.clone()
            } else {
                ts.shape_line(
                    SharedString::from(hard[r].to_owned()),
                    font_size,
                    &slice_runs(runs, abs.clone()),
                    None,
                )
            });
            lines.push(abs);
        }
    }
    size.width = size.width.ceil();
    (
        PreWrapLayout {
            lines,
            wrap_width: wrap,
            size,
        },
        shaped,
    )
}

impl Element for PreWrapText {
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
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = window.pixel_snap(
            style
                .line_height
                .to_pixels(font_size.into(), window.rem_size()),
        );
        let runs = runs(&self.text, &style, &self.highlights);
        let text = self.text.clone();
        let handle = self.handle.clone();
        let id = window.request_measured_layout(
            Default::default(),
            move |known, available, window, _| {
                let offered = match available.width {
                    AvailableSpace::Definite(w) => Some(w),
                    _ => None,
                };
                let cached = handle.0.borrow().as_ref().map(|i| i.layout.clone());
                if let Some(c) = &cached {
                    // Our own width handed back as a fixed one, or the same
                    // offer again: the layout stands.
                    let echoed = known.width == Some(c.size.width);
                    let same = known.width.is_none() && offered == c.wrap_width;
                    if echoed || same {
                        return c.size;
                    }
                }
                let wrap = known.width.or(offered);
                let (layout, shaped) = lay_out(&text, &runs, font_size, line_height, wrap, window);
                let size = layout.size;
                *handle.0.borrow_mut() = Some(Inner {
                    layout,
                    shaped,
                    line_height,
                    origin: None,
                });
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
        _window: &mut Window,
        _cx: &mut App,
    ) {
        if let Some(inner) = self.handle.0.borrow_mut().as_mut() {
            inner.origin = Some(bounds.origin);
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let inner = self.handle.0.borrow();
        let Some(inner) = inner.as_ref() else { return };
        let Some(origin) = inner.origin else { return };
        for (line, at) in inner
            .shaped
            .iter()
            .zip(line_origins(origin, inner.line_height))
        {
            let _ = line.paint(at, inner.line_height, TextAlign::Left, None, window, cx);
        }
    }
}

/// Where each visual line paints: one under the other from `origin`.
fn line_origins(origin: Point<Pixels>, line_height: Pixels) -> impl Iterator<Item = Point<Pixels>> {
    (0..).map(move |i| origin + point(px(0.), line_height * i as f32))
}

impl IntoElement for PreWrapText {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A monospace pen: every byte is 1 wide.
    fn mono(text: &str, wrap: f32) -> Vec<&str> {
        wrap_line(text, wrap, |i| i as f32)
            .into_iter()
            .map(|(r, _)| &text[r])
            .collect()
    }

    #[test]
    fn text_with_spaces_wraps_at_the_spaces() {
        assert_eq!(mono("aaa bbb ccc", 7.), ["aaa bbb ", "ccc"]);
        assert_eq!(mono("aaa bbb ccc", 6.), ["aaa ", "bbb ", "ccc"]);
        // Trailing spaces hang: "aaa bbb" fits in 7 even with its space.
        let lines = wrap_line("aaa bbb   ccc", 7., |i| i as f32);
        assert_eq!(lines[0], (0..10, 7.));
        assert_eq!(lines[1], (10..13, 3.));
        assert_eq!(mono("short", 80.), ["short"]);
    }

    #[test]
    fn an_unbreakable_run_stays_whole_on_its_own_line() {
        let token = "x".repeat(30);
        let text = format!("  \"k\": \"{token}\",");
        let lines = wrap_line(&text, 10., |i| i as f32);
        let got: Vec<&str> = lines.iter().map(|(r, _)| &text[r.clone()]).collect();
        // The key on one line, the token (with its comma) whole on the
        // next, wider than the box.
        assert_eq!(got, ["  \"k\": ", &format!("\"{token}\",")[..]]);
        assert_eq!(lines[1].1, 33.);
        // What follows it starts a new line.
        let text = format!("{token} next");
        assert_eq!(mono(&text, 10.), [&format!("{token} ")[..], "next"]);
    }

    #[test]
    fn a_hyphen_is_an_opportunity_and_an_empty_line_is_one_line() {
        assert_eq!(mono("alpha-beta-gamma", 11.), ["alpha-beta-", "gamma"]);
        assert_eq!(mono("", 10.), [""]);
        assert_eq!(wrap_line("", 10., |i| i as f32), [(0..0, 0.)]);
    }

    #[test]
    fn a_line_that_fits_exactly_stays_whole_and_tabs_hang_too() {
        // "aaa bbb" is 7 wide: at 7 it fits, at 6.9 it doesn't.
        assert_eq!(mono("aaa bbb", 7.), ["aaa bbb"]);
        assert_eq!(mono("aaa bbb", 6.9), ["aaa ", "bbb"]);
        // A word exactly the box's width is no overflow.
        assert_eq!(mono("aaaaa bb", 5.), ["aaaaa ", "bb"]);
        // A tab before the break hangs as a space does.
        let lines = wrap_line("aaa\tbbb", 3., |i| i as f32);
        assert_eq!(lines[0], (0..4, 3.));
    }

    #[test]
    fn runs_too_wide_one_after_another_each_take_a_line() {
        assert_eq!(
            mono("a xxxxxxxxxx yyyyyyyyyy", 5.),
            ["a ", "xxxxxxxxxx ", "yyyyyyyyyy"]
        );
    }

    #[test]
    fn lines_paint_one_under_the_other() {
        let at: Vec<_> = line_origins(point(px(5.), px(10.)), px(15.))
            .take(3)
            .collect();
        assert_eq!(
            at,
            [
                point(px(5.), px(10.)),
                point(px(5.), px(25.)),
                point(px(5.), px(40.))
            ]
        );
    }

    #[test]
    fn runs_cover_the_text_and_slices_cut_them() {
        let base = TextStyle::default();
        let hl = HighlightStyle::default();
        let r = runs("abcdefgh", &base, &[(2..4, hl), (4..6, hl)]);
        assert_eq!(r.iter().map(|r| r.len).collect::<Vec<_>>(), [2, 2, 2, 2]);
        let s = slice_runs(&r, 3..7);
        assert_eq!(s.iter().map(|r| r.len).collect::<Vec<_>>(), [1, 2, 1]);
        assert!(slice_runs(&r, 8..8).is_empty());
    }
}
