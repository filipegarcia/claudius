//! `GET /api/sessions/search` (`app/api/sessions/search/route.ts`): full-text
//! search across one workspace's raw `.jsonl` transcripts, the Sessions
//! page's "search inside the messages". The route lives in
//! `claudius-server`'s `session_search.rs`; everything it decides is here.
//!
//! What it scans: `projectRoot(dir)`, i.e. `homedir()/.claude/projects/` +
//! `encodeProjectDir(dir)` (every non-alphanumeric UTF-16 unit a `-`), under
//! `path.resolve`. That is `homedir()`, not `$CLAUDE_CONFIG_DIR`, and the
//! name is never hashed the way the SDK hashes cwds over 200 encoded chars,
//! as in TS. The encoded name is one `[A-Za-z0-9-]+` segment, so `dir` can't
//! climb out (`../..` is just `------`), and `assertWithin`'s refusal
//! ("invalid dir") is unreachable but kept.
//!
//! Which files: the folder's names (`readdir`: raw-byte order) that end in
//! `.jsonl`, each `stat`ed (following symlinks; any failure is mtime 0),
//! stable-sorted newest first by Node's `mtimeMs` double (ties keep name
//! order; 0 and pre-1970 times sort last), then cut to [`MAX_FILES`]. Names
//! that aren't a plain id (`^[A-Za-z0-9][A-Za-z0-9_-]*$` before `.jsonl`)
//! are dropped only after the cut, so they still take slots. Containment is
//! lexical (`resolve`, then `startsWith(base + "/")` right above each fs
//! call): a symlinked transcript is read wherever it points, as in TS. A
//! file that can't be read (unreadable, a directory, a dangling link) is
//! skipped, and so is one Node can't hold as a string (over 2 GiB, or over
//! V8's 2^29 − 24 units once decoded).
//!
//! How it reads (F02): TS holds each file whole as a string; here a worker
//! reads and scans it in bounded chunks (the `scan` module), with the
//! answer [`first_hit`] and [`snippet`] give on the whole text. The refusals
//! stay node's: the 2 GiB one from the regular file's size before any read,
//! the string-length one from the units decoded so far. Every byte decodes
//! to at most one unit, so a regular file of at most 2^29 − 24 bytes can't
//! be refused and its scan stops at the hit; any other file is decoded to
//! its end (or to the limit) before a hit counts, the units counted and
//! dropped chunk by chunk.
//!
//! The match: TS escapes the query (MDN's metacharacter escape) and runs
//! `new RegExp(escaped, "gi").exec(text)` on the lossily decoded text. Here
//! no regex is built: [`find`] is a linear scan for the query as a literal
//! under the `i` flag's rule *without* `u`, the ECMAScript `Canonicalize`
//! that V8 implements per UTF-16 unit ([`canonicalize`]): a unit's full
//! `toUpperCase` if that is one unit, unless it would map a non-ASCII unit
//! to ASCII. So `σ`/`ς`/`Σ`, `µ`/`μ`/`Μ` and `ǅ`/`ǆ`/`Ǆ` match each other;
//! `ß` (upper `SS`) matches only itself and not `ẞ`; `ı`, `ſ` and the
//! Kelvin sign don't match `i`/`s`/`k`; `İ` doesn't match `i`; `ΐ` and
//! `ﬁ` match only themselves; astral letters (`𐐀`/`𐐨`) are compared unit by
//! unit, so only exactly. That is not Unicode simple case folding (the `u`
//! flag), which would fold `ſ`, `K`, `ẞ`.
//!
//! Which match ([`first_hit`], CC 2.1.300): not every match counts. The
//! engine writes `api-request-shape` (the whole system prompt and the tools
//! JSON), `api-request-blob` and `api-request` entries into every
//! transcript, so a word from the system prompt used to match every
//! session. A match on a raw JSONL line holding the constant
//! [`API_REQUEST_LINE_MARKER`] is skipped and the walk jumps past that
//! whole line (TS moves the `g` regex's `lastIndex` to `lineEnd + 1`, so a
//! 2 MB dump costs one skip); the first match on any other line wins. The
//! line runs from the `\n` before the match's start to the one at or after
//! it; `lastIndexOf` is inclusive, so a match *on* a newline has its line
//! start past its line end, which reads as an empty line and an empty
//! snippet, as in TS.
//!
//! The snippet ([`snippet`]): [`SNIPPET_RADIUS`] UTF-16 units each side of
//! the match, clamped to the matched line so it never bleeds into a
//! neighbouring JSONL entry, so the window can split a surrogate pair (the
//! lone half is kept and `JSON.stringify` prints it as `\udxxx`); the raw
//! JSONL escapes
//! `\n` `\r` `\t` → space, `\"` → `"`, `\\` → `\` (three passes in that
//! order: `\\n` becomes `\ `), JS-whitespace runs → one space, trimmed, and
//! `…` on each side the window doesn't reach the end of the *line*.
//!
//! The order of the answer: TS reads [`CONCURRENCY`] files at a time and
//! pushes matches as reads complete, then keeps the first `limit`. Here the
//! answer is the first `limit` matches in scan order (newest first), which
//! is what TS answers whenever reads complete in the order they start (the
//! golden pins that with one libuv thread); under load TS can answer a big
//! file's match after a smaller, older one's.

