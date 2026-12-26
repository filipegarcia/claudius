//! Math in the transcript (U05b): which TeX `components/chat/Markdown.tsx`
//! typesets, and RaTeX's layout of it. No GPUI here; the view's markdown
//! plugins ([`crate::view`]'s `math_view`) draw what this lays out.
//!
//! **What is math** (`Markdown.tsx` 431-443, 512-523). With `math` on
//! (assistant text, a plan, a subagent's text) and the text free of
//! pathological dollar runs ([`has_pathological_dollar_runs`]),
//! [`normalize_math_delimiters`] (`lib/shared/math-delimiters.ts`) rewrites
//! `\(…\)`, `\[…\]` and Pandoc-rule `$…$` to `$$`, and remark-math parses
//! with `singleDollarTextMath: false`: `$$…$$` in a paragraph is inline,
//! a `$$` fence on its own lines is display, and rehype-katex also typesets
//! a ```` ```math ```` fence as display. A lone `$` is never math.
//!
//! gpui-base parses with `markdown-rs`'s math on and single dollars on,
//! with no public way to turn single dollars off. Its unclaimed math spans
//! fall back to their source, so [`claim`] declines a `$…$` node; and
//! [`escape_lone_dollars`] escapes a lone `$` whose would-be span holds
//! markup (a `$$` formula, code, a backslash, emphasis…), which the fallback
//! can't restore across the span's edges. A plain `$5 and $10` keeps its
//! source as typed (a select-all copies the source).
//!
//! **Layout** is RaTeX (KaTeX's parser, layout rules and fonts in Rust,
//! MIT; the fonts OFL-1.1): parse → layout → display list, in em of the
//! math font, which is KaTeX's 1.21× the text ([`KATEX_SCALE`]).
//! [`svg`] draws the list as an SVG with the glyph outlines embedded.
//! [`layout`]'s box is KaTeX's, the one the text line holds; the raster may
//! reach past it, where KaTeX's ink overflows its box (U05z7).
//!
//! Recorded from the TS by `rust/scripts/markdown-math-golden.mjs`
//! (`tests/math_golden.rs`).

use gpui_kit::component::text::markdown_ast as mdast;
use ratex_layout::{
    LayoutOptions, layout as ratex_layout, to_display_list_with_shift, validate_layout,
};
use ratex_svg::{SvgOptions, render_to_svg};
use ratex_types::{Color, DisplayList, MathStyle};

use crate::prepass::{index_of, map_prose_segments, space};

mod line;

pub use line::LineFonts;

/// KaTeX's `.katex { font-size: 1.21em }`.
pub const KATEX_SCALE: f32 = 1.21;

/// `MAX_LONG_DOLLAR_RUNS` (`math-delimiters.ts` 318).
pub const MAX_LONG_DOLLAR_RUNS: usize = 16;

/// The largest side of a formula's raster, in device pixels. KaTeX caps
/// every user size at `maxSize: 20` em; RaTeX has no such cap, so a formula
/// past this shows as an error instead of allocating a giant image.
pub const MAX_RASTER_PX: f32 = 8192.;

const DOLLAR: u16 = b'$' as u16;
const BACKSLASH: u16 = b'\\' as u16;
const BACKTICK: u16 = b'`' as u16;
const NEWLINE: u16 = b'\n' as u16;

fn unit(c: u8) -> u16 {
    u16::from(c)
}

