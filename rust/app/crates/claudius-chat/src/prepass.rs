//! The markdown renderer's pure pre-passes (`components/chat/Markdown.tsx`
//! 512-523, `SystemPill.tsx` 383), ported from the shared TS modules:
//!
//! - `lib/shared/user-asterisks.ts` as [`keep_literal_asterisks`] (the
//!   user's own prompt keeps `2*3*4` and `src/**/*.ts` as typed);
//! - `lib/shared/lone-backslash.ts` as [`preserve_lone_backslashes`] (a lone
//!   `\` in `"\"` / `(\)` and a Windows path's `\.claude` / `\__tests__`
//!   stay visible);
//! - `lib/shared/markdown-nesting.ts` as [`is_markdown_too_deep`] (past 64
//!   levels of lists or quotes the text shows as plain text);
//! - `lib/shared/compact-summary-tools.ts` as
//!   [`split_compact_summary_tools`] (the compaction summary's
//!   `<tools-used-before-summary>` tag line);
//! - their shared segmenter, [`map_prose_segments`] and [`inline_code_end`]
//!   from `lib/shared/math-delimiters.ts`.
//!
//! The asterisk and backslash passes index UTF-16 code units, as the TS
//! does with `text[i]`: an astral character is two units, neither of them a
//! letter, digit or space. They work on `encode_utf16` and only ever insert
//! ASCII between whole units, so the result is valid UTF-8 again.
//!
//! Recorded from the TS by `rust/scripts/markdown-prepass-golden.mjs`
//! (`tests/prepass_golden.rs`).

use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory as _};

/// JS `\s` (and `String.prototype.trim`'s set): WhiteSpace + LineTerminator.
fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\u{9}' | '\u{a}' | '\u{b}' | '\u{c}' | '\u{d}' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// `s.trim()`.
fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

const BACKTICK: u16 = b'`' as u16;
const BACKSLASH: u16 = b'\\' as u16;
const STAR: u16 = b'*' as u16;
const UNDERSCORE: u16 = b'_' as u16;
const NEWLINE: u16 = b'\n' as u16;

/// The code unit as an ASCII byte, if it is one.
fn ascii(u: Option<&u16>) -> Option<u8> {
    u.and_then(|&u| u8::try_from(u).ok()).filter(u8::is_ascii)
}

/// `/\s/.test(unit)`: a surrogate is never whitespace.
pub(crate) fn space(u: u16) -> bool {
    char::from_u32(u32::from(u)).is_some_and(is_js_space)
}

/// `/[\p{L}\p{N}]/u.test(unit)`: a lone surrogate is neither.
fn alnum(u: u16) -> bool {
    char::from_u32(u32::from(u)).is_some_and(|c| {
        matches!(
            c.general_category_group(),
            GeneralCategoryGroup::Letter | GeneralCategoryGroup::Number
        )
    })
}

/// `text.indexOf(needle, from)` over code units.
pub(crate) fn index_of(text: &[u16], needle: &[u16], from: usize) -> Option<usize> {
    if needle.is_empty() {
        return Some(from.min(text.len()));
    }
    let last = text.len().checked_sub(needle.len())?;
    (from..=last).find(|&p| text[p..p + needle.len()] == *needle)
}

/// `inlineCodeEnd` (`math-delimiters.ts` 97-112): one past the inline code
/// span opening at `i` (a run of backticks), or one past the opening run
/// when nothing closes it (an unmatched run stays literal).
pub fn inline_code_end(text: &[u16], i: usize) -> usize {
    let n = text.len();
    let mut run = 1;
    while text.get(i + run) == Some(&BACKTICK) {
        run += 1;
    }
    let fence = vec![BACKTICK; run];
    let mut search = i + run;
    while search < n {
        let Some(at) = index_of(text, &fence, search) else {
            break;
        };
        let mut len = run;
        while text.get(at + len) == Some(&BACKTICK) {
            len += 1;
        }
        if len == run {
            return at + run;
        }
        search = at + len;
    }
    i + run
}

/// `isBlank` (`math-delimiters.ts` 221): `/^[ \t]*$/`.
fn is_blank_line(line: &str) -> bool {
    line.bytes().all(|b| b == b' ' || b == b'\t')
}

