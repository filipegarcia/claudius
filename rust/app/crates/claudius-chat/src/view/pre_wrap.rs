//! `white-space: pre-wrap` as Chromium lays it out (U06f, U36c2i): each
//! line of the text wraps where Blink's line breaker may break it
//! (`claudius_gpui_theme::clamp`'s [`break_opportunities`], U36c2f: no
//! break after a `/`, `.` or `:` before a letter, so a path or a URL stays
//! whole unless it has a `-` or a `?`), trailing spaces and tabs hang, and a
//! run with no opportunity that doesn't fit stays whole and overflows
//! (`overflow-wrap: normal`), so its `overflow-auto` box scrolls sideways.
//! GPUI's own wrapper breaks inside such a run, and after the `/`.
//!
//! A tab goes to the next stop of `tab-size: 8` (eight of the font's space
//! advances, counted from its visual line's start, a stop nearer than half
//! a space skipped: [`tab_stop`] via [`line_advance`], U36c2e), not to
//! CoreText's 28 px stop: each visual line is shaped whole, then cut after
//! each tab ([`set_tabs`]), and each piece is painted at its stop. The
//! find highlights ride on the shaped runs, so each piece keeps its part,
//! and a tab paints no highlight background: Chromium paints a
//! `::highlight()` (TranscriptSearch.tsx) under the characters around a
//! tab and under spaces, but not under the tab (measured in headless
//! Chromium 147, Geist Mono 12px: "a\tx" highlighted is yellow under "a"
//! and "x" only). The text's last `\n` makes no line, as in Chromium
//! (`pre_wrap_text_golden.json`'s `pre_wrap_a_final_break_makes_no_line`);
//! a blank line before it is one.
//!
//! [`PreWrapText::no_wrap`] is the same text in a `white-space: pre` box (a
//! tool call's `<pre>`): its lines never wrap, and its tabs sit at the same
//! stops.
//!
//! [`PreWrapText`] is a leaf element: it wraps at the width its parent
//! offers and reports its widest line, so the parent must not stretch it
//! (`items_start` in a column): a scroll box then takes the overflowing
//! line as its content width. A later pass that hands the reported width
//! back as a fixed width keeps the layout.
//!
//! [`break_opportunities`]: claudius_gpui_theme::clamp::break_opportunities
//! [`tab_stop`]: claudius_gpui_theme::clamp::tab_stop

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use claudius_gpui_theme::clamp::{DrawnLine, line_advance, set_tabs, wrap_line_by};
use gpui_kit::{
    App, AvailableSpace, Bounds, ContentMask, Element, ElementId, GlobalElementId, HighlightStyle,
    InspectorElementId, IntoElement, LayoutId, Pixels, Point, SharedString, Size, TextAlign,
    TextRun, TextStyle, Window, point, px,
};

/// What the box lays out of `text`: Chromium makes no line after the
/// text's last `\n`, so it is dropped; a blank line before it stays a line
/// ("three\n\n" is "three" and a blank line).
pub fn laid_out(text: &str) -> &str {
    text.strip_suffix('\n').unwrap_or(text)
}

/// The visual lines of one hard line `hard` (no `\n`): each one's byte
/// range (the breaking spaces kept at the end of the line before) and its
/// advance without them, its tabs at their stops from its own start.
/// `wrap: None` keeps the line whole (`white-space: pre`, or no width
/// known yet), its advance whole. `x(i)` is byte `i`'s pen position on the
/// shaped line; `space` the font's space advance (a tab's stops).
pub fn visual_lines(
    hard: &str,
    wrap: Option<f32>,
    x: impl Fn(usize) -> f32,
    space: f32,
) -> Vec<(Range<usize>, f32)> {
    let advance = |r: Range<usize>| line_advance(hard, r, &x, space);
    match wrap {
        Some(w) => wrap_line_by(hard, w, advance),
        None => vec![(0..hard.len(), advance(0..hard.len()))],
    }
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
    /// Byte ranges of the visual lines, top to bottom (a hard line's `\n`
    /// in none of them).
    pub lines: Vec<Range<usize>>,
    pub wrap_width: Option<Pixels>,
    pub size: Size<Pixels>,
}

struct Inner {
    layout: PreWrapLayout,
    drawn: Vec<DrawnLine>,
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

    /// Where the last layout set byte `index` of visual line `line` (an
    /// index into that line, as [`PreWrapLayout::lines`] cuts it): px from
    /// the line's start, its tabs at their stops (U36c2i). `None` before
    /// the first layout or past the lines.
    pub fn x_for(&self, line: usize, index: usize) -> Option<f32> {
        let inner = self.0.borrow();
        let l = inner.as_ref()?.drawn.get(line)?;
        Some(f32::from(l.x_for_index(index)))
    }

    /// Where the last frame put the text's top left, in the window. `None`
    /// before it is drawn.
    pub fn origin(&self) -> Option<Point<Pixels>> {
        self.0.borrow().as_ref()?.origin
    }
}

