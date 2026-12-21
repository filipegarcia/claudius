//! U07c's pure rules: what PromptInput does with an attached image, a
//! dropped file and a large paste, ported one for one (no regex is
//! compiled). Replayed against the real TS by
//! `tests/composer_intake_golden.rs` (`rust/scripts/composer-intake-golden.mjs`).
//!
//! - `lib/shared/large-paste.ts`: [`is_large_paste`], [`diff_edit`],
//!   [`apply_edit_to_ranges`], [`pasted_spans`], [`inline_pastes_in_text`].
//! - `lib/shared/invisible-unicode.ts`: [`rebase_ranges_through_strip`].
//! - `lib/client/image-intake.ts`: [`describe_oversized_images`].
//! - `lib/client/file-paths.ts`: [`resolve_dropped_path`].
//! - `components/chat/PromptInput.tsx`: [`strip_image_token`] (`:217`),
//!   [`image_tokens`] (`:1720`), [`path_mentions`] (`:1733`), the paste's
//!   plan ([`paste_plan`], `onPaste` `:1830`), the paste-range layout effect
//!   ([`track_paste`], `:400`) and the send's `inline_pastes`
//!   ([`send_inline_pastes`], `:1095`).
//!
//! **Offsets.** A [`PasteRange`] and a [`PendingPaste`] hold UTF-16 offsets,
//! as the TS's do: a paste may hold any character, and the ranges must cut
//! the text where the TS cuts it. The editor's carets (UTF-8 bytes) are
//! converted with [`utf16_offset`].

use claudius_agent::js::{number_to_string, trim};

use crate::rules::{bullets_to_markdown, is_invisible, is_js_space};

/// `MAX_IMAGE_BYTES` (PromptInput.tsx:205): 20 MB.
pub const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;

/// `LARGE_PASTE_MIN_CHARS` (large-paste.ts:9).
pub const LARGE_PASTE_MIN_CHARS: usize = 800;

/// The UTF-16 offset of the UTF-8 byte offset `byte` in `s` (clamped to a
/// character boundary at or before it).
pub fn utf16_offset(s: &str, byte: usize) -> usize {
    let mut b = byte.min(s.len());
    while !s.is_char_boundary(b) {
        b -= 1;
    }
    s[..b].encode_utf16().count()
}

/// The UTF-8 byte offset of the UTF-16 offset `unit` in `s` (a unit inside a
/// surrogate pair lands after the pair).
pub fn byte_offset(s: &str, unit: usize) -> usize {
    let mut n = 0;
    for (i, c) in s.char_indices() {
        if n >= unit {
            return i;
        }
        n += c.len_utf16();
    }
    s.len()
}

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// `s.slice(start, end)` over UTF-16 units (a split surrogate pair reads as
/// U+FFFD, where JS keeps the lone half).
fn slice16(s: &[u16], start: usize, end: usize) -> String {
    let end = end.min(s.len());
    let start = start.min(end);
    String::from_utf16_lossy(&s[start..end])
}

/// `haystack.indexOf(needle)` over UTF-16 units.
fn index_of16(haystack: &[u16], needle: &[u16]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

// ------------------------------------------------------------------------
// large-paste.ts

/// `isLargePaste` (large-paste.ts:28): more than 800 UTF-16 units, or more
/// than two `\n`.
pub fn is_large_paste(text: &str) -> bool {
    if text.encode_utf16().count() > LARGE_PASTE_MIN_CHARS {
        return true;
    }
    text.bytes().filter(|&b| b == b'\n').nth(2).is_some()
}

/// `PasteRange`: where a large paste sits in the composer (UTF-16).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PasteRange {
    pub start: usize,
    pub end: usize,
}

/// `TextEdit`: `removed` units at `at` replaced by `inserted` units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextEdit {
    pub at: usize,
    pub removed: usize,
    pub inserted: usize,
}

/// `diffEdit(prev, next, caret)` (large-paste.ts:57).
pub fn diff_edit(prev: &str, next: &str, caret: Option<usize>) -> TextEdit {
    let p = units(prev);
    let n = units(next);
    diff_edit16(&p, &n, caret)
}