use std::io::Read;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use claudius_agent::js;

use crate::js_string::MAX_STRING_LENGTH;
use crate::node_fs::IO_MAX_LENGTH;
use crate::{node_fs, node_path, paths, project_folders, sessions_list};

mod scan;

/// UTF-16 units of context on each side of the match.
pub const SNIPPET_RADIUS: usize = 60;
/// The newest this many `.jsonl` names are scanned.
pub const MAX_FILES: usize = 600;
/// Files read at once.
pub const CONCURRENCY: usize = 8;
/// The engine-internal entries skipped in content search (CC 2.1.300). In
/// raw JSONL an UNESCAPED `"type":"api-request` is a real JSON key, not
/// string content (a quote inside a string value is written `\"`), and the
/// prefix covers `api-request-shape`, `api-request-blob` and `api-request`.
/// A constant, never derived from the query.
pub const API_REQUEST_LINE_MARKER: &str = "\"type\":\"api-request";

/// What node can read into a string: `readFile`'s size refusal and V8's
/// string length ([`Limits::NODE`]; tests shrink them).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub io_max: u64,
    pub max_units: usize,
}

impl Limits {
    pub const NODE: Limits = Limits {
        io_max: IO_MAX_LENGTH,
        max_units: MAX_STRING_LENGTH,
    };

    /// node 22's `readFileHandle(fd, { encoding: "utf8" })` on a file the
    /// caller opened (the `open` stays at the caller's sink): `fstat`, a
    /// regular file over `io_max` bytes refused unread, then the bytes
    /// decoded with U+FFFD for invalid sequences (a BOM is kept), and a text
    /// over `max_units` UTF-16 units refused (`result += chunk` throws).
    /// `usage_seed` and `asset_ingest` read through it (I27), and
    /// `cost_aggregate` (I29); the search used to, and now reads in chunks
    /// with the same refusals (F02).
    pub fn read_utf8(self, file: std::fs::File) -> Result<String, ReadError> {
        let meta = file
            .metadata()
            .map_err(|e| ReadError::Fs(node_fs::uv_exception(&e, "fstat", None, None)))?;
        if meta.is_file() && meta.len() > self.io_max {
            return Err(ReadError::TooLarge(meta.len()));
        }
        // Every 3 bytes decode to at least one unit, so a text cut at this
        // many bytes is already too long for V8, as the whole one would be;
        // the cap keeps an endless file (a link to a device) from being read
        // forever, where node reads until the string overflows.
        let cap = 3 * (self.max_units as u64 + 1);
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut std::io::Read::take(file, cap), &mut bytes)
            .map_err(|e| ReadError::Fs(node_fs::uv_exception(&e, "read", None, None)))?;
        let text = match String::from_utf8(bytes) {
            Ok(s) => s,
            Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
        };
        if text.chars().map(char::len_utf16).sum::<usize>() > self.max_units {
            return Err(ReadError::TooLong);
        }
        Ok(text)
    }
}

/// Why `fs.promises.readFile(path, "utf8")` rejects ([`Limits::read_utf8`]).
/// `Display` is `String(err)`, the first line `console.warn` prints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadError {
    /// `open`, `fstat` or `read` failed: `Error: EISDIR: illegal operation
    /// on a directory, read`.
    Fs(node_fs::NodeError),
    /// `ERR_FS_FILE_TOO_LARGE`: a regular file of this many bytes.
    TooLarge(u64),
    /// V8's string-length `RangeError`.
    TooLong,
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadError::Fs(e) => write!(f, "Error: {}", e.message),
            ReadError::TooLarge(size) => write!(
                f,
                "RangeError [ERR_FS_FILE_TOO_LARGE]: File size ({size}) is greater than 2 GiB"
            ),
            ReadError::TooLong => f.write_str("RangeError: Invalid string length"),
        }
    }
}

impl std::error::Error for ReadError {}

const ELLIPSIS: u16 = 0x2026;
const NEWLINE: u16 = b'\n' as u16;
const BACKSLASH: u16 = b'\\' as u16;
const SPACE: u16 = b' ' as u16;

/// ECMAScript `Canonicalize(ch)` for a non-`u` `i` regex, as V8 runs it on
/// a UTF-16 unit: `toUpperCase` of the one-unit string, kept if it is one
/// unit and doesn't take a non-ASCII unit to ASCII; else the unit itself (a
/// lone surrogate is itself). The uppercase is node's own
/// ([`js_string::to_upper`](crate::js_string::to_upper)'s table), not
/// Rust's `char::to_uppercase`, whose Unicode version moves with the
/// toolchain: rustc 1.100's Unicode 18 pairs units node 22's ICU (Unicode
/// 17) keeps apart, such as U+0277 and U+A7DD.
pub fn canonicalize(unit: u16) -> u16 {
    table()[usize::from(unit)]
}

