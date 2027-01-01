//! `components/git/DiffViewer.tsx` and `lib/shared/unified-diff.ts`:
//! hunk-aware unified-diff parsing (CC 2.1.335) and large-diff paging
//! (CC 2.1.341).

use std::sync::{Arc, OnceLock};

use crate::editor::{added_lines, removed_lines, stripe_tooltips};
use crate::types::js_number;

/// `DIFF_ROW_PAGE` (`DiffViewer.tsx:33`, CC 2.1.341): render the first 2,000
/// rows and let the user page in more, or everything, from the footer.
pub const DIFF_ROW_PAGE: usize = 2000;

/// Hidden-row count above which the footer warns that showing all rows can
/// take a few seconds (`DiffViewer.tsx:102`, `5b8a6057`).
pub const DIFF_SHOW_ALL_WARN_THRESHOLD: usize = 20_000;

thread_local! {
    static PARSED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many diffs this thread has parsed (tests).
#[doc(hidden)]
pub fn diffs_parsed() -> usize {
    PARSED.with(std::cell::Cell::get)
}

/// `DiffRow` (`lib/shared/unified-diff.ts`; the viewer's `Line`): one row of
/// the viewer. TS names: `Ctx` is `context` with `oldLine` / `newLine`, an
/// `Add`'s `n` is `newLine`, a `Del`'s `oldLine`; a `hunk` row's
/// `oldStart` / `oldCount` / `newStart` / `newCount` are its header's
/// ([`combined_hunk_header`], then [`hunk_header`]).
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    Hunk { text: String },
    Add { text: String, n: f64 },
    Del { text: String, n: f64 },
    Ctx { text: String, ln: f64, rn: f64 },
    Meta { text: String },
}

impl Line {
    pub fn text(&self) -> &str {
        match self {
            Line::Hunk { text }
            | Line::Add { text, .. }
            | Line::Del { text, .. }
            | Line::Ctx { text, .. }
            | Line::Meta { text } => text,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Line::Hunk { .. } => "hunk",
            Line::Add { .. } => "add",
            Line::Del { .. } => "del",
            Line::Ctx { .. } => "ctx",
            Line::Meta { .. } => "meta",
        }
    }

    /// `gutterLeft` (DiffViewer.tsx:132).
    pub fn gutter_left(&self) -> String {
        match self {
            Line::Del { n, .. } => js_number(*n),
            Line::Ctx { ln, .. } => js_number(*ln),
            _ => String::new(),
        }
    }

    /// `gutterRight` (DiffViewer.tsx:138).
    pub fn gutter_right(&self) -> String {
        match self {
            Line::Add { n, .. } => js_number(*n),
            Line::Ctx { rn, .. } => js_number(*rn),
            _ => String::new(),
        }
    }

    /// `prefix` (DiffViewer.tsx:144): `−` is U+2212.
    pub fn prefix(&self) -> &'static str {
        match self {
            Line::Add { .. } => "+",
            Line::Del { .. } => "−",
            Line::Hunk { .. } => "@",
            _ => " ",
        }
    }
}

/// `\d+` at the start of `s`: the digits and the rest.
fn digits(s: &str) -> Option<(&str, &str)> {
    let n = s.bytes().take_while(u8::is_ascii_digit).count();
    (n > 0).then(|| s.split_at(n))
}

/// `(?:,(\d+))?`: the optional count (defaulting to `1.` when omitted) and the
/// rest of `s`.
fn opt_count(s: &str) -> Option<(f64, &str)> {
    match s.strip_prefix(',') {
        Some(rest) => {
            let (d, tail) = digits(rest)?;
            Some((d.parse().ok()?, tail))
        }
        None => Some((1., s)),
    }
}

/// `/^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/`:
/// `(old_start, old_count, new_start, new_count)` (`lib/shared/unified-diff.ts`).
pub fn hunk_header(raw: &str) -> Option<(f64, f64, f64, f64)> {
    let s = raw.strip_prefix("@@ -")?;
    let (old_start, s) = digits(s)?;
    let (old_count, s) = opt_count(s)?;
    let s = s.strip_prefix(" +")?;
    let (new_start, s) = digits(s)?;
    let (new_count, s) = opt_count(s)?;
    s.strip_prefix(" @@")?;
    Some((
        old_start.parse().ok()?,
        old_count,
        new_start.parse().ok()?,
        new_count,
    ))
}

