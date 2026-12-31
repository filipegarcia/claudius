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

/// `MAX_PARAGRAPH_DELIMITERS` (`markdown-nesting.ts` 120, CC 2.1.328).
pub const MAX_PARAGRAPH_DELIMITERS: usize = 1500;
/// `MAX_TABLE_COLUMNS` (`markdown-nesting.ts` 121, CC 2.1.328).
pub const MAX_TABLE_COLUMNS: usize = 256;
/// `MAX_TABLE_CELLS` (`markdown-nesting.ts` 122, CC 2.1.328).
pub const MAX_TABLE_CELLS: usize = 3000;

/// `containerPrefix` (`markdown-nesting.ts` 128-150): byte offset where
/// `line`'s content starts after its container prefix (indentation, `>`,
/// list markers) and whether that prefix opened a list item.
fn container_prefix(line: &str) -> (usize, bool) {
    let b = line.as_bytes();
    let n = b.len();
    let blank = |c: Option<&u8>| matches!(c, None | Some(b' ' | b'\t'));
    let digit = |c: Option<&u8>| c.is_some_and(u8::is_ascii_digit);
    let mut i = 0;
    let mut list_item = false;
    loop {
        while i < n && (b[i] == b' ' || b[i] == b'\t') {
            i += 1;
        }
        let ch = b.get(i);
        if ch == Some(&b'>') {
            i += 1;
        } else if matches!(ch, Some(b'-' | b'*' | b'+')) && i + 1 < n && blank(b.get(i + 1)) {
            i += 1;
            list_item = true;
        } else if digit(ch) {
            let mut j = i;
            while j < n && j - i < 9 && digit(b.get(j)) {
                j += 1;
            }
            if !matches!(b.get(j), Some(b'.' | b')')) || !blank(b.get(j + 1)) {
                return (i, list_item);
            }
            i = j + 1;
            list_item = true;
        } else {
            return (i, list_item);
        }
    }
}

/// `delimiterRowColumns` (`markdown-nesting.ts` 157-185): columns of a GFM
/// table delimiter row starting at `from`, or 0 when `line` isn't one.
fn delimiter_row_columns(line: &str, from: usize) -> usize {
    let b = line.as_bytes();
    let n = b.len();
    let mut i = from;
    let mut pipes = 0usize;
    let mut cols = 0usize;
    if b.get(i) == Some(&b'|') {
        pipes += 1;
        i += 1;
    }
    loop {
        while i < n && (b[i] == b' ' || b[i] == b'\t') {
            i += 1;
        }
        if i >= n {
            break;
        }
        if b[i] == b':' {
            i += 1;
        }
        let mut dashes = 0usize;
        while i < n && b[i] == b'-' {
            dashes += 1;
            i += 1;
        }
        if dashes == 0 {
            return 0;
        }
        if b.get(i) == Some(&b':') {
            i += 1;
        }
        while i < n && (b[i] == b' ' || b[i] == b'\t') {
            i += 1;
        }
        cols += 1;
        if i >= n {
            break;
        }
        if b[i] != b'|' {
            return 0;
        }
        pipes += 1;
        i += 1;
    }
    if pipes > 0 { cols } else { 0 }
}

/// `emphasisDelimiters` (`markdown-nesting.ts` 193-237): `*`, `_` and `~` in
/// `line` from `from`, outside inline code spans.
fn emphasis_delimiters(line: &str, from: usize) -> usize {
    let b = line.as_bytes();
    let mut count = 0usize;
    let mut count_range = |a: usize, end: usize| {
        for &c in &b[a..end] {
            if c == b'*' || c == b'_' || c == b'~' {
                count += 1;
            }
        }
    };
    if !b[from..].contains(&b'`') {
        count_range(from, b.len());
        return count;
    }
    let mut starts: Vec<usize> = Vec::new();
    let mut lens: Vec<usize> = Vec::new();
    let mut i = from;
    while i < b.len() {
        if b[i] != b'`' {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        while j < b.len() && b[j] == b'`' {
            j += 1;
        }
        starts.push(i);
        lens.push(j - i);
        i = j;
    }
    let mut next: Vec<Option<usize>> = vec![None; starts.len()];
    let mut latest: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for k in (0..starts.len()).rev() {
        next[k] = latest.get(&lens[k]).copied();
        latest.insert(lens[k], k);
    }
    let mut pos = from;
    let mut k = 0;
    while k < starts.len() {
        let Some(close) = next[k] else {
            k += 1;
            continue;
        };
        count_range(pos, starts[k]);
        pos = starts[close] + lens[close];
        k = close + 1;
    }
    count_range(pos, b.len());
    count
}

/// A `<Markdown>` text ready for the parser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prepared {
    pub text: String,
    /// Too deep or too costly to parse: `text` is the raw text, shown plain.
    pub plain: bool,
    /// Its formulas are typeset.
    pub math: bool,
}