/// `indentColumns` (`math-delimiters.ts` 224-232): tabs advance to the next
/// multiple of 4.
fn indent_columns(line: &str) -> usize {
    let mut col = 0;
    for b in line.bytes() {
        match b {
            b' ' => col += 1,
            b'\t' => col += 4 - (col % 4),
            _ => break,
        }
    }
    col
}

/// `LIST_ITEM_RE` (`math-delimiters.ts` 220):
/// `/^ {0,3}(?:[-*+]|\d{1,9}[.)])(?:[ \t]|$)/`.
fn is_list_item(line: &str) -> bool {
    let b = line.as_bytes();
    let k = b.iter().take_while(|&&c| c == b' ').count();
    if k > 3 {
        return false;
    }
    let mut i = k;
    match b.get(i) {
        Some(b'-' | b'*' | b'+') => i += 1,
        Some(c) if c.is_ascii_digit() => {
            let d = b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
            if d > 9 || !matches!(b.get(i + d), Some(b'.' | b')')) {
                return false;
            }
            i += d + 1;
        }
        _ => return false,
    }
    matches!(b.get(i), None | Some(b' ' | b'\t'))
}

/// `FENCE_RE` (`math-delimiters.ts` 48), `/^\s*(`{3,}|~{3,})/`: the run's
/// byte range.
fn fence_run(line: &str) -> Option<(usize, usize)> {
    let start = line.len() - line.trim_start_matches(is_js_space).len();
    let ch = *line.as_bytes().get(start)?;
    if ch != b'`' && ch != b'~' {
        return None;
    }
    let len = line.as_bytes()[start..]
        .iter()
        .take_while(|&&c| c == ch)
        .count();
    (len >= 3).then_some((start, start + len))
}

/// `mapProseSegments` (`math-delimiters.ts` 252-305): `rewrite` over every
/// prose run of `markdown` (each passed whole, possibly many lines); fenced
/// code (``` / ~~~, also one still open) and indented code are copied as
/// they are. Inline code spans are the callback's to skip
/// ([`inline_code_end`]).
pub fn map_prose_segments(markdown: &str, mut rewrite: impl FnMut(&str) -> String) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut prose: Vec<&str> = Vec::new();
    // The open fence's character and length.
    let mut fence: Option<(u8, usize)> = None;
    // Indented code can't interrupt a paragraph, so it needs a blank line
    // (or the start) before it; inside a list the same indentation is item
    // continuation, so it stays prose until a blank line followed by an
    // unindented non-item line closes the list.
    let mut prev_blank = true;
    let mut in_list = false;
    let mut indented_code = false;
    let mut flush = |prose: &mut Vec<&str>, out: &mut Vec<String>| {
        if !prose.is_empty() {
            out.push(rewrite(&prose.join("\n")));
        }
        prose.clear();
    };
    for line in markdown.split('\n') {
        let blank = is_blank_line(line);
        if let Some((ch, len)) = fence {
            out.push(line.to_owned());
            if let Some((s, e)) = fence_run(line)
                && line.as_bytes()[s] == ch
                && e - s >= len
                && js_trim(line) == &line[s..e]
            {
                fence = None;
            }
            prev_blank = blank;
            continue;
        }
        if indented_code && !blank && indent_columns(line) < 4 {
            indented_code = false;
        }
        if !indented_code && prev_blank && !in_list && !blank && indent_columns(line) >= 4 {
            flush(&mut prose, &mut out);
            indented_code = true;
        }
        if indented_code {
            out.push(line.to_owned());
            prev_blank = blank;
            continue;
        }
        if !blank {
            if is_list_item(line) {
                in_list = true;
            } else if prev_blank && indent_columns(line) == 0 {
                in_list = false;
            }
        }
        prev_blank = blank;
        if let Some((s, e)) = fence_run(line) {
            flush(&mut prose, &mut out);
            fence = Some((line.as_bytes()[s], e - s));
            out.push(line.to_owned());
            continue;
        }
        prose.push(line);
    }
    flush(&mut prose, &mut out);
    out.join("\n")
}

// ------------------------------------------------- user-asterisks.ts

