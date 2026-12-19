//! Inline find-in-transcript highlighting (`components/chat/TranscriptSearch.tsx`,
//! `app/globals.css`, U21p9).
//!
//! Mirrors the web's CSS Custom Highlight API (`HL_ALL` = `#ffe14d`,
//! `HL_CURRENT` = `#ff9632`, dark text `#111` on both). Every matching
//! substring across transcript rows is painted inline; the current active hit
//! is painted with the distinct `HL_CURRENT` color.

use std::ops::Range;
use std::sync::Arc;

use claudius_gpui_theme::{ThemeName, hsla};
use claudius_theme::color;
use gpui_kit::{HighlightStyle, Hsla, SharedString, StyledText};
use regex::{Regex, RegexBuilder};

/// TS `::highlight(transcript-find)` background (`#ffe14d`, `app/globals.css:323`).
pub const HL_ALL_BG: &str = "#ffe14d";
/// TS `::highlight(transcript-find-current)` background (`#ff9632`, `app/globals.css:327`).
pub const HL_CURRENT_BG: &str = "#ff9632";
/// TS `::highlight(...)` foreground (`#111`, `app/globals.css:324,328`).
pub const HL_FG: &str = "#111111";

/// Safety cap per block/transcript scan (mirrors `find-in-transcript.ts:77`).
pub const MAX_MATCHES: usize = 5_000;

/// Active in-session transcript find state painted inline across rows (U21p9).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindHighlight {
    /// Search query (empty means nothing is highlighted).
    pub query: String,
    /// Case-sensitive matching (`Aa`).
    pub match_case: bool,
    /// Regular expression matching (`.*`).
    pub use_regex: bool,
    /// Message uuid owning the current active hit, if any.
    pub current_uuid: Option<String>,
    /// 0-based occurrence index of the current hit within `current_uuid`.
    pub current_occurrence: usize,
}

impl FindHighlight {
    /// Convenience constructor for a literal search query.
    pub fn literal(
        query: impl Into<String>,
        match_case: bool,
        current_uuid: Option<String>,
        current_occurrence: usize,
    ) -> Self {
        Self {
            query: query.into(),
            match_case,
            use_regex: false,
            current_uuid,
            current_occurrence,
        }
    }
}

/// One inline find-in-transcript hit painted in a transcript row (U21p9).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaintedFindHit {
    /// Owning row's message uuid.
    pub message_uuid: String,
    /// Matched substring text as painted in the row.
    pub text: String,
    /// UTF-8 byte range of this hit within its painted text block.
    pub range: Range<usize>,
    /// `true` when this hit is the active current match (`HL_CURRENT`),
    /// `false` for all other hits (`HL_ALL`).
    pub is_current: bool,
}

/// A compiled [`FindHighlight`] cached on `TranscriptView` so rendering rows
/// does not recompile the regex on every block.
#[derive(Clone, Debug)]
pub struct CompiledFind {
    pub spec: FindHighlight,
    regex: Option<Arc<Regex>>,
}

impl CompiledFind {
    pub fn new(spec: FindHighlight) -> Self {
        let regex = if spec.query.is_empty() {
            None
        } else {
            let pattern = if spec.use_regex {
                spec.query.clone()
            } else {
                regex::escape(&spec.query)
            };
            RegexBuilder::new(&pattern)
                .case_insensitive(!spec.match_case)
                .build()
                .ok()
                .map(Arc::new)
        };
        Self { spec, regex }
    }