/// `isWordChar` (`math-delimiters.ts` 54): `/[A-Za-z0-9_]/`; out of range
/// is not.
fn word(u: Option<u16>) -> bool {
    u.and_then(|u| u8::try_from(u).ok())
        .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// `isSpace` (`math-delimiters.ts` 55): out of range counts as a space.
fn spc(u: Option<u16>) -> bool {
    u.is_none_or(space)
}

fn js_trim16(s: &[u16]) -> &[u16] {
    let is = |u: &u16| space(*u);
    let start = s.iter().position(|u| !is(u)).unwrap_or(s.len());
    let end = s.iter().rposition(|u| !is(u)).map_or(start, |e| e + 1);
    &s[start..end]
}

/// `text.lastIndexOf("\n", from)` over code units (`from` may be -1, which
/// JS clamps to 0).
fn last_newline(text: &[u16], from: isize) -> Option<usize> {
    let from = usize::try_from(from.max(0)).ok()?;
    (0..=from.min(text.len().checked_sub(1)?))
        .rev()
        .find(|&p| text[p] == NEWLINE)
}

/// The start of the line holding `index` (`lastIndexOf("\n", index - 1) + 1`).
fn line_start(text: &[u16], index: usize) -> usize {
    last_newline(text, index as isize - 1).map_or(0, |p| p + 1)
}

/// `containerPrefix` (`math-delimiters.ts` 63-68): the line's leading
/// `[ \t]*(?:>[ \t]?)*`, plus the width of a list marker after it as spaces.
fn container_prefix(text: &[u16], index: usize) -> Vec<u16> {
    let line = &text[line_start(text, index)..index];
    let is_blank = |u: u16| u == unit(b' ') || u == unit(b'\t');
    let mut i = line.iter().take_while(|&&u| is_blank(u)).count();
    while line.get(i) == Some(&unit(b'>')) {
        i += 1;
        if line.get(i).is_some_and(|&u| is_blank(u)) {
            i += 1;
        }
    }
    let mut out = line[..i].to_vec();
    let marker = match line.get(i) {
        Some(&u) if u == unit(b'-') || u == unit(b'*') || u == unit(b'+') => Some(1),
        Some(&u) if (unit(b'0')..=unit(b'9')).contains(&u) => {
            let d = line[i..]
                .iter()
                .take_while(|&&u| (unit(b'0')..=unit(b'9')).contains(&u))
                .count();
            let closes = line
                .get(i + d)
                .is_some_and(|&u| u == unit(b'.') || u == unit(b')'));
            (d <= 9 && closes).then_some(d + 1)
        }
        _ => None,
    };
    if let Some(m) = marker {
        let gap = line[i + m..].iter().take_while(|&&u| is_blank(u)).count();
        if gap > 0 {
            out.extend(std::iter::repeat_n(unit(b' '), m + gap));
        }
    }
    out
}

/// `looksLikeTex` (`math-delimiters.ts` 80-82).
fn looks_like_tex(body: &[u16]) -> bool {
    let has = |set: &[u8]| body.iter().any(|&u| set.iter().any(|&c| u == unit(c)));
    has(b"\\^_{}=")
        || (has(b"+-*/<>|")
            && body
                .iter()
                .any(|&u| u8::try_from(u).is_ok_and(|b| b.is_ascii_alphabetic())))
}

/// `stripQuoteMarkers` (`math-delimiters.ts` 89-92): drops `depth` leading
/// `/^[ \t]*>[ \t]?/`s.
fn strip_quote_markers(mut line: &[u16], depth: usize) -> &[u16] {
    let is_blank = |u: &u16| *u == unit(b' ') || *u == unit(b'\t');
    for _ in 0..depth {
        let lead = line.iter().take_while(|u| is_blank(u)).count();
        if line.get(lead) != Some(&unit(b'>')) {
            break;
        }
        let mut end = lead + 1;
        if line.get(end).is_some_and(is_blank) {
            end += 1;
        }
        line = &line[end..];
    }
    line
}

fn split_lines(s: &[u16]) -> Vec<&[u16]> {
    s.split(|&u| u == NEWLINE).collect()
}

fn join_lines(lines: &[Vec<u16>]) -> Vec<u16> {
    let mut out = Vec::new();
    for (k, l) in lines.iter().enumerate() {
        if k > 0 {
            out.push(NEWLINE);
        }
        out.extend_from_slice(l);
    }
    out
}

/// `normalizeProse` (`math-delimiters.ts` 118-208).
fn normalize_prose(prose: &str) -> String {
    let text: Vec<u16> = prose.encode_utf16().collect();
    let n = text.len();
    let at = |p: usize| text.get(p).copied();
    let dd = [DOLLAR, DOLLAR];
    let mut out: Vec<u16> = Vec::with_capacity(n + 16);
    let mut i = 0;
    while i < n {
        let ch = text[i];
        if ch == BACKTICK {
            let end = crate::prepass::inline_code_end(&text, i);
            out.extend_from_slice(&text[i..end]);
            i = end;
            continue;
        }
        if ch == BACKSLASH {
            let next = at(i + 1);
            let bracket = next == Some(unit(b'['));
            if bracket || next == Some(unit(b'(')) {
                let closer = [BACKSLASH, unit(if bracket { b']' } else { b')' })];
                let end = index_of(&text, &closer, i + 2);
                let indent = container_prefix(&text, i);
                let depth = indent.iter().filter(|&&u| u == unit(b'>')).count();
                let body: Vec<u16> = match end {
                    None => Vec::new(),
                    Some(end) => {
                        let lines: Vec<Vec<u16>> = split_lines(&text[i + 2..end])
                            .into_iter()
                            .enumerate()
                            .map(|(k, l)| {
                                if k == 0 {
                                    l.to_vec()
                                } else {
                                    strip_quote_markers(l, depth).to_vec()
                                }
                            })
                            .collect();
                        join_lines(&lines)
                    }
                };
                if let Some(end) = end
                    && !js_trim16(&body).is_empty()
                    && looks_like_tex(&body)
                    && (bracket || !body.contains(&NEWLINE))
                {
                    if bracket {
                        let ls = line_start(&text, i);
                        let at_line_start = text[ls..i]
                            .iter()
                            .all(|&u| u == unit(b' ') || u == unit(b'\t'));
                        let lines: Vec<Vec<u16>> = split_lines(js_trim16(&body))
                            .into_iter()
                            .map(|l| {
                                let mut v = indent.clone();
                                v.extend_from_slice(js_trim16(l));
                                v
                            })
                            .collect();
                        if !at_line_start {
                            out.push(NEWLINE);
                            out.extend_from_slice(&indent);
                        }
                        out.extend_from_slice(&dd);
                        out.push(NEWLINE);
                        out.extend(join_lines(&lines));
                        out.push(NEWLINE);
                        out.extend_from_slice(&indent);
                        out.extend_from_slice(&dd);
                        i = end + 2;
                        // The closing fence must end its line.
                        if i < n && text[i] != NEWLINE {
                            out.push(NEWLINE);
                            out.extend_from_slice(&indent);
                        }
                    } else {
                        out.extend_from_slice(&dd);
                        out.extend_from_slice(js_trim16(&body));
                        out.extend_from_slice(&dd);
                        i = end + 2;
                    }
                    continue;
                }
            }
            // Any other backslash escape stays a pair (`\$`, `\\`, `\*` …).
            out.extend_from_slice(&text[i..(i + 2).min(n)]);
            i += 2;
            continue;
        }
        if ch == DOLLAR {
            // `$$…$$` (inline or a fenced block) is already remark-math syntax.
            if at(i + 1) == Some(DOLLAR) {
                match index_of(&text, &dd, i + 2) {
                    None => {
                        out.extend_from_slice(&text[i..]);
                        i = n;
                    }
                    Some(end) => {
                        out.extend_from_slice(&text[i..end + 2]);
                        i = end + 2;
                    }
                }
                continue;
            }
            // Single `$`: promote only when it passes the Pandoc-style rule,
            // and never for a shell expansion (`${VAR}`, `$(cmd)`).
            let prev = i.checked_sub(1).and_then(at);
            let next = at(i + 1);
            if !spc(next) && !word(prev) && next != Some(unit(b'{')) && next != Some(unit(b'(')) {
                let mut j = i + 1;
                let mut close = None;
                while j < n && text[j] != NEWLINE {
                    if text[j] == BACKSLASH {
                        j += 2;
                        continue;
                    }
                    if text[j] == DOLLAR {
                        if at(j + 1) != Some(DOLLAR) {
                            close = Some(j);
                        }
                        break;
                    }
                    j += 1;
                }
                if let Some(c) = close
                    && !spc(at(c - 1))
                    && !word(at(c + 1))
                    && at(c + 1) != Some(DOLLAR)
                {
                    out.extend_from_slice(&dd);
                    out.extend_from_slice(&text[i + 1..c]);
                    out.extend_from_slice(&dd);
                    i = c + 1;
                    continue;
                }
            }
            out.push(DOLLAR);
            i += 1;
            continue;
        }
        out.push(ch);
        i += 1;
    }
    String::from_utf16_lossy(&out)
}

/// `normalizeMathDelimiters` (`math-delimiters.ts` 241-244): every math
/// delimiter in `markdown` as remark-math's `$$`, code left alone. The input
/// as it is when it has no candidate delimiter.
pub fn normalize_math_delimiters(markdown: &str) -> String {
    if !(markdown.contains('$') || markdown.contains("\\[") || markdown.contains("\\(")) {
        return markdown.to_owned();
    }
    map_prose_segments(markdown, normalize_prose)
}

/// `hasPathologicalDollarRuns` (`math-delimiters.ts` 320-335): more than
/// [`MAX_LONG_DOLLAR_RUNS`] runs of three or more `$`.
pub fn has_pathological_dollar_runs(text: &str) -> bool {
    let b = text.as_bytes();
    let (mut runs, mut i) = (0, 0);
    while i < b.len() {
        if b[i] != b'$' {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < b.len() && b[j] == b'$' {
            j += 1;
        }
        if j - i >= 3 {
            runs += 1;
            if runs > MAX_LONG_DOLLAR_RUNS {
                return true;
            }
        }
        i = j;
    }
    false
}

/// The `$` run's length from `i`.
fn dollar_run(text: &[u16], i: usize) -> usize {
    text[i..].iter().take_while(|&&u| u == DOLLAR).count()
}

/// Whether `text[i..]` is a blank line's end: the paragraph stops there.
fn blank_line_after(text: &[u16], nl: usize) -> bool {
    let rest = &text[nl + 1..];
    let k = rest
        .iter()
        .take_while(|&&u| u == unit(b' ') || u == unit(b'\t'))
        .count();
    rest.get(k).is_none_or(|&u| u == NEWLINE)
}

/// The next run of exactly `len` `$` at or after `from`, within the
/// paragraph.
fn next_run(text: &[u16], from: usize, len: usize) -> Option<usize> {
    let mut j = from;
    while j < text.len() {
        let u = text[j];
        if u == NEWLINE && blank_line_after(text, j) {
            return None;
        }
        if u == DOLLAR {
            let r = dollar_run(text, j);
            if r == len {
                return Some(j);
            }
            j += r;
            continue;
        }
        j += 1;
    }
    None
}

/// A `$$` fence opening a display block: only blanks / `>` before it on
/// its line, and no `$` after it there.
fn opens_flow(text: &[u16], i: usize, run: usize) -> bool {
    let ls = line_start(text, i);
    let lead_ok = text[ls..i]
        .iter()
        .all(|&u| u == unit(b' ') || u == unit(b'\t') || u == unit(b'>'));
    let rest = &text[i + run..];
    let eol = rest
        .iter()
        .position(|&u| u == NEWLINE)
        .unwrap_or(rest.len());
    lead_ok && !rest[..eol].contains(&DOLLAR)
}

/// One past the display block a `$$` fence of `run` at `i` opens: the end
/// of its closing fence line, or the end of the text.
fn flow_end(text: &[u16], i: usize, run: usize) -> usize {
    let mut p = text[i..]
        .iter()
        .position(|&u| u == NEWLINE)
        .map_or(text.len(), |e| i + e);
    while p < text.len() {
        let start = p + 1;
        let end = text[start..]
            .iter()
            .position(|&u| u == NEWLINE)
            .map_or(text.len(), |e| start + e);
        let line = &text[start..end];
        let body: Vec<u16> = line.iter().copied().filter(|&u| u != unit(b'>')).collect();
        let t = js_trim16(&body);
        if t.len() >= run && t.iter().all(|&u| u == DOLLAR) {
            return end;
        }
        p = end;
    }
    text.len()
}

/// Bytes that start inline markup (gpui-base's `may_hold_inline_markup`),
/// and `$` (a `$$` formula inside the span).
fn markup(u: u16) -> bool {
    u8::try_from(u).is_ok_and(|b| {
        matches!(
            b,
            b'<' | b'*' | b'_' | b'[' | b']' | b'`' | b'~' | b'\\' | b'!' | b'&' | b'$'
        )
    })
}

/// The whitespace-delimited token around `i` looks like a URL.
fn in_url(text: &[u16], i: usize) -> bool {
    let mut s = i;
    while s > 0 && !space(text[s - 1]) {
        s -= 1;
    }
    let mut e = i;
    while e < text.len() && !space(text[e]) {
        e += 1;
    }
    let tok = String::from_utf16_lossy(&text[s..e]).to_ascii_lowercase();
    tok.contains("://") || tok.trim_start_matches(['<', '(']).starts_with("www.")
}

/// [`escape_lone_dollars`] over one prose run.
fn escape_prose(prose: &str) -> String {
    let text: Vec<u16> = prose.encode_utf16().collect();
    let n = text.len();
    let mut out: Vec<u16> = Vec::with_capacity(n + 4);
    let mut i = 0;
    while i < n {
        let ch = text[i];
        if ch == BACKTICK {
            let end = crate::prepass::inline_code_end(&text, i);
            out.extend_from_slice(&text[i..end]);
            i = end;
            continue;
        }
        if ch == BACKSLASH {
            out.extend_from_slice(&text[i..(i + 2).min(n)]);
            i += 2;
            continue;
        }
        if ch != DOLLAR {
            out.push(ch);
            i += 1;
            continue;
        }
        let run = dollar_run(&text, i);
        if run >= 2 {
            // A formula (inline, or a display block) is copied whole; an
            // unclosed run is literal.
            let end = if opens_flow(&text, i, run) {
                flow_end(&text, i, run)
            } else {
                next_run(&text, i + run, run).map_or(i + run, |c| c + run)
            };
            out.extend_from_slice(&text[i..end]);
            i = end;
            continue;
        }
        // A lone `$`: markdown-rs pairs it with the paragraph's next lone
        // `$`. A plain span falls back to its source as typed; one holding
        // markup would lose it at the span's edges, so it isn't opened.
        match next_run(&text, i + 1, 1) {
            Some(c) if text[i + 1..c].iter().any(|&u| markup(u)) && !in_url(&text, i) => {
                out.extend_from_slice(&[BACKSLASH, DOLLAR]);
                i += 1;
            }
            Some(c) => {
                out.extend_from_slice(&text[i..=c]);
                i = c + 1;
            }
            None => {
                out.push(DOLLAR);
                i += 1;
            }
        }
    }
    String::from_utf16_lossy(&out)
}

/// Escapes the lone `$`s gpui-base's parser (single-dollar math on) would
/// pair into a span that holds markup, so the text parses as remark-math
/// (`singleDollarTextMath: false`) parses it. Code, `$$` formulas and URLs
/// are left alone; text without a lone `$` is returned as it is.
pub fn escape_lone_dollars(markdown: &str) -> String {
    if !markdown.contains('$') {
        return markdown.to_owned();
    }
    map_prose_segments(markdown, escape_prose)
}

/// [`escape_all_dollars`] over one prose run.
fn escape_all_prose(prose: &str) -> String {
    let text: Vec<u16> = prose.encode_utf16().collect();
    let n = text.len();
    let mut out: Vec<u16> = Vec::with_capacity(n + 8);
    let mut i = 0;
    while i < n {
        let ch = text[i];
        if ch == BACKTICK {
            let end = crate::prepass::inline_code_end(&text, i);
            out.extend_from_slice(&text[i..end]);
            i = end;
            continue;
        }
        if ch == BACKSLASH {
            out.extend_from_slice(&text[i..(i + 2).min(n)]);
            i += 2;
            continue;
        }
        if ch == DOLLAR {
            out.push(BACKSLASH);
        }
        out.push(ch);
        i += 1;
    }
    String::from_utf16_lossy(&out)
}

/// Every `$` outside code escaped: with math off (pathological dollar
/// runs) remark-math isn't in the pipeline and every dollar is text, while
/// gpui-base's parser has math on (an unclaimed `$$` block would be a code
/// block).
pub fn escape_all_dollars(markdown: &str) -> String {
    if !markdown.contains('$') {
        return markdown.to_owned();
    }
    map_prose_segments(markdown, escape_all_prose)
}

/// A markdown text for a `<Markdown math>` block: the TS pre-pass's output
/// with [`escape_lone_dollars`] after it, and whether math is on. Past the
/// pathological dollar runs math is off and every `$` is text
/// ([`escape_all_dollars`]).
pub fn prepare(text: &str) -> (String, bool) {
    if has_pathological_dollar_runs(text) {
        return (escape_all_dollars(text), false);
    }
    if !text.contains('$') && !text.contains("\\[") && !text.contains("\\(") {
        return (text.to_owned(), true);
    }
    (escape_lone_dollars(&normalize_math_delimiters(text)), true)
}

/// A formula the markdown typesets.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Formula {
    pub tex: String,
    pub display: bool,
}

/// What rehype-katex typesets: remark-math's inline `$$…$$` (or longer
/// runs, never one `$`), its `$$` blocks, and a ```` ```math ```` fence.
/// `source` is the node's markdown source.
pub fn claim(node: &mdast::Node, source: Option<&str>) -> Option<Formula> {
    match node {
        mdast::Node::InlineMath(m) if source.is_some_and(|s| s.starts_with("$$")) => {
            Some(Formula {
                tex: m.value.clone(),
                display: false,
            })
        }
        mdast::Node::Math(m) => Some(Formula {
            tex: m.value.clone(),
            display: true,
        }),
        mdast::Node::Code(c) if c.lang.as_deref() == Some("math") => Some(Formula {
            tex: c.value.clone(),
            display: true,
        }),
        _ => None,
    }
}

/// A laid-out formula, in em of the math font: KaTeX's box, which the text
/// line holds, and the raster's extent, which may reach past it (U05z7,
/// U05z7a).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    /// KaTeX's box width (the advance): what the text line holds (`0.0` for
    /// a standalone `\mathllap{x}` / `\mathrlap{x}` / `\mathclap{x}`,
    /// U05z7a).
    pub width: f64,
    /// KaTeX's box above the baseline and below it (its `.strut`): what
    /// the line holds.
    pub height: f64,
    pub depth: f64,
    /// How far the raster reaches left of the box's left edge (the shift
    /// `to_display_list_with_shift` applied so left-overhanging ink stays
    /// inside the raster, U05z7a), and the raster's full width.
    pub ink_left: f64,
    pub ink_width: f64,
    /// The raster above the baseline and below it: the box, grown to the
    /// ink RaTeX draws past it (`\smash`'s body, a one-symbol `\mathop`
    /// moved by CSS `top`, `\cancel`'s stroke), never less than the box.
    /// KaTeX's spans don't clip, so that ink paints over the lines around
    /// the formula without making its line taller.
    pub ink_height: f64,
    pub ink_depth: f64,
    /// The fonts of the glyphs on the formula's own line, at their sizes:
    /// each brings its strut to a display block's line (U05z7b).
    pub line_fonts: LineFonts,
}

