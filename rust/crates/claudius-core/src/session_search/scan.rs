//! The search's bounded-memory read (F02). TS reads each transcript whole
//! (`readFile(target, "utf8")`) and walks the string with its `g` regex.
//! Holding that string as UTF-16 cost about 320 MB for a 107 MB file, with
//! [`CONCURRENCY`](super::CONCURRENCY) workers at once. Here a worker reads
//! [`CHUNK_BYTES`] at a time into buffers it reuses for every file, so a
//! search holds at most `CONCURRENCY × (CHUNK_BYTES + 3)` bytes plus as many
//! UTF-16 units, whatever the files' sizes:
//!
//! * [`decode`] turns each chunk into the units the whole file decodes to
//!   (`String::from_utf8_lossy`, one U+FFFD per maximal invalid subpart, a
//!   BOM kept). A sequence cut at the chunk's end waits for the next one.
//! * [`Scanner`] walks the units once and answers what
//!   [`first_hit`](super::first_hit) and [`snippet`](super::snippet) answer
//!   on the whole text. The match state carries from chunk to chunk, so a
//!   straddling match is found without scanning anything twice. The chunks
//!   overlap by the last `query + SNIPPET_RADIUS - 1` units, which hold a
//!   straddling match's start and its snippet's left side. Each line's
//!   `api-request` marker is tracked as the line streams past, so a
//!   multi-megabyte line is never held: a match waits ([`Pending`]) until
//!   its line ends or shows the marker, keeping only its snippet window.

use std::collections::VecDeque;

use super::{API_REQUEST_LINE_MARKER, Hit, NEWLINE, SNIPPET_RADIUS, clean, table, window};

/// Bytes read per step.
pub(super) const CHUNK_BYTES: usize = 256 * 1024;

const REPLACEMENT: u16 = 0xfffd;

/// Decodes `bytes` onto `out` as `String::from_utf8_lossy` + `encode_utf16`
/// would, and returns how many trailing bytes are a sequence cut short, left
/// for the caller to put before the next chunk's bytes. At the `last` chunk
/// a cut sequence is one U+FFFD, as at the end of a whole file.
pub(super) fn decode(bytes: &[u8], last: bool, out: &mut Vec<u16>) -> usize {
    let mut rest = bytes;
    loop {
        match std::str::from_utf8(rest) {
            Ok(s) => {
                push_utf16(s, out);
                return 0;
            }
            Err(e) => {
                let (valid, after) = rest.split_at(e.valid_up_to());
                if let Ok(s) = std::str::from_utf8(valid) {
                    push_utf16(s, out);
                }
                match e.error_len() {
                    Some(bad) => {
                        out.push(REPLACEMENT);
                        rest = &after[bad..];
                    }
                    None if last => {
                        out.push(REPLACEMENT);
                        return 0;
                    }
                    None => return after.len(),
                }
            }
        }
    }
}

/// `out.extend(s.encode_utf16())`, with ASCII runs (most of a transcript)
/// widened a block at a time.
fn push_utf16(s: &str, out: &mut Vec<u16>) {
    let bytes = s.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        let mut ascii = at;
        while ascii + 32 <= bytes.len() && bytes[ascii..ascii + 32].is_ascii() {
            ascii += 32;
        }
        ascii += bytes[ascii..].iter().take_while(|b| b.is_ascii()).count();
        out.extend(bytes[at..ascii].iter().map(|&b| u16::from(b)));
        // Then up to the next ASCII byte, which is always a char boundary.
        let other = ascii + bytes[ascii..].iter().take_while(|b| !b.is_ascii()).count();
        out.extend(s[ascii..other].encode_utf16());
        at = other;
    }
}

/// The first `x` in `units`, compared a block at a time.
fn find_unit(units: &[u16], x: u16) -> Option<usize> {
    let mut at = 0;
    for block in units.chunks_exact(32) {
        if block.iter().fold(false, |any, &u| any | (u == x)) {
            break;
        }
        at += 32;
    }
    units[at..].iter().position(|&u| u == x).map(|i| at + i)
}

/// Every unit after its canonical unit, sorted: a case class is a range.
fn classes() -> &'static [(u16, u16)] {
    static CLASSES: std::sync::OnceLock<Vec<(u16, u16)>> = std::sync::OnceLock::new();
    CLASSES.get_or_init(|| {
        let table = table();
        let mut all: Vec<(u16, u16)> = (0..=u16::MAX).map(|u| (table[usize::from(u)], u)).collect();
        all.sort_unstable();
        all
    })
}

/// The KMP failure table of `needle`.
fn failure(needle: &[u16]) -> Vec<usize> {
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
    fail
}

/// The query, compiled once per search and shared by the workers.
pub(super) struct Pattern {
    /// The query's units under [`canonicalize`](super::canonicalize).
    needle: Vec<u16>,
    fail: Vec<usize>,
    /// Where the query's first `\n` is: only a `\n` canonicalizes to one,
    /// so a match holding one ends the line its start is on there.
    newline_at: Option<usize>,
    /// How many `\n` the query holds.
    newlines: usize,
    marker: Vec<u16>,
    marker_fail: Vec<usize>,
    /// The units that can move the walk from its rest state (no partial
    /// match of the query or the marker): the query's first unit's class,
    /// the marker's first unit and `\n`.
    starts: Box<[bool; 0x10000]>,
}