/// `<Markdown>`'s checks and pre-passes (`Markdown.tsx:512-545`), for every
/// surface: the depth and cost checks on the raw text, then `literalAsterisks`
/// (the user's own prompt), the lone backslashes, the math pass (`math`),
/// the file names' underscores and the single tildes.
pub fn prepare(raw: &str, literal_asterisks: bool, math: bool) -> Prepared {
    if is_markdown_too_deep(raw) || is_markdown_too_costly(raw) {
        return Prepared {
            text: raw.to_owned(),
            plain: true,
            math: false,
        };
    }
    let text = if literal_asterisks {
        preserve_lone_backslashes(&keep_literal_asterisks(raw))
    } else {
        preserve_lone_backslashes(raw)
    };
    let (text, math) = if math {
        crate::math::prepare(&text)
    } else {
        (text, false)
    };
    Prepared {
        text: escape_single_tildes(&keep_literal_underscores(&text, math), math),
        plain: false,
        math,
    }
}

/// `isMarkdownTooCostly` (`markdown-nesting.ts` 249-299, CC 2.1.328): true
/// when `text` has a paragraph with more than [`MAX_PARAGRAPH_DELIMITERS`]
/// emphasis delimiters, a table delimiter row wider than
/// [`MAX_TABLE_COLUMNS`], or more than [`MAX_TABLE_CELLS`] table cells.
pub fn is_markdown_too_costly(text: &str) -> bool {
    let mut fence: Option<(u8, usize)> = None;
    let mut delimiters = 0usize;
    let mut table_cols = 0usize;
    let mut cells = 0usize;
    for line in text.split('\n') {
        let (i, list_item) = container_prefix(line);
        let b = line.as_bytes();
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
                delimiters = 0;
                table_cols = 0;
                continue;
            }
        }
        if fence.is_some() {
            continue;
        }
        if i >= line.trim_end_matches(is_js_space).len() {
            delimiters = 0;
            table_cols = 0;
            continue;
        }
        if table_cols > 0 {
            cells += table_cols;
            if cells > MAX_TABLE_CELLS {
                return true;
            }
            continue;
        }
        let cols = delimiter_row_columns(line, i);
        if cols > 0 {
            if cols > MAX_TABLE_COLUMNS {
                return true;
            }
            table_cols = cols;
            cells += cols * 2;
            if cells > MAX_TABLE_CELLS {
                return true;
            }
            continue;
        }
        if list_item || b.get(i) == Some(&b'#') {
            delimiters = 0;
        }
        delimiters += emphasis_delimiters(line, i);
        if delimiters > MAX_PARAGRAPH_DELIMITERS {
            return true;
        }
        if b.get(i) == Some(&b'#') {
            delimiters = 0;
        }
    }
    false
}

// ------------------------------------------------- literal-underscores.ts

const TILDE: u16 = b'~' as u16;
const DOLLAR: u16 = b'$' as u16;
const MAX_DESTINATION: usize = 2048;
const MAX_WORD_LOOKBACK: usize = 2048;

fn is_path_char(u: u16) -> bool {
    if let Some(b) = ascii(Some(&u)) {
        return b.is_ascii_alphanumeric()
            || matches!(b, b'_' | b'.' | b'-' | b'/' | b'~' | b'+' | b':');
    }
    alnum(u)
}