    /// Finds all non-empty match ranges in `text`, advancing `row_occ` (the
    /// running 0-based occurrence counter for `row_uuid`). Returns
    /// `(byte_range, is_current)` pairs in ascending non-overlapping order.
    pub fn match_ranges(
        &self,
        row_uuid: &str,
        text: &str,
        row_occ: &mut usize,
    ) -> Vec<(Range<usize>, bool)> {
        let Some(re) = &self.regex else {
            return Vec::new();
        };
        let is_current_row = self.spec.current_uuid.as_deref() == Some(row_uuid);
        let mut out = Vec::new();
        for m in re.find_iter(text) {
            if out.len() >= MAX_MATCHES {
                break;
            }
            if m.start() == m.end() {
                continue;
            }
            let is_current = is_current_row && *row_occ == self.spec.current_occurrence;
            *row_occ += 1;
            out.push((m.start()..m.end(), is_current));
        }
        out
    }

    /// Every non-empty match in `text` (at most [`MAX_MATCHES`]), none
    /// current and no row's count advanced: a text the find bar doesn't
    /// count, which still paints its matches `HL_ALL` (a card's `<pre>`,
    /// U36c2o).
    pub fn uncounted_ranges(&self, text: &str) -> Vec<Range<usize>> {
        let Some(re) = &self.regex else {
            return Vec::new();
        };
        re.find_iter(text)
            .filter(|m| m.start() != m.end())
            .take(MAX_MATCHES)
            .map(|m| m.range())
            .collect()
    }

    /// Collects [`PaintedFindHit`]s for `text`, advancing `row_occ`.
    pub fn collect_hits(
        &self,
        row_uuid: &str,
        text: &str,
        row_occ: &mut usize,
        out: &mut Vec<PaintedFindHit>,
    ) {
        for (range, is_current) in self.match_ranges(row_uuid, text, row_occ) {
            out.push(PaintedFindHit {
                message_uuid: row_uuid.to_owned(),
                text: text[range.clone()].to_owned(),
                range,
                is_current,
            });
        }
    }
}

/// `HighlightStyle` for `StyledText` inline find hits (`HL_ALL` / `HL_CURRENT`).
/// Sets both the background color (`#ffe14d` / `#ff9632`) and dark foreground
/// (`#111`) matching `app/globals.css:322-329` on both light and dark themes.
pub fn styled_highlight(is_current: bool) -> HighlightStyle {
    let bg = color::parse(if is_current { HL_CURRENT_BG } else { HL_ALL_BG }).expect("a color");
    let fg = color::parse(HL_FG).expect("a color");
    HighlightStyle {
        color: Some(hsla(fg)),
        background_color: Some(hsla(bg)),
        ..Default::default()
    }
}

/// Background color for `TextViewState` `RangeHighlight` (painted behind
/// existing glyphs without overriding text color).
///
/// Light themes use opaque TS `#ffe14d` / `#ff9632` (dark glyphs stay high
/// contrast); dark themes use translucent `#ffe14d` (38%) / `#ff9632` (62%)
/// so light glyphs remain legible while keeping all-hits yellow and current-hit
/// orange clearly distinct.
pub fn range_highlight_bg(theme: ThemeName, is_current: bool) -> Hsla {
    let mut c =
        hsla(color::parse(if is_current { HL_CURRENT_BG } else { HL_ALL_BG }).expect("a color"));
    if theme.is_dark() {
        c.a = if is_current { 0.62 } else { 0.38 };
    }
    c
}

/// `over` (sorted, not overlapping) painted over `base` (sorted, not
/// overlapping): both cut where either starts or ends, each part `base`'s
/// style with `over`'s on top, as a find hit's `::highlight()` sets its
/// color and background over a JSON token's color (U36c2o). Sorted and
/// not overlapping, as `PreWrapText` takes its highlights.
pub fn overlay(
    base: &[(Range<usize>, HighlightStyle)],
    over: &[(Range<usize>, HighlightStyle)],
) -> Vec<(Range<usize>, HighlightStyle)> {
    if over.is_empty() {
        return base.to_vec();
    }
    let mut cuts: Vec<usize> = base
        .iter()
        .chain(over)
        .flat_map(|(r, _)| [r.start, r.end])
        .collect();
    cuts.sort_unstable();
    cuts.dedup();
    let at = |runs: &[(Range<usize>, HighlightStyle)], i: usize| {
        let k = runs.partition_point(|(r, _)| r.end <= i);
        runs.get(k).filter(|(r, _)| r.start <= i).map(|(_, s)| *s)
    };
    let mut out = Vec::new();
    for w in cuts.windows(2) {
        let style = match (at(base, w[0]), at(over, w[0])) {
            (None, None) => continue,
            (Some(b), None) => b,
            (None, Some(o)) => o,
            (Some(b), Some(o)) => b.highlight(o),
        };
        out.push((w[0]..w[1], style));
    }
    out
}