fn canonicalize_slow(unit: u16) -> u16 {
    let Some(c) = char::from_u32(u32::from(unit)) else {
        return unit;
    };
    let upper = crate::js_string::to_upper(c.encode_utf8(&mut [0; 4]));
    let mut upper = upper.encode_utf16();
    let (Some(cu), None) = (upper.next(), upper.next()) else {
        return unit;
    };
    if unit < 128 || cu >= 128 { cu } else { unit }
}

fn table() -> &'static [u16] {
    static TABLE: std::sync::OnceLock<Vec<u16>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| (0..=u16::MAX).map(canonicalize_slow).collect())
}

/// `new RegExp(escape(query), "gi").exec(text).index`: the first UTF-16
/// index where every unit of `query` matches under [`canonicalize`] (a
/// linear KMP scan, never a pattern). An empty query matches at 0.
pub fn find(text: &[u16], query: &[u16]) -> Option<usize> {
    find_from(text, query, 0)
}

/// [`find`] from `at` on (the `g` regex's `lastIndex`): `None` once `at` is
/// past the text, as `exec` answers with `lastIndex > length`.
pub fn find_from(text: &[u16], query: &[u16], at: usize) -> Option<usize> {
    if at > text.len() {
        return None;
    }
    find_units(text[at..].iter().copied(), query).map(|i| i + at)
}

fn find_units(text: impl Iterator<Item = u16>, query: &[u16]) -> Option<usize> {
    let needle: Vec<u16> = query.iter().map(|&u| canonicalize(u)).collect();
    if needle.is_empty() {
        return Some(0);
    }
    // KMP failure table over the canonical needle.
    let mut fail = vec![0usize; needle.len()];
    let mut k = 0;
    for i in 1..needle.len() {
        while k > 0 && needle[i] != needle[k] {
            k = fail[k - 1];
        }
        if needle[i] == needle[k] {
            k += 1;
        }
        fail[i] = k;
    }
    let mut k = 0;
    for (i, unit) in text.enumerate() {
        let unit = canonicalize(unit);
        while k > 0 && unit != needle[k] {
            k = fail[k - 1];
        }
        if unit == needle[k] {
            k += 1;
            if k == needle.len() {
                return Some(i + 1 - k);
            }
        }
    }
    None
}

/// The match the route takes, and the raw JSONL line it sits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hit {
    /// Its UTF-16 index in the text.
    pub index: usize,
    /// One past the `\n` before `index` (`lastIndexOf("\n", index) + 1`,
    /// so a match *on* a newline starts its line one past itself).
    pub line_start: usize,
    /// The `\n` at or after `index` (`indexOf`), else the text's length.
    pub line_end: usize,
}

/// The TS match walk (CC 2.1.300): the first match of `query` that isn't on
/// an [`API_REQUEST_LINE_MARKER`] line; a match on one jumps the scan past
/// that whole line.
pub fn first_hit(text: &[u16], query: &[u16]) -> Option<Hit> {
    let marker: Vec<u16> = API_REQUEST_LINE_MARKER.encode_utf16().collect();
    let mut at = 0;
    loop {
        let index = find_from(text, query, at)?;
        // `text.lastIndexOf("\n", index)` is inclusive of `index` (and an
        // empty query can match at the very end, where there is no unit).
        let line_start = text[..(index + 1).min(text.len())]
            .iter()
            .rposition(|&u| u == NEWLINE)
            .map_or(0, |p| p + 1);
        let line_end = text[index..]
            .iter()
            .position(|&u| u == NEWLINE)
            .map_or(text.len(), |p| index + p);
        // `text.slice(lineStart, lineEnd)`, which is empty when the start
        // is past the end.
        let line = text.get(line_start..line_end).unwrap_or_default();
        if find_literal(line, &marker).is_none() {
            return Some(Hit {
                index,
                line_start,
                line_end,
            });
        }
        at = line_end + 1;
    }
}

/// `haystack.includes(needle)`: a plain, case-sensitive scan.
fn find_literal(haystack: &[u16], needle: &[u16]) -> Option<usize> {
    if needle.len() > haystack.len() {
        return None;
    }
    (0..=haystack.len() - needle.len()).find(|&i| haystack[i..].starts_with(needle))
}

/// The snippet window `[start, end)` around a match of `len` units,
/// clamped to the hit's line (CC 2.1.300): `Math.max(lineStart, index -
/// RADIUS)` to `Math.max(start, Math.min(lineEnd, index + len + RADIUS))`.
fn window(hit: &Hit, len: usize) -> (usize, usize) {
    let start = hit.line_start.max(hit.index.saturating_sub(SNIPPET_RADIUS));
    let end = start.max(hit.line_end.min(hit.index + len + SNIPPET_RADIUS));
    (start, end)
}

/// The TS snippet for a match of `len` units at `hit` in `text`.
pub fn snippet(text: &[u16], hit: &Hit, len: usize) -> Vec<u16> {
    let (start, end) = window(hit, len);
    clean(
        &text[start..end],
        start > hit.line_start,
        end < hit.line_end,
    )
}