/// `destinationEnd` (`literal-underscores.ts` 46-60): index just past the `)`
/// closing a link destination opening at `open`, or `None`.
fn destination_end(text: &[u16], open: usize) -> Option<usize> {
    let limit = text.len().min(open + MAX_DESTINATION);
    let mut depth = 0usize;
    let mut j = open;
    while j < limit {
        let ch = text[j];
        if ch == NEWLINE {
            return None;
        }
        if ch == BACKSLASH {
            j += 2;
            continue;
        }
        if ch == u16::from(b'(') {
            depth += 1;
        } else if ch == u16::from(b')') {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(j + 1);
            }
        }
        j += 1;
    }
    None
}

/// `EMAIL` (`/[\p{L}\p{N}.+_-]@[\p{L}\p{N}-]+\./u`, `literal-underscores.ts` 64).
fn contains_email(word: &[u16]) -> bool {
    let is_local = |u: u16| alnum(u) || matches!(ascii(Some(&u)), Some(b'.' | b'+' | b'_' | b'-'));
    let is_host = |u: u16| alnum(u) || ascii(Some(&u)) == Some(b'-');
    for (idx, &u) in word.iter().enumerate() {
        if u != u16::from(b'@') || idx == 0 {
            continue;
        }
        if !is_local(word[idx - 1]) {
            continue;
        }
        let mut j = idx + 1;
        while j < word.len() && is_host(word[j]) {
            j += 1;
        }
        if j > idx + 1 && word.get(j) == Some(&u16::from(b'.')) {
            return true;
        }
    }
    false
}

/// `isLinkWord` (`literal-underscores.ts` 70-72).
fn is_link_word(word: &[u16]) -> bool {
    if index_of(word, &[b':' as u16, b'/' as u16, b'/' as u16], 0).is_some() {
        return true;
    }
    // `/^[<([*_"']*www\./i`
    let lead = word
        .iter()
        .take_while(|&&u| {
            matches!(
                ascii(Some(&u)),
                Some(b'<' | b'(' | b'[' | b'*' | b'_' | b'"' | b'\'')
            )
        })
        .count();
    let rest = &word[lead..];
    if rest.len() >= 4
        && rest[..3]
            .iter()
            .all(|&u| u == u16::from(b'w') || u == u16::from(b'W'))
        && rest[3] == u16::from(b'.')
    {
        return true;
    }
    contains_email(word)
}

/// `EXTENSION_END` (`/\.[\p{L}\p{N}]{1,10}(?::\d+){0,2}$/u`, `literal-underscores.ts` 41).
fn has_extension_end(core: &[u16]) -> bool {
    let mut end = core.len();
    // Optional up to two `:\d+` suffixes.
    for _ in 0..2 {
        let mut d = end;
        while d > 0 && ascii(core.get(d - 1)).is_some_and(|b| b.is_ascii_digit()) {
            d -= 1;
        }
        if d < end && d > 0 && core[d - 1] == u16::from(b':') {
            end = d - 1;
        } else {
            break;
        }
    }
    let mut ext_start = end;
    while ext_start > 0 && alnum(core[ext_start - 1]) {
        ext_start -= 1;
    }
    let ext_len = end - ext_start;
    (1..=10).contains(&ext_len) && ext_start > 0 && core[ext_start - 1] == u16::from(b'.')
}

