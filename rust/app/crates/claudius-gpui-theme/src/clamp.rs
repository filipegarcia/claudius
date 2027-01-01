//! Tailwind's `line-clamp-N` as Chromium draws it (U36c2): [`clamped_text`].
//!
//! GPUI's own clamp (`line_clamp(n)` + `text_ellipsis()`, gpui-pre's
//! `LineWrapper::truncate_wrapped_line`) fills the last line with as many
//! characters as fit before the "…", the start of the next line's words
//! included ("…and API-co…" at 264 px). Chromium (LayoutNG's
//! `LineTruncator`) lays the text out first and then ends the last allowed
//! line: it keeps the words that wrapped onto that line and puts the "…"
//! after them when they and the "…" fit ("…and API-…"); otherwise it drops
//! graphemes from the line's end until they do, and keeps at least the
//! line's first grapheme. Measured in headless Chromium on the TS's markup
//! (`tests/fixtures/clamp_golden.json`):
//! - the white space that ends the line (a soft wrap's space, a hard
//!   break) takes no room, so the "…" follows the last word;
//! - a cut inside the line keeps what precedes it as is: "to …" keeps the
//!   space, "correctness,…" the comma (GPUI's truncation trims both);
//! - a hard break ends the last line like a wrap, and an empty last line
//!   is drawn as "…" alone;
//! - white space at the end of the text never makes a line (it hangs).
//!
//! A `white-space: pre-wrap` box ([`ClampedText::pre_wrap`], [`Spaces`];
//! U36c2b, measured in `tests/fixtures/clamp_pre_wrap_golden.json`) keeps
//! its spaces and tabs as text, so the rule changes in two places:
//! - the spaces that end the last line (a soft wrap's run, those before a
//!   `\n`, a line of spaces alone) stay before the "…": "third line   …",
//!   "…error: the …", or, when they don't fit, are trimmed by grapheme
//!   like any text;
//! - the text's last `\n` makes no line, but a blank line or a line of
//!   spaces after the clamp is still a line, so the box above it ends in
//!   "…"; spaces after the text's last word hang, as in `normal`.
//!
//! [`ClampedText`] does this at layout time, in the element's measure
//! function, with the window's text system: it shapes each hard line,
//! breaks it where Chromium may ([`break_opportunities`], U36c2f) with
//! trailing spaces hanging (U36c2c) and unbreakable runs wider than the
//! box overflowing rather than splitting mid-word (U36c2d) ([`wrap_line`]),
//! finds the last allowed line's graphemes (the boundaries `LineWrapper`
//! breaks a word too long for its line at, [`grapheme_boundaries`]) and
//! their x on the shaped line, cuts with [`last_line_keep`], and draws the
//! kept lines, one shaped line each (a line with tabs in pieces, U36c2e).
//! Every layout measures again, so the cut follows the width on the frame
//! it changes (no frame of lag). The box clips what it draws, as the
//! browser's `overflow: hidden` does.
//!
//! Chromium's lines, measured in headless Chromium
//! (`tests/fixtures/clamp_text_golden.json`):
//! - a line breaks where Blink's own breaker allows, not where UAX #14
//!   alone does ([`break_opportunities`], U36c2f): between two ASCII
//!   characters only after `-` and `?` and before an opening bracket
//!   after some punctuation, so a path or a URL breaks after neither `/`
//!   nor `.`; ICU's UAX #14 decides only next to other non-ASCII text;
//! - a tab advances to the next stop of `tab-size: 8`, every eight space
//!   advances from its line's start, skipping a stop nearer than half a
//!   space ([`tab_stop`], U36c2e; CoreText's own stops are every 28 px);
//! - a lone `\r` set through the DOM (as React sets the text) is no line
//!   break in `pre-wrap`: it takes no room, CoreText draws nothing for it,
//!   and no line breaks next to it unless it sits in a run of spaces
//!   (U36c2h); in `normal` it is white space, so it collapses.
//!
//! By default [`clamped_text`] collapses white space as CSS
//! `white-space: normal` does ([`collapse_white_space`]: `\r\n`, `\n`,
//! `\t`, `\r`, and runs of ASCII spaces become a single space, trimmed at
//! both ends; U36c2d). Call [`ClampedText::pre_wrap`] for a
//! `whitespace-pre-wrap` box: it keeps hard line breaks and every space
//! and tab, and ends its last line by the pre-wrap rule above (U36c2b).
//! `pre-line` (which keeps the breaks but collapses the spaces and drops
//! those at a line's end) has no mode of its own; text with no spaces
//! around its breaks draws the same with `.pre_wrap()`. [`wrapped_text`]
//! is the same element with no clamp, for a pre-wrap box that shows all of
//! its text (the opened hook reason).
//!
//! The element has no accessibility node, as a `StyledText` has none: the
//! page names its controls from the data (an Agents row is described by
//! its whole description), so a reader hears the full text, as with the
//! browser's clamped `<div>`.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::{
    App, AvailableSpace, Bounds, ContentMask, Element, ElementId, GlobalElementId,
    IndentAdjustment, InspectorElementId, IntoElement, LayoutId, LineFragment, LineWrapper, Pixels,
    ShapedLine, SharedString, Size, Style, TextAlign, TextStyle, WhiteSpace, Window, point, px,
};