/// `isLiteralRun` (`user-asterisks.ts` 29-37): the run of `*` from `i` to
/// `j` (one past) is an asterisk the user meant as such.
fn is_literal_run(text: &[u16], i: usize, j: usize) -> bool {
    let prev = i.checked_sub(1).and_then(|p| text.get(p)).copied();
    let next = text.get(j).copied();
    let (Some(prev), Some(next)) = (prev, next) else {
        return false;
    };
    if space(prev) || space(next) {
        return false;
    }
    let is = |u: u16, c: u8| u == u16::from(c);
    if is(prev, b'/') || is(next, b'/') {
        return true;
    }
    if is(next, b'.') && text.get(j + 1).is_some_and(|&u| alnum(u)) {
        return true;
    }
    if is(prev, b'.')
        && i.checked_sub(2)
            .and_then(|p| text.get(p))
            .is_some_and(|&u| alnum(u))
    {
        return true;
    }
    let digit = |u: u16| ascii(Some(&u)).is_some_and(|b| b.is_ascii_digit());
    digit(prev) && digit(next)
}

/// `inUrlToken` (`user-asterisks.ts` 39-46): the whitespace-delimited token
/// around `i` has `://` or starts (after `<` / `(`) with `www.`.
fn in_url_token(text: &[u16], i: usize) -> bool {
    let mut start = i;
    while start > 0 && !space(text[start - 1]) {
        start -= 1;
    }
    let mut end = i;
    while end < text.len() && !space(text[end]) {
        end += 1;
    }
    let tok = &text[start..end];
    if index_of(tok, &[b':' as u16, b'/' as u16, b'/' as u16], 0).is_some() {
        return true;
    }
    // `/^[<(]*www\./i`
    let lead = tok
        .iter()
        .take_while(|&&u| u == u16::from(b'<') || u == u16::from(b'('))
        .count();
    let rest = &tok[lead..];
    rest.len() >= 4
        && rest[..3]
            .iter()
            .all(|&u| u == u16::from(b'w') || u == u16::from(b'W'))
        && rest[3] == u16::from(b'.')
}

/// `escapeInProse` (`user-asterisks.ts` 48-80).
fn escape_in_prose(prose: &str) -> String {
    let text: Vec<u16> = prose.encode_utf16().collect();
    let n = text.len();
    let mut out: Vec<u16> = Vec::with_capacity(n + 8);
    let mut i = 0;
    while i < n {
        let ch = text[i];
        if ch == BACKTICK {
            let end = inline_code_end(&text, i);
            out.extend_from_slice(&text[i..end]);
            i = end;
            continue;
        }
        if ch == BACKSLASH {
            out.extend_from_slice(&text[i..(i + 2).min(n)]);
            i += 2;
            continue;
        }
        if ch == STAR {
            let mut j = i;
            while text.get(j) == Some(&STAR) {
                j += 1;
            }
            // An escape pair is consumed whole above, so an escaped `\*`
            // never gets here and `text[i - 1]` is always a raw character.
            let literal = is_literal_run(&text, i, j) && !in_url_token(&text, i);
            for _ in i..j {
                if literal {
                    out.push(BACKSLASH);
                }
                out.push(STAR);
            }
            i = j;
            continue;
        }
        out.push(ch);
        i += 1;
    }
    String::from_utf16_lossy(&out)
}

/// `keepLiteralAsterisks` (`user-asterisks.ts` 83-86): escapes the
/// asterisks of a user prompt a person meant literally (next to a `/`, next
/// to a `.` inside a name, between two digits), outside code and URLs. The
/// input as it is when it has no `*`.
pub fn keep_literal_asterisks(markdown: &str) -> String {
    if !markdown.contains('*') {
        return markdown.to_owned();
    }
    map_prose_segments(markdown, escape_in_prose)
}

// ------------------------------------------------- lone-backslash.ts

/// `CLOSER_FOR` (`lone-backslash.ts` 29-36).
fn closer_for(opener: u16) -> Option<u16> {
    let c = match u8::try_from(opener).ok()? {
        b'"' => b'"',
        b'\'' => b'\'',
        b'(' => b')',
        b'[' => b']',
        b'{' => b'}',
        b'<' => b'>',
        _ => return None,
    };
    Some(u16::from(c))
}

