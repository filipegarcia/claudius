//! The session viewer's whole history, across compactions:
//! `fullHistoryMessages` (`lib/server/compacted-history.ts`, 366dcf5b),
//! behind `GET /api/sessions/transcript/:id` and the plain-text export.
//!
//! Compaction keeps appending to the same `<id>.jsonl`: a `compact_boundary`
//! system entry with `parentUuid: null`, then the "This session is being
//! continued…" summary. `getSessionMessages` walks `parentUuid` back from the
//! leaf and stops at that null, so it returns the post-compact context only.
//! The TS reads the transcript through `importSessionToStore` (one
//! `JSON.parse` per line, into an in-memory store), re-links every root
//! boundary (`stitchCompactedHistory`), lets `getSessionMessages` build the
//! chain from the stitched entries (its `sessionStore` option), and copies
//! each system entry's `subtype`, and a boundary's token stats, back onto
//! its message (`annotateSystemMessages`).
//!
//! Here the read and the stitch are one light pass over the lines (a few
//! fields per line, the rest checked and skipped as a `Value` parse would);
//! the re-linked boundary lines are rewritten, and F03's
//! [`crate::transcript_index`] builds the chain over that text, so the chain
//! rules stay the ones `getSessionMessages` uses everywhere else.
//!
//! - **Read** (`importSessionToStore`): a session id that isn't a UUID is
//!   `Invalid sessionId: <id>`; no transcript ([`crate::session_file::find`],
//!   the lookup `getSessionMessages` uses) is `Session <id> not found`; the
//!   file's `open` / `read` failures are Node's messages. The whole file is
//!   read (no 5 MiB pre-compact skip, unlike `getSessionMessages`). Lines are
//!   split at `\n`, one trailing `\r` dropped, empty ones skipped, and each is
//!   `JSON.parse`d as it stands: unlike `getSessionMessages`' own reader,
//!   leading control bytes are not trimmed, so such a line is dropped.
//! - **Stitch**: a `system` entry with `subtype: "compact_boundary"` and a
//!   falsy `parentUuid` gets as parent its `logicalParentUuid` when an entry
//!   with that uuid comes earlier in the file, else the last main-chain
//!   entry before it (a string `uuid`; `user` / `assistant` / `system` /
//!   `attachment`; `isSidechain !== true`; no `teamName`; not a
//!   `fork_briefing`), else `null`. Its `compactMetadata` loses
//!   `preservedSegment` and `preservedMessages`, so the kept messages stay
//!   where they were written. A `null` line throws there (`e.uuid`), which
//!   the routes read as a failed stitched read.
//! - **Annotate**: a `system` message whose entry (the last `system` entry
//!   with that uuid) has a truthy `subtype` gets it as `subtype`; a
//!   `compact_boundary` also gets `compactBoundary`: `trigger` (a string),
//!   `preTokens`, `postTokens`, `durationMs` (numbers), each only when set.
//!
//! An `Err` is the thrown error's `message`: the transcript route answers
//! the post-compact chain with it as `historyError`, the export falls back
//! to that chain silently.

use std::collections::HashMap;
use std::fmt;

use claudius_agent::js;
use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

use crate::node_fs::FsError;
use crate::sessions_list::ListEnv;
use crate::sessions_store::is_uuid;
use crate::transcript_index;

// ───────────────────────────── light parse ─────────────────────────────

fn expect_any(f: &mut fmt::Formatter) -> fmt::Result {
    f.write_str("any JSON value")
}