fn diff_edit16(p: &[u16], n: &[u16], caret: Option<usize>) -> TextEdit {
    let max = p.len().min(n.len());
    let mut at = 0;
    while at < max && p[at] == n[at] {
        at += 1;
    }
    let mut tail = 0;
    while tail < max - at && p[p.len() - 1 - tail] == n[n.len() - 1 - tail] {
        tail += 1;
    }
    let mut edit = TextEdit {
        at,
        removed: p.len() - at - tail,
        inserted: n.len() - at - tail,
    };
    if let Some(caret) = caret
        && (edit.removed == 0 || edit.inserted == 0)
    {
        let mut suffix = tail;
        while suffix < max && p[p.len() - 1 - suffix] == n[n.len() - 1 - suffix] {
            suffix += 1;
        }
        // `Math.max(0, prev.length - edit.removed - suffix)`.
        let lo = (p.len() as i64 - edit.removed as i64 - suffix as i64).max(0);
        let want = caret as i64 - edit.inserted as i64;
        if want >= lo && want < edit.at as i64 {
            edit.at = want as usize;
        }
    }
    edit
}

/// `applyEditToRanges(ranges, edit)` (large-paste.ts:89).
pub fn apply_edit_to_ranges(ranges: &[PasteRange], edit: TextEdit) -> Vec<PasteRange> {
    let TextEdit {
        at,
        removed,
        inserted,
    } = edit;
    let edit_end = at + removed;
    let shift = |x: usize| (x + inserted).saturating_sub(removed);
    let mut out = Vec::new();
    for r in ranges {
        if edit_end <= r.start {
            out.push(PasteRange {
                start: shift(r.start),
                end: shift(r.end),
            });
        } else if at >= r.end {
            out.push(*r);
        } else {
            if r.start < at {
                out.push(PasteRange {
                    start: r.start,
                    end: at,
                });
            }
            if r.end > edit_end {
                out.push(PasteRange {
                    start: at + inserted,
                    end: shift(r.end),
                });
            }
        }
    }
    out
}

/// `pastedSpans(ranges, text)` (large-paste.ts:114): the ranges clamped to
/// the text, merged where they overlap or touch, as strings.
pub fn pasted_spans(ranges: &[PasteRange], text: &str) -> Vec<String> {
    let t = units(text);
    let mut sorted: Vec<PasteRange> = ranges
        .iter()
        .map(|r| PasteRange {
            start: r.start,
            end: r.end.min(t.len()),
        })
        .filter(|r| r.end > r.start)
        .collect();
    // `Array.prototype.sort` is stable.
    sorted.sort_by_key(|r| r.start);
    let mut merged: Vec<PasteRange> = Vec::new();
    for r in sorted {
        match merged.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => merged.push(r),
        }
    }
    merged.iter().map(|r| slice16(&t, r.start, r.end)).collect()
}

/// `inlinePastesInText(segments, text)` (large-paste.ts:18): each segment,
/// trimmed, that is still in `text`.
pub fn inline_pastes_in_text(segments: &[String], text: &str) -> Vec<String> {
    segments
        .iter()
        .map(|s| trim(s))
        .filter(|t| !t.is_empty() && text.contains(*t))
        .map(str::to_owned)
        .collect()
}

// ------------------------------------------------------------------------
// invisible-unicode.ts

/// `rebaseRangesThroughStrip(ranges, text)` (invisible-unicode.ts:118):
/// the ranges, recorded against `text`, moved onto
/// `stripInvisibleUnicode(text).cleaned`; a range that collapses is dropped.
pub fn rebase_ranges_through_strip(ranges: &[PasteRange], text: &str) -> Vec<PasteRange> {
    let mut removed: Vec<(usize, usize)> = Vec::new();
    let mut at = 0;
    for c in text.chars() {
        if is_invisible(c) {
            removed.push((at, c.len_utf16()));
        }
        at += c.len_utf16();
    }
    if removed.is_empty() {
        return ranges.to_vec();
    }
    let map = |offset: usize| {
        let mut shift = 0;
        for &(index, length) in &removed {
            if index >= offset {
                break;
            }
            shift += length.min(offset - index);
        }
        offset - shift
    };
    ranges
        .iter()
        .filter_map(|r| {
            let (start, end) = (map(r.start), map(r.end));
            (end > start).then_some(PasteRange { start, end })
        })
        .collect()
}

// ------------------------------------------------------------------------
// image-intake.ts, file-paths.ts