/// `isUnsafeSpot` (`lone-backslash.ts` 55-69): a quote line, indented code,
/// a URL token, link syntax or an HTML attribute value, where doubling the
/// backslash at `i` would change what renders.
fn is_unsafe_spot(text: &[u16], i: usize) -> bool {
    let line_start = text[..i]
        .iter()
        .rposition(|&u| u == NEWLINE)
        .map_or(0, |p| p + 1);
    let prefix = &text[line_start..i];
    let is = |u: Option<&u16>, c: u8| u == Some(&u16::from(c));
    // `/^ {0,3}>/`
    let spaces = prefix.iter().take_while(|&&u| u == u16::from(b' ')).count();
    if spaces <= 3 && is(prefix.get(spaces), b'>') {
        return true;
    }
    // `/^(?: {4}|\t)/`
    if spaces >= 4 || is(prefix.first(), b'\t') {
        return true;
    }
    let mut tok_start = i;
    while tok_start > line_start && !space(text[tok_start - 1]) {
        tok_start -= 1;
    }
    let mut tok_end = i;
    while tok_end < text.len() && !space(text[tok_end]) {
        tok_end += 1;
    }
    let scheme = [b':' as u16, b'/' as u16, b'/' as u16];
    if index_of(&text[tok_start..tok_end], &scheme, 0).is_some() {
        return true;
    }
    let before = |k: usize| i.checked_sub(k).and_then(|p| text.get(p));
    let opener = before(1);
    if is(opener, b'[') && is(text.get(i + 2), b'(') {
        return true;
    }
    if is(opener, b'(') && is(before(2), b']') {
        return true;
    }
    if (is(opener, b'"') || is(opener, b'\'')) && is(before(2), b'=') {
        return true;
    }
    false
}

/// `PATH_SEGMENT_LEADS` (`lone-backslash.ts` 96): what a folder name after
/// a kept separator can start with.
fn is_path_segment_lead(u: u16) -> bool {
    matches!(
        u8::try_from(u),
        Ok(b'.' | b'_' | b'-' | b'$' | b'#' | b'@' | b'~' | b'!' | b'+' | b'&' | b'%' | b'=')
    )
}

/// `WINDOWS_PATH_START.test(token)` (`lone-backslash.ts` 97):
/// `/^[*_("'[<]*(?:[A-Za-z]:\\|\\\\[^\\\s]|%[A-Za-z_][A-Za-z0-9_()]*%\\|~\\|\.{1,2}\\)/`.
/// The leading class can't start any alternative, so it is skipped
/// greedily with no backtracking.
fn is_windows_path_start(tok: &[u16]) -> bool {
    let b = |k: usize| ascii(tok.get(k));
    let mut p = 0;
    while matches!(b(p), Some(b'*' | b'_' | b'(' | b'"' | b'\'' | b'[' | b'<')) {
        p += 1;
    }
    let drive = b(p).is_some_and(|c| c.is_ascii_alphabetic())
        && b(p + 1) == Some(b':')
        && b(p + 2) == Some(b'\\');
    let unc = b(p) == Some(b'\\')
        && b(p + 1) == Some(b'\\')
        && tok.get(p + 2).is_some_and(|&u| u != BACKSLASH && !space(u));
    let var =
        b(p) == Some(b'%') && b(p + 1).is_some_and(|c| c.is_ascii_alphabetic() || c == b'_') && {
            let mut q = p + 2;
            while b(q).is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'(' | b')'))
            {
                q += 1;
            }
            b(q) == Some(b'%') && b(q + 1) == Some(b'\\')
        };
    let home = b(p) == Some(b'~') && b(p + 1) == Some(b'\\');
    let dots = b(p) == Some(b'.')
        && (b(p + 1) == Some(b'\\') || (b(p + 1) == Some(b'.') && b(p + 2) == Some(b'\\')));
    drive || unc || var || home || dots
}