impl Metrics {
    /// A display formula's line in Chromium at `px` px per em of the math
    /// font: px above the baseline and below, KaTeX's box or the struts on
    /// its line, whichever reaches further (U05z7b, [`line`]).
    pub fn display_line(&self, px: f64) -> (f64, f64) {
        let (above, below) = line::struts(&self.line_fonts, px);
        ((self.height * px).max(above), (self.depth * px).max(below))
    }
}

/// The environments KaTeX 0.19 allows only in display mode
/// (`validateAmsEnvironmentContext`, and `CD`'s).
const DISPLAY_ONLY: &[&str] = &[
    "align",
    "align*",
    "alignat",
    "alignat*",
    "split",
    "gather",
    "gather*",
    "equation",
    "equation*",
    "CD",
];

/// What KaTeX, as `Markdown.tsx` configures it, throws on and RaTeX
/// accepts: mhchem's `\ce` and `\pu` (KaTeX's contrib extension, which the
/// app doesn't load), and inline `\tag` and display-only environments. The
/// scan reads control words as KaTeX's lexer does (`\\ce` is a line
/// break, a `%` comment runs to the end of its line).
fn katex_rejects(tex: &str, display: bool) -> Option<String> {
    let b = tex.as_bytes();
    let n = b.len();
    let mut i = 0;
    while i < n {
        match b[i] {
            b'%' => {
                i = tex[i..].find('\n').map_or(n, |e| i + e);
            }
            b'\\' => {
                let start = i + 1;
                let mut end = start;
                while end < n && b[end].is_ascii_alphabetic() {
                    end += 1;
                }
                if end == start {
                    i = start + 1;
                    continue;
                }
                let word = &tex[start..end];
                i = end;
                match word {
                    "ce" | "pu" => return Some(format!("Undefined control sequence: \\{word}")),
                    "tag" if !display => {
                        return Some("\\tag works only in display equations".into());
                    }
                    "begin" if !display => {
                        let rest = tex[end..].trim_start();
                        let env = rest
                            .strip_prefix('{')
                            .and_then(|r| r.split_once('}'))
                            .map(|(env, _)| env.trim());
                        if let Some(env) = env.filter(|e| DISPLAY_ONLY.contains(e)) {
                            return Some(format!("{{{env}}} can be used only in display mode."));
                        }
                    }
                    _ => {}
                }
            }
            _ => i += 1,
        }
    }
    None
}