/// `.replace(/\\X/g, to)`: each `\` + `x` pair, left to right without
/// overlap, becomes `to`.
fn unescape(s: &[u16], x: &[u8], to: u16) -> Vec<u16> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == BACKSLASH
            && s.get(i + 1)
                .is_some_and(|&n| x.iter().any(|&b| u16::from(b) == n))
        {
            out.push(to);
            i += 2;
        } else {
            out.push(s[i]);
            i += 1;
        }
    }
    out
}

fn is_space(unit: u16) -> bool {
    // Every JS whitespace character is in the BMP; a surrogate never is one.
    char::from_u32(u32::from(unit)).is_some_and(js::is_whitespace)
}

/// The window's text as the TS cleans it, with the `…` marks.
fn clean(window: &[u16], before: bool, after: bool) -> Vec<u16> {
    let s = unescape(window, b"nrt", SPACE);
    let s = unescape(&s, b"\"", u16::from(b'"'));
    let s = unescape(&s, b"\\", BACKSLASH);
    // `.replace(/\s+/g, " ").trim()`
    let mut out = Vec::with_capacity(s.len() + 2);
    if before {
        out.push(ELLIPSIS);
    }
    let body = out.len();
    let mut gap = false;
    for u in s {
        if is_space(u) {
            gap = true;
            continue;
        }
        if gap && out.len() > body {
            out.push(SPACE);
        }
        gap = false;
        out.push(u);
    }
    if after {
        out.push(ELLIPSIS);
    }
    out
}

/// `Math.min(200, Math.max(1, Number(raw ?? "100") || 100))`, as the count
/// `matches.slice(0, limit)` keeps (a fraction truncates).
pub fn limit(raw: Option<&str>) -> usize {
    let n = js::to_number(raw.unwrap_or("100"));
    let n = if n.is_nan() || n == 0.0 { 100.0 } else { n };
    n.clamp(1.0, 200.0) as usize
}

/// `projectRoot(dir)`: `assertWithin(join(home, ".claude", "projects"),
/// encodeProjectDir(dir))`, or `None` where it throws `PathInjectionError`.
pub fn project_base(home: &str, dir: &str) -> Option<String> {
    let base = node_path::resolve(&[&node_path::join(&[home, ".claude", "projects"])]);
    let child = node_path::resolve(&[&base, &paths::encode_project_dir(dir)]);
    // The child is one non-empty `[A-Za-z0-9-]+` segment, so it is never the
    // base itself and always under it; TS's empty, NUL and equality tests
    // can't fire.
    child.starts_with(&format!("{base}/")).then_some(child)
}

/// The `.jsonl` names under each of `bases` in scan order: newest `mtimeMs` first,
/// ties in `readdir` order, at most [`MAX_FILES`]. Empty when none can
/// be listed.
pub fn list_files<'a>(bases: &[&'a str]) -> Vec<(&'a str, String)> {
    let mut files: Vec<((&str, String), f64)> = Vec::new();
    for base in bases {
        let under = format!("{base}/");
        let names = node_fs::readdir(base).unwrap_or_default();
        for name in names.into_iter().filter(|n| n.ends_with(".jsonl")) {
            let target = node_path::resolve(&[base, &name]);
            let mut mtime = 0.0;
            if target.starts_with(&under) {
                mtime = std::fs::metadata(&target)
                    .and_then(|m| m.modified())
                    .map_or(0.0, node_fs::mtime_ms);
            }
            files.push(((base, name), mtime));
        }
    }
    // `sort((a, b) => b.mtime - a.mtime)`: stable, and the times are finite.
    files.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    files.truncate(MAX_FILES);
    files.into_iter().map(|(file, _)| file).collect()
}

/// One `SessionContentMatch`; `snippet` is UTF-16 since it can hold a lone
/// surrogate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub session_id: String,
    pub snippet: Vec<u16>,
}

/// `^[A-Za-z0-9][A-Za-z0-9_-]*$`
fn is_session_id(id: &str) -> bool {
    let b = id.as_bytes();
    b.first().is_some_and(u8::is_ascii_alphanumeric)
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'-')
}

/// A worker's read buffers, reused for every file it scans: `chunk` bytes
/// (plus a sequence cut at the last chunk's end) and their units.
struct Buffers {
    bytes: Vec<u8>,
    units: Vec<u16>,
}

impl Buffers {
    fn new(chunk: usize) -> Buffers {
        Buffers {
            bytes: vec![0; chunk.max(1) + 3],
            units: Vec::with_capacity(chunk.max(1) + 3),
        }
    }
}

/// One worker step: `name`'s match, if it is a plain id that reads and
/// holds `query`.
fn scan_file(
    base: &str,
    name: &str,
    pat: &scan::Pattern,
    limits: Limits,
    buf: &mut Buffers,
) -> Option<Match> {
    let session_id = name.strip_suffix(".jsonl")?;
    if !is_session_id(session_id) {
        return None;
    }
    // Inline path-injection barrier at the sinks: resolve under the base and
    // confirm containment.
    let target = node_path::resolve(&[base, name]);
    if !target.starts_with(&format!("{base}/")) {
        return None;
    }
    // `readFile(target, "utf8")`: any rejection skips the file.
    let mut file = std::fs::File::open(&target).ok()?;
    let meta = file.metadata().ok()?;
    if meta.is_file() && meta.len() > limits.io_max {
        return None; // ERR_FS_FILE_TOO_LARGE
    }
    // A byte decodes to at most one unit, so this file can't be too long
    // for V8 and its first hit is final.
    let fits = meta.is_file() && meta.len() <= limits.max_units as u64;
    let found = scan_read(&mut file, fits, pat, limits.max_units, buf)?;
    Some(Match {
        session_id: session_id.to_owned(),
        snippet: found.snippet,
    })
}

