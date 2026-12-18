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
//! [`ClampedText`] does this at layout time, in the element's measure
//! function, with the window's text system: it shapes the whole text at
//! the width the layout offers (so its lines are the ones GPUI would draw
//! for it, `LineLayout::compute_wrap_boundaries` on the shaped glyphs),
//! finds the last allowed line's graphemes (the boundaries `LineWrapper`
//! breaks a word too long for its line at, [`grapheme_boundaries`]) and
//! their x on the shaped line, cuts with [`last_line_keep`], and draws the
//! kept lines, one shaped line each. Every layout measures again, so the
//! cut follows the width on the frame it changes (no frame of lag). The
//! box clips what it draws, as the browser's `overflow: hidden` does.
//!
//! Where it still differs from the browser, the lines themselves (the last
//! one's words too) are GPUI's wrap, as for any GPUI text: a line's
//! trailing space doesn't hang, so a word whose space overflows goes down
//! a line ("performance…" at 242 px where Chromium keeps "performance
//! an…"); a word wider than the box breaks between graphemes where
//! Chromium lets it overflow (one such word ends in "…" where Chromium
//! draws one clipped line); and a `\n` in the text is a hard break where
//! the TS's `white-space: normal` boxes read it as a space.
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
    SharedString, Size, Style, TextStyle, WhiteSpace, Window, WrappedLine, px,
};

/// The "…" that ends a cut box (U+2026, as Chromium's `line-clamp`).
pub const ELLIPSIS: &str = "\u{2026}";

/// The white space CSS collapses (`white-space: normal` / `pre-line`):
/// space, tab, line feed, carriage return, form feed. Not U+00A0.
pub fn collapsible(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}')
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
/// white space after its `max`th line.
pub fn is_cut(text: &str, lines: &[Range<usize>], max: usize) -> bool {
    max > 0
        && lines.len() > max
        && !text[lines[max - 1].end..]
            .trim_matches(collapsible)
            .is_empty()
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
/// space takes no room); otherwise the last grapheme boundary where the
/// kept bytes and the "…" fit, and at least the line's first grapheme
/// (Chromium truncates its first child, never hides it).
pub fn last_line_keep(
    text: &str,
    line: Range<usize>,
    width: f32,
    ellipsis: f32,
    graphemes: &[usize],
    x: impl Fn(usize) -> f32,
) -> usize {
    let start = line.start;
    let end = start + text[line].trim_end_matches(collapsible).len();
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
        drawn: Drawn::default(),
    }
}

/// The [`clamped_text`] element.
pub struct ClampedText {
    text: SharedString,
    lines: usize,
    drawn: Drawn,
}

impl ClampedText {
    /// What the element drew last: a handle a view can keep past the frame.
    pub fn drawn(&self) -> &Drawn {
        &self.drawn
    }
}

/// What a [`ClampedText`] drew on its last layout.
#[derive(Clone, Default)]
pub struct Drawn(Rc<RefCell<Option<Layout>>>);

struct Layout {
    lines: Vec<WrappedLine>,
    line_height: Pixels,
    text: String,
}

impl Drawn {
    /// The drawn text, a `\n` between its lines (each soft wrap too),
    /// ending in "…" when cut. `None` before the first layout.
    pub fn text(&self) -> Option<String> {
        self.0.borrow().as_ref().map(|l| l.text.clone())
    }
}

/// The inherited text style the element was laid out with.
struct Font {
    style: TextStyle,
    size: Pixels,
    line_height: Pixels,
}