/// `/^(@{3,}) -(\d+)(?:,(\d+))? (?:-\d+(?:,\d+)? )*\+(\d+)(?:,(\d+))? \1/`:
/// combined-diff hunk (`diff --cc`, what `git diff-files -p` prints for an
/// unmerged path): `(cols, old_start, old_count, new_start, new_count)`, where
/// `cols` is `N - 1` prefix columns for `N` `@` signs, `old_*` is the first
/// parent's range, and `new_*` is the result's range (`lib/shared/unified-diff.ts`).
pub fn combined_hunk_header(raw: &str) -> Option<(usize, f64, f64, f64, f64)> {
    let ats = raw.bytes().take_while(|&b| b == b'@').count();
    if ats < 3 {
        return None;
    }
    let at_run = &raw[..ats];
    let s = raw[ats..].strip_prefix(" -")?;
    let (old_start, s) = digits(s)?;
    let (old_count, s) = opt_count(s)?;
    let mut s = s.strip_prefix(' ')?;
    while let Some(rest) = s.strip_prefix('-') {
        let (_, rest) = digits(rest)?;
        let (_, rest) = opt_count(rest)?;
        s = rest.strip_prefix(' ')?;
    }
    let s = s.strip_prefix('+')?;
    let (new_start, s) = digits(s)?;
    let (new_count, s) = opt_count(s)?;
    let s = s.strip_prefix(' ')?;
    s.strip_prefix(at_run)?;
    Some((
        ats - 1,
        old_start.parse().ok()?,
        old_count,
        new_start.parse().ok()?,
        new_count,
    ))
}

/// `/^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/`: the two start lines.
pub fn hunk_starts(raw: &str) -> Option<(f64, f64)> {
    let (old_start, _, new_start, _) = hunk_header(raw)?;
    Some((old_start, new_start))
}