/// Reads `file` to its end through `buf`, decoding and walking each chunk:
/// the walk's answer, or `None` when the read fails, the text decodes to
/// more than `max_units`, or nothing matches. When `fits`, the read stops
/// at the answer.
fn scan_read(
    file: &mut impl Read,
    fits: bool,
    pat: &scan::Pattern,
    max_units: usize,
    buf: &mut Buffers,
) -> Option<scan::Found> {
    let mut scanner = scan::Scanner::new(pat);
    let (mut carry, mut units, mut done) = (0, 0usize, false);
    loop {
        let read = match file.read(&mut buf.bytes[carry..]) {
            Ok(read) => read,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        };
        let filled = carry + read;
        buf.units.clear();
        carry = scan::decode(&buf.bytes[..filled], read == 0, &mut buf.units);
        buf.bytes.copy_within(filled - carry..filled, 0);
        units += buf.units.len();
        if units > max_units {
            return None; // V8's "Invalid string length"
        }
        if !done {
            done = scanner.feed(&buf.units);
        }
        if read == 0 || (done && fits) {
            break;
        }
    }
    scanner.finish()
}

/// The route's search over `base`: the first `limit` matching files in
/// scan order, read [`CONCURRENCY`] at a time. Workers stop taking files
/// once `limit` matches are in, and every file before the cursor has been
/// read by then, so the first `limit` by index are the answer.
pub fn search_in(bases: &[&str], query: &str, limit: usize) -> Vec<Match> {
    search_with(bases, query, limit, Limits::NODE)
}

fn search_with(bases: &[&str], query: &str, limit: usize, limits: Limits) -> Vec<Match> {
    search_chunked(bases, query, limit, limits, scan::CHUNK_BYTES)
}

/// [`search_with`], reading `chunk` bytes at a time (tests shrink it).
fn search_chunked(
    bases: &[&str],
    query: &str,
    limit: usize,
    limits: Limits,
    chunk: usize,
) -> Vec<Match> {
    let files = list_files(bases);
    let query: Vec<u16> = query.encode_utf16().collect();
    let pat = scan::Pattern::new(&query);
    let cursor = AtomicUsize::new(0);
    let found = AtomicUsize::new(0);
    let hits = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..CONCURRENCY.min(files.len()) {
            s.spawn(|| {
                let mut buf = Buffers::new(chunk);
                while found.load(Ordering::SeqCst) < limit {
                    let i = cursor.fetch_add(1, Ordering::SeqCst);
                    let Some((base, name)) = files.get(i) else {
                        break;
                    };
                    if let Some(m) = scan_file(base, name, &pat, limits, &mut buf) {
                        hits.lock().unwrap().push((i, m));
                        found.fetch_add(1, Ordering::SeqCst);
                    }
                }
            });
        }
    });
    let mut hits = hits.into_inner().unwrap();
    hits.sort_by_key(|(i, _)| *i);
    // A chat that is in two folders is one.
    let mut seen = std::collections::HashSet::new();
    let matches = hits.into_iter().map(|(_, m)| m);
    let once = matches.filter(|m| seen.insert(m.session_id.clone()));
    once.take(limit).collect()
}