/// The clamp of `text` at `width` (`None`: no width known, so no wraps and
/// a "…" that always fits), shaped for drawing, with its size.
fn layout(
    text: &SharedString,
    max: usize,
    font: &Font,
    width: Option<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> (Layout, Size<Pixels>) {
    let Font {
        style,
        size: font_size,
        line_height,
    } = font;
    let (font_size, line_height) = (*font_size, *line_height);
    let wrap_width = width.filter(|_| style.white_space == WhiteSpace::Normal);
    let shaped = window
        .text_system()
        .shape_text(
            text.clone(),
            font_size,
            &[style.to_run(text.len())],
            wrap_width,
            None,
        )
        .unwrap_or_default();
    // Each shaped line is one of the text's hard lines; its wrap
    // boundaries are glyphs, whose byte is where the next line starts.
    let mut hard_starts = Vec::with_capacity(shaped.len());
    let mut wraps = Vec::new();
    let mut at = 0;
    for line in &shaped {
        hard_starts.push(at);
        for b in line.wrap_boundaries() {
            wraps.push(at + line.unwrapped_layout.runs[b.run_ix].glyphs[b.glyph_ix].index);
        }
        at += line.len() + 1;
    }
    let lines = visual_lines(text, &wraps);
    let mut size = Size::<Pixels>::default();
    for line in &shaped {
        let s = line.size(line_height);
        size.width = size.width.max(s.width).ceil();
    }
    let joined = |ranges: &[Range<usize>]| {
        ranges
            .iter()
            .map(|r| text[r.clone()].trim_end_matches('\n'))
            .collect::<Vec<_>>()
            .join("\n")
    };
    if !is_cut(text, &lines, max) {
        for line in &shaped {
            size.height += line.size(line_height).height;
        }
        let text = joined(&lines);
        return (
            Layout {
                lines: shaped.into_iter().collect(),
                line_height,
                text,
            },
            size,
        );
    }
    // The last allowed line, on its hard line's shaped layout.
    let last = lines[max - 1].clone();
    let h = hard_starts.partition_point(|&s| s <= last.start) - 1;
    let (hs, unwrapped) = (hard_starts[h], shaped[h].unwrapped_layout.clone());
    let origin = unwrapped.x_for_index(last.start - hs);
    let x = |b: usize| f32::from(unwrapped.x_for_index(b - hs) - origin);
    let body = text[last.clone()].trim_end_matches('\n');
    let mut wrapper = cx.text_system().line_wrapper(style.font(), font_size);
    let graphemes = grapheme_boundaries(&mut wrapper, body, last.start);
    let ellipsis = window
        .text_system()
        .shape_line(
            ELLIPSIS.into(),
            font_size,
            &[style.to_run(ELLIPSIS.len())],
            None,
        )
        .width();
    let keep = last_line_keep(
        text,
        last.clone(),
        width.map_or(f32::INFINITY, f32::from),
        f32::from(ellipsis),
        &graphemes,
        x,
    );
    let mut drawn = joined(&lines[..max - 1]);
    if max > 1 {
        drawn.push('\n');
    }
    drawn.push_str(&text[last.start..keep]);
    drawn.push_str(ELLIPSIS);
    let shaped = window
        .text_system()
        .shape_text(
            drawn.clone().into(),
            font_size,
            &[style.to_run(drawn.len())],
            None,
            None,
        )
        .unwrap_or_default();
    size.height = line_height * max as f32;
    (
        Layout {
            lines: shaped.into_iter().collect(),
            line_height,
            text: drawn,
        },
        size,
    )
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
        let style = window.text_style();
        let size = style.font_size.to_pixels(window.rem_size());
        let line_height =
            window.pixel_snap(style.line_height.to_pixels(size.into(), window.rem_size()));
        let font = Font {
            style,
            size,
            line_height,
        };
        // White space at the end of the text makes no line (it hangs).
        let text = match self.text.trim_end_matches(collapsible) {
            t if t.len() == self.text.len() => self.text.clone(),
            t => SharedString::from(t.to_owned()),
        };
        let (max, drawn) = (self.lines.max(1), self.drawn.clone());
        let id = window.request_measured_layout(
            Style::default(),
            move |known, available, window, cx| {
                let width = known.width.or(match available.width {
                    AvailableSpace::Definite(w) => Some(w),
                    _ => None,
                });
                let (layout, size) = layout(&text, max, &font, width, window, cx);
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
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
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
                line.paint(origin, l.line_height, align, Some(bounds), window, cx)
                    .ok();
                origin.y += line.size(l.line_height).height;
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