/// `white-space: pre-wrap` text in the window's text style, with
/// `highlights` (sorted, not overlapping) over it.
pub struct PreWrapText {
    text: SharedString,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    handle: PreWrapHandle,
    wraps: bool,
}

impl PreWrapText {
    pub fn new(text: impl Into<SharedString>) -> Self {
        PreWrapText {
            text: text.into(),
            highlights: Vec::new(),
            handle: PreWrapHandle::default(),
            wraps: true,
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

    /// The box is `white-space: pre` (a `<pre>` with no `whitespace-*`
    /// class): every line whole, however wide, its tabs at Chromium's
    /// stops.
    pub fn no_wrap(mut self) -> Self {
        self.wraps = false;
        self
    }
}

/// The font the text is laid out in.
struct Font {
    size: Pixels,
    line_height: Pixels,
    /// The space's advance (a tab's stops); 0 for a text with no tab.
    space: f32,
}

/// Lays `text` out at `wrap` wide (`None`: each line whole).
fn lay_out(
    text: &SharedString,
    runs: &[TextRun],
    font: &Font,
    wrap: Option<Pixels>,
    window: &mut Window,
) -> (PreWrapLayout, Vec<DrawnLine>) {
    let ts = window.text_system().clone();
    let shape = |s: &str, range: Range<usize>| {
        ts.shape_line(
            SharedString::from(s.to_owned()),
            font.size,
            &slice_runs(runs, range),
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
        for (r, width) in visual_lines(hard, wrap.map(f32::from), x, font.space) {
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
    (
        PreWrapLayout {
            lines,
            wrap_width: wrap,
            size,
        },
        drawn,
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
        // A tab's stops are eight of the font's spaces (U36c2e).
        let space = if self.text.contains('\t') {
            let space = window.text_system().shape_line(
                SharedString::new_static(" "),
                font_size,
                &[style.to_run(1)],
                None,
            );
            f32::from(space.width())
        } else {
            0.
        };
        let font = Font {
            size: font_size,
            line_height,
            space,
        };
        let runs = runs(&self.text, &style, &self.highlights);
        let text = self.text.clone();
        let handle = self.handle.clone();
        let wraps = self.wraps;
        let id = window.request_measured_layout(
            Default::default(),
            move |known, available, window, _| {
                let offered = match available.width {
                    AvailableSpace::Definite(w) => Some(w),
                    _ => None,
                };
                let cached = handle.0.borrow().as_ref().map(|i| i.layout.clone());
                if let Some(c) = &cached {
                    // Our own width handed back as a fixed one, the same
                    // offer again, or no wrap at all: the layout stands.
                    let echoed = known.width == Some(c.size.width);
                    let same = known.width.is_none() && offered == c.wrap_width;
                    if echoed || same || !wraps {
                        return c.size;
                    }
                }
                let wrap = known.width.or(offered).filter(|_| wraps);
                let (layout, drawn) = lay_out(&text, &runs, &font, wrap, window);
                let size = layout.size;
                *handle.0.borrow_mut() = Some(Inner {
                    layout,
                    drawn,
                    line_height: font.line_height,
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
        let lh = inner.line_height;
        for (line, at) in inner.drawn.iter().zip(line_origins(origin, lh)) {
            paint_line(line, at, lh, window, cx);
        }
    }
}

/// Paints one visual line at `at`: the backgrounds of its find
/// highlights, then its glyphs, each piece at its x (U36c2i). A piece
/// before a tab paints its backgrounds only up to the tab: Chromium paints
/// none under a tab (the module doc), and CoreText's own tab would run on
/// past the next piece's stop.
fn paint_line(
    line: &DrawnLine,
    at: Point<Pixels>,
    line_height: Pixels,
    window: &mut Window,
    cx: &mut App,
) {
    let pieces = line.pieces();
    for (k, (x, _, piece)) in pieces.iter().enumerate() {
        let o = at + point(*x, px(0.));
        if k + 1 == pieces.len() {
            piece
                .paint_background(o, line_height, TextAlign::Left, None, window, cx)
                .ok();
            continue;
        }
        // Snapped as a quad's edge is (to the nearest device pixel): a
        // content mask covers whole device pixels, so an unsnapped edge
        // would let the tab's own background show a pixel wide.
        let tab_x = window.pixel_snap(o.x + piece.x_for_index(piece.len() - 1));
        let before = Bounds::from_corners(o, point(tab_x, o.y + line_height));
        window.with_content_mask(Some(ContentMask { bounds: before }), |window| {
            piece
                .paint_background(o, line_height, TextAlign::Left, None, window, cx)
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

    /// A monospace pen: every byte is 1 wide, a space too, so a tab stops
    /// every 8.
    fn mono(text: &str, wrap: f32) -> Vec<&str> {
        visual_lines(text, Some(wrap), |i| i as f32, 1.)
            .into_iter()
            .map(|(r, _)| &text[r])
            .collect()
    }

    #[test]
    fn text_with_spaces_wraps_at_the_spaces() {
        assert_eq!(mono("aaa bbb ccc", 7.), ["aaa bbb ", "ccc"]);
        assert_eq!(mono("aaa bbb ccc", 6.), ["aaa ", "bbb ", "ccc"]);
        // Trailing spaces hang: "aaa bbb" fits in 7 even with its space.
        let lines = visual_lines("aaa bbb   ccc", Some(7.), |i| i as f32, 1.);
        assert_eq!(lines[0], (0..10, 7.));
        assert_eq!(lines[1], (10..13, 3.));
        assert_eq!(mono("short", 80.), ["short"]);
    }

    #[test]
    fn an_unbreakable_run_stays_whole_on_its_own_line() {
        let token = "x".repeat(30);
        let text = format!("  \"k\": \"{token}\",");
        let lines = visual_lines(&text, Some(10.), |i| i as f32, 1.);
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
        assert_eq!(visual_lines("", Some(10.), |i| i as f32, 1.), [(0..0, 0.)]);
    }

    /// U36c2i: Blink's breaker (U36c2f), not UAX #14: no break after a `/`
    /// or a `.` before a letter, so a path breaks before its `(` and after
    /// a `-`, never inside a directory name; UAX #14 alone breaks after
    /// each `/`.
    #[test]
    fn a_path_breaks_where_chromium_breaks_it() {
        let trace = "    at check (/Users/me/project/hooks/check-token.js:12:34)";
        assert_eq!(
            mono(trace, 30.),
            [
                "    at check ",
                "(/Users/me/project/hooks/check-",
                "token.js:12:34)"
            ]
        );
        assert_eq!(
            mono("see https://example.com/docs?section=env now", 20.),
            ["see ", "https://example.com/docs?", "section=env now"]
        );
        assert_eq!(mono("key=value|other=thing", 8.), ["key=value|other=thing"]);
    }

    /// U36c2i: a tab goes to the next stop of eight spaces from its visual
    /// line's start (CoreText's would be its own 28 px), and hangs at a
    /// wrap as a space does.
    #[test]
    fn a_tab_stops_every_eight_spaces_from_its_line_s_start() {
        // "ab" then a tab: to 8; "cd" to 10.
        assert_eq!(
            visual_lines("ab\tcd", None, |i| i as f32, 1.),
            [(0..5, 10.)]
        );
        // Two tabs from 8: to 16, then 24.
        assert_eq!(
            visual_lines("abcdefgh\t\tij", None, |i| i as f32, 1.),
            [(0..12, 26.)]
        );
        // A tab half a space from a stop skips it: 7.6 goes to 16.
        assert_eq!(
            visual_lines("a\tb", None, |i| [0., 7.6, 8.6, 9.6][i], 1.),
            [(0..3, 17.)]
        );
        // The tab hangs at the wrap, and the next line counts from its own
        // start: "cd\tx" there is 9 wide, not 2 + 8 from the hard line's.
        let lines = visual_lines("abcdefghij\tcd\tx", Some(12.), |i| i as f32, 1.);
        assert_eq!(lines, [(0..11, 10.), (11..15, 9.)]);
        // A tab in a box narrower than its stop still goes to it.
        assert_eq!(mono("\tx", 4.), ["\t", "x"]);
    }

    #[test]
    fn a_line_that_fits_exactly_stays_whole_and_tabs_hang_too() {
        // "aaa bbb" is 7 wide: at 7 it fits, at 6.9 it doesn't.
        assert_eq!(mono("aaa bbb", 7.), ["aaa bbb"]);
        assert_eq!(mono("aaa bbb", 6.9), ["aaa ", "bbb"]);
        // A word exactly the box's width is no overflow.
        assert_eq!(mono("aaaaa bb", 5.), ["aaaaa ", "bb"]);
        // A tab before the break hangs as a space does.
        let lines = visual_lines("aaa\tbbb", Some(3.), |i| i as f32, 1.);
        assert_eq!(lines[0], (0..4, 3.));
    }

    #[test]
    fn runs_too_wide_one_after_another_each_take_a_line() {
        assert_eq!(
            mono("a xxxxxxxxxx yyyyyyyyyy", 5.),
            ["a ", "xxxxxxxxxx ", "yyyyyyyyyy"]
        );
    }

    /// U36c2i: the text's last `\n` makes no line; a blank line before it,
    /// or a line of spaces after it, is one.
    #[test]
    fn the_last_newline_makes_no_line() {
        assert_eq!(laid_out("one\ntwo\n"), "one\ntwo");
        assert_eq!(laid_out("one\ntwo\n\n"), "one\ntwo\n");
        assert_eq!(laid_out("one\n   "), "one\n   ");
        assert_eq!(laid_out("one\r\n"), "one\r");
        assert_eq!(laid_out("\n"), "");
        assert_eq!(laid_out("one"), "one");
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