/// RaTeX's display list for `tex` and the formula's [`Metrics`], or
/// KaTeX-style error text. A panic in RaTeX is an error too (the text comes
/// from a model).
///
/// The box is RaTeX's layout box, KaTeX's. `to_display_list` grows the
/// list (the raster) to hold ink past that box: it moves the items down by
/// the ink above the box, so the list's baseline is at its `height`, and
/// only ever grows its height and depth.
fn display_list(tex: &str, display: bool, color: Color) -> Result<(DisplayList, Metrics), String> {
    if let Some(e) = katex_rejects(tex, display) {
        return Err(format!("ParseError: {e}"));
    }
    let tex = tex.to_owned();
    std::panic::catch_unwind(move || {
        let nodes = ratex_parser::parse(&tex).map_err(|e| format!("ParseError: {e}"))?;
        let opts = LayoutOptions {
            style: if display {
                MathStyle::Display
            } else {
                MathStyle::Text
            },
            color,
            ..Default::default()
        };
        let lbox = ratex_layout(&nodes, &opts);
        validate_layout(&lbox)?;
        let (list, shift_x) = to_display_list_with_shift(&lbox);
        let m = Metrics {
            width: lbox.width,
            height: lbox.height,
            depth: lbox.depth,
            ink_left: shift_x,
            ink_width: list.width,
            ink_height: list.height,
            ink_depth: list.depth,
            line_fonts: line::line_fonts(&lbox),
        };
        let finite = [
            m.width,
            m.height,
            m.depth,
            m.ink_left,
            m.ink_width,
            m.ink_height,
            m.ink_depth,
        ]
        .iter()
        .all(|v| v.is_finite());
        if !finite {
            return Err("Layout error: not a finite size".to_owned());
        }
        Ok((list, m))
    })
    .unwrap_or_else(|_| Err("Layout error: RaTeX panicked".to_owned()))
}