/// `describeOversizedImages(names, limitBytes)` (image-intake.ts:8).
pub fn describe_oversized_images(names: &[String], limit_bytes: u64) -> Option<String> {
    if names.is_empty() {
        return None;
    }
    // `Math.round(limitBytes / (1024 * 1024))`.
    let mb = (limit_bytes as f64 / (1024.0 * 1024.0) + 0.5).floor();
    let mb = number_to_string(mb);
    if names.len() == 1 {
        return Some(format!(
            "\u{201c}{}\u{201d} is too large to attach (max {mb} MB).",
            names[0]
        ));
    }
    Some(format!(
        "{} images are too large to attach (max {mb} MB): {}",
        names.len(),
        names.join(", ")
    ))
}

/// `resolveDroppedPath(absPath, basename, cwd)` (file-paths.ts:172): the
/// path relative to the workspace when it is inside it, else absolute (the
/// basename when the OS path is unknown).
pub fn resolve_dropped_path(abs_path: Option<&str>, basename: &str, cwd: Option<&str>) -> String {
    let Some(abs) = abs_path.filter(|a| !a.is_empty()) else {
        return basename.to_owned();
    };
    let Some(cwd) = cwd.filter(|c| !c.is_empty()) else {
        return abs.to_owned();
    };
    // `stripTrailingSlash`: `s.replace(/\/+$/, "")`.
    let root = cwd.trim_end_matches('/');
    if root.is_empty() || abs == root {
        return abs.to_owned();
    }
    match abs.strip_prefix(root).and_then(|r| r.strip_prefix('/')) {
        Some(rel) => rel.to_owned(),
        None => abs.to_owned(),
    }
}

// ------------------------------------------------------------------------
// PromptInput.tsx

/// `stripImageToken(text, ordinal)` (PromptInput.tsx:217): every
/// `[Image #N]` and the one whitespace character after it. (The TS's
/// fallback, `\s?\[Image #N\]`, can only run when the first pattern
/// matched nothing, so it never removes anything.)
pub fn strip_image_token(text: &str, ordinal: f64) -> String {
    let token = format!("[Image #{}]", crate::rules::num_text(ordinal));
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(&token) {
        out.push_str(&rest[..at]);
        rest = &rest[at + token.len()..];
        if let Some(c) = rest.chars().next()
            && is_js_space(c)
        {
            rest = &rest[c.len_utf8()..];
        }
    }
    out.push_str(rest);
    out
}

/// The tokens an attach inserts at the caret: `[Image #N] ` each
/// (PromptInput.tsx:1720).
pub fn image_tokens(ordinals: &[f64]) -> String {
    ordinals
        .iter()
        .map(|o| format!("[Image #{}] ", crate::rules::num_text(*o)))
        .collect()
}

/// A dropped non-image file's mentions appended to `prev`
/// (PromptInput.tsx:2138): an `atMentionToken` each (quoted when it needs
/// to be, CC 2.1.346), joined by a space, after a space when `prev` doesn't
/// end in one, and a trailing space.
pub fn path_mentions(prev: &str, paths: &[String]) -> String {
    let tokens: Vec<String> = paths
        .iter()
        .map(|p| crate::mention::at_mention_token(p))
        .collect();
    let sep = if !prev.is_empty() && !prev.ends_with(' ') {
        " "
    } else {
        ""
    };
    format!("{prev}{sep}{} ", tokens.join(" "))
}

/// `text.replace(/\r\n?/g, "\n")`: a textarea stores line breaks as LF.
pub fn normalize_newlines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(c);
        }
    }
    out
}

/// What a plain-text paste does (`onPaste`, PromptInput.tsx:1850).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PastePlan {
    /// The large paste to record (the cleaned text, LF line breaks).
    pub pending: Option<String>,
    /// `stripInvisibleUnicode`'s count: when non-zero the paste is taken
    /// over and `cleaned` is inserted instead (and the notice shows).
    pub removed: usize,
    /// The text that lands in the box.
    pub cleaned: String,
}

/// `onPaste`'s text half: strip the invisible characters, and mark a large
/// paste (measured before the LF normalization, recorded after it).
pub fn paste_plan(pasted: &str) -> PastePlan {
    let strip = crate::rules::strip_invisible_unicode(pasted);
    PastePlan {
        pending: is_large_paste(&strip.cleaned).then(|| normalize_newlines(&strip.cleaned)),
        removed: strip.removed_count,
        cleaned: strip.cleaned,
    }
}