/// The "…" that ends a cut box (U+2026, as Chromium's `line-clamp`).
pub const ELLIPSIS: &str = "\u{2026}";

/// CSS `tab-size`'s initial value: a tab stop every 8 space advances.
pub const TAB_SIZE: f32 = 8.;

/// Where the pen goes after a tab at `pen` (px from its line's start), in
/// a font whose space advances `space` (U36c2e): Chromium's `tab-size: 8`
/// (Blink's `Font::TabWidth`) stops every [`TAB_SIZE`] spaces from the
/// line's start, and skips a stop nearer than half a space. Measured in
/// `tests/fixtures/clamp_text_golden.json`: Geist Mono 10.5px stops every
/// 50.4 px, Geist 10px every 20 px (18.78 px goes to 40, 18.73 px to 20).
/// CoreText, as GPUI shapes a tab, stops every 28 px.
pub fn tab_stop(pen: f32, space: f32) -> f32 {
    let interval = TAB_SIZE * space;
    if interval <= 0. {
        return pen;
    }
    let mut advance = interval - pen.rem_euclid(interval);
    if advance < space / 2. {
        advance += interval;
    }
    pen + advance
}

/// The advance of `text[range]` set as a line that starts at
/// `range.start` (U36c2e): each tab goes to its [`tab_stop`], counted from
/// that start, and the runs between tabs advance as shaped. `x(i)` is byte
/// `i`'s pen position on the shaped text (CoreText's own tab stops in it
/// don't matter: only the runs between tabs are read); `space` is the
/// font's space advance.
pub fn line_advance(text: &str, range: Range<usize>, x: impl Fn(usize) -> f32, space: f32) -> f32 {
    let mut pen = 0.;
    let mut at = range.start;
    for (t, _) in text[range.clone()].match_indices('\t') {
        let t = range.start + t;
        pen = tab_stop(pen + x(t) - x(at), space);
        at = t + 1;
    }
    pen + x(range.end) - x(at)
}

/// Blink's line-break table for two printable ASCII characters
/// (`kAsciiLineBreakTable` in `text_break_iterator.cc`, as measured in
/// `tests/fixtures/clamp_text_golden.json`'s `pairs`): whether a line may
/// break between `prev` and `next`. After `-`, before anything but
/// `!$),./:;?]}` (and a digit, which [`break_opportunities`] decides from
/// the character before the `-`); after `?`, before anything but
/// `!"'),./:;?]}`; before `(`, `<`, `[`, `{` after `!"#%&)*+,.:;=>\]|}~`;
/// nowhere else, so never after `/`, `.` or `:` before a letter.
pub fn ascii_break(prev: char, next: char) -> bool {
    LineWrapper::blink_ascii_break(prev, next)
}

