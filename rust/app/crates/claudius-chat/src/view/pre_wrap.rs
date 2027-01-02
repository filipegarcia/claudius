//! `white-space: pre-wrap` as Chromium lays it out (U06f, U36c2i, U36c2x):
//! thin wrapper over [`claudius_gpui_theme::tab_text::TabText`], preserving
//! [`PreWrapHandle`], [`PreWrapLayout`], and [`PreWrapText::no_wrap`].
//!
//! Layout, Blink line-breaking (`break_opportunities`, U36c2f), `tab-size: 8`
//! stops (`line_advance` / `set_tabs`, U36c2e), offered-width echo handling
//! (a column parent with `items_start` handing the reported width back as
//! available width), and highlight painting (`paint_line`, clipped at tabs)
//! all live in [`TabText`].

use std::ops::Range;

use crate::find_highlight::styled_highlight;
use claudius_gpui_theme::clamp::{line_advance, wrap_line_by};
use claudius_gpui_theme::selectable::SelectableTabText;
pub use claudius_gpui_theme::tab_text::laid_out;
use claudius_gpui_theme::tab_text::{TabText, TabTextLayout};
use gpui_kit::{
    AnyElement, ElementId, HighlightStyle, IntoElement, Pixels, Point, SharedString, Size,
};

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

/// A handle on a [`PreWrapText`]'s last layout (the tests read it).
#[derive(Clone, Default)]
pub struct PreWrapHandle(TabTextLayout);

impl PreWrapHandle {
    pub fn layout(&self) -> Option<PreWrapLayout> {
        Some(PreWrapLayout {
            lines: self.0.lines()?,
            wrap_width: self.0.wrap_width()?,
            size: self.0.size()?,
        })
    }

    /// Where the last layout set byte `index` of visual line `line` (an
    /// index into that line, as [`PreWrapLayout::lines`] cuts it): px from
    /// the line's start, its tabs at their stops (U36c2i). `None` before
    /// the first layout or past the lines.
    pub fn x_for(&self, line: usize, index: usize) -> Option<f32> {
        self.0.x_for(line, index)
    }

    /// Where the last frame put the text's top left, in the window. `None`
    /// before it is drawn.
    pub fn origin(&self) -> Option<Point<Pixels>> {
        self.0.origin()
    }

    /// The highlights the last layout drew, as the element was given them
    /// (U36c2o: the find bar's, over a card's JSON token colors too):
    /// byte ranges in the text and their styles. `None` before the first
    /// layout.
    pub fn highlights(&self) -> Option<Vec<(Range<usize>, HighlightStyle)>> {
        self.0.highlights()
    }
}

/// `white-space: pre-wrap` text in the window's text style, with
/// `highlights` over it. Backed by [`TabText`].
pub struct PreWrapText {
    tab: TabText,
    text: SharedString,
    /// The id it is selectable under.
    selectable: Option<ElementId>,
}

impl PreWrapText {
    pub fn new(text: impl Into<SharedString>) -> Self {
        let text = text.into();
        Self {
            tab: TabText::new(text.clone()),
            text,
            selectable: None,
        }
    }

    /// The text is in the window's selection (GF269), under `id`.
    pub fn selectable(mut self, id: impl Into<ElementId>) -> Self {
        self.selectable = Some(id.into());
        self
    }

    fn map(self, f: impl FnOnce(TabText) -> TabText) -> Self {
        Self {
            tab: f(self.tab),
            ..self
        }
    }

    pub fn with_highlights(self, highlights: Vec<(Range<usize>, HighlightStyle)>) -> Self {
        // The find bar's current match (a card's JSON colors merge into it).
        let current = styled_highlight(true).background_color;
        let found = (highlights.iter())
            .find(|(_, style)| style.background_color == current)
            .map(|(range, _)| range.clone());
        self.map(|tab| tab.with_highlights(highlights).reveal(found))
    }

    /// Lays out into `handle` (a test reads the lines back).
    pub fn with_handle(self, handle: PreWrapHandle) -> Self {
        self.map(|tab| tab.with_layout(handle.0))
    }

    /// A run that doesn't fit its line breaks between graphemes
    /// (`overflow-wrap: break-word`).
    pub fn break_words(self) -> Self {
        self.map(TabText::break_words)
    }

    /// The box is `white-space: pre` (a `<pre>` with no `whitespace-*`
    /// class): every line whole, however wide, its tabs at Chromium's
    /// stops.
    pub fn no_wrap(self) -> Self {
        self.map(TabText::no_wrap)
    }
}

impl IntoElement for PreWrapText {
    type Element = AnyElement;

    fn into_element(self) -> AnyElement {
        match self.selectable {
            Some(id) => {
                SelectableTabText::from_tab_text(id, self.text, self.tab).into_any_element()
            }
            None => self.tab.into_any_element(),
        }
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
}