impl Pattern {
    pub(super) fn new(query: &[u16]) -> Pattern {
        let table = table();
        let needle: Vec<u16> = query.iter().map(|&u| table[usize::from(u)]).collect();
        let marker: Vec<u16> = API_REQUEST_LINE_MARKER.encode_utf16().collect();
        let mut starts: Box<[bool; 0x10000]> = vec![false; 0x10000]
            .into_boxed_slice()
            .try_into()
            .expect("a unit table");
        if let Some(&first) = needle.first() {
            let classes = classes();
            let from = classes.partition_point(|&(canon, _)| canon < first);
            for &(_, unit) in classes[from..]
                .iter()
                .take_while(|&&(canon, _)| canon == first)
            {
                starts[usize::from(unit)] = true;
            }
        }
        starts[usize::from(NEWLINE)] = true;
        starts[usize::from(marker[0])] = true;
        Pattern {
            starts,
            fail: failure(&needle),
            newline_at: needle.iter().position(|&u| u == NEWLINE),
            newlines: needle.iter().filter(|&&u| u == NEWLINE).count(),
            needle,
            marker_fail: failure(&marker),
            marker,
        }
    }

    /// Units a chunk carries over from the one before: a match ending at a
    /// chunk's first unit starts `len - 1` back, and its window starts up
    /// to [`SNIPPET_RADIUS`] before that.
    fn overlap(&self) -> usize {
        (self.needle.len() + SNIPPET_RADIUS).saturating_sub(1)
    }
}

/// A line that ended, kept while a query holding `\n` can still match from
/// it.
#[derive(Debug, Clone, Copy)]
struct Line {
    start: usize,
    /// Its `\n`.
    end: usize,
    marker: bool,
}

/// A match on the current line, waiting for the line to end (it wins) or to
/// show the marker (the walk skips the line).
#[derive(Debug)]
struct Pending {
    index: usize,
    line_start: usize,
    /// The snippet window's first unit.
    from: usize,
    /// The window's units from `from`, up to the match's end + the radius.
    units: Vec<u16>,
}

/// The walk's answer: the [`Hit`] [`first_hit`](super::first_hit) finds on
/// the whole text, and its [`snippet`](super::snippet).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Found {
    pub hit: Hit,
    pub snippet: Vec<u16>,
}

/// The TS match walk over units fed in chunks ([`Scanner::feed`], then
/// [`Scanner::finish`] at the end of the file).
pub(super) struct Scanner<'p> {
    pat: &'p Pattern,
    /// The index of the next unit fed.
    pos: usize,
    /// The query's KMP state.
    k: usize,
    /// The marker's KMP state on the current line.
    mk: usize,
    line_start: usize,
    /// The current line holds the marker so far.
    line_marker: bool,
    /// The walk's `lastIndex`: a match starting before it doesn't count.
    /// `usize::MAX` skips the rest of the current line (the walk resumes
    /// one past its `\n`).
    min_start: usize,
    /// The last `newlines` lines that ended.
    lines: VecDeque<Line>,
    pending: Option<Pending>,
    /// The overlap: the last [`Pattern::overlap`] units fed.
    tail: Vec<u16>,
    found: Option<Found>,
}