/// `isWindowsPathSeparator` (`lone-backslash.ts` 99-107): the backslash at
/// `i` separates a Windows path's folders and the next folder starts with
/// punctuation (`C:\Users\me\.claude`).
fn is_windows_path_separator(text: &[u16], i: usize) -> bool {
    let next = text.get(i + 1);
    let prev = i.checked_sub(1).and_then(|p| text.get(p));
    if !next.is_some_and(|&u| is_path_segment_lead(u)) {
        return false;
    }
    match prev {
        Some(&u) if !space(u) && u != BACKSLASH => {}
        _ => return false,
    }
    let mut tok_start = i;
    while tok_start > 0 && !space(text[tok_start - 1]) {
        tok_start -= 1;
    }
    is_windows_path_start(&text[tok_start..=i]) && !is_unsafe_spot(text, i)
}

/// `/[!-/:-@[-`{-~]/`: ASCII punctuation, what a backslash escapes.
fn is_ascii_punct(u: u16) -> bool {
    ascii(Some(&u)).is_some_and(|b| b.is_ascii_punctuation())
}

/// `preserveInProse` (`lone-backslash.ts` 109-169).
fn preserve_in_prose(prose: &str) -> String {
    let text: Vec<u16> = prose.encode_utf16().collect();
    let n = text.len();
    let mut out: Vec<u16> = Vec::with_capacity(n + 8);
    let mut i = 0;
    // One past the last character emitted as a plain (unescaped) one: the
    // TS's `lastPlain + 1`, so "none yet" is 0.
    let mut after_plain = 0;
    while i < n {
        let ch = text[i];
        if ch == BACKTICK {
            let end = inline_code_end(&text, i);
            out.extend_from_slice(&text[i..end]);
            i = end;
            continue;
        }
        if ch == BACKSLASH {
            let prev = i.checked_sub(1).map(|p| text[p]);
            let next = text.get(i + 1).copied();
            let plain_before = after_plain == i;
            if let Some(prev) = prev
                && plain_before
                && closer_for(prev).is_some_and(|c| next == Some(c))
                && !is_unsafe_spot(&text, i)
            {
                // A lone backslash between an opener and its closer.
                out.extend_from_slice(&[BACKSLASH, BACKSLASH]);
                i += 1;
                continue;
            }
            if plain_before && is_windows_path_separator(&text, i) {
                // A Windows path separator before `.claude` / `_build`.
                out.extend_from_slice(&[BACKSLASH, BACKSLASH]);
                i += 1;
                // CC 2.1.334: with the separator literal, a folder like
                // `__tests__` would open strong emphasis, so its leading `_`
                // run is escaped too. Only `_`: `*` can't be in a Windows
                // file name, so it is always the author's markdown.
                while text.get(i) == Some(&UNDERSCORE) {
                    out.extend_from_slice(&[BACKSLASH, UNDERSCORE]);
                    i += 1;
                    after_plain = i;
                }
                continue;
            }
            // Any other escape stays a pair.
            out.extend_from_slice(&text[i..(i + 2).min(n)]);
            // Before anything but ASCII punctuation the backslash isn't an
            // escape, so the character after it is plain.
            if next.is_some_and(|u| !is_ascii_punct(u)) {
                after_plain = i + 2;
            }
            i += 2;
            continue;
        }
        out.push(ch);
        after_plain = i + 1;
        i += 1;
    }
    String::from_utf16_lossy(&out)
}

/// `preserveLoneBackslashes` (`lone-backslash.ts` 176-179): doubles every
/// lone backslash between an opener and its closer, and a Windows path's
/// separator before a folder starting with punctuation, so CommonMark shows
/// it instead of reading an escape. The input as it is when it has no `\`.
pub fn preserve_lone_backslashes(markdown: &str) -> String {
    if !markdown.contains('\\') {
        return markdown.to_owned();
    }
    map_prose_segments(markdown, preserve_in_prose)
}

// ------------------------------------------------- markdown-nesting.ts

/// `MAX_MARKDOWN_NESTING` (`markdown-nesting.ts` 26).
pub const MAX_MARKDOWN_NESTING: usize = 64;