/// `escapeRun` (`literal-underscores.ts` 75-109).
fn escape_underscore_run(run: &[u16], out: &mut Vec<u16>) {
    if !run.contains(&UNDERSCORE) {
        out.extend_from_slice(run);
        return;
    }
    let mut end = run.len();
    while end > 0 && (run[end - 1] == u16::from(b'.') || run[end - 1] == u16::from(b':')) {
        end -= 1;
    }
    let mut core_end = end;
    while core_end > 0 && run[core_end - 1] == UNDERSCORE {
        core_end -= 1;
    }
    let mut core_start = 0;
    while core_start < core_end && run[core_start] == UNDERSCORE {
        core_start += 1;
    }
    let core = &run[core_start..core_end];
    if core.is_empty() || (!core.contains(&u16::from(b'/')) && !has_extension_end(core)) {
        out.extend_from_slice(run);
        return;
    }
    let mut body: Vec<u16> = Vec::with_capacity(core.len() + 8);
    let mut escaped = false;
    let mut i = core_start;
    while i < core_end {
        if run[i] != UNDERSCORE {
            body.push(run[i]);
            i += 1;
            continue;
        }
        let mut j = i;
        while j < core_end && run[j] == UNDERSCORE {
            j += 1;
        }
        let intraword = i > 0 && alnum(run[i - 1]) && run.get(j).is_some_and(|&u| alnum(u));
        if intraword {
            body.extend_from_slice(&run[i..j]);
        } else {
            for _ in i..j {
                body.push(BACKSLASH);
                body.push(UNDERSCORE);
            }
            escaped = true;
        }
        i = j;
    }
    if escaped {
        for _ in 0..core_start {
            out.push(BACKSLASH);
            out.push(UNDERSCORE);
        }
    } else {
        out.extend_from_slice(&run[..core_start]);
    }
    out.extend_from_slice(&body);
    out.extend_from_slice(&run[core_end..]);
}

/// True when `text[i..]` begins a reference definition (`/^ {0,3}\[[^\]\n]+\]:/`).
fn is_ref_def_start(text: &[u16], i: usize) -> bool {
    let limit = text.len().min(i + 1024);
    let mut p = i;
    let mut spaces = 0;
    while p < limit && text[p] == u16::from(b' ') && spaces < 3 {
        p += 1;
        spaces += 1;
    }
    if text.get(p) != Some(&u16::from(b'[')) {
        return false;
    }
    p += 1;
    let label_start = p;
    while p < limit && text[p] != u16::from(b']') && text[p] != NEWLINE {
        p += 1;
    }
    p > label_start
        && text.get(p) == Some(&u16::from(b']'))
        && text.get(p + 1) == Some(&u16::from(b':'))
}

fn escape_underscores_in_prose(prose: &str, math: bool) -> String {
    let text: Vec<u16> = prose.encode_utf16().collect();
    let n = text.len();
    let mut out: Vec<u16> = Vec::with_capacity(n + 8);
    let mut i = 0;
    let mut word_end: Option<usize> = None;
    let mut word_is_link = false;
    while i < n {
        let ch = text[i];
        if (i == 0 || text[i - 1] == NEWLINE) && is_ref_def_start(&text, i) {
            let stop = index_of(&text, &[NEWLINE], i).unwrap_or(n);
            out.extend_from_slice(&text[i..stop]);
            i = stop;
            continue;
        }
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
        if math && ch == DOLLAR && text.get(i + 1) == Some(&DOLLAR) {
            let stop = index_of(&text, &[DOLLAR, DOLLAR], i + 2).map_or(n, |c| c + 2);
            out.extend_from_slice(&text[i..stop]);
            i = stop;
            continue;
        }
        if ch == u16::from(b']')
            && text.get(i + 1) == Some(&u16::from(b'('))
            && let Some(end) = destination_end(&text, i + 1)
        {
            out.extend_from_slice(&text[i..end]);
            i = end;
            continue;
        }
        if ch == u16::from(b'<') {
            let mut j = i + 1;
            while j < n
                && text[j] != u16::from(b'>')
                && text[j] != u16::from(b'<')
                && !space(text[j])
            {
                j += 1;
            }
            if j < n && text[j] == u16::from(b'>') && j > i + 1 {
                out.extend_from_slice(&text[i..=j]);
                i = j + 1;
                continue;
            }
        }
        if is_path_char(ch) {
            let mut j = i;
            while j < n && is_path_char(text[j]) {
                j += 1;
            }
            let run = &text[i..j];
            if run.contains(&UNDERSCORE) {
                if word_end.is_none_or(|we| i >= we) {
                    let mut ws = i;
                    while ws > 0 && i - ws < MAX_WORD_LOOKBACK && !space(text[ws - 1]) {
                        ws -= 1;
                    }
                    let mut we = j;
                    while we < n
                        && !space(text[we])
                        && !(text[we] == u16::from(b']')
                            && text.get(we + 1) == Some(&u16::from(b'(')))
                    {
                        we += 1;
                    }
                    word_end = Some(we);
                    word_is_link = (ws > 0 && !space(text[ws - 1])) || is_link_word(&text[ws..we]);
                }
                if word_is_link {
                    out.extend_from_slice(run);
                } else {
                    escape_underscore_run(run, &mut out);
                }
            } else {
                out.extend_from_slice(run);
            }
            i = j;
            continue;
        }
        out.push(ch);
        i += 1;
    }
    String::from_utf16_lossy(&out)
}