/// `parseUnifiedDiff` (`lib/shared/unified-diff.ts`, CC 2.1.335): hunk-aware
/// unified-diff parser, including combined (`diff --cc`) `@@@` hunks.
///
/// Consumes each hunk's `old_count` / `new_count` lines so:
/// - blank context lines printed as `""` under `diff.suppressBlankEmpty` stay
///   as [`Line::Ctx`] with accurate line numbers;
/// - changed lines starting with `++` or `--` (printed `+++…` / `---…`) inside
///   a hunk are always [`Line::Add`] / [`Line::Del`], never mistaken for file
///   headers;
/// - combined (`diff --cc`) `@@@` hunks read `N - 1` prefix columns (`+` in any
///   column is [`Line::Add`], `-` with no `+` is [`Line::Del`], all spaces or
///   `""` is [`Line::Ctx`]; line numbers follow the first parent and the result);
/// - `\ No newline at end of file` is [`Line::Meta`] and consumes no count;
/// - any other line ends the hunk early and is classified as between hunks.
pub fn parse_unified_diff(diff: &str) -> Vec<Line> {
    PARSED.with(|n| n.set(n.get() + 1));
    let mut out = Vec::new();
    if diff.is_empty() {
        return out;
    }
    let mut old_line = 0f64;
    let mut new_line = 0f64;
    let mut old_left = 0f64;
    let mut new_left = 0f64;
    // Prefix columns of the combined hunk being read (0 = a plain hunk).
    let mut cols = 0usize;
    for raw in diff.split('\n') {
        if cols > 0 && (old_left > 0. || new_left > 0.) {
            // Combined hunk: a `+` in any column means the line is in the
            // result only; otherwise a `-` in any column means it was dropped
            // from a parent; all spaces is context. Line numbers follow the
            // first parent (old side) and the result (new side), like
            // `git diff --cc`'s header.
            let blank = raw.is_empty();
            let prefix_len = raw.len().min(cols);
            let prefix = &raw.as_bytes()[..prefix_len];
            if blank
                || (!prefix.is_empty() && prefix.iter().all(|&b| matches!(b, b' ' | b'+' | b'-')))
            {
                let text = &raw[prefix_len..];
                // A line kept in the result is in parent i when column i is
                // ` `; a dropped line (any `-`) is in parent i when column i
                // is `-`.
                let has_plus = !blank && prefix.contains(&b'+');
                let has_minus = !blank && prefix.contains(&b'-');
                let dropped = has_minus && !has_plus;
                let in_first_parent = blank
                    || if dropped {
                        prefix.first() == Some(&b'-')
                    } else {
                        prefix.first() == Some(&b' ')
                    };
                if has_plus {
                    out.push(Line::Add {
                        text: text.into(),
                        n: new_line,
                    });
                    new_line += 1.;
                    new_left = (new_left - 1.).max(0.);
                } else if has_minus {
                    out.push(Line::Del {
                        text: text.into(),
                        n: old_line,
                    });
                } else {
                    out.push(Line::Ctx {
                        text: text.into(),
                        ln: old_line,
                        rn: new_line,
                    });
                    new_line += 1.;
                    new_left = (new_left - 1.).max(0.);
                }
                if in_first_parent {
                    old_line += 1.;
                    old_left = (old_left - 1.).max(0.);
                }
                continue;
            }
            if raw.as_bytes().first() == Some(&b'\\') {
                out.push(Line::Meta { text: raw.into() });
                continue;
            }
            old_left = 0.;
            new_left = 0.;
            cols = 0;
        }
        if cols == 0 && (old_left > 0. || new_left > 0.) {
            let first = raw.as_bytes().first().copied();
            if raw.is_empty() || first == Some(b' ') {
                let text = if raw.is_empty() { "" } else { &raw[1..] };
                out.push(Line::Ctx {
                    text: text.into(),
                    ln: old_line,
                    rn: new_line,
                });
                old_line += 1.;
                new_line += 1.;
                old_left = (old_left - 1.).max(0.);
                new_left = (new_left - 1.).max(0.);
                continue;
            }
            if first == Some(b'+') {
                out.push(Line::Add {
                    text: raw[1..].into(),
                    n: new_line,
                });
                new_line += 1.;
                new_left = (new_left - 1.).max(0.);
                continue;
            }
            if first == Some(b'-') {
                out.push(Line::Del {
                    text: raw[1..].into(),
                    n: old_line,
                });
                old_line += 1.;
                old_left = (old_left - 1.).max(0.);
                continue;
            }
            if first == Some(b'\\') {
                out.push(Line::Meta { text: raw.into() });
                continue;
            }
            // Not a content shape — the hunk was truncated or under-counted.
            // Close it and classify the line as if we were between hunks.
            old_left = 0.;
            new_left = 0.;
        }
        if let Some((c, old_start, old_count, new_start, new_count)) = combined_hunk_header(raw) {
            cols = c;
            out.push(Line::Hunk { text: raw.into() });
            old_line = old_start;
            new_line = new_start;
            old_left = old_count;
            new_left = new_count;
            continue;
        }
        cols = 0;
        if let Some((old_start, old_count, new_start, new_count)) = hunk_header(raw) {
            out.push(Line::Hunk { text: raw.into() });
            old_line = old_start;
            new_line = new_start;
            old_left = old_count;
            new_left = new_count;
            continue;
        }
        if raw.is_empty() {
            continue;
        }
        out.push(Line::Meta { text: raw.into() });
    }
    out
}

/// A diff's text, parsed once (GF876), with what the page draws from it at
/// each frame: the TS keeps the same with `useMemo`.
#[derive(Debug, Default)]
pub struct ParsedDiff {
    pub lines: Vec<Line>,
    /// `addedLineNumbers` / `removedLineNumbers`.
    pub added: Vec<f64>,
    pub removed: Vec<f64>,
    tooltips: OnceLock<Vec<(f64, Arc<str>)>>,
}

impl ParsedDiff {
    pub fn new(text: &str) -> ParsedDiff {
        let lines = parse_unified_diff(text);
        ParsedDiff {
            added: added_lines(&lines),
            removed: removed_lines(&lines),
            lines,
            tooltips: OnceLock::new(),
        }
    }