/// `markdownNestingDepth(text, stopAt)` (`markdown-nesting.ts` 39-93): the
/// estimated deepest quote / list nesting, per line the container markers
/// at its start plus half the indentation of a line that opens with one;
/// fenced code is skipped. Returns as soon as the depth passes `stop_at`
/// (`usize::MAX` is the TS's `Infinity`). Every test is on an ASCII byte,
/// so bytes index as the TS's code units do.
pub fn markdown_nesting_depth(text: &str, stop_at: usize) -> usize {
    let blank = |c: Option<&u8>| matches!(c, None | Some(b' ' | b'\t'));
    let digit = |c: Option<&u8>| c.is_some_and(u8::is_ascii_digit);
    let mut max = 0;
    let mut fence: Option<(u8, usize)> = None;
    for line in text.split('\n') {
        let b = line.as_bytes();
        let n = b.len();
        let mut i = 0;
        let mut indent = 0;
        while i < n && (b[i] == b' ' || b[i] == b'\t') {
            indent += if b[i] == b'\t' { 4 } else { 1 };
            i += 1;
        }
        let mut markers = 0;
        loop {
            let ch = b.get(i);
            let bullet = matches!(ch, Some(b'-' | b'*' | b'+')) && blank(b.get(i + 1));
            if ch == Some(&b'>') || bullet {
                i += 1;
            } else if digit(ch) {
                let mut j = i;
                while j < n && j - i < 9 && digit(b.get(j)) {
                    j += 1;
                }
                if matches!(b.get(j), Some(b'.' | b')')) && blank(b.get(j + 1)) {
                    i = j + 1;
                } else {
                    break;
                }
            } else {
                break;
            }
            markers += 1;
            while i < n && (b[i] == b' ' || b[i] == b'\t') {
                i += 1;
            }
        }
        // Fences are found after the container prefix, so one opened in a
        // quote or list item (`> ```ts`) counts.
        if let Some(&ch) = b.get(i)
            && (ch == b'`' || ch == b'~')
        {
            let run = b[i..].iter().take_while(|&&c| c == ch).count();
            if run >= 3 {
                match fence {
                    None => fence = Some((ch, run)),
                    Some((c, len)) if ch == c && run >= len => fence = None,
                    Some(_) => {}
                }
                continue;
            }
        }
        if fence.is_some() || markers == 0 {
            continue;
        }
        let depth = markers + indent / 2;
        if depth > max {
            max = depth;
            if max > stop_at {
                return max;
            }
        }
    }
    max
}

/// `isMarkdownTooDeep` (`markdown-nesting.ts` 96-98): deeper than
/// [`MAX_MARKDOWN_NESTING`], so the bubble shows plain text.
pub fn is_markdown_too_deep(text: &str) -> bool {
    markdown_nesting_depth(text, MAX_MARKDOWN_NESTING) > MAX_MARKDOWN_NESTING
}

// ------------------------------------------------- compact-summary-tools.ts

/// `CompactSummaryParts` (`compact-summary-tools.ts` 24-29).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompactSummaryParts {
    /// Tool names in the engine's order, de-duplicated; empty when none ran.
    pub tools: Vec<String>,
    /// The summary with the tag line removed.
    pub body: String,
}

const TOOLS_OPEN: &str = "<tools-used-before-summary>";
const TOOLS_CLOSE: &str = "</tools-used-before-summary>";