/// `JSON.stringify({ matches })`.
pub fn matches_json(matches: &[Match]) -> String {
    let mut out = String::from(r#"{"matches":["#);
    for (i, m) in matches.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(r#"{"sessionId":"#);
        out.push_str(&js::stringify(&serde_json::Value::from(
            m.session_id.as_str(),
        )));
        out.push_str(r#","snippet":"#);
        js::stringify_utf16(&m.snippet, &mut out);
        out.push('}');
    }
    out.push_str("]}");
    out
}

/// The whole handler on the `searchParams.get` values: status and JSON body.
/// `home` is `os.homedir()`.
pub fn respond(
    home: &str,
    q: Option<&str>,
    dir: Option<&str>,
    raw_limit: Option<&str>,
) -> (u16, String) {
    let q = q.unwrap_or_default();
    let dir = dir.unwrap_or_default();
    let limit = limit(raw_limit);
    if js::trim(q).is_empty() {
        return (200, r#"{"matches":[]}"#.into());
    }
    if dir.is_empty() {
        return (400, r#"{"error":"dir is required"}"#.into());
    }
    let Some(base) = project_base(home, dir) else {
        return (400, r#"{"error":"invalid dir"}"#.into());
    };
    // The TS looks only in `base` (GF506).
    let projects = node_path::resolve(&[&node_path::join(&[home, ".claude", "projects"])]);
    let mut all = project_folders::of(&projects, dir).unwrap_or_default();
    // The chats in its git worktrees too (GF510). Like the SDK's list, this
    // leaves out those of a deleted one. No workspace is a relative folder,
    // which would be looked up from the server's own.
    let worktrees = dir
        .starts_with('/')
        .then(|| sessions_list::git_worktrees(dir));
    for worktree in worktrees.into_iter().flatten() {
        let more = project_folders::of(&projects, &worktree).unwrap_or_default();
        all.extend(
            more.into_iter()
                .filter(|f| !all.contains(f))
                .collect::<Vec<_>>(),
        );
    }
    let mut bases: Vec<&str> = all.iter().map(|f| f.dir.as_str()).collect();
    if !bases.contains(&base.as_str()) {
        bases.insert(0, &base);
    }
    (200, matches_json(&search_in(&bases, q, limit)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn canonicalize_follows_to_upper_case_with_the_two_refusals() {
        for (c, want) in [
            ('a', 'A'),
            ('A', 'A'),
            ('σ', 'Σ'),
            ('ς', 'Σ'),
            ('µ', 'Μ'),
            ('ǅ', 'Ǆ'),
            ('ß', 'ß'),
            ('ẞ', 'ẞ'),
            ('ı', 'ı'),
            ('ſ', 'ſ'),
            ('\u{212a}', '\u{212a}'),
            ('İ', 'İ'),
            ('ΐ', 'ΐ'),
            ('ﬁ', 'ﬁ'),
            ('ꭰ', 'Ꭰ'),
            ('ა', 'Ა'),
        ] {
            assert_eq!(canonicalize(c as u16), want as u16, "{c}");
        }
        assert_eq!(canonicalize(0xd801), 0xd801, "a surrogate is itself");
    }

    #[test]
    fn find_is_literal_and_linear() {
        assert_eq!(find(&u("Hello WORLD"), &u("world")), Some(6));
        assert_eq!(find(&u("a.b"), &u(".")), Some(1));
        assert_eq!(find(&u("axb"), &u("a.b")), None);
        assert_eq!(find(&u("ΟΔΟΣ"), &u("οδος")), Some(0));
        assert_eq!(find(&u("straße"), &u("STRASSE")), None);
        assert_eq!(find(&u("x𐐀"), &u("𐐨")), None);
        assert_eq!(find(&u("x𐐀"), &u("𐐀")), Some(1));
        assert_eq!(find(&u("abc"), &u("")), Some(0));
        // KMP restarts inside a partial match.
        assert_eq!(find(&u("aabaabaaab"), &u("AABAAAB")), Some(3));
        assert_eq!(find(&u("aabaabaab"), &u("aabaaab")), None);
        assert_eq!(find(&u("aabaabaaabaaab"), &u("aaab")), Some(6));
        assert_eq!(find(&u("abababc"), &u("ababc")), Some(2));
        // The failure table falls back through a non-zero prefix.
        assert_eq!(find(&u("aabaaabaaaa"), &u("aabaaaa")), Some(4));
        let long = "a".repeat(200_000);
        assert_eq!(find(&u(&long), &u(&format!("{}b", "a".repeat(5000)))), None);
    }

    /// The route's answer for one text: the snippet of its first hit.
    fn snip(t: &str, q: &str) -> Option<String> {
        let t = u(t);
        let hit = first_hit(&t, &u(q))?;
        Some(String::from_utf16_lossy(&snippet(
            &t,
            &hit,
            q.encode_utf16().count(),
        )))
    }

    #[test]
    fn api_request_lines_are_skipped_and_snippets_stay_on_their_line() {
        let shape = |w: &str| format!("{{\"type\":\"api-request-shape\",\"shape\":\"{w}\"}}");
        let user = |w: &str| format!("{{\"type\":\"user\",\"message\":\"{w}\"}}");
        // Only in a shape line: no match at all.
        assert_eq!(
            snip(
                &format!("{}\n{}\n", shape("zephyrine"), user("hi")),
                "zephyrine"
            ),
            None
        );
        // The later real line wins, and the snippet keeps to it.
        let both = format!(
            "{}\n{}\n",
            shape("marmalade free"),
            user("marmaladeword here")
        );
        assert_eq!(
            snip(&both, "marmalade").as_deref(),
            Some(&*user("marmaladeword here"))
        );
        // All three variants are skipped; so is a blob before the real line.
        for t in ["api-request-shape", "api-request-blob", "api-request"] {
            let line = format!("{{\"type\":\"{t}\",\"x\":\"wombat\"}}");
            assert_eq!(snip(&format!("{line}\n"), "wombat"), None, "{t}");
            assert_eq!(
                snip(&format!("{line}\n{}\n", user("wombat")), "wombat").as_deref(),
                Some(&*user("wombat")),
            );
        }
        // An escaped marker inside a string value is not the key.
        let escaped = r#"{"type":"user","message":"\"type\":\"api-request wombat"}"#;
        assert!(snip(escaped, "wombat").is_some());
        // The marker anywhere on the line counts, not just at its start.
        assert_eq!(
            snip(
                "{\"a\":1,\"type\":\"api-request\",\"b\":\"wombat\"}\n",
                "wombat"
            ),
            None
        );
        // The window never crosses into the neighbouring entry.
        let noisy = format!(
            "{}\n{}\n{}\n",
            shape(&"s".repeat(80)),
            user("xyzzy"),
            shape(&"t".repeat(80))
        );
        assert_eq!(snip(&noisy, "xyzzy").as_deref(), Some(&*user("xyzzy")));
        // A match on a newline: the line start sits past the line end.
        assert_eq!(snip("ab\ncd", "\nc").as_deref(), Some(""));
        // A skip past the last line ends the walk.
        assert_eq!(snip("{\"type\":\"api-request\",\"b\":\"q\"}", "q"), None);
        // An empty query can't reach the route (a blank `q` answers early),
        // but the walk still terminates on one and never panics.
        assert_eq!(snip("abc", "").as_deref(), Some("abc"));
        assert_eq!(snip("", "").as_deref(), Some(""));
        assert_eq!(snip("{\"type\":\"api-request\"}", ""), None);
    }

    #[test]
    fn snippets_unescape_in_pass_order_and_mark_cuts() {
        let s = |t: &str, q: &str| snip(t, q).unwrap();
        assert_eq!(s(r#"a\nb\"c\\d\\ne"#, "c"), r#"a b"c\d\ e"#);
        assert_eq!(s(" \t x  y\u{85}z\u{feff} ", "x"), "x y\u{85}z");
        let long = format!("{}Mid{}", "a".repeat(70), "b".repeat(70));
        assert_eq!(
            s(&long, "mid"),
            format!("…{}Mid{}…", "a".repeat(60), "b".repeat(60))
        );
        assert_eq!(
            s(&format!("{}x", "a".repeat(60)), "x"),
            format!("{}x", "a".repeat(60))
        );
        assert_eq!(
            s(&format!("{}x", "a".repeat(61)), "x"),
            format!("…{}x", "a".repeat(60))
        );
    }

    #[test]
    fn limit_coerces_like_the_route() {
        for (raw, want) in [
            (None, 100),
            (Some(""), 100),
            (Some("0"), 100),
            (Some("abc"), 100),
            (Some("-3"), 1),
            (Some("0.5"), 1),
            (Some("2.9"), 2),
            (Some("1e3"), 200),
            (Some("Infinity"), 200),
            (Some("0x10"), 16),
        ] {
            assert_eq!(limit(raw), want, "{raw:?}");
        }
    }

    #[test]
    fn the_base_is_the_resolved_encoded_project_dir() {
        assert_eq!(
            project_base("/h", "/w/x.y").as_deref(),
            Some("/h/.claude/projects/-w-x-y")
        );
        assert_eq!(
            project_base("/h/../h2/", "../..").as_deref(),
            Some("/h2/.claude/projects/-----")
        );
        assert_eq!(
            project_base("/h", "😀").as_deref(),
            Some("/h/.claude/projects/--")
        );
    }

    fn ids(matches: Vec<Match>) -> Vec<String> {
        matches.into_iter().map(|m| m.session_id).collect()
    }

    #[cfg(unix)]
    #[test]
    fn reads_stop_where_node_cannot_hold_the_text() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().to_str().unwrap().to_owned();
        std::fs::write(dir.path().join("ten.jsonl"), "needle1234").unwrap();
        std::fs::write(dir.path().join("wide.jsonl"), "n€€€").unwrap();
        std::fs::write(dir.path().join("long.jsonl"), "€€€€x").unwrap();
        std::os::unix::fs::symlink("/dev/zero", dir.path().join("zero.jsonl")).unwrap();
        let find = |io_max, max_units, q: &str| {
            ids(search_with(&[&base], q, 100, Limits { io_max, max_units }))
        };
        assert_eq!(find(10, 10, "needle"), ["ten"]);
        assert!(find(9, 10, "needle").is_empty(), "10 bytes: refused unread");
        assert!(find(10, 9, "needle").is_empty(), "10 units: too long");
        // 10 bytes, 4 units: under the 15-byte cap, so read whole.
        assert_eq!(find(100, 4, "€€€"), ["wide"]);
        assert!(find(100, 3, "€€€").is_empty());
        // 13 bytes, 5 units: too long, even though its first 12 bytes aren't.
        assert!(find(100, 4, "€€€€").is_empty());
        assert_eq!(find(100, 5, "€€€€"), ["long"]);
        // An endless file is cut at the cap, and that is too long.
        assert!(find(100, 4, "\0").is_empty());
        assert_eq!(Limits::NODE.max_units, 536_870_888);
        assert_eq!(Limits::NODE.io_max, 2_147_483_647);
    }

    /// `Limits::read_utf8` at both limits, on ASCII, multi-byte and invalid
    /// UTF-8 (node 22 counts the same units: `Buffer#toString` gives 2, 4
    /// and 9 for the three texts below).
    #[test]
    fn read_utf8_stops_where_node_does() {
        let dir = tempfile::tempdir().unwrap();
        let put = |name: &str, bytes: &[u8]| {
            let p = dir.path().join(name);
            std::fs::write(&p, bytes).unwrap();
            p
        };
        let read = |p: &std::path::Path, io_max, max_units| {
            Limits { io_max, max_units }.read_utf8(std::fs::File::open(p).unwrap())
        };
        // A BOM is kept and is one unit: 4 bytes, 2 units.
        let bom = put("bom", b"\xef\xbb\xbfA");
        assert_eq!(read(&bom, 4, 2).as_deref(), Ok("\u{feff}A"));
        assert_eq!(read(&bom, 3, 2), Err(ReadError::TooLarge(4)));
        assert_eq!(read(&bom, 4, 1), Err(ReadError::TooLong));
        // 2-, 3- and 4-byte characters: 9 bytes, 4 units.
        let wide = put("wide", "é€😀".as_bytes());
        assert_eq!(read(&wide, 9, 4).as_deref(), Ok("é€😀"));
        assert_eq!(read(&wide, 8, 4), Err(ReadError::TooLarge(9)));
        assert_eq!(read(&wide, 9, 3), Err(ReadError::TooLong));
        // One U+FFFD per maximal subpart (ff | e2 82 | ed | a0 | 80 | f0 |
        // 80 | e2 82 at the end): 11 bytes, 9 units.
        let bad = put("bad", b"\xff\xe2\x82a\xed\xa0\x80\xf0\x80\xe2\x82");
        let want = "\u{fffd}\u{fffd}a\u{fffd}\u{fffd}\u{fffd}\u{fffd}\u{fffd}\u{fffd}";
        assert_eq!(read(&bad, 11, 9).as_deref(), Ok(want));
        assert_eq!(read(&bad, 10, 9), Err(ReadError::TooLarge(11)));
        assert_eq!(read(&bad, 11, 8), Err(ReadError::TooLong));
        // 13 bytes, 5 units: too long at 4, though its first 12 bytes (a
        // `3 * max_units` cap) would pass.
        let long = put("long", "€€€€x".as_bytes());
        assert_eq!(read(&long, 100, 5).as_deref(), Ok("€€€€x"));
        assert_eq!(read(&long, 100, 4), Err(ReadError::TooLong));
        let empty = put("empty", b"");
        assert_eq!(read(&empty, 0, 0).as_deref(), Ok(""));
        // A directory opens and fails at `read`, without a path.
        let e = read(dir.path(), 100, 100).unwrap_err();
        assert_eq!(
            e.to_string(),
            "Error: EISDIR: illegal operation on a directory, read"
        );
        assert!(matches!(e, ReadError::Fs(ref n) if n.code == "EISDIR" && n.path.is_none()));
        // Only a regular file's size is checked: a directory's isn't 0.
        assert!(std::fs::metadata(dir.path()).unwrap().len() > 0);
        assert_eq!(read(dir.path(), 0, 100), Err(e));
        // node 22's own text for each limit (the I27 probe of the real
        // `readFile`).
        assert_eq!(
            ReadError::TooLarge(2_147_483_648).to_string(),
            "RangeError [ERR_FS_FILE_TOO_LARGE]: File size (2147483648) is greater than 2 GiB"
        );
        assert_eq!(
            ReadError::TooLong.to_string(),
            "RangeError: Invalid string length"
        );
    }

    /// An endless file (no size) is read up to the cap, and that is too
    /// long.
    #[cfg(unix)]
    #[test]
    fn read_utf8_caps_an_endless_file() {
        let zero = || std::fs::File::open("/dev/zero").unwrap();
        let limits = Limits {
            io_max: 0,
            max_units: 4,
        };
        assert_eq!(limits.read_utf8(zero()), Err(ReadError::TooLong));
    }

    #[test]
    fn the_answer_is_the_first_matches_in_scan_order() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().to_str().unwrap().to_owned();
        let mut want = Vec::new();
        for i in 0..40u64 {
            let p = dir.path().join(format!("f{i:02}.jsonl"));
            std::fs::write(&p, if i % 3 == 0 { "miss" } else { "a hit" }).unwrap();
            let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000 + i);
            std::fs::File::open(&p)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(t))
                .unwrap();
            if i % 3 != 0 {
                want.insert(0, format!("f{i:02}"));
            }
        }
        std::fs::write(dir.path().join("f99.txt"), "a hit").unwrap();
        for _ in 0..20 {
            assert_eq!(ids(search_in(&[&base], "HIT", 5)), want[..5]);
            assert_eq!(ids(search_in(&[&base], "hit", 200)), want);
            assert_eq!(ids(search_in(&[&base], "hit", 1)), want[..1]);
        }
        assert_eq!(list_files(&[&base]).len(), 40);
        assert!(search_in(&[&format!("{base}/nope")], "hit", 5).is_empty());
    }

    #[test]
    fn session_ids_are_plain_tokens() {
        for ok in ["a", "A9", "a_b-c", "0-"] {
            assert!(is_session_id(ok), "{ok}");
        }
        for bad in ["", "-a", "_a", "a.b", "a b", "é", "a\n"] {
            assert!(!is_session_id(bad), "{bad:?}");
        }
    }
}