/// `pendingPasteRef`: the large paste `onPaste` just saw and the selection
/// it replaces (UTF-16).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PendingPaste {
    pub text: String,
    pub start: usize,
    pub end: usize,
}

/// The paste ranges' layout effect (PromptInput.tsx:400), for a value that
/// changed from `prev`: the paste's own edit when it is exactly what
/// happened, else the diff (the caret, UTF-16, settling a repeat), carried
/// through the ranges; the pending paste's range is added where it landed.
pub fn track_paste(
    prev: &str,
    value: &str,
    pending: Option<&PendingPaste>,
    caret: Option<usize>,
    ranges: &[PasteRange],
) -> Vec<PasteRange> {
    let p = units(prev);
    let v = units(value);
    let exact = pending.filter(|pp| {
        // `prev.slice(0, start) + text + prev.slice(end)`.
        let mut joined = p[..pp.start.min(p.len())].to_vec();
        joined.extend_from_slice(&units(&pp.text));
        joined.extend_from_slice(&p[pp.end.min(p.len())..]);
        joined == v
    });
    let edit = match exact {
        Some(pp) => TextEdit {
            at: pp.start,
            removed: pp.end.saturating_sub(pp.start),
            inserted: units(&pp.text).len(),
        },
        None => diff_edit16(&p, &v, caret),
    };
    let mut out = apply_edit_to_ranges(ranges, edit);
    if let Some(pp) = pending {
        let text = units(&pp.text);
        let start = if exact.is_some() {
            Some(pp.start)
        } else {
            index_of16(&v, &text)
        };
        if let Some(start) = start {
            out.push(PasteRange {
                start,
                end: start + text.len(),
            });
        }
    }
    out
}

/// submit()'s `wire` (PromptInput.tsx:1407, :1425): the cleaned text as it
/// goes out (`outgoingPromptText`, CC 2.1.347: the first line keeps its
/// indent, a `/` or `!` head is trimmed), its `\u{2022}` bullets back to
/// markdown.
pub fn send_wire(cleaned: &str) -> String {
    bullets_to_markdown(&claudius_client::shared::outgoing_prompt_text(cleaned))
}

/// The send's `inline_pastes` (PromptInput.tsx:1433): the ranges, moved
/// onto the cleaned text when characters were stripped (`removed`), merged
/// into spans, each in its bullet-converted form when that is how it reads
/// in `wire`, and kept when still in `wire`. Returns the ranges as sent
/// (what a failed send puts back) and the pastes.
pub fn send_inline_pastes(
    ranges: &[PasteRange],
    value: &str,
    stripped: &str,
    removed: usize,
    wire: &str,
) -> (Vec<PasteRange>, Vec<String>) {
    let sent = if removed > 0 {
        rebase_ranges_through_strip(ranges, value)
    } else {
        ranges.to_vec()
    };
    let spans: Vec<String> = pasted_spans(&sent, stripped)
        .into_iter()
        .map(|span| {
            let md = bullets_to_markdown(&span);
            if wire.contains(trim(&md)) { md } else { span }
        })
        .collect();
    let pastes = inline_pastes_in_text(&spans, wire);
    (sent, pastes)
}

// ------------------------------------------------------------------------
// Files

/// `File.type` for an image, as Chromium derives it from the name's
/// extension (its built-in tables, then the OS's): `None` for anything that
/// isn't an image. Not the TS's (the browser's), so not in the golden.
pub fn image_media_type(name: &str) -> Option<&'static str> {
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "apng" => "image/apng",
        "jpg" | "jpeg" | "jpe" | "jfif" | "pjpeg" | "pjp" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "svg" | "svgz" => "image/svg+xml",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "ico" => "image/x-icon",
        "heic" => "image/heic",
        "heif" => "image/heif",
        "xbm" => "image/x-xbitmap",
        _ => return None,
    })
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 with padding (`readAsDataURL`'s payload).
pub fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            B64[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// Standard base64 (padding optional, no whitespace); `None` when malformed.
pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let s = s.trim_end_matches('=');
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests;