/// Any JSON value, read (and so checked) as a `Value` would be, then dropped.
struct Skip;
impl<'de> Deserialize<'de> for Skip {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Skip, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Skip;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                expect_any(f)
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Skip, E> {
                Ok(Skip)
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Skip, E> {
                Ok(Skip)
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Skip, E> {
                Ok(Skip)
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Skip, E> {
                Ok(Skip)
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<Skip, E> {
                Ok(Skip)
            }
            fn visit_unit<E: de::Error>(self) -> Result<Skip, E> {
                Ok(Skip)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Skip, A::Error> {
                while a.next_element::<Skip>()?.is_some() {}
                Ok(Skip)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Skip, A::Error> {
                while a.next_key::<Skip>()?.is_some() {
                    a.next_value::<Skip>()?;
                }
                Ok(Skip)
            }
        }
        d.deserialize_any(V)
    }
}

/// A map key, as the visitors tell them apart (no allocation).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Key {
    Type,
    Uuid,
    Parent,
    Logical,
    Subtype,
    Sidechain,
    TeamName,
    Attachment,
    CompactMetadata,
    Other,
}

impl<'de> Deserialize<'de> for Key {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Key, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Key;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a key")
            }
            fn visit_str<E: de::Error>(self, k: &str) -> Result<Key, E> {
                Ok(match k {
                    "type" => Key::Type,
                    "uuid" => Key::Uuid,
                    "parentUuid" => Key::Parent,
                    "logicalParentUuid" => Key::Logical,
                    "subtype" => Key::Subtype,
                    "isSidechain" => Key::Sidechain,
                    "teamName" => Key::TeamName,
                    "attachment" => Key::Attachment,
                    "compactMetadata" => Key::CompactMetadata,
                    _ => Key::Other,
                })
            }
        }
        d.deserialize_identifier(V)
    }
}