/// Where Chromium may break one hard line of `text` (no `\n`), U36c2f:
/// the byte offsets a line may end at, ascending, the text's end last.
/// Blink's own breaker (`LazyLineBreakIterator::NextBreakablePosition`,
/// `word-break: normal`), measured in headless Chromium
/// (`tests/fixtures/clamp_text_golden.json`), not UAX #14 alone:
///
/// - after a run of spaces and tabs, before whatever follows it (even a
///   `)` or a `.`), never inside it;
/// - never next to a `\r` (U36c2h), unless it ends a run of spaces;
/// - between two printable ASCII characters, Blink's table
///   ([`ascii_break`]); a `-` before a digit only after an ASCII letter or
///   digit ("x-1" breaks, "-1" and "é-1" don't);
/// - next to any other non-ASCII character but U+00A0, UAX #14
///   (`icu_segmenter`, as Blink asks ICU): after the `/` of "a/é", between
///   CJK ideographs, around an em dash;
/// - nowhere else (other ASCII controls, U+00A0 beside ASCII).
pub fn break_opportunities(text: &str) -> Vec<usize> {
    LineWrapper::break_opportunities(text)
}

/// The white space CSS collapses (`white-space: normal` / `pre-line`):
/// space, tab, line feed, carriage return, form feed. Not U+00A0.
pub fn collapsible(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}')
}

/// Collapses CSS `white-space: normal` white space (U36c2d): trims
/// leading and trailing [`collapsible`] characters and replaces each
/// remaining run of collapsible characters with a single ASCII space.
pub fn collapse_white_space(text: &str) -> String {
    let trimmed = text.trim_matches(collapsible);
    let mut out = String::with_capacity(trimmed.len());
    let mut in_space = false;
    for c in trimmed.chars() {
        if collapsible(c) {
            if !in_space {
                out.push(' ');
                in_space = true;
            }
        } else {
            out.push(c);
            in_space = false;
        }
    }
    out
}

/// The box's `white-space`, as far as the clamp is concerned.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Spaces {
    /// `normal`: white space collapses ([`collapse_white_space`]), white
    /// space that ends a line takes no room before the "…", and white
    /// space at the text's end is no text.
    #[default]
    Normal,
    /// `pre-wrap`: spaces and tabs are text, the ones that end the last
    /// line included; only the line's `\n` is not. The text's last `\n`
    /// makes no line, and spaces after its last word hang.
    PreWrap,
}

/// What the box lays out of `text`: the white space at its end that makes
/// no line dropped (U36c2, U36c2b).
///
/// - `Normal`: all of it (it collapses or hangs).
/// - `PreWrap`: the text's last `\n` (Chromium makes no line after it),
///   then the spaces and tabs after the last line's words (they hang). A
///   last line of spaces alone is a line, so it stays; a blank line before
///   the last `\n` stays too ("three\n\n" is two lines).
pub fn laid_out(text: &str, spaces: Spaces) -> &str {
    match spaces {
        Spaces::Normal => text.trim_end_matches(collapsible),
        Spaces::PreWrap => {
            let text = text.strip_suffix('\n').unwrap_or(text);
            let words = text.trim_end_matches([' ', '\t']);
            if words.is_empty() || words.ends_with('\n') {
                text
            } else {
                words
            }
        }
    }
}

/// A pre-wrap box's text as it lays it out: [`laid_out`]'s end dropped
/// (U36c2b: only what makes no line, a blank last line or a last line of
/// spaces kept). A `\r` stays (U36c2h): Chromium draws a lone `\r` set
/// through the DOM as nothing, on the line it is on (no line break), and
/// so does CoreText; a `\r\n` ends its line at the `\n`.
fn prepare_pre_wrap(text: &SharedString) -> SharedString {
    let kept = laid_out(text, Spaces::PreWrap);
    if kept.len() == text.len() {
        text.clone()
    } else {
        SharedString::from(kept.to_owned())
    }
}