/// `keepLiteralUnderscores` (`literal-underscores.ts` 198-201, CC 2.1.346):
/// escapes delimiter-capable `_` runs inside path-like tokens so file names
/// like `__init__.py` and `src/__tests__/a.ts` keep their underscores instead
/// of rendering as emphasis. Runs after `preserve_lone_backslashes` and
/// `math::prepare`.
pub fn keep_literal_underscores(markdown: &str, math: bool) -> String {
    if !markdown.contains('_') {
        return markdown.to_owned();
    }
    map_prose_segments(markdown, |prose| escape_underscores_in_prose(prose, math))
}

// ------------------------------------------------- single-tilde (CC 2.1.329)

fn escape_single_tildes_in_prose(prose: &str, math: bool) -> String {
    let text: Vec<u16> = prose.encode_utf16().collect();
    let n = text.len();
    let mut out: Vec<u16> = Vec::with_capacity(n + 8);
    let mut i = 0;
    while i < n {
        let ch = text[i];
        if (i == 0 || text[i - 1] == NEWLINE) && is_ref_def_start(&text, i) {
            let stop = index_of(&text, &[NEWLINE], i).unwrap_or(n);
            out.extend_from_slice(&text[i..stop]);
            i = stop;
            continue;
        }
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
        if math && ch == DOLLAR && text.get(i + 1) == Some(&DOLLAR) {
            let stop = index_of(&text, &[DOLLAR, DOLLAR], i + 2).map_or(n, |c| c + 2);
            out.extend_from_slice(&text[i..stop]);
            i = stop;
            continue;
        }
        if ch == u16::from(b']')
            && text.get(i + 1) == Some(&u16::from(b'('))
            && let Some(end) = destination_end(&text, i + 1)
        {
            out.extend_from_slice(&text[i..end]);
            i = end;
            continue;
        }
        if ch == u16::from(b'<') {
            let mut j = i + 1;
            while j < n
                && text[j] != u16::from(b'>')
                && text[j] != u16::from(b'<')
                && !space(text[j])
            {
                j += 1;
            }
            if j < n && text[j] == u16::from(b'>') && j > i + 1 {
                out.extend_from_slice(&text[i..=j]);
                i = j + 1;
                continue;
            }
        }
        if ch == TILDE {
            let mut j = i;
            while j < n && text[j] == TILDE {
                j += 1;
            }
            if j - i == 1 && !in_link_word_at(&text, i) {
                out.push(BACKSLASH);
                out.push(TILDE);
            } else {
                out.extend_from_slice(&text[i..j]);
            }
            i = j;
            continue;
        }
        out.push(ch);
        i += 1;
    }
    String::from_utf16_lossy(&out)
}

/// Like `in_url_token`, but stops at a link's `](` so `[a~b](https://…)`
/// isn't judged by its URL destination.
fn in_link_word_at(text: &[u16], i: usize) -> bool {
    let mut ws = i;
    while ws > 0 && i - ws < MAX_WORD_LOOKBACK && !space(text[ws - 1]) {
        ws -= 1;
    }
    let mut we = i;
    while we < text.len()
        && !space(text[we])
        && !(text[we] == u16::from(b']') && text.get(we + 1) == Some(&u16::from(b'(')))
    {
        we += 1;
    }
    is_link_word(&text[ws..we])
}