/// Builds a `StyledText` with inline find highlights applied, if any.
pub fn styled_text(text: impl Into<SharedString>, ranges: &[(Range<usize>, bool)]) -> StyledText {
    let styled = StyledText::new(text.into());
    if ranges.is_empty() {
        return styled;
    }
    styled.with_highlights(
        ranges
            .iter()
            .map(|(r, is_current)| (r.clone(), styled_highlight(*is_current))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_case_insensitive_marks_all_and_distinct_current() {
        let find = CompiledFind::new(FindHighlight::literal(
            "d10",
            false,
            Some("asst-1".into()),
            1,
        ));
        let mut occ = 0;
        let r_user = find.match_ranges("user-1", "Tell me about the D10 rule", &mut occ);
        assert_eq!(r_user, vec![(18..21, false)]);

        let mut occ = 0;
        let text = "The D10 reminder.\nA second paragraph mentions d10 again, and use d10 too.";
        let r_asst = find.match_ranges("asst-1", text, &mut occ);
        assert_eq!(r_asst.len(), 3);
        assert_eq!(&text[r_asst[0].0.clone()], "D10");
        assert!(!r_asst[0].1);
        assert_eq!(&text[r_asst[1].0.clone()], "d10");
        assert!(r_asst[1].1);
        assert_eq!(&text[r_asst[2].0.clone()], "d10");
        assert!(!r_asst[2].1);
    }

    #[test]
    fn match_case_filters_uppercase_hits() {
        let find = CompiledFind::new(FindHighlight::literal(
            "d10",
            true,
            Some("asst-1".into()),
            0,
        ));
        let mut occ = 0;
        let text = "The D10 reminder, d10 again, and use d10 too.";
        let r = find.match_ranges("asst-1", text, &mut occ);
        assert_eq!(r.len(), 2);
        assert_eq!(&text[r[0].0.clone()], "d10");
        assert!(r[0].1);
        assert_eq!(&text[r[1].0.clone()], "d10");
        assert!(!r[1].1);
    }

    #[test]
    fn miss_empty_and_invalid_regex_produce_zero_hits() {
        let miss = CompiledFind::new(FindHighlight::literal("zzz", false, None, 0));
        let mut occ = 0;
        assert!(miss.match_ranges("u1", "hello world", &mut occ).is_empty());

        let empty = CompiledFind::new(FindHighlight::literal("", false, None, 0));
        assert!(empty.match_ranges("u1", "hello world", &mut occ).is_empty());

        let bad_re = CompiledFind::new(FindHighlight {
            query: "[unclosed".into(),
            match_case: false,
            use_regex: true,
            current_uuid: None,
            current_occurrence: 0,
        });
        assert!(
            bad_re
                .match_ranges("u1", "hello [unclosed", &mut occ)
                .is_empty()
        );
    }

    #[test]
    fn hl_all_and_hl_current_colors_are_distinct_in_light_and_dark() {
        for theme in [ThemeName::Light, ThemeName::Dark] {
            assert_ne!(
                range_highlight_bg(theme, false),
                range_highlight_bg(theme, true),
                "HL_ALL and HL_CURRENT must be distinct in {theme:?}"
            );
        }
        assert_ne!(styled_highlight(false), styled_highlight(true));
    }
}