/// Where one hard line of `text` breaks at `wrap` wide (U36c2c, U36c2d):
/// Chromium's break opportunities ([`break_opportunities`], U36c2f) with
/// trailing spaces and tabs hanging (excluded from the fit check against
/// `wrap`), and an unbreakable run wider than `wrap` staying whole on its
/// own line rather than splitting mid-word.
///
/// Returns each visual line's byte range (keeping the breaking spaces at
/// the end of the line before, as Chromium's line boxes hold them) and
/// its ink width without those trailing spaces. `x(i)` is the pen
/// position at byte `i` (`0` at `0`). An empty line is one empty visual
/// line. A line with tabs needs [`wrap_line_by`].
pub fn wrap_line(text: &str, wrap: f32, x: impl Fn(usize) -> f32) -> Vec<(Range<usize>, f32)> {
    wrap_line_by(text, wrap, |r| x(r.end) - x(r.start))
}

/// [`wrap_line`] with `advance(range)`, the width of `text[range]` set as
/// a line that starts at `range.start` ([`line_advance`]: a tab's stop
/// counts from its line's start, U36c2e).
pub fn wrap_line_by(
    text: &str,
    wrap: f32,
    advance: impl Fn(Range<usize>) -> f32,
) -> Vec<(Range<usize>, f32)> {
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
        // Alone on its line and still too wide: it overflows whole.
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

/// The visual lines of `text` laid out with soft wraps at `wraps` (the byte
/// offsets where a line starts after a soft wrap, ascending): every `\n`
/// ends a line too. A line's range keeps what ends it (the space a soft
/// wrap left, the `\n`), as Chromium's line boxes hold them.
pub fn visual_lines(text: &str, wraps: &[usize]) -> Vec<Range<usize>> {
    let mut starts: Vec<usize> = text.match_indices('\n').map(|(i, _)| i + 1).collect();
    starts.extend(wraps.iter().copied().filter(|&w| w > 0 && w < text.len()));
    starts.sort_unstable();
    starts.dedup();
    let mut lines = Vec::with_capacity(starts.len() + 1);
    let mut start = 0;
    for s in starts {
        if s > start {
            lines.push(start..s);
            start = s;
        }
    }
    lines.push(start..text.len());
    lines
}

/// Whether a box clamped to `max` lines ends in "…": the text has more than
/// white space after its `max`th line (`Normal`), or any line after it
/// (`PreWrap`: a blank line or a line of spaces is a line). `text` is what
/// [`laid_out`] keeps, `lines` its [`visual_lines`].
pub fn is_cut(text: &str, lines: &[Range<usize>], max: usize, spaces: Spaces) -> bool {
    max > 0
        && lines.len() > max
        && (spaces == Spaces::PreWrap
            || !text[lines[max - 1].end..]
                .trim_matches(collapsible)
                .is_empty())
}

/// Chromium's last allowed line (LayoutNG's `LineTruncator::TruncateLine`):
/// the end of the bytes of `text` kept before the "…".
///
/// - `line`: the last allowed line's range, as [`visual_lines`] gives it;
/// - `width`: the box's content width; `ellipsis`: the "…"'s advance;
/// - `graphemes`: the grapheme boundaries in `text` (at least the line's);
/// - `x(b)`: how far byte `b` of the line is from the line's start, as
///   laid out.
///
/// The line's own words stay when they and the "…" fit (its ending white
/// space takes no room; in `PreWrap` only its `\n`); otherwise the last
/// grapheme boundary where the kept bytes and the "…" fit, and at least
/// the line's first grapheme (Chromium truncates its first child, never
/// hides it).
pub fn last_line_keep(
    text: &str,
    line: Range<usize>,
    width: f32,
    ellipsis: f32,
    graphemes: &[usize],
    x: impl Fn(usize) -> f32,
    spaces: Spaces,
) -> usize {
    let start = line.start;
    let body = &text[line];
    let end = start
        + match spaces {
            Spaces::Normal => body.trim_end_matches(collapsible),
            Spaces::PreWrap => body.strip_suffix('\n').unwrap_or(body),
        }
        .len();
    if x(end) + ellipsis <= width {
        return end;
    }
    let inner: Vec<usize> = graphemes
        .iter()
        .copied()
        .filter(|&b| b > start && b < end)
        .collect();
    inner
        .iter()
        .rev()
        .copied()
        .find(|&b| x(b) + ellipsis <= width)
        .or_else(|| inner.first().copied())
        .unwrap_or(end)
}

/// The grapheme boundaries of `line`, which starts at byte `at` of its
/// text, from GPUI's own line wrapper: wrapped at zero width, every
/// grapheme overflows its line and `LineWrapper::wrap_line` breaks before
/// it (its emergency break keeps a grapheme whole; gpui-pre's
/// `test_emergency_wrap_elements_and_graphemes`). The line's end is last.
/// A grapheme whose first character has no advance (U+200B) stays with
/// the one before it.
pub fn grapheme_boundaries(wrapper: &mut LineWrapper, line: &str, at: usize) -> Vec<usize> {
    let mut out: Vec<usize> = wrapper
        .wrap_line(
            &[LineFragment::text(line)],
            px(0.),
            IndentAdjustment::NoIndent,
        )
        .map(|b| at + b.ix)
        .collect();
    out.push(at + line.len());
    out
}

/// A text clamped to `lines` lines that ends the last in "…" as Chromium
/// does (`line-clamp-N`; see the module doc). It takes its font, size,
/// line height and color from the parent's text style, as a `StyledText`.
pub fn clamped_text(text: impl Into<SharedString>, lines: usize) -> ClampedText {
    ClampedText {
        text: text.into(),
        lines,
        spaces: Spaces::Normal,
        drawn: Drawn::default(),
    }
}

/// `text` with no clamp: every line, broken and set as [`clamped_text`]
/// does (Chromium's break opportunities, hanging spaces, its tab stops),
/// for a box that shows all of its text (U36c2e: the opened hook reason,
/// with [`ClampedText::pre_wrap`]), so it draws the same lines as the
/// clamped box it opens from.
pub fn wrapped_text(text: impl Into<SharedString>) -> ClampedText {
    clamped_text(text, usize::MAX)
}

/// The [`clamped_text`] element.
pub struct ClampedText {
    text: SharedString,
    lines: usize,
    spaces: Spaces,
    drawn: Drawn,
}

impl ClampedText {
    /// The box is `white-space: pre-wrap` ([`Spaces::PreWrap`]): it keeps
    /// `\n` hard breaks and its spaces and tabs, as text up to the "…",
    /// instead of collapsing white space as `white-space: normal` (the
    /// default; U36c2d).
    pub fn pre_wrap(mut self) -> Self {
        self.spaces = Spaces::PreWrap;
        self
    }

    /// What the element drew last: a handle a view can keep past the frame.
    pub fn drawn(&self) -> &Drawn {
        &self.drawn
    }
}

/// What a [`ClampedText`] drew on its last layout.
#[derive(Clone, Default)]
pub struct Drawn(Rc<RefCell<Option<Layout>>>);

struct Layout {
    lines: Vec<DrawnLine>,
    line_height: Pixels,
    text: String,
}

/// One drawn line: its shaped pieces, each at its x from the line's start
/// and from its byte in the line, and the line's advance. A line without
/// a tab is one piece; a tab ends a piece, and the next starts at the
/// tab's [`tab_stop`] (U36c2e). [`set_tabs`] makes one; claudius-chat's
/// `PreWrapText` draws its lines with it too (U36c2i).
pub struct DrawnLine {
    pieces: Vec<(Pixels, usize, ShapedLine)>,
    width: Pixels,
}

impl DrawnLine {
    /// The x of byte `index` of the line.
    pub fn x_for_index(&self, index: usize) -> Pixels {
        let k = self
            .pieces
            .partition_point(|(_, start, _)| *start <= index)
            .max(1);
        let (x, start, piece) = &self.pieces[k - 1];
        *x + piece.x_for_index(index - start)
    }

    /// The pieces, left to right: each one's x from the line's start, its
    /// first byte in the line, and its glyphs. Every piece but the last
    /// ends in its tab, and the next one starts at that tab's stop.
    pub fn pieces(&self) -> &[(Pixels, usize, ShapedLine)] {
        &self.pieces
    }

    /// The line's advance, its tabs at their stops (trailing white space
    /// included).
    pub fn width(&self) -> Pixels {
        self.width
    }
}

/// `line` (shaped whole, CoreText's tab stops in it) set with Chromium's
/// tab stops from its start, `space` the font's space advance: split after
/// each tab ([`ShapedLine::split_at`] keeps each run's glyphs as shaped,
/// the kerning into the tab's glyph too), each piece after a tab moved to
/// the tab's [`tab_stop`]. The tab's own glyph (CoreText's space) ends
/// the piece before it.
pub fn set_tabs(line: ShapedLine, space: f32) -> DrawnLine {
    let text = line.text.clone();
    if !text.contains('\t') {
        let width = line.width();
        return DrawnLine {
            pieces: vec![(px(0.), 0, line)],
            width,
        };
    }
    let x = |i: usize| f32::from(line.x_for_index(i));
    let mut pieces = Vec::new();
    let mut rest = line.clone();
    let (mut at, mut pen) = (0, 0.);
    for (t, _) in text.match_indices('\t') {
        let (head, tail) = rest.split_at(t + 1 - at);
        pieces.push((px(pen), at, head));
        pen = tab_stop(pen + x(t) - x(at), space);
        (rest, at) = (tail, t + 1);
    }
    let width = px(pen) + rest.width();
    pieces.push((px(pen), at, rest));
    DrawnLine { pieces, width }
}

impl Drawn {
    /// The drawn text, a `\n` between its lines (each soft wrap too),
    /// ending in "…" when cut. `None` before the first layout.
    pub fn text(&self) -> Option<String> {
        self.0.borrow().as_ref().map(|l| l.text.clone())
    }

    /// Where the last layout set byte `index` of drawn line `line` (a line
    /// of [`Self::text`], its "…" included): px from the box's left, before
    /// `text-align`. `None` before the first layout or past the lines.
    pub fn x_for(&self, line: usize, index: usize) -> Option<f32> {
        let state = self.0.borrow();
        let l = state.as_ref()?.lines.get(line)?;
        Some(f32::from(l.x_for_index(index)))
    }
}

/// The inherited text style the element was laid out with.
struct Font {
    style: TextStyle,
    size: Pixels,
    line_height: Pixels,
}

thread_local! {
    static WRAPPED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many bytes of clamped text this thread has wrapped (tests).
#[doc(hidden)]
pub fn bytes_wrapped() -> usize {
    WRAPPED.with(std::cell::Cell::get)
}

/// [`layout_of`] the start of `text` that fills the box and two lines more,
/// so a long text costs no more than a short one (GF905).
fn layout(
    text: &SharedString,
    max: usize,
    spaces: Spaces,
    font: &Font,
    width: Option<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> (Layout, Size<Pixels>) {
    if let Some(w) =
        width.filter(|_| max < usize::MAX && font.style.white_space == WhiteSpace::Normal)
    {
        // A narrow letter's width; a line of narrower ones doubles the try.
        let line = f32::from(w) / (f32::from(font.size) * 0.4).max(1.);
        let mut len = ((line.max(1.) as usize).saturating_mul(max + 2)).max(64);
        while len < text.len() {
            while !text.is_char_boundary(len) {
                len -= 1;
            }
            let start = SharedString::from(text[..len].to_owned());
            let part = layout_of(&start, true, max, spaces, font, width, window, cx);
            if let Some(out) = part {
                return out;
            }
            len = len.saturating_mul(2);
        }
    }
    layout_of(text, false, max, spaces, font, width, window, cx).expect("all of the text")
}

/// The clamp of `text` at `width` (`None`: no width known, so no wraps and
/// a "…" that always fits), shaped for drawing, with its size. `None` when
/// `text` is the `start` of a longer one and doesn't settle what shows: the
/// last line it makes may go on, and the one before may end elsewhere.
#[allow(clippy::too_many_arguments)]
fn layout_of(
    text: &SharedString,
    start: bool,
    max: usize,
    spaces: Spaces,
    font: &Font,
    width: Option<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> Option<(Layout, Size<Pixels>)> {
    let Font {
        style,
        size: font_size,
        line_height,
    } = font;
    let (font_size, line_height) = (*font_size, *line_height);
    let wrap_width = width.filter(|_| style.white_space == WhiteSpace::Normal);
    let ts = window.text_system().clone();
    let shape = |s: &str| {
        ts.shape_line(
            SharedString::from(s.to_owned()),
            font_size,
            &[style.to_run(s.len())],
            None,
        )
    };
    // A tab advances to Chromium's stops (U36c2e), so its line needs the
    // font's space advance: pre-wrap keeps tabs, `normal` has none left.
    let space = if text.contains('\t') {
        f32::from(shape(" ").width())
    } else {
        0.
    };
    // Shape each hard line whole, then break where Chromium may (U36c2f),
    // hanging trailing spaces and overflowing unbreakable runs (U36c2c,
    // U36c2d), tabs at their stops from each line's start (U36c2e).
    let mut hard_starts = Vec::new();
    let mut hard_lens = Vec::new();
    let mut hard_shaped: Vec<ShapedLine> = Vec::new();
    let mut wraps = Vec::new();
    let mut at = 0;
    for hard in text.split('\n') {
        let whole = shape(hard);
        if let Some(w) = wrap_width {
            WRAPPED.with(|n| n.set(n.get() + hard.len()));
            let x = |i: usize| f32::from(whole.x_for_index(i));
            let visual = wrap_line_by(hard, f32::from(w), |r| line_advance(hard, r, x, space));
            for (r, _) in visual.into_iter().skip(1) {
                wraps.push(at + r.start);
            }
        }
        hard_starts.push(at);
        hard_lens.push(hard.len());
        hard_shaped.push(whole);
        at += hard.len() + 1;
    }
    let lines = visual_lines(text, &wraps);
    if start && lines.len() < max + 2 {
        return None;
    }
    let joined = |ranges: &[Range<usize>]| {
        ranges
            .iter()
            .map(|r| text[r.clone()].trim_end_matches('\n'))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let shape_visual = |r: &Range<usize>| -> DrawnLine {
        let body = text[r.clone()].trim_end_matches('\n');
        let h = hard_starts.partition_point(|&s| s <= r.start) - 1;
        let line = if r.start == hard_starts[h] && body.len() == hard_lens[h] {
            hard_shaped[h].clone()
        } else {
            shape(body.trim_end_matches([' ', '\t']))
        };
        set_tabs(line, space)
    };
    if !is_cut(text, &lines, max, spaces) {
        let mut shaped = Vec::with_capacity(lines.len());
        let mut max_w = px(0.);
        for r in &lines {
            let line = shape_visual(r);
            max_w = max_w.max(line.width);
            shaped.push(line);
        }
        let mut size = Size {
            width: max_w.ceil(),
            height: line_height * shaped.len() as f32,
        };
        if let Some(w) = wrap_width {
            size.width = size.width.min(w);
        }
        let text = joined(&lines);
        return Some((
            Layout {
                lines: shaped,
                line_height,
                text,
            },
            size,
        ));
    }
    // The last allowed line, on its hard line's shaped layout, its tabs at
    // their stops from the line's start.
    let last = lines[max - 1].clone();
    let h = hard_starts.partition_point(|&s| s <= last.start) - 1;
    let (hs, whole) = (hard_starts[h], &hard_shaped[h]);
    let hard = &text[hs..hs + hard_lens[h]];
    let x_whole = |i: usize| f32::from(whole.x_for_index(i));
    let x = |b: usize| line_advance(hard, last.start - hs..b - hs, x_whole, space);
    let body = text[last.clone()].trim_end_matches('\n');
    let mut wrapper = cx.text_system().line_wrapper(style.font(), font_size);
    let graphemes = grapheme_boundaries(&mut wrapper, body, last.start);
    let ellipsis = shape(ELLIPSIS).width();
    let keep = last_line_keep(
        text,
        last.clone(),
        width.map_or(f32::INFINITY, f32::from),
        f32::from(ellipsis),
        &graphemes,
        x,
        spaces,
    );
    let mut drawn = joined(&lines[..max - 1]);
    if max > 1 {
        drawn.push('\n');
    }
    let last_drawn = format!("{}{ELLIPSIS}", &text[last.start..keep]);
    drawn.push_str(&last_drawn);
    let mut shaped = Vec::with_capacity(max);
    let mut max_w = px(0.);
    for r in &lines[..max - 1] {
        let line = shape_visual(r);
        max_w = max_w.max(line.width);
        shaped.push(line);
    }
    let last_line = set_tabs(shape(&last_drawn), space);
    max_w = max_w.max(last_line.width);
    shaped.push(last_line);
    let mut size = Size {
        width: max_w.ceil(),
        height: line_height * max as f32,
    };
    if let Some(w) = wrap_width {
        size.width = size.width.min(w);
    }
    Some((
        Layout {
            lines: shaped,
            line_height,
            text: drawn,
        },
        size,
    ))
}

impl Element for ClampedText {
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
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, ()) {
        // A keyboard scroller's name from contents (U22k2d1m10).
        window.record_laid_out_text(&self.text);
        let style = window.text_style();
        let size = style.font_size.to_pixels(window.rem_size());
        let line_height =
            window.pixel_snap(style.line_height.to_pixels(size.into(), window.rem_size()));
        let font = Font {
            style,
            size,
            line_height,
        };
        // Less the white space at its end that makes no line.
        let text = match self.spaces {
            Spaces::PreWrap => prepare_pre_wrap(&self.text),
            Spaces::Normal => {
                let collapsed = collapse_white_space(&self.text);
                if collapsed == self.text.as_ref() {
                    self.text.clone()
                } else {
                    SharedString::from(collapsed)
                }
            }
        };
        let (max, spaces, drawn) = (self.lines.max(1), self.spaces, self.drawn.clone());
        let id = window.request_measured_layout(
            Style::default(),
            move |known, available, window, cx| {
                let width = known.width.or(match available.width {
                    AvailableSpace::Definite(w) => Some(w),
                    _ => None,
                });
                let (layout, size) = layout(&text, max, spaces, &font, width, window, cx);
                drawn.0.replace(Some(layout));
                size
            },
        );
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) {
        window.place_a11y_text(&self.text, bounds);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let state = self.drawn.0.borrow();
        let Some(l) = state.as_ref() else {
            return;
        };
        let align = window.text_style().text_align;
        // `line-clamp`'s `overflow: hidden`.
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            let mut origin = bounds.origin;
            for line in &l.lines {
                if let [(_, _, whole)] = line.pieces.as_slice() {
                    whole
                        .paint(
                            origin,
                            l.line_height,
                            align,
                            Some(bounds.size.width),
                            window,
                            cx,
                        )
                        .ok();
                } else {
                    // A line set in pieces (its tabs, U36c2e) is aligned
                    // whole, as `ShapedLine::paint` aligns one.
                    let free = bounds.size.width - line.width;
                    let offset = match align {
                        TextAlign::Left => px(0.),
                        TextAlign::Center => free / 2.,
                        TextAlign::Right => free,
                    };
                    for (x, _, piece) in &line.pieces {
                        let at = point(origin.x + offset + *x, origin.y);
                        piece
                            .paint(at, l.line_height, TextAlign::Left, None, window, cx)
                            .ok();
                    }
                }
                origin.y += l.line_height;
            }
        });
    }
}

impl IntoElement for ClampedText {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}