/// `splitCompactSummaryTools` (`compact-summary-tools.ts` 31-44): the first
/// `TOOLS_TAG` match,
/// `/<tools-used-before-summary>([^<]*)<\/tools-used-before-summary>[ \t]*\r?\n?/`,
/// split out of the summary. `[^<]*` can only end at the next `<`, so each
/// opening tag either closes there or doesn't match; text with no match
/// comes back whole.
pub fn split_compact_summary_tools(text: &str) -> CompactSummaryParts {
    let mut from = 0;
    while let Some(rel) = text[from..].find(TOOLS_OPEN) {
        let at = from + rel;
        let body = at + TOOLS_OPEN.len();
        let names_end = text[body..].find('<').map(|p| body + p);
        if let Some(close) = names_end
            && text[close..].starts_with(TOOLS_CLOSE)
        {
            let bytes = text.as_bytes();
            let mut end = close + TOOLS_CLOSE.len();
            while matches!(bytes.get(end), Some(b' ' | b'\t')) {
                end += 1;
            }
            if bytes.get(end) == Some(&b'\r') {
                end += 1;
            }
            if bytes.get(end) == Some(&b'\n') {
                end += 1;
            }
            let mut tools: Vec<String> = Vec::new();
            for name in text[body..close].split(',').map(js_trim) {
                if !name.is_empty() && !tools.iter().any(|t| t == name) {
                    tools.push(name.to_owned());
                }
            }
            return CompactSummaryParts {
                tools,
                body: format!("{}{}", &text[..at], &text[end..]),
            };
        }
        from = at + 1;
    }
    CompactSummaryParts {
        tools: Vec::new(),
        body: text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asterisks_meant_literally_are_escaped_and_emphasis_is_kept() {
        assert_eq!(keep_literal_asterisks("2*3*4"), "2\\*3\\*4");
        assert_eq!(keep_literal_asterisks("src/**/*.ts"), "src/\\*\\*/\\*.ts");
        assert_eq!(
            keep_literal_asterisks("**bold** and *now*."),
            "**bold** and *now*."
        );
        assert_eq!(keep_literal_asterisks("foo**bar**"), "foo**bar**");
        assert_eq!(keep_literal_asterisks("`2*3` and 2*3"), "`2*3` and 2\\*3");
        assert_eq!(
            keep_literal_asterisks("see http://x/*.ts"),
            "see http://x/*.ts"
        );
        assert_eq!(keep_literal_asterisks("no stars"), "no stars");
    }

    #[test]
    fn an_astral_letter_is_two_units_neither_a_letter() {
        // `text[i - 2]` is the low surrogate of U+1D400, not a letter.
        assert_eq!(keep_literal_asterisks("\u{1d400}.*x"), "\u{1d400}.*x");
        assert_eq!(keep_literal_asterisks("a.*x"), "a.\\*x");
    }

    #[test]
    fn lone_backslashes_between_pairs_and_windows_separators_double() {
        assert_eq!(
            preserve_lone_backslashes(r#"use "\" here"#),
            r#"use "\\" here"#
        );
        assert_eq!(
            preserve_lone_backslashes(r"(\) [\] {\} <\>"),
            r"(\\) [\\] {\\} <\\>"
        );
        assert_eq!(
            preserve_lone_backslashes(r"\(\) \[\] \{\}"),
            r"\(\) \[\] \{\}"
        );
        assert_eq!(
            preserve_lone_backslashes(r"C:\Users\me\.claude"),
            r"C:\Users\me\\.claude"
        );
        assert_eq!(preserve_lone_backslashes(r#"> "\""#), r#"> "\""#);
        assert_eq!(preserve_lone_backslashes(r#"a="\""#), r#"a="\""#);
        assert_eq!(
            preserve_lone_backslashes("```\n\"\\\"\n```"),
            "```\n\"\\\"\n```"
        );
    }

    #[test]
    fn nesting_counts_markers_and_half_the_indent_outside_fences() {
        assert_eq!(markdown_nesting_depth("> > - x", usize::MAX), 3);
        assert_eq!(markdown_nesting_depth("    - x", usize::MAX), 3);
        assert_eq!(
            markdown_nesting_depth("```\n> > >\n```\nplain", usize::MAX),
            0
        );
        assert!(!is_markdown_too_deep(&">".repeat(64)));
        assert!(is_markdown_too_deep(&">".repeat(65)));
        assert_eq!(markdown_nesting_depth(&">".repeat(500), 64), 500);
    }

    #[test]
    fn the_tools_tag_splits_out_once() {
        let p = split_compact_summary_tools(
            "<tools-used-before-summary>Bash, Edit, Bash,, Read</tools-used-before-summary>  \r\nSummary: x",
        );
        assert_eq!(p.tools, ["Bash", "Edit", "Read"]);
        assert_eq!(p.body, "Summary: x");
        let none = split_compact_summary_tools("Summary: <b>");
        assert!(none.tools.is_empty());
        assert_eq!(none.body, "Summary: <b>");
    }

    #[test]
    fn inline_code_end_skips_longer_runs() {
        let t: Vec<u16> = "`a``b` c".encode_utf16().collect();
        assert_eq!(inline_code_end(&t, 0), 6);
        let u: Vec<u16> = "``a`".encode_utf16().collect();
        assert_eq!(inline_code_end(&u, 0), 2);
    }
}