/// The box of `tex` and its raster's extent, or the error KaTeX-style
/// options show as source.
pub fn layout(tex: &str, display: bool) -> Result<Metrics, String> {
    display_list(tex, display, Color::BLACK).map(|(_, m)| m)
}

/// `tex` as an SVG `font_px` per em (device pixels: the window's scale
/// times the math font), drawn in `rgba` (0–1) where the TeX sets no color.
/// The SVG is the raster: [`Metrics::ink_width`] wide (drawn at
/// `-[`Metrics::ink_left`]`), [`Metrics::ink_height`] above the baseline
/// and [`Metrics::ink_depth`] below it.
pub fn svg(tex: &str, display: bool, font_px: f64, rgba: [f32; 4]) -> Result<String, String> {
    let [r, g, b, a] = rgba;
    let (list, _) = display_list(tex, display, Color::new(r, g, b, a))?;
    let w = list.width * font_px;
    let h = (list.height + list.depth) * font_px;
    if w > f64::from(MAX_RASTER_PX) || h > f64::from(MAX_RASTER_PX) {
        return Err("Formula too large".to_owned());
    }
    Ok(render_to_svg(
        &list,
        &SvgOptions {
            font_size: font_px,
            padding: 0.0,
            embed_glyphs: true,
            ..Default::default()
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pandoc_rule_promotes_math_and_leaves_prices() {
        assert_eq!(normalize_math_delimiters("$x^2$ and $5"), "$$x^2$$ and $5");
        assert_eq!(normalize_math_delimiters("$5 and $10"), "$5 and $10");
        assert_eq!(normalize_math_delimiters("${A}/$(b)"), "${A}/$(b)");
        assert_eq!(normalize_math_delimiters("\\(a+b\\)"), "$$a+b$$");
        assert_eq!(normalize_math_delimiters("\\[x=1\\]"), "$$\nx=1\n$$");
        assert_eq!(normalize_math_delimiters("\\[Done\\]"), "\\[Done\\]");
    }

    #[test]
    fn a_lone_dollar_span_holding_markup_is_escaped() {
        assert_eq!(escape_lone_dollars("$5 and $10"), "$5 and $10");
        assert_eq!(escape_lone_dollars("$a $$b$$ c$"), "\\$a $$b$$ c$");
        assert_eq!(escape_lone_dollars("**$5** or $6"), "**\\$5** or $6");
        assert_eq!(escape_lone_dollars("`$a` $b"), "`$a` $b");
        assert_eq!(escape_lone_dollars("$$\n$x$ *y*\n$$"), "$$\n$x$ *y*\n$$");
        assert_eq!(escape_lone_dollars("$a\n\n*b* $"), "$a\n\n*b* $");
        // After a display block's closing fence the text is prose again.
        assert_eq!(
            escape_lone_dollars("$$\n$x$ *y*\n$$\nafter $f *g* h$"),
            "$$\n$x$ *y*\n$$\nafter \\$f *g* h$"
        );
    }

    #[test]
    fn a_dollar_in_a_url_is_left_alone() {
        let url = "see https://x.com/$a *b* $c";
        assert_eq!(escape_lone_dollars(url), url);
        assert_eq!(escape_lone_dollars("see $a *b* $c"), "see \\$a *b* $c");
    }

    #[test]
    fn math_off_escapes_every_dollar_outside_code() {
        let text = format!("{}`$x$` $$y$$\n```\n$z$\n```", "$$$ ".repeat(17));
        let (out, on) = prepare(&text);
        assert!(!on);
        assert!(out.ends_with("`$x$` \\$\\$y\\$\\$\n```\n$z$\n```"), "{out}");
        assert_eq!(escape_all_dollars("no dollars"), "no dollars");
    }

    #[test]
    fn what_katex_rejects_and_ratex_accepts_is_an_error() {
        let rejects = |tex, display| katex_rejects(tex, display).is_some();
        assert!(rejects(r"\ce{H2O}", true));
        assert!(rejects(r"x + \pu{1 m}", false));
        assert!(!rejects(r"a \\ce", true), "a line break, then ce");
        assert!(!rejects("a % \\ce{x}\nb", true), "a comment");
        assert!(!rejects(r"\cent \put", false));
        assert!(rejects(r"x \tag{1}", false));
        assert!(!rejects(r"x \tag{1}", true));
        assert!(rejects(r"\begin {align*} a \end{align*}", false));
        assert!(rejects(r"\begin{CD} A \end{CD}", false));
        assert!(!rejects(r"\begin{align} a \end{align}", true));
        assert!(!rejects(r"\begin{aligned} a \end{aligned}", false));
        assert!(!rejects(r"\begin{pmatrix} a \end{pmatrix}", false));
        assert_eq!(
            layout(r"\ce{H2O}", true),
            Err(r"ParseError: Undefined control sequence: \ce".to_owned())
        );
    }

    #[test]
    fn pathological_runs_turn_math_off() {
        assert!(!has_pathological_dollar_runs(&"$$$ ".repeat(16)));
        assert!(has_pathological_dollar_runs(&"$$$ ".repeat(17)));
        assert!(!prepare(&"$$$ ".repeat(17)).1);
    }

    #[test]
    fn layout_and_errors() {
        let m = layout("\\frac{a}{b}", true).expect("lays out");
        assert!(m.width > 0.3 && m.height > 0.5 && m.depth > 0.3, "{m:?}");
        assert!(layout("\\frac{1}{", false).is_err());
        let s = svg("x", false, 20.0, [1.0, 0.0, 0.0, 1.0]).expect("draws");
        assert!(s.starts_with("<svg"), "{s}");
        // KaTeX caps a size at `maxSize: 20` em; RaTeX doesn't, so a
        // giant box is an error, not a giant raster.
        assert!(svg("\\rule{1em}{100em}", true, 20.0, [0.0; 4]).is_ok());
        let tall = svg("\\rule{1em}{1000em}", true, 20.0, [0.0; 4]);
        assert_eq!(tall, Err("Formula too large".to_owned()));
        assert!(layout("\\rule{1em}{1000em}", true).is_ok());
    }

    #[test]
    fn zero_width_laps_report_box_width_and_ink_overhang() {
        let llap = layout(r"\mathllap{x}", false).expect("llap");
        assert_eq!(llap.width, 0.0);
        assert!((llap.ink_width - 0.5715).abs() < 0.001, "{llap:?}");
        assert!((llap.ink_left - llap.ink_width).abs() < 1e-6, "{llap:?}");

        let rlap = layout(r"\mathrlap{x}", false).expect("rlap");
        assert_eq!(rlap.width, 0.0);
        assert!((rlap.ink_width - 0.5715).abs() < 0.001, "{rlap:?}");
        assert_eq!(rlap.ink_left, 0.0);

        let clap = layout(r"\mathclap{x}", false).expect("clap");
        assert_eq!(clap.width, 0.0);
        assert!((clap.ink_width - 0.5715).abs() < 0.001, "{clap:?}");
        assert!(
            (clap.ink_left - clap.ink_width / 2.0).abs() < 1e-6,
            "{clap:?}"
        );

        let plain = layout("x + y", false).expect("x + y");
        assert!(plain.width > 0.0);
        assert_eq!(plain.ink_width, plain.width);
        assert_eq!(plain.ink_left, 0.0);
    }
}