/// CC 2.1.329 parity — a single `~` must not draw strikethrough ("3~5 days …
/// 7~10 days"), while `~~text~~` still strikes through. `gpui-base` enables
/// GFM's `gfm_strikethrough_single_tilde`, so this pre-pass escapes lone `~`
/// characters in prose (skipping code, link destinations, autolinks, URLs,
/// reference definitions, and `$$…$$` math).
pub fn escape_single_tildes(markdown: &str, math: bool) -> String {
    if !markdown.contains('~') {
        return markdown.to_owned();
    }
    map_prose_segments(markdown, |prose| escape_single_tildes_in_prose(prose, math))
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

    #[test]
    fn too_costly_catches_dense_delimiters_and_huge_tables() {
        assert!(!is_markdown_too_costly("normal **bold** and _em_ text"));
        assert!(!is_markdown_too_costly(&"*_".repeat(750))); // 1500 delimiters == cap
        assert!(is_markdown_too_costly(&"*_".repeat(751))); // 1502 > 1500
        // Fenced code and inline code don't count.
        assert!(!is_markdown_too_costly(&format!(
            "```\n{}\n```",
            "*_".repeat(2000)
        )));
        assert!(!is_markdown_too_costly(&format!("`{}`", "*_".repeat(2000))));
        // Wide table delimiter row (> 256 cols).
        let wide = format!("|{}", " --- |".repeat(257));
        assert!(is_markdown_too_costly(&wide));
        let ok_wide = format!("|{}", " --- |".repeat(256));
        assert!(!is_markdown_too_costly(&ok_wide));
        // Many table cells (> 3000 cells).
        let header = "| a | b | c |\n| --- | --- | --- |\n";
        let big_table = format!("{header}{}", "| 1 | 2 | 3 |\n".repeat(1000));
        assert!(is_markdown_too_costly(&big_table));
    }

    #[test]
    fn literal_underscores_escape_filenames_and_url_link_labels() {
        assert_eq!(
            keep_literal_underscores("__init__.py", false),
            r"\_\_init\_\_.py"
        );
        assert_eq!(
            keep_literal_underscores("src/__tests__/a.ts", false),
            r"src/\_\_tests\_\_/a.ts"
        );
        // Link label with URL destination: label escaped, destination untouched.
        assert_eq!(
            keep_literal_underscores("[__init__.py](https://example.com/__init__.py)", false),
            r"[\_\_init\_\_.py](https://example.com/__init__.py)"
        );
        // Intraword underscores untouched.
        assert_eq!(
            keep_literal_underscores("my_var_name.py", false),
            "my_var_name.py"
        );
        // Normal prose emphasis untouched.
        assert_eq!(
            keep_literal_underscores("__bold__ and _em_ and __src/a.py__", false),
            "__bold__ and _em_ and __src/a.py__"
        );
        // Code, autolinks, and $$ math skipped.
        assert_eq!(
            keep_literal_underscores("`__init__.py` <https://a/__init__.py>", false),
            "`__init__.py` <https://a/__init__.py>"
        );
        assert_eq!(
            keep_literal_underscores("$$x_1 + __a/b__$$", true),
            "$$x_1 + __a/b__$$"
        );
        // Scoped package /@ is a path, not an email.
        assert_eq!(
            keep_literal_underscores("packages/@app/__init__.py", false),
            r"packages/@app/\_\_init\_\_.py"
        );
    }

    #[test]
    fn single_tildes_escape_while_double_tildes_stay_strikethrough() {
        assert_eq!(
            escape_single_tildes("3~5 days … 7~10 days", false),
            r"3\~5 days … 7\~10 days"
        );
        assert_eq!(
            escape_single_tildes("~~struck~~ and ~approx", false),
            r"~~struck~~ and \~approx"
        );
        assert_eq!(
            escape_single_tildes("`3~5` and [a~b](https://x/a~b)", false),
            r"`3~5` and [a\~b](https://x/a~b)"
        );
        assert_eq!(
            escape_single_tildes("see https://example.com/~user/a", false),
            "see https://example.com/~user/a"
        );
    }
}