/// `attachment?.type === "fork_briefing"`, for an `attachment` of any type.
struct ForkBriefing(bool);
impl<'de> Deserialize<'de> for ForkBriefing {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<ForkBriefing, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = ForkBriefing;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                expect_any(f)
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<ForkBriefing, E> {
                Ok(ForkBriefing(false))
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<ForkBriefing, E> {
                Ok(ForkBriefing(false))
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<ForkBriefing, E> {
                Ok(ForkBriefing(false))
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<ForkBriefing, E> {
                Ok(ForkBriefing(false))
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<ForkBriefing, E> {
                Ok(ForkBriefing(false))
            }
            fn visit_unit<E: de::Error>(self) -> Result<ForkBriefing, E> {
                Ok(ForkBriefing(false))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<ForkBriefing, A::Error> {
                while a.next_element::<Skip>()?.is_some() {}
                Ok(ForkBriefing(false))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<ForkBriefing, A::Error> {
                let mut hit = false;
                while let Some(k) = a.next_key::<Key>()? {
                    if k == Key::Type {
                        hit = a.next_value::<Value>()?.as_str() == Some("fork_briefing");
                    } else {
                        a.next_value::<Skip>()?;
                    }
                }
                Ok(ForkBriefing(hit))
            }
        }
        d.deserialize_any(V)
    }
}

/// What the stitch and the annotation read of one entry (an object line).
/// A duplicated key reads as its last value, as `JSON.parse` keeps it.
#[derive(Default)]
struct Head {
    ty: Option<Box<str>>,
    uuid: Option<Box<str>>,
    /// `parentUuid` is truthy.
    has_parent: bool,
    logical: Option<Box<str>>,
    subtype: Option<Value>,
    /// `isSidechain === true`.
    sidechain: bool,
    /// `teamName` is truthy.
    team_name: bool,
    fork_briefing: bool,
    compact_meta: Option<Value>,
}

/// One parsed line: `null`, an object, or any other JSON value.
enum Parsed {
    Null,
    Object(Box<Head>),
    Other,
}

impl<'de> Deserialize<'de> for Parsed {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Parsed, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Parsed;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                expect_any(f)
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Parsed, E> {
                Ok(Parsed::Other)
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Parsed, E> {
                Ok(Parsed::Other)
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Parsed, E> {
                Ok(Parsed::Other)
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Parsed, E> {
                Ok(Parsed::Other)
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<Parsed, E> {
                Ok(Parsed::Other)
            }
            fn visit_unit<E: de::Error>(self) -> Result<Parsed, E> {
                Ok(Parsed::Null)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Parsed, A::Error> {
                while a.next_element::<Skip>()?.is_some() {}
                Ok(Parsed::Other)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Parsed, A::Error> {
                let mut h = Head::default();
                let string = |v: Value| match v {
                    Value::String(s) => Some(s.into_boxed_str()),
                    _ => None,
                };
                while let Some(k) = a.next_key::<Key>()? {
                    match k {
                        Key::Type => h.ty = string(a.next_value()?),
                        Key::Uuid => h.uuid = string(a.next_value()?),
                        Key::Parent => h.has_parent = js::truthy(&a.next_value::<Value>()?),
                        Key::Logical => h.logical = string(a.next_value()?),
                        Key::Subtype => h.subtype = Some(a.next_value()?),
                        Key::Sidechain => {
                            h.sidechain = a.next_value::<Value>()? == Value::Bool(true)
                        }
                        Key::TeamName => h.team_name = js::truthy(&a.next_value::<Value>()?),
                        Key::Attachment => h.fork_briefing = a.next_value::<ForkBriefing>()?.0,
                        Key::CompactMetadata => h.compact_meta = Some(a.next_value()?),
                        Key::Other => {
                            a.next_value::<Skip>()?;
                        }
                    }
                }
                Ok(Parsed::Object(Box::new(h)))
            }
        }
        d.deserialize_any(V)
    }
}

impl Head {
    fn is_system(&self) -> bool {
        self.ty.as_deref() == Some("system")
    }
    /// A root `compact_boundary` (`!e.parentUuid`).
    fn is_root_boundary(&self) -> bool {
        self.is_system()
            && self.subtype.as_ref().and_then(Value::as_str) == Some("compact_boundary")
            && !self.has_parent
    }
    /// `isMainChainEntry`: the SDK's leaf-candidate rule.
    fn is_main_chain(&self) -> bool {
        self.uuid.is_some()
            && matches!(
                self.ty.as_deref(),
                Some("user" | "assistant" | "system" | "attachment")
            )
            && !self.sidechain
            && !self.team_name
            && !(self.ty.as_deref() == Some("attachment") && self.fork_briefing)
    }
}

/// A line `importSessionToStore` reads: its bytes in the file (one trailing
/// `\r` left out) and what it parsed to.
struct Line {
    start: usize,
    end: usize,
    parsed: Parsed,
}

/// The index of the first `\n` in `s` (libc's vectorized `memchr`).
fn newline(s: &[u8]) -> Option<usize> {
    #[cfg(unix)]
    {
        // SAFETY: `memchr` reads at most `s.len()` bytes from `s`, and a hit
        // points into it.
        let p = unsafe { libc::memchr(s.as_ptr().cast(), i32::from(b'\n'), s.len()) };
        (!p.is_null()).then(|| p as usize - s.as_ptr() as usize)
    }
    #[cfg(not(unix))]
    {
        s.iter().position(|&b| b == b'\n')
    }
}

/// The lines of `src[from..to]` (whole lines) as `importSessionToStore`
/// hands them on, with how many non-empty ones `JSON.parse` refused.
fn read_range(src: &[u8], from: usize, to: usize) -> (Vec<Line>, usize) {
    let mut out = Vec::new();
    let mut refused = 0;
    let mut at = from;
    while at < to {
        let end = newline(&src[at..to]).map_or(to, |i| at + i);
        let start = at;
        at = end + 1;
        let end = if end > start && src[end - 1] == b'\r' {
            end - 1
        } else {
            end
        };
        if start == end {
            continue;
        }
        match serde_json::from_str::<Parsed>(&transcript_index::decode(&src[start..end])) {
            Ok(parsed) => out.push(Line { start, end, parsed }),
            Err(_) => refused += 1,
        }
    }
    (out, refused)
}

/// Below this many bytes a transcript is read on one thread.
const PARALLEL_BYTES: usize = 4 << 20;

/// [`read_range`] over the whole transcript; a big one is cut into runs of
/// whole lines read on several threads.
fn read_lines(src: &[u8]) -> (Vec<Line>, usize) {
    let n = if src.len() >= PARALLEL_BYTES {
        transcript_index::workers()
    } else {
        1
    };
    if n <= 1 {
        return read_range(src, 0, src.len());
    }
    let mut cuts = vec![0];
    for k in 1..n {
        let from = (src.len() * k / n).max(*cuts.last().unwrap_or(&0));
        cuts.push(newline(&src[from..]).map_or(src.len(), |i| from + i + 1));
    }
    cuts.push(src.len());
    let parts: Vec<(Vec<Line>, usize)> = std::thread::scope(|s| {
        let handles: Vec<_> = cuts
            .windows(2)
            .map(|w| {
                let (from, to) = (w[0], w[1]);
                s.spawn(move || read_range(src, from, to))
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    });
    let mut out = Vec::with_capacity(parts.iter().map(|p| p.0.len()).sum());
    let mut refused = 0;
    for (lines, r) in parts {
        out.extend(lines);
        refused += r;
    }
    (out, refused)
}

// ───────────────────────────── stitch ─────────────────────────────

/// What `stitchCompactedHistory` throws for a `null` entry.
const NULL_ENTRY: &str = "Cannot read properties of null (reading 'uuid')";

/// `stitchCompactedHistory`: the new parent of each re-linked boundary, by
/// line index (`None`: it stays a root). `Err` where the TS throws.
fn relinks(lines: &[Line]) -> Result<HashMap<usize, Option<&str>>, String> {
    let mut first: HashMap<&str, usize> = HashMap::new();
    for (i, l) in lines.iter().enumerate() {
        match &l.parsed {
            Parsed::Null => return Err(NULL_ENTRY.into()),
            Parsed::Object(h) => {
                if let Some(u) = h.uuid.as_deref() {
                    first.entry(u).or_insert(i);
                }
            }
            Parsed::Other => {}
        }
    }
    let mut out = HashMap::new();
    let mut last_main: Option<&str> = None;
    for (i, l) in lines.iter().enumerate() {
        let Parsed::Object(h) = &l.parsed else {
            continue;
        };
        if h.is_root_boundary() {
            let logical = h
                .logical
                .as_deref()
                .filter(|u| first.get(u).is_some_and(|&at| at < i));
            out.insert(i, logical.or(last_main));
        }
        if h.is_main_chain() {
            last_main = h.uuid.as_deref();
        }
    }
    Ok(out)
}

/// A re-linked boundary's line: `parentUuid` set (in place, or appended),
/// and an object `compactMetadata` without its preservation keys. (The TS
/// spreads any other truthy `compactMetadata` into an object; neither form
/// has the keys the chain walk reads, so it is left as written.)
fn relinked_line(text: &str, parent: Option<&str>) -> Option<String> {
    let Ok(Value::Object(mut e)) = serde_json::from_str::<Value>(text) else {
        return None;
    };
    e.insert(
        "parentUuid".into(),
        parent.map_or(Value::Null, |p| Value::String(p.to_owned())),
    );
    if let Some(Value::Object(meta)) = e.get_mut("compactMetadata") {
        meta.shift_remove("preservedSegment");
        meta.shift_remove("preservedMessages");
    }
    serde_json::to_string(&Value::Object(e)).ok()
}

/// The JSONL the chain is built from: every line `JSON.parse` read, in
/// order, each re-linked boundary rewritten. `None`: `src` itself will do.
fn stitched(
    src: &[u8],
    lines: &[Line],
    refused: usize,
    relinks: &HashMap<usize, Option<&str>>,
) -> Option<Vec<u8>> {
    if relinks.is_empty() && refused == 0 {
        return None;
    }
    let mut out = Vec::with_capacity(src.len() + 64 * relinks.len());
    for (i, l) in lines.iter().enumerate() {
        let bytes = &src[l.start..l.end];
        match relinks
            .get(&i)
            .and_then(|p| relinked_line(&transcript_index::decode(bytes), *p))
        {
            Some(line) => out.extend_from_slice(line.as_bytes()),
            None => out.extend_from_slice(bytes),
        }
        out.push(b'\n');
    }
    Some(out)
}

/// [`stitched`] over JSONL text, for tests: the lines as the chain walk
/// reads them, or the `stitchCompactedHistory` throw.
#[doc(hidden)]
pub fn stitch_text(text: &str) -> Result<String, String> {
    let src = text.as_bytes();
    let (lines, refused) = read_lines(src);
    let relinks = relinks(&lines)?;
    Ok(match stitched(src, &lines, refused, &relinks) {
        Some(out) => String::from_utf8_lossy(&out).into_owned(),
        None => text.to_owned(),
    })
}

// ───────────────────────────── annotate ─────────────────────────────

/// `typeof v === "number" && Number.isFinite(v)` (a parsed number always is).
fn num(meta: &Map<String, Value>, key: &str) -> Option<Value> {
    meta.get(key).filter(|v| v.is_number()).cloned()
}

/// `annotateSystemMessages`.
fn annotate(list: &mut [Value], lines: &[Line]) {
    let mut systems: HashMap<&str, &Head> = HashMap::new();
    for l in lines {
        if let Parsed::Object(h) = &l.parsed
            && h.is_system()
            && let Some(u) = h.uuid.as_deref()
        {
            systems.insert(u, h);
        }
    }
    if systems.is_empty() {
        return;
    }
    for m in list {
        let Value::Object(m) = m else { continue };
        if m.get("type").and_then(Value::as_str) != Some("system") {
            continue;
        }
        let Some(raw) = m
            .get("uuid")
            .and_then(Value::as_str)
            .and_then(|u| systems.get(u))
        else {
            continue;
        };
        let Some(subtype) = raw.subtype.as_ref().filter(|s| js::truthy(s)) else {
            continue;
        };
        m.insert("subtype".into(), subtype.clone());
        if subtype.as_str() != Some("compact_boundary") {
            continue;
        }
        let mut info = Map::new();
        if let Some(Value::Object(meta)) = &raw.compact_meta {
            if let Some(t) = meta.get("trigger").filter(|t| t.is_string()) {
                info.insert("trigger".into(), t.clone());
            }
            for key in ["preTokens", "postTokens", "durationMs"] {
                if let Some(n) = num(meta, key) {
                    info.insert(key.into(), n);
                }
            }
        }
        m.insert("compactBoundary".into(), Value::Object(info));
    }
}

// ───────────────────────────── the read ─────────────────────────────

/// `fullHistoryMessages(id, dir, includeSystem)`: every message of the
/// session, pre-compaction turns included, in order; `Err` is the thrown
/// error's `message`.
pub fn full_history(
    session_id: &str,
    dir: Option<&str>,
    include_system: bool,
) -> Result<Vec<Value>, String> {
    full_history_in(session_id, dir, include_system, &ListEnv::from_process())
}

/// [`full_history`] against an explicit projects dir (tests).
pub fn full_history_in(
    session_id: &str,
    dir: Option<&str>,
    include_system: bool,
    env: &ListEnv,
) -> Result<Vec<Value>, String> {
    if !is_uuid(session_id) {
        return Err(format!("Invalid sessionId: {session_id}"));
    }
    let Some(found) = crate::session_file::find(session_id, dir, env) else {
        return Err(format!("Session {session_id} not found"));
    };
    let src = read(&found.file.to_string_lossy())?;
    messages_of(&src, include_system)
}

/// `fs.promises.open(path, "r")`, then reading it whole: Node's messages.
fn read(path: &str) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)
        .map_err(|e| FsError::new(&e, "open", Some(path), None).message)?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes)
        .map_err(|e| FsError::new(&e, "read", None, None).message)?;
    Ok(bytes)
}

/// The stitched, annotated messages of a transcript's bytes.
fn messages_of(src: &[u8], include_system: bool) -> Result<Vec<Value>, String> {
    let (lines, refused) = read_lines(src);
    let relinks = relinks(&lines)?;
    let text = stitched(src, &lines, refused, &relinks);
    let text = text.as_deref().unwrap_or(src);
    let plan = transcript_index::plan(text);
    let mut list = transcript_index::messages(&plan, text, include_system);
    annotate(&mut list, &lines);
    Ok(list)
}

/// [`full_history`] over JSONL text, for tests.
#[doc(hidden)]
pub fn messages_from_text(text: &str, include_system: bool) -> Result<Vec<Value>, String> {
    messages_of(text.as_bytes(), include_system)
}

#[cfg(test)]
#[path = "compacted_history_tests.rs"]
mod tests;