impl<'p> Scanner<'p> {
    pub(super) fn new(pat: &'p Pattern) -> Scanner<'p> {
        Scanner {
            pat,
            pos: 0,
            k: 0,
            mk: 0,
            line_start: 0,
            line_marker: false,
            min_start: 0,
            lines: VecDeque::new(),
            pending: None,
            tail: Vec::with_capacity(pat.overlap()),
            found: None,
        }
    }

    /// Walks the next units; `true` once the answer is known (the rest of
    /// the file can't change it).
    pub(super) fn feed(&mut self, chunk: &[u16]) -> bool {
        if self.found.is_some() {
            return true;
        }
        let pat = self.pat;
        let table: &[u16; 0x10000] = table().try_into().expect("a unit table");
        let n = pat.needle.len();
        let base = self.pos;
        let mut k = self.k;
        let mut mk = self.mk;
        let mut i = 0;
        while i < chunk.len() {
            // Fast paths over units that can't change the answer (an empty
            // query matches at every unit, so it takes none). A skip can
            // leave `k` / `mk` stale only where a `\n` resets them first.
            if n > 0 {
                let rest = &chunk[i..];
                let skip = match &self.pending {
                    // A query without `\n` matches inside one line, so the
                    // rest of a line that can't hold a counted match goes.
                    None if pat.newlines == 0
                        && (self.line_marker || self.min_start == usize::MAX) =>
                    {
                        find_unit(rest, NEWLINE)
                    }
                    // At rest, only a unit in `starts` moves the walk.
                    None if k == 0 && mk == 0 => {
                        rest.iter().position(|&u| pat.starts[usize::from(u)])
                    }
                    // Past the window, the pending match waits only for
                    // the line's end or the marker.
                    Some(pending) if mk == 0 && base + i >= pending.index + n + SNIPPET_RADIUS => {
                        rest.iter()
                            .position(|&u| u == NEWLINE || u == pat.marker[0])
                    }
                    _ => Some(0),
                };
                match skip {
                    Some(skip) => i += skip,
                    None => break,
                }
            }
            let u = chunk[i];
            let p = base + i;
            i += 1;
            if self.pending.is_some() && self.extend_pending(u, p) {
                return true;
            }
            if u == NEWLINE {
                self.end_line(p);
                mk = 0;
            } else if !self.line_marker {
                while mk > 0 && u != pat.marker[mk] {
                    mk = pat.marker_fail[mk - 1];
                }
                if u == pat.marker[mk] {
                    mk += 1;
                    if mk == pat.marker.len() {
                        mk = 0;
                        self.line_marker = true;
                        // The walk skips the pending match's line.
                        if self.pending.take().is_some() {
                            self.min_start = usize::MAX;
                        }
                    }
                }
            }
            if n == 0 {
                // An empty query matches everywhere: the walk's first
                // match is at its `lastIndex`, always a line's start.
                if p == self.min_start && self.pending.is_none() && self.empty_match(u, p) {
                    return true;
                }
                continue;
            }
            let c = table[usize::from(u)];
            while k > 0 && c != pat.needle[k] {
                k = pat.fail[k - 1];
            }
            if c == pat.needle[k] {
                k += 1;
                if k == n {
                    k = pat.fail[k - 1];
                    let start = p + 1 - n;
                    if start >= self.min_start
                        && self.pending.is_none()
                        && self.matched(start, p, chunk, base)
                    {
                        return true;
                    }
                }
            }
        }
        self.k = k;
        self.mk = mk;
        let keep = pat.overlap();
        if chunk.len() >= keep {
            self.tail.clear();
            self.tail.extend_from_slice(&chunk[chunk.len() - keep..]);
        } else {
            self.tail.extend_from_slice(chunk);
            let extra = self.tail.len().saturating_sub(keep);
            self.tail.drain(..extra);
        }
        self.pos = base + chunk.len();
        false
    }

    /// The end of the file: a pending match's line ends here.
    pub(super) fn finish(mut self) -> Option<Found> {
        if self.found.is_none() {
            let len = self.pos;
            if let Some(pending) = self.pending.take() {
                self.accept_pending(pending, len);
            } else if self.pat.needle.is_empty() && self.min_start == len {
                // The empty match at the very end, after a skipped last
                // line (or in an empty file): an empty line.
                self.accept(
                    Hit {
                        index: len,
                        line_start: len,
                        line_end: len,
                    },
                    &[],
                );
            }
        }
        self.found
    }

    fn end_line(&mut self, p: usize) {
        if self.pat.newlines > 0 {
            self.lines.push_back(Line {
                start: self.line_start,
                end: p,
                marker: self.line_marker,
            });
            if self.lines.len() > self.pat.newlines {
                self.lines.pop_front();
            }
        }
        self.line_start = p + 1;
        self.line_marker = false;
        if self.min_start == usize::MAX {
            self.min_start = p + 1;
        }
    }

    /// The units `[from, to)`, from the overlap and the chunk at `base`.
    fn units(&self, chunk: &[u16], base: usize, from: usize, to: usize) -> Vec<u16> {
        (from..to)
            .map(|x| match x.checked_sub(base) {
                Some(i) => chunk[i],
                None => self.tail[self.tail.len() - (base - x)],
            })
            .collect()
    }

    fn accept(&mut self, hit: Hit, window_units: &[u16]) {
        let (start, end) = window(&hit, self.pat.needle.len());
        debug_assert_eq!(window_units.len(), end - start);
        self.found = Some(Found {
            hit,
            snippet: clean(window_units, start > hit.line_start, end < hit.line_end),
        });
    }

    fn accept_pending(&mut self, pending: Pending, line_end: usize) {
        let hit = Hit {
            index: pending.index,
            line_start: pending.line_start,
            line_end,
        };
        let (start, end) = window(&hit, self.pat.needle.len());
        debug_assert_eq!(start, pending.from);
        self.accept(hit, &pending.units[..end - start]);
    }

    /// A unit on the pending match's line: its `\n` makes the match the
    /// answer; any other unit inside the window is kept.
    fn extend_pending(&mut self, u: u16, p: usize) -> bool {
        if u == NEWLINE {
            if let Some(pending) = self.pending.take() {
                self.accept_pending(pending, p);
            }
            return true;
        }
        let n = self.pat.needle.len();
        if let Some(pending) = &mut self.pending
            && p < pending.index + n + SNIPPET_RADIUS
        {
            pending.units.push(u);
        }
        false
    }

    /// The empty query's match at `p`, the start of a line (unit `u`).
    fn empty_match(&mut self, u: u16, p: usize) -> bool {
        if u == NEWLINE {
            // An empty line: `lastIndexOf` finds this `\n` itself.
            self.accept(
                Hit {
                    index: p,
                    line_start: p + 1,
                    line_end: p,
                },
                &[],
            );
            return true;
        }
        self.pending = Some(Pending {
            index: p,
            line_start: self.line_start,
            from: p,
            units: vec![u],
        });
        false
    }

    /// A match of the whole query at `[start, p]`, the walk's next one.
    fn matched(&mut self, start: usize, p: usize, chunk: &[u16], base: usize) -> bool {
        let n = self.pat.needle.len();
        match self.pat.newline_at {
            Some(0) => {
                // A match on a `\n`: an empty line, which never holds the
                // marker.
                self.accept(
                    Hit {
                        index: start,
                        line_start: start + 1,
                        line_end: start,
                    },
                    &[],
                );
                true
            }
            Some(at) => {
                // The match's line ended at its first `\n`, so its marker
                // is known.
                let end = start + at;
                // Kept: its `\n` is the first of the match's `newlines`.
                let Some(line) = self.lines.iter().find(|l| l.end == end).copied() else {
                    return false;
                };
                if line.marker {
                    self.min_start = end + 1;
                    return false;
                }
                let hit = Hit {
                    index: start,
                    line_start: line.start,
                    line_end: end,
                };
                let (from, to) = window(&hit, n);
                let units = self.units(chunk, base, from, to);
                self.accept(hit, &units);
                true
            }
            None if self.line_marker => {
                self.min_start = usize::MAX;
                false
            }
            None => {
                let from = self.line_start.max(start.saturating_sub(SNIPPET_RADIUS));
                self.pending = Some(Pending {
                    index: start,
                    line_start: self.line_start,
                    from,
                    units: self.units(chunk, base, from, p + 1),
                });
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        Buffers, Limits, Match, canonicalize, first_hit, scan_read, search_chunked, snippet,
    };
    use super::*;

    fn u(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    /// The whole-text walk: what the route answered before F02.
    fn whole(text: &[u16], q: &[u16]) -> Option<Found> {
        first_hit(text, q).map(|hit| Found {
            hit,
            snippet: snippet(text, &hit, q.len()),
        })
    }

    /// The units fed in pieces ending at each of `cuts` (ascending).
    fn fed_at(text: &[u16], q: &[u16], cuts: &[usize]) -> Option<Found> {
        let pat = Pattern::new(q);
        let mut scanner = Scanner::new(&pat);
        let mut at = 0;
        for &cut in cuts.iter().chain([text.len()].iter()) {
            if scanner.feed(&text[at..cut]) {
                break;
            }
            at = cut;
        }
        scanner.finish()
    }

    /// The units fed `chunk` at a time.
    fn fed(text: &[u16], q: &[u16], chunk: usize) -> Option<Found> {
        let cuts: Vec<usize> = (chunk..text.len()).step_by(chunk).collect();
        fed_at(text, q, &cuts)
    }

    /// A reader handing out `bytes` in the given pieces, one per `read`
    /// (cut further when the buffer is shorter).
    struct Pieces<'a> {
        bytes: &'a [u8],
        cuts: Vec<usize>,
        at: usize,
    }

    impl std::io::Read for Pieces<'_> {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            let next = self
                .cuts
                .iter()
                .copied()
                .find(|&c| c > self.at)
                .unwrap_or(self.bytes.len());
            let n = (next - self.at).min(out.len());
            out[..n].copy_from_slice(&self.bytes[self.at..self.at + n]);
            self.at += n;
            Ok(n)
        }
    }

    /// The file path: `bytes` read in pieces ending at `cuts`, decoded and
    /// walked, with `chunk`-byte buffers.
    fn read_at(bytes: &[u8], q: &[u16], cuts: &[usize], chunk: usize) -> Option<Found> {
        let mut file = Pieces {
            bytes,
            cuts: cuts.to_vec(),
            at: 0,
        };
        let pat = Pattern::new(q);
        scan_read(&mut file, true, &pat, usize::MAX, &mut Buffers::new(chunk))
    }

    /// The file path, `chunk` bytes per read.
    fn read(bytes: &[u8], q: &[u16], chunk: usize) -> Option<Found> {
        read_at(bytes, q, &[], chunk)
    }

    /// The whole-text answer on `bytes` decoded as the route decodes them.
    fn whole_bytes(bytes: &[u8], q: &[u16]) -> Option<Found> {
        whole(&u(&String::from_utf8_lossy(bytes)), q)
    }

    /// Every way of feeding `text` agrees with the whole-text walk: every
    /// single cut, every pair of cuts on short texts, and fixed chunks.
    fn agrees(text: &str, q: &str) -> Option<Found> {
        let (t, q) = (u(text), u(q));
        let want = whole(&t, &q);
        for cut in 0..=t.len() {
            assert_eq!(
                fed_at(&t, &q, &[cut]),
                want,
                "unit cut {cut}: {text:?} / {q:?}"
            );
        }
        if t.len() <= 80 {
            for a in 0..=t.len() {
                for b in a..=t.len() {
                    assert_eq!(fed_at(&t, &q, &[a, b]), want, "cuts {a},{b}");
                }
            }
        }
        for chunk in [1, 2, 3, 5, 64] {
            assert_eq!(fed(&t, &q, chunk), want, "chunk {chunk}: {text:?} / {q:?}");
        }
        let bytes = text.as_bytes();
        for cut in 0..=bytes.len() {
            assert_eq!(read_at(bytes, &q, &[cut], 4096), want, "byte cut {cut}");
        }
        for chunk in [1, 2, 3, 4, 5, 7] {
            assert_eq!(read(bytes, &q, chunk), want, "{chunk}-byte reads");
        }
        want
    }

    fn snip(found: &Option<Found>) -> Option<String> {
        found.as_ref().map(|f| String::from_utf16_lossy(&f.snippet))
    }

    #[test]
    fn decode_matches_the_whole_lossy_decode_at_every_cut() {
        let cases: [&[u8]; 9] = [
            b"plain ascii",
            "é€😀ß𐐀".as_bytes(),
            b"\xef\xbb\xbfBOM\r\nnext\r\n",
            b"\xff\xe2\x82a\xed\xa0\x80\xf0\x80\xe2\x82",
            b"\xe2\x82",
            b"\xf0\x9f\x98",
            b"a\xf0\x9f\x98\x80\xf0\x9f",
            b"\xc0\xaf\xe0\x80\xbf\xf4\x90\x80\x80\xc2",
            b"",
        ];
        let decode_at = |bytes: &[u8], cuts: &[usize]| {
            let mut out = Vec::new();
            let mut carried: Vec<u8> = Vec::new();
            let mut at = 0;
            for &cut in cuts.iter().chain([bytes.len()].iter()) {
                carried.extend_from_slice(&bytes[at..cut]);
                let keep = decode(&carried, false, &mut out);
                carried.drain(..carried.len() - keep);
                at = cut;
            }
            assert!(carried.len() <= 3);
            decode(&carried, true, &mut out);
            out
        };
        for bytes in cases {
            let want = u(&String::from_utf8_lossy(bytes));
            for a in 0..=bytes.len() {
                for b in a..=bytes.len() {
                    assert_eq!(decode_at(bytes, &[a, b]), want, "{bytes:x?} cut at {a},{b}");
                }
            }
        }
        // Random bytes, weighted to UTF-8's lead and continuation bytes.
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for _ in 0..3000 {
            let len = rng.below(24);
            let bytes: Vec<u8> = (0..len)
                .map(|_| match rng.below(6) {
                    0 => b'a',
                    1 => 0x80 + rng.below(0x40) as u8,
                    2 => 0xc0 + rng.below(0x20) as u8,
                    3 => 0xe0 + rng.below(0x10) as u8,
                    4 => 0xf0 + rng.below(0x10) as u8,
                    _ => rng.below(256) as u8,
                })
                .collect();
            let want = u(&String::from_utf8_lossy(&bytes));
            let cuts: Vec<usize> = {
                let mut c: Vec<usize> = (0..rng.below(5)).map(|_| rng.below(len + 1)).collect();
                c.sort_unstable();
                c
            };
            assert_eq!(decode_at(&bytes, &cuts), want, "{bytes:x?} cut at {cuts:?}");
        }
    }

    #[test]
    fn a_hit_straddling_a_chunk_boundary() {
        let text = format!(
            "{{\"type\":\"user\",\"message\":\"before\"}}\n{{\"type\":\"user\",\"message\":\"{} the NeedleWord {}\"}}\n",
            "x".repeat(70),
            "y".repeat(70)
        );
        let found = agrees(&text, "needleword");
        let hit = found.as_ref().unwrap().hit;
        assert_eq!(hit.index, text.find("NeedleWord").unwrap());
        assert_eq!(
            snip(&found).unwrap(),
            format!("…{} the NeedleWord {}…", "x".repeat(55), "y".repeat(59))
        );
        // A partial match at a chunk's end that fails in the next one, then
        // the real one straddling a later boundary (the KMP state carries).
        agrees("aabaabaaab aabaaab", "AABAAAB");
        agrees("abababc|ababc", "ababc");
    }

    #[test]
    fn a_surrogate_pair_split_by_a_boundary() {
        // The query is an astral letter: two units, compared exactly.
        let found = agrees("x 𐐨 𐐀 y", "𐐀");
        assert_eq!(found.unwrap().hit.index, 5);
        assert_eq!(agrees("x 𐐨 y", "𐐀"), None);
        // A window edge splits a pair: the lone half is kept, from the
        // overlap on the left and from the line on the right.
        let left = format!("{}{}{}", "😀", "a".repeat(59), "Q");
        let found = agrees(&left, "q").unwrap();
        assert_eq!(found.snippet[0], ELLIPSIS);
        assert_eq!(found.snippet[1], 0xde00, "the low half of 😀");
        let right = format!("Q{}😀z", "b".repeat(59));
        let found = agrees(&right, "q").unwrap();
        assert_eq!(
            found.snippet[found.snippet.len() - 2],
            0xd83d,
            "the high half"
        );
        assert_eq!(*found.snippet.last().unwrap(), ELLIPSIS);
        // Lone surrogates in the units themselves (no file holds them, but
        // the walk is per unit) split at every cut.
        let t: Vec<u16> = [&u("a")[..], &[0xd801], &u("b😀c"), &[0xdc00, 0xd800]].concat();
        for q in [
            vec![0xd801],
            u("b😀"),
            vec![0xde00, u16::from(b'c')],
            vec![0xdc00, 0xd800],
        ] {
            let want = whole(&t, &q);
            assert!(want.is_some(), "{q:x?}");
            for chunk in 1..=t.len() {
                assert_eq!(fed(&t, &q, chunk), want, "{q:x?} by {chunk}");
            }
        }
    }

    #[test]
    fn a_hit_that_only_matches_after_folding() {
        // `canonicalize` maps one unit to one unit, so the folded length is
        // the raw one in UTF-16; in UTF-8 it isn't: ɐ is 2 bytes, Ɐ 3.
        assert_eq!(canonicalize('ɐ' as u16), 'Ɐ' as u16);
        assert_eq!(('ɐ'.len_utf8(), 'Ɐ'.len_utf8()), (2, 3));
        assert_eq!(canonicalize('ᲀ' as u16), 'В' as u16, "3 bytes folds to 2");
        for (text, q) in [
            ("{\"m\":\"ὈΔΟΣ ΟΔΟΣ end\"}", "οδος"),
            ("{\"m\":\"pre ɐɐɐ Ɐɐ post\"}", "ⱯⱯⱯ"),
            ("{\"m\":\"pre ⱯⱯⱯ post\"}", "ɐɐɐ"),
            ("{\"m\":\"ᲀᲀ x вВ\"}", "ВВ"),
            ("{\"m\":\"µ unit Μu\"}", "μU"),
            ("{\"m\":\"ǅǆǄ\"}", "ǆǆǆ"),
        ] {
            let found = agrees(text, q).unwrap_or_else(|| panic!("{text} / {q}"));
            assert!(found.hit.index > 0);
        }
        // Not folded: ß/ẞ, ſ/s, the Kelvin sign.
        assert_eq!(agrees("{\"m\":\"STRAẞE\"}", "straße"), None);
        assert_eq!(agrees("{\"m\":\"ſ \u{212a}\"}", "s k"), None);
    }

    #[test]
    fn multi_byte_utf8_split_at_a_byte_chunk_boundary() {
        let text = "{\"m\":\"é€😀 naïve café 😀€é\"}\n{\"m\":\"€ CAFÉ €\"}\n";
        // The first line's "café" (é folds to É), after 😀's two units.
        assert_eq!(agrees(text, "CAFÉ").unwrap().hit.index, 17);
        agrees(text, "😀€é");
        agrees(text, "€ c");
        // Invalid bytes on either side of a cut are one U+FFFD each, as in
        // the whole decode, so the offsets after them agree.
        let bytes = b"{\"m\":\"\xe2\x82 \xff bad \xf0\x9f\x98 needle\"}\n";
        let q = u("needle");
        let want = whole_bytes(bytes, &q);
        // `{"m":"` 6, then one unit each for `e2 82`, the space, `ff`, then
        // " bad " and `f0 9f 98` (cut short by the space) and the space.
        assert_eq!(want.as_ref().unwrap().hit.index, 16);
        for a in 0..=bytes.len() {
            for b in a..=bytes.len() {
                assert_eq!(read_at(bytes, &q, &[a, b], 4096), want, "{a},{b}");
            }
        }
        let fffd = u("\u{fffd} bad");
        assert_eq!(read(bytes, &fffd, 1).unwrap().hit.index, 8);
    }

    #[test]
    fn a_snippet_window_crossing_a_boundary() {
        // 60 units each side, the line running on past both: the window
        // spans many small chunks, its left side from the overlap.
        let line = format!("{{\"m\":\"{}<ZZ>{}\"}}", "l".repeat(100), "r".repeat(100));
        let found = agrees(&line, "<zz>").unwrap();
        assert_eq!(
            snip(&Some(found)).unwrap(),
            format!("…{}<ZZ>{}…", "l".repeat(60), "r".repeat(60))
        );
        // Clamped to the line on both sides, the neighbours longer than
        // the radius.
        let text = format!(
            "{}\n{{\"m\":\"ab <ZZ> cd\"}}\n{}",
            "p".repeat(90),
            "n".repeat(90)
        );
        assert_eq!(
            snip(&agrees(&text, "<zz>")).unwrap(),
            "{\"m\":\"ab <ZZ> cd\"}"
        );
        // The window ends exactly at the end of the line / of the file.
        agrees(&format!("{}<ZZ>{}", "a".repeat(60), "b".repeat(60)), "<zz>");
        agrees(
            &format!("{}<ZZ>{}\n", "a".repeat(61), "b".repeat(61)),
            "<zz>",
        );
        // Escapes cut by the window edge are cleaned as the whole text's.
        agrees(
            &format!("{}\\n<ZZ>\\\\\\\"{}\\t", "\\".repeat(59), "q".repeat(58)),
            "<zz>",
        );
    }

    #[test]
    fn crlf_and_bom() {
        let bytes = "\u{feff}needle first\r\n{\"type\":\"api-request\",\"x\":\"needle\"}\r\n{\"m\":\"needle two\"}\r\n";
        // The BOM is a unit of its own, so the first match is at 1, and a
        // BOM cut between its bytes decodes the same.
        let found = agrees(bytes, "NEEDLE").unwrap();
        assert_eq!(
            found.hit,
            Hit {
                index: 1,
                line_start: 0,
                line_end: 14
            }
        );
        // The `\r` belongs to the line (only `\n` ends one): the snippet
        // trims it, and `﻿` is JS whitespace.
        assert_eq!(snip(&Some(found)).unwrap(), "needle first");
        // The api-request line between CRLFs is skipped.
        let skipped = bytes.replacen("needle first", "first", 1);
        let found = agrees(&skipped, "needle").unwrap();
        assert_eq!(snip(&Some(found)).unwrap(), "{\"m\":\"needle two\"}");
        // A query holding the CRLF spans lines.
        agrees(bytes, "first\r\n{");
        agrees(bytes, "\r\n");
        agrees(bytes, "\n{\"m\"");
    }

    #[test]
    fn the_marker_anywhere_on_a_long_line_skips_it() {
        let marker = "\"type\":\"api-request\"";
        // Far after the match (past its window), far before it (beyond the
        // overlap), and split across chunks either way.
        for line in [
            format!("{{\"a\":\"wombat {}\",{marker}}}", "z".repeat(200)),
            format!("{{{marker},\"a\":\"{} wombat\"}}", "z".repeat(200)),
        ] {
            assert_eq!(agrees(&format!("{line}\n"), "wombat"), None);
            let text = format!("{line}\n{{\"m\":\"the wombat\"}}");
            let found = agrees(&text, "wombat").unwrap();
            assert_eq!(snip(&Some(found)).unwrap(), "{\"m\":\"the wombat\"}");
        }
        // A marker that only starts on the match's line and ends on the
        // next doesn't count, nor does an escaped one.
        agrees("{\"x\":\"wombat\",\"type\":\"api-\n-request\"}", "wombat");
        assert!(agrees("{\"x\":\"type\":\"api-\nrequest wombat\"}", "wombat").is_some());
        agrees("{\"m\":\"\\\"type\\\":\\\"api-request wombat\"}", "wombat");
        // Overlapping prefixes of the marker.
        agrees("\"type\":\"type\":\"api-request wombat", "wombat");
        agrees("\"\"type\":\"api-requesu wombat", "wombat");
    }

    #[test]
    fn queries_holding_newlines() {
        let one = "{\"type\":\"user\",\"m\":\"one\"}";
        let shape = "{\"type\":\"api-request-shape\",\"s\":\"tail\"}";
        let user = "{\"type\":\"user\",\"m\":\"head\"}";
        agrees(&format!("{one}\n{one}\n"), "\"}\n{\"");
        assert_eq!(
            agrees(&format!("{shape}\n{user}\n"), "\"}\n{\"type\":\"user\""),
            None
        );
        // Skipped from a marker line, the next match overlaps the first.
        let found = agrees(&format!("{shape} x\nx\nx"), "x\nx").unwrap();
        assert_eq!(found.hit.index, shape.len() + 3);
        agrees("ab\ncd", "\nc");
        agrees("a\n\n\nb", "\n\n");
        agrees(&format!("{shape}\n\n{shape}\nq\nq"), "\nq");
        agrees(&format!("{shape}\na\nb\n{shape}\na\nb\nc"), "a\nb\nc");
        // A marker line inside a match: the match counts (its start's line
        // has no marker), so the walk can't skip that line.
        let marked = "\"type\":\"api-request\"}";
        let found = agrees(&format!("{user}\n{marked}\nz"), &format!("}}\n{marked}\nZ"));
        assert_eq!(found.unwrap().hit.index, user.len() - 1);
        agrees(
            &format!("{user}\n{marked} {marked}\n{marked}\nz"),
            &format!("{marked}\n{marked}\nz"),
        );
    }

    #[test]
    fn the_empty_query_walks_like_the_whole_text() {
        let shape = "{\"type\":\"api-request\"}";
        for text in [
            "",
            "abc",
            "\n",
            "\nabc",
            shape,
            &format!("{shape}\n"),
            &format!("{shape}\n{shape}\n"),
            &format!("{shape}\n\n{shape}"),
            &format!("{shape}\nnext line\n"),
        ] {
            agrees(text, "");
        }
    }

    /// The scan answers what the whole-text walk answers on every recorded
    /// case of the golden (the TS's own answers), fed in every chunk size up
    /// to 8 units and through the file path.
    #[test]
    fn the_golden_cases_scan_alike_in_chunks() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/session_search_golden.json"
        );
        let fx: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let cases = fx["pure"].as_array().unwrap();
        assert!(cases.len() >= 1900);
        let (mut hits, mut through_files) = (0, 0);
        for c in cases {
            let (text, q) = (c["text"].as_str().unwrap(), c["q"].as_str().unwrap());
            let (t, q) = (u(text), u(q));
            let want = whole(&t, &q);
            assert_eq!(
                want.as_ref().map(|f| f.hit.index as u64),
                c["got"]["index"].as_u64(),
                "{text:?}"
            );
            hits += usize::from(want.is_some());
            for chunk in (1..=8).chain([61, 4096]) {
                assert_eq!(fed(&t, &q, chunk), want, "{text:?} / {q:?} by {chunk}");
            }
            for chunk in [1, 2, 3, 5] {
                assert_eq!(
                    read(text.as_bytes(), &q, chunk),
                    want,
                    "{text:?} / {q:?} by {chunk} bytes"
                );
            }
            through_files += 1;
        }
        assert!(hits > 600, "{hits}");
        assert_eq!(through_files, cases.len());
    }

    /// Generated JSONL-ish texts and queries (marker lines, CRLF, BOM,
    /// folding pairs, astral letters, newlines in the query), fed in random
    /// cuts and read in random byte chunks.
    #[test]
    fn random_texts_scan_alike_in_chunks() {
        const PARTS: [&str; 22] = [
            "{\"type\":\"user\",\"m\":\"",
            "\"}\n",
            "\"}\r\n",
            "{\"type\":\"api-request-shape\",\"s\":\"",
            "\"type\":\"api-request",
            "\\n",
            "\\\"",
            "\\\\",
            " ",
            "\t",
            "needle",
            "NEEDLE",
            "nee",
            "σς",
            "ΣΣ",
            "ɐⱯ",
            "😀",
            "𐐀𐐨",
            "é€",
            "\u{feff}",
            "\n",
            "x",
        ];
        let mut rng = Rng(0x2545_f491_4f6c_dd1d);
        let mut hits = 0;
        for round in 0..4000 {
            let mut text = String::new();
            for _ in 0..rng.below(40) {
                let part = PARTS[rng.below(PARTS.len())];
                if rng.below(8) == 0 {
                    text.push_str(&"w".repeat(rng.below(90)));
                }
                text.push_str(part);
            }
            let q = match rng.below(4) {
                // A piece of the text, maybe case-flipped, so it often hits.
                0 | 1 if !text.is_empty() => {
                    let chars: Vec<char> = text.chars().collect();
                    let a = rng.below(chars.len());
                    let b = (a + 1 + rng.below(8)).min(chars.len());
                    let s: String = chars[a..b].iter().collect();
                    if rng.below(2) == 0 {
                        s.to_uppercase()
                    } else {
                        s.to_lowercase()
                    }
                }
                _ => {
                    let a = PARTS[rng.below(PARTS.len())];
                    let b = PARTS[rng.below(PARTS.len())];
                    format!("{a}{}", &b[..b.chars().next().map_or(0, char::len_utf8)])
                }
            };
            let (t, qu) = (u(&text), u(&q));
            let want = whole(&t, &qu);
            hits += usize::from(want.is_some());
            let cuts: Vec<usize> = {
                let mut c: Vec<usize> = (0..rng.below(6)).map(|_| rng.below(t.len() + 1)).collect();
                c.sort_unstable();
                c
            };
            assert_eq!(
                fed_at(&t, &qu, &cuts),
                want,
                "round {round}: {text:?} / {q:?} at {cuts:?}"
            );
            assert_eq!(fed(&t, &qu, 1 + rng.below(9)), want, "round {round}");
            let chunk = 1 + rng.below(9);
            assert_eq!(
                read(text.as_bytes(), &qu, chunk),
                want,
                "round {round}: {chunk} bytes"
            );
        }
        assert!(hits > 1000, "{hits} hits");
    }

    fn ids(matches: Vec<Match>) -> Vec<String> {
        matches.into_iter().map(|m| m.session_id).collect()
    }

    /// The refusals at node's sizes hold in any chunk size, decided from
    /// the file's size (the 2 GiB one) and the units decoded (V8's), never
    /// from a hit made before the end.
    #[cfg(unix)]
    #[test]
    fn the_refusals_hold_in_chunks() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().to_str().unwrap().to_owned();
        std::fs::write(dir.path().join("ten.jsonl"), "needle1234").unwrap();
        std::fs::write(dir.path().join("wide.jsonl"), "n€€€").unwrap();
        std::fs::write(dir.path().join("long.jsonl"), "€€€€x").unwrap();
        // 10 bytes, 6 units: over a 4-unit cap in bytes, but it fits.
        std::fs::write(dir.path().join("multi.jsonl"), "h€€x").unwrap();
        // The hit's line ends at unit 7, before the text passes a 10-unit
        // limit: the hit is final there only when the file fits.
        std::fs::write(dir.path().join("line.jsonl"), "needle\n1234").unwrap();
        std::os::unix::fs::symlink("/dev/zero", dir.path().join("zero.jsonl")).unwrap();
        for chunk in [1, 2, 3, 4, 64] {
            let find = |io_max, max_units, q: &str| {
                ids(search_chunked(
                    &[&base],
                    q,
                    100,
                    Limits { io_max, max_units },
                    chunk,
                ))
            };
            assert_eq!(find(11, 10, "needle"), ["ten"], "{chunk}");
            let mut both = find(11, 11, "needle");
            both.sort();
            assert_eq!(both, ["line", "ten"]);
            assert!(find(9, 10, "needle").is_empty(), "10 bytes: refused unread");
            assert!(
                find(10, 9, "needle").is_empty(),
                "10 units: too long after the hit"
            );
            assert_eq!(find(100, 4, "€€€"), ["wide"]);
            assert!(find(100, 3, "€€€").is_empty());
            assert!(find(100, 4, "€€€€").is_empty());
            assert_eq!(find(100, 5, "€€€€"), ["long"]);
            assert_eq!(find(100, 4, "h€"), ["multi"]);
            assert!(find(100, 3, "h€").is_empty());
            assert!(find(100, 4, "\0").is_empty(), "endless: too long");
            assert_eq!(find(100, 100, "\0\0"), Vec::<String>::new());
        }
    }

    /// The whole route answer is the same in every chunk size, on files
    /// whose hits sit across boundaries.
    #[test]
    fn every_chunk_size_answers_alike() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().to_str().unwrap().to_owned();
        let shape = "{\"type\":\"api-request-shape\",\"s\":\"Needle\"}";
        let files = [
            (
                "a",
                format!(
                    "\u{feff}{shape}\r\n{{\"m\":\"{} needle 😀 {}\"}}\r\n",
                    "é".repeat(70),
                    "€".repeat(70)
                ),
            ),
            ("b", format!("{shape}\n{shape}\n")),
            ("c", "{\"m\":\"x\"}\n{\"m\":\"NEEDLE\"}".to_owned()),
            ("d", "needle".to_owned()),
            ("e", format!("{}needle{}", "\\".repeat(61), "ß".repeat(61))),
        ];
        for (i, (name, body)) in files.iter().enumerate() {
            let p = dir.path().join(format!("{name}.jsonl"));
            std::fs::write(&p, body).unwrap();
            let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000 - i as u64);
            std::fs::File::open(&p)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(t))
                .unwrap();
        }
        let want = search_chunked(&[&base], "needle", 100, Limits::NODE, CHUNK_BYTES);
        assert_eq!(ids(want.clone()), ["a", "c", "d", "e"]);
        for (m, (_, body)) in want.iter().zip(files.iter().filter(|(n, _)| *n != "b")) {
            let t = u(body);
            assert_eq!(
                Some(&m.snippet),
                whole(&t, &u("needle")).map(|f| f.snippet).as_ref()
            );
        }
        for chunk in 1..=9 {
            assert_eq!(
                search_chunked(&[&base], "needle", 100, Limits::NODE, chunk),
                want,
                "{chunk}"
            );
        }
    }

    /// xorshift64*: a seeded generator, so a failure replays.
    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 33) as usize % n.max(1)
        }
    }

    const ELLIPSIS: u16 = 0x2026;
}