    /// The gutter's tooltips, made when first asked for.
    pub fn tooltips(&self) -> &[(f64, Arc<str>)] {
        self.tooltips.get_or_init(|| stripe_tooltips(&self.lines))
    }
}

/// `countDiffLines` (`lib/shared/unified-diff.ts`): added / removed line
/// totals matching `git diff --numstat` for text diffs.
pub fn count_diff_lines(diff: &str) -> (usize, usize) {
    let mut added = 0usize;
    let mut removed = 0usize;
    for row in parse_unified_diff(diff) {
        match row {
            Line::Add { .. } => added += 1,
            Line::Del { .. } => removed += 1,
            _ => {}
        }
    }
    (added, removed)
}

/// `n.toLocaleString()` for row counts (`2000` -> `"2,000"`).
pub fn format_row_count(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        let rem = digits.len() - i;
        if i > 0 && rem.is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// A paged slice of [`Line`]s and the footer metadata (`DiffViewer.tsx:42-129`,
/// CC 2.1.341).
#[derive(Clone, Debug, PartialEq)]
pub struct DiffPage<'a> {
    pub shown: &'a [Line],
    pub total: usize,
    pub hidden: usize,
    /// Show the `"Show 2,000 more"` button (`hidden > DIFF_ROW_PAGE`).
    pub show_more: bool,
    /// Append the slow-render warning before `"Show all"` (`hidden > 20_000`).
    pub warn_show_all: bool,
}

impl DiffPage<'_> {
    /// Summary text shown in `diff-truncated`.
    pub fn summary_text(&self) -> String {
        let mut s = format!(
            "Showing {} of {} rows.",
            format_row_count(self.shown.len()),
            format_row_count(self.total),
        );
        if self.warn_show_all {
            s.push_str(" Showing all of them can take a few seconds.");
        }
        s
    }

    /// Label for `diff-show-more`.
    pub fn show_more_label(&self) -> String {
        format!("Show {} more", format_row_count(DIFF_ROW_PAGE))
    }

    /// Label for `diff-show-all`.
    pub fn show_all_label(&self) -> String {
        format!("Show all {} rows", format_row_count(self.total))
    }
}

/// Slice `lines` to `limit` rows and compute footer state.
pub fn page_diff_rows(lines: &[Line], limit: usize) -> DiffPage<'_> {
    let shown = if lines.len() > limit {
        &lines[..limit]
    } else {
        lines
    };
    let hidden = lines.len().saturating_sub(shown.len());
    DiffPage {
        shown,
        total: lines.len(),
        hidden,
        show_more: hidden > DIFF_ROW_PAGE,
        warn_show_all: hidden > DIFF_SHOW_ALL_WARN_THRESHOLD,
    }
}

/// What the diff pane shows (DiffViewer.tsx:72): loading, the error, the
/// binary notice, "No textual changes.", or the rows (owned, or
/// [`diff_rows_view`]'s borrowed ones).
#[derive(Clone, Debug, PartialEq)]
pub enum DiffView<R = Vec<Line>, E = String> {
    Loading,
    Error(E),
    Binary,
    Empty,
    Rows(R),
}

/// The viewer's branches, in its order.
pub fn diff_view(diff: &str, binary: bool, loading: bool, error: Option<&str>) -> DiffView {
    let lines = parse_unified_diff(diff);
    match diff_rows_view(&lines, binary, loading, error) {
        DiffView::Loading => DiffView::Loading,
        DiffView::Error(e) => DiffView::Error(e.into()),
        DiffView::Binary => DiffView::Binary,
        DiffView::Empty => DiffView::Empty,
        DiffView::Rows(_) => DiffView::Rows(lines),
    }
}

/// [`diff_view`] of a parsed diff's `lines` (none: an empty diff).
pub fn diff_rows_view<'a>(
    lines: &'a [Line],
    binary: bool,
    loading: bool,
    error: Option<&'a str>,
) -> DiffView<&'a [Line], &'a str> {
    if loading {
        return DiffView::Loading;
    }
    if let Some(e) = error.filter(|e| !e.is_empty()) {
        return DiffView::Error(e);
    }
    if binary {
        return DiffView::Binary;
    }
    if lines.is_empty() {
        return DiffView::Empty;
    }
    DiffView::Rows(lines)
}
