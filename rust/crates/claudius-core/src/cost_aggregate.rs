//! `lib/server/cost-aggregate.ts` (D18b): the per-workspace Cost page
//! (`GET /api/cost`), and the transcript rows and pricing that
//! [`crate::cost_overview`] (`GET /api/cost/overview`) shares.
//!
//! - [`summarize_project_dir`]: every `<id>.jsonl` of one
//!   `homedir()/.claude/projects/<dir>` plus its subagent transcripts, each
//!   distilled to one [`Row`] per assistant turn (the model, the local day,
//!   the token counts, the 1-hour slice of the cache writes, the record's own
//!   `costUSD`, `inference_geo`), through the dir's `.claudius-cost-cache.json`
//!   (v3): a file is parsed again only when its `mtimeMs` or `size` changed,
//!   entries of files that are gone are dropped, and the cache is rewritten
//!   (`JSON.stringify`) when anything changed. The cache is kept as the JSON
//!   value it was read as, so foreign keys and their order survive a rewrite.
//!   Both the transcripts and the cache file are read as node's
//!   `readFile(path, "utf8")` reads them ([`Limits::read_utf8`], I29): a
//!   transcript node can't read into a string (over 2 GiB, or past V8's
//!   string length) is an empty summary (`firstSeenMs` 0, no rows), cached
//!   by its `mtimeMs` and `size` like any other, and such a cache file is
//!   a fresh cache.
//!
//!   Two things the TS doesn't do, with the same answers (F05): each dir's
//!   cache is also kept in memory with the cache file's stamp, and a call
//!   that would neither parse a transcript nor change the file answers
//!   from it without reading the file (see "the memo" below); and a
//!   transcript's lines are parsed only when they may hold an API call,
//!   a large one on several threads.
//! - [`row_usd`]: the record's `costUSD`, else the LiteLLM list price
//!   ([`litellm_pricing::cost_from_usage`]: the 200k / 100k tiers, 1-hour
//!   cache writes at twice the tiered input rate) times the 1.1x US
//!   data-residency premium; then the `modelPricing` override
//!   ([`model_pricing_override::apply_model_pricing`]).
//! - [`aggregate`]: the report. Turns dedupe by `message.id:requestId` across
//!   files, oldest file first (then `localeCompare` on the path), so a
//!   resumed or forked transcript's replayed turns count once. Totals per
//!   day, per model and per session (a session's subagent transcripts fold
//!   into its row; its model is the most-used one), the session titles and
//!   account pins from the project's `.claudius.db`, and the today / rolling
//!   7-day / rolling 30-day sums by local day key.
//!
//! JS semantics mirrored: lines read as `JSON.parse` reads them (lone
//! surrogates, `1e400` as Infinity), token fields through `Number(x ?? 0)`
//! (strings, booleans and arrays coerce, an object coerces to NaN, one with
//! its own `toString` throws), a non-string `message.model` throws at
//! `startsWith`, NaN surviving into the totals (written as `null`), V8's
//! sort with its NaN comparisons, ICU `localeCompare`, a plain object's
//! histogram (a model named like an `Object.prototype` property never wins;
//! array-index model names come first), and every throw's `err.message`.
//!
//! Differences: a cache entry that matches a transcript's `mtimeMs` and
//! `size` but isn't shaped as Claudius writes it (its `rows` not an array of
//! row objects, a non-number token field, a non-string model or day) is
//! parsed again, where TS uses it as it is (and may throw on it).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex};

use claudius_agent::js;
use indexmap::IndexMap;
use jiff::tz::TimeZone;
use serde_json::{Map, Value, json};

use crate::accounts::AccountsStore;
use crate::asset_list::v8_sort;
use crate::cost_pricing::inference_geo_multiplier;
use crate::litellm_pricing::{self, LiteLlmPricing, OBJECT_PROTOTYPE_KEYS, PricingTable, Usage};
use crate::model_pricing_override::{self as mpo, OverrideTokens};
use crate::session_search::Limits;
use crate::settings::{self, Scope};
use crate::{
    collate, db_agents, js_date, js_num, js_string, managed_settings, node_fs, node_path, paths,
    project_folders, session_accounts, sessions_db, usage_seed, workspace_relocate,
};

/// What a call threw: the `err.message` the route answers with.
pub type Thrown = String;

/// The cache file in each project dir.
pub const CACHE_FILE: &str = ".claudius-cost-cache.json";
/// `CACHE_VERSION`.
pub const CACHE_VERSION: f64 = 3.0;
/// `new Date(t)`'s `TimeClip` bound.
const MAX_TIME: f64 = 8.64e15;

/// The empty report's note.
pub const NOTE_EMPTY: &str = "No sessions recorded yet for this project.";
/// The note with a `modelPricing` override.
pub const NOTE_OVERRIDE: &str = "Cost uses your org's contracted modelPricing rates (settings.json) instead of list price where a rate matches; deduplicated by message+request id so resumed/forked sessions aren't double-counted.";
/// The note at list price.
pub const NOTE_LIST: &str = "Cost uses on-disk token counts priced with LiteLLM public list prices (1-hour cache writes at 2\u{d7} input, as Claude Code bills them), deduplicated by message+request id so resumed/forked sessions aren't double-counted.";

/// `Date.now()` and the process's time zone, which the day keys use.
#[derive(Clone, Debug)]
pub struct Clock {
    pub now_ms: f64,
    pub tz: TimeZone,
}

impl Clock {
    /// The real clock in the system zone (`TZ` first).
    pub fn system() -> Clock {
        Clock {
            now_ms: crate::now_ms() as f64,
            tz: TimeZone::system(),
        }
    }
}

// ───────────────────────────── day keys ─────────────────────────────

/// The UTC offset (ms) in force at `utc_ms`. jiff stops at years ±9999, so
/// past ±9000 the instant is moved by whole 400-year Gregorian cycles (the
/// zone's final rule repeats with them), as `js_date` does.
fn offset_ms(tz: &TimeZone, utc_ms: i64) -> i64 {
    const CYCLE: i64 = 146_097 * 86_400_000;
    const EDGE: i64 = 221_845_392_000_000; // 9000-01-01T00:00:00Z
    let cycles = if utc_ms > EDGE {
        (utc_ms - EDGE) / CYCLE + 1
    } else if utc_ms < -EDGE {
        -((-EDGE - utc_ms) / CYCLE + 1)
    } else {
        0
    };
    let secs = (utc_ms - cycles * CYCLE).div_euclid(1000);
    jiff::Timestamp::from_second(secs).map_or(0, |ts| i64::from(tz.to_offset(ts).seconds()) * 1000)
}

/// Days since 1970-01-01 to the civil date.
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

/// `dayKey(ms)` in `tz`: `${getFullYear()}-${MM}-${dd}` (the year
/// unpadded, `-5` before year 1), `NaN-NaN-NaN` for an invalid date.
pub fn day_key_in(ms: f64, tz: &TimeZone) -> String {
    local_day(ms, tz).map_or_else(|| "NaN-NaN-NaN".into(), key_of_day)
}

/// The local calendar day `ms` falls on, in days since 1970-01-01; `None`
/// for an invalid `Date`.
fn local_day(ms: f64, tz: &TimeZone) -> Option<i64> {
    if !ms.is_finite() || ms.abs() > MAX_TIME {
        return None;
    }
    let t = ms.trunc() as i64;
    Some((t + offset_ms(tz, t)).div_euclid(86_400_000))
}

fn key_of_day(day: i64) -> String {
    let (y, m, d) = civil(day);
    format!("{y}-{m:02}-{d:02}")
}

// ───────────────────────────── rows ─────────────────────────────

/// One assistant turn (`Row`). Token fields are JS numbers (NaN and
/// Infinity included); a `null` read back from the cache is 0, as JS
/// arithmetic takes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// `message.id:requestId`; `None` for `null` (or another falsy key).
    pub k: Option<String>,
    pub m: String,
    pub d: String,
    pub i: f64,
    pub o: f64,
    pub cr: f64,
    pub cw: f64,
    /// `row.cw1h ?? 0`.
    pub cw1h: f64,
    pub u: Option<f64>,
    pub geo: Option<String>,
}

/// `FileSummary`, as the aggregation reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct FileSummary {
    pub path: String,
    pub first_seen_ms: f64,
    pub last_seen_ms: f64,
    pub rows: Vec<Row>,
}

/// `Math.min(a, b)`.
fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == 0.0 && b == 0.0 {
        if a.is_sign_negative() { a } else { b }
    } else if a < b {
        a
    } else {
        b
    }
}

/// `Math.max(a, b)`.
fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == 0.0 && b == 0.0 {
        if a.is_sign_positive() { a } else { b }
    } else if a > b {
        a
    } else {
        b
    }
}

/// A JS number's truthiness.
fn truthy_num(x: f64) -> bool {
    x != 0.0 && !x.is_nan()
}

const NO_PRIMITIVE: &str = "Cannot convert object to primitive value";

/// `Number(v ?? 0)` (`None` is `undefined`).
fn number_or_zero(v: Option<&Value>) -> Result<f64, Thrown> {
    match v {
        None | Some(Value::Null) => Ok(0.0),
        Some(v) => {
            if let Some(f) = db_agents::infinity(v) {
                return Ok(f);
            }
            js_string::to_js_number(Some(v)).map_err(|_| NO_PRIMITIVE.to_owned())
        }
    }
}

/// `obj.key` for a value read as an object: a plain object's own property,
/// `undefined` for anything else (none of the keys read here is on a
/// primitive's prototype).
fn get<'a>(v: Option<&'a Value>, key: &str) -> Option<&'a Value> {
    v?.as_object()?.get(key)
}

/// Whether `line` may hold an API call. A row needs `type` to be
/// `"assistant"` and a `usage` key, and without a `\u` escape both can only
/// be spelled out in the text. Nothing in a line without them can throw
/// either, so it isn't parsed: two thirds of a transcript's bytes are other
/// lines (tool results, user turns).
fn may_be_turn(line: &str) -> bool {
    (line.contains("\"assistant\"") && line.contains("\"usage\"")) || line.contains("\\u")
}

/// One transcript line as a row, `Ok(None)` when it isn't an API call.
fn parse_line(line: &str, tz: &TimeZone) -> Result<Option<(Row, f64)>, Thrown> {
    if !line.starts_with('{') || !may_be_turn(line) {
        return Ok(None);
    }
    let Ok(r) = db_agents::read_js(line) else {
        return Ok(None);
    };
    let r = Some(&r);
    if get(r, "type").and_then(db_agents::as_str) != Some("assistant") {
        return Ok(None);
    }
    let message = get(r, "message");
    // `if (!message?.usage) continue;`
    let Some(u) = get(message, "usage").filter(|u| js::truthy(u)) else {
        return Ok(None);
    };
    let ts = match get(r, "timestamp").and_then(db_agents::as_str) {
        Some(s) => js_date::date_parse(s),
        None => None,
    };
    let Some(ts) = ts else { return Ok(None) };
    let model = match get(message, "model") {
        None | Some(Value::Null) => "(unknown)".to_owned(),
        Some(v) => match db_agents::as_str(v) {
            Some(s) => s.to_owned(),
            None => return Err("model.startsWith is not a function".into()),
        },
    };
    if model.starts_with("<synthetic>") {
        return Ok(None);
    }
    let u = Some(u);
    let cc = get(u, "cache_creation");
    let total = number_or_zero(get(u, "cache_creation_input_tokens"))?;
    let cache_write = if truthy_num(total) {
        total
    } else {
        number_or_zero(get(cc, "ephemeral_5m_input_tokens"))?
            + number_or_zero(get(cc, "ephemeral_1h_input_tokens"))?
    };
    let one_hour = number_or_zero(get(cc, "ephemeral_1h_input_tokens"))?;
    let cw1h = js_min(
        if truthy_num(one_hour) { one_hour } else { 0.0 },
        cache_write,
    );
    let msg_id = get(message, "id").and_then(db_agents::as_str);
    let req_id = get(r, "requestId").and_then(db_agents::as_str);
    let cost = get(r, "costUSD").and_then(db_agents::number);
    let k = match (msg_id, req_id) {
        (Some(a), Some(b)) if !a.is_empty() && !b.is_empty() => Some(format!("{a}:{b}")),
        _ => None,
    };
    let d = day_key_in(ts as f64, tz);
    let i = number_or_zero(get(u, "input_tokens"))?;
    let o = number_or_zero(get(u, "output_tokens"))?;
    let cr = number_or_zero(get(u, "cache_read_input_tokens"))?;
    let geo = get(u, "inference_geo")
        .and_then(db_agents::as_str)
        .map(str::to_owned);
    Ok(Some((
        Row {
            k,
            m: model,
            d,
            i,
            o,
            cr,
            cw: cache_write,
            cw1h,
            u: cost,
            geo,
        },
        ts as f64,
    )))
}

/// A row as `JSON.stringify` writes it into the cache.
fn row_json(r: &Row) -> Value {
    json!({
        "k": r.k,
        "m": r.m,
        "d": r.d,
        "i": js_num(r.i),
        "o": js_num(r.o),
        "cr": js_num(r.cr),
        "cw": js_num(r.cw),
        "cw1h": js_num(r.cw1h),
        "u": r.u.map_or(Value::Null, js_num),
        "geo": r.geo,
    })
}

/// A transcript of at least this many bytes per worker is parsed in
/// parallel.
const CHUNK_MIN: usize = 256 * 1024;
/// The most threads one transcript is parsed on.
const MAX_WORKERS: usize = 8;

/// `text.split("\n")`'s API calls, in line order, or the first line's throw.
/// A large text is cut at line ends into a chunk per worker, parsed at once;
/// the chunks' rows are joined in order and the first chunk that throws
/// answers, as the sequential loop would.
fn parse_lines(text: &str, tz: &TimeZone) -> Result<Vec<(Row, f64)>, Thrown> {
    let chunk = |part: &str| -> Result<Vec<(Row, f64)>, Thrown> {
        let mut rows = Vec::new();
        for line in part.split('\n') {
            if let Some(r) = parse_line(line, tz)? {
                rows.push(r);
            }
        }
        Ok(rows)
    };
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(MAX_WORKERS)
        .min(text.len() / CHUNK_MIN);
    if workers < 2 {
        return chunk(text);
    }
    // Each cut is just past a newline, so every line lands whole in one part
    // (a part's trailing empty line is no row, as an empty line never is).
    let mut parts = Vec::with_capacity(workers);
    let mut start = 0;
    for w in 1..workers {
        let target = (text.len() * w / workers).max(start);
        let Some(nl) = text.as_bytes()[target..].iter().position(|&b| b == b'\n') else {
            break;
        };
        let end = target + nl + 1;
        parts.push(&text[start..end]);
        start = end;
    }
    parts.push(&text[start..]);
    let results: Vec<Result<Vec<(Row, f64)>, Thrown>> = std::thread::scope(|s| {
        let handles: Vec<_> = parts[1..]
            .iter()
            .map(|part| s.spawn(move || chunk(part)))
            .collect();
        let first = chunk(parts[0]);
        std::iter::once(first)
            .chain(
                handles
                    .into_iter()
                    .map(|h| h.join().unwrap_or_else(|p| std::panic::resume_unwind(p))),
            )
            .collect()
    });
    let mut rows = Vec::new();
    for r in results {
        rows.extend(r?);
    }
    Ok(rows)
}

/// `summarizeFile(path, mtimeMs, size)`: the summary and its cache entry.
/// The file is read as node's `readFile(path, "utf8")` reads it under
/// `limits`; any rejection (`catch`) is `firstSeenMs` 0 and no rows.
fn summarize_file(
    path: &str,
    mtime_ms: f64,
    size: f64,
    tz: &TimeZone,
    limits: Limits,
) -> Result<(FileSummary, Value), Thrown> {
    let mut s = FileSummary {
        path: path.to_owned(),
        first_seen_ms: f64::INFINITY,
        last_seen_ms: 0.0,
        rows: Vec::new(),
    };
    let text = match std::fs::File::open(path) {
        Ok(file) => limits.read_utf8(file).ok(),
        Err(_) => None,
    };
    let read = text.as_ref().map_or(0, String::len);
    crate::read_meter::whole(Path::new(path), read);
    match text {
        Some(text) => {
            for (row, ts) in parse_lines(&text, tz)? {
                s.rows.push(row);
                if ts < s.first_seen_ms {
                    s.first_seen_ms = ts;
                }
                if ts > s.last_seen_ms {
                    s.last_seen_ms = ts;
                }
            }
            if s.first_seen_ms == f64::INFINITY {
                s.first_seen_ms = 0.0;
            }
        }
        None => s.first_seen_ms = 0.0,
    }
    let value = entry_json(&s, mtime_ms, size);
    Ok((s, value))
}

/// A summary as the cache file has it, for a transcript of this `mtimeMs`
/// and `size`.
fn entry_json(s: &FileSummary, mtime_ms: f64, size: f64) -> Value {
    json!({
        "path": s.path,
        "mtimeMs": js_num(mtime_ms),
        "size": js_num(size),
        "firstSeenMs": js_num(s.first_seen_ms),
        "lastSeenMs": js_num(s.last_seen_ms),
        "rows": s.rows.iter().map(row_json).collect::<Vec<_>>(),
    })
}

/// A cached token field: missing is `undefined` (NaN in the sums), `null`
/// is 0; anything but a number is a shape Claudius doesn't write.
fn cached_num(o: &Map<String, Value>, key: &str) -> Option<f64> {
    match o.get(key) {
        None => Some(f64::NAN),
        Some(Value::Null) => Some(0.0),
        Some(v) => db_agents::number(v),
    }
}

/// A cached row as the aggregation reads it, `None` when it isn't shaped as
/// Claudius writes it.
fn cached_row(v: &Value) -> Option<Row> {
    let o = v.as_object()?;
    let k = match o.get("k") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let s = db_agents::as_str(v)?;
            (!s.is_empty()).then(|| s.to_owned())
        }
    };
    let cw1h = match o.get("cw1h") {
        None | Some(Value::Null) => 0.0,
        Some(v) => db_agents::number(v)?,
    };
    let u = match o.get("u") {
        None | Some(Value::Null) => None,
        Some(v) => Some(db_agents::number(v)?),
    };
    Some(Row {
        k,
        m: db_agents::as_str(o.get("m")?)?.to_owned(),
        d: db_agents::as_str(o.get("d")?)?.to_owned(),
        i: cached_num(o, "i")?,
        o: cached_num(o, "o")?,
        cr: cached_num(o, "cr")?,
        cw: cached_num(o, "cw")?,
        cw1h,
        u,
        geo: o.get("geo").and_then(db_agents::as_str).map(str::to_owned),
    })
}

/// A cache entry as a summary, `None` when it isn't shaped as Claudius
/// writes it.
fn cached_summary(v: &Value) -> Option<FileSummary> {
    let o = v.as_object()?;
    Some(FileSummary {
        path: db_agents::as_str(o.get("path")?)?.to_owned(),
        first_seen_ms: db_agents::number(o.get("firstSeenMs")?)?,
        last_seen_ms: db_agents::number(o.get("lastSeenMs")?)?,
        rows: o
            .get("rows")?
            .as_array()?
            .iter()
            .map(cached_row)
            .collect::<Option<Vec<_>>>()?,
    })
}

/// `cached && cached.mtimeMs === stat.mtimeMs && cached.size === stat.size`.
fn is_hit(cached: Option<&Value>, mtime_ms: f64, size: f64) -> bool {
    let Some(o) = cached.and_then(Value::as_object) else {
        return false;
    };
    o.get("mtimeMs").and_then(db_agents::number) == Some(mtime_ms)
        && o.get("size").and_then(db_agents::number) == Some(size)
}

/// `readCache(dir)`: the parsed file at `path` (the dir's [`CACHE_FILE`])
/// when its `version` is 3 and its `files` truthy, else a fresh
/// `{version: 3, files: {}}`. The file is read as node's
/// `readFile(path, "utf8")` reads it under `limits`, inside the same `try`.
/// With the file's text, when that's what it gives.
fn read_cache(path: &str, limits: Limits) -> (Map<String, Value>, Option<String>) {
    if let Ok(file) = std::fs::File::open(path)
        && let Ok(text) = limits.read_utf8(file)
        && {
            crate::read_meter::whole(Path::new(path), text.len());
            true
        }
        && let Ok(Value::Object(m)) = db_agents::json_parse_js(&text)
        && m.get("version").and_then(Value::as_f64) == Some(CACHE_VERSION)
        && m.get("files").is_some_and(js::truthy)
    {
        return (m, Some(text));
    }
    let mut m = Map::new();
    m.insert("version".into(), json!(3));
    m.insert("files".into(), json!({}));
    (m, None)
}

/// `writeCache(dir, cache)` to the dir's cache file at `path`, best effort:
/// whether it was written. `text` is the cache's `JSON.stringify`.
fn write_cache(path: &str, text: &str) -> bool {
    node_fs::mkdir_recursive(&node_path::dirname(path), 0o777).is_ok()
        && node_fs::write_file(path, text, 0o666).is_ok()
}

/// `String(v)` of a primitive, for V8's `Cannot create property` message.
fn primitive_text(v: &Value) -> (&'static str, String) {
    if let Some(f) = db_agents::infinity(v) {
        return (
            "number",
            if f > 0.0 { "Infinity" } else { "-Infinity" }.into(),
        );
    }
    match v {
        Value::Bool(b) => ("boolean", b.to_string()),
        Value::Number(n) => (
            "number",
            js::number_to_string(n.as_f64().unwrap_or(f64::NAN)),
        ),
        Value::String(s) => ("string", s.clone()),
        _ => ("object", String::new()),
    }
}

// ───────────────────────────── the memo ─────────────────────────────
//
// The TS reads and parses each dir's cache file on every call (6 MB for a
// 245 MB project). This keeps each dir's `files` in memory, as a read of
// the file would give them, with the file's stamp. A call whose cache file
// still has that stamp, and whose transcripts are exactly the remembered
// entries with the same `mtimeMs` and `size` (so the TS would neither parse
// a transcript nor drop an entry, and wouldn't write), answers from memory
// without reading the file. Any other call (a transcript appended, added or
// removed; the cache file edited, replaced or removed, even with its mtime
// and size put back) takes the TS's path, and remembers what it read or
// wrote. Prices aren't kept: they're applied per call.
//
// When only transcripts changed, and the cache file is byte for byte what
// the memory would write (as it is when Claudius wrote it), the file isn't
// read either: the changed transcripts are parsed, and the same text is
// written as the TS's path would write (GP40).

/// A file as `stat` sees it. A write, a replace, a `touch` or a `utimes`
/// changes one of these; the ctime can't be set from user space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    dev: u64,
    ino: u64,
    size: u64,
    mtime: (i64, i64),
    ctime: (i64, i64),
}

impl Stamp {
    /// The stamp of the regular file at `path` (through links, as
    /// `readFile` opens it); `None` for anything else.
    #[cfg(unix)]
    fn of(path: &str) -> Option<Stamp> {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::metadata(path)
            .ok()
            .filter(std::fs::Metadata::is_file)?;
        Some(Stamp {
            dev: m.dev(),
            ino: m.ino(),
            size: m.size(),
            mtime: (m.mtime(), m.mtime_nsec()),
            ctime: (m.ctime(), m.ctime_nsec()),
        })
    }

    /// No memo off unix.
    #[cfg(not(unix))]
    fn of(_path: &str) -> Option<Stamp> {
        None
    }
}

/// One cache entry: its transcript's `mtimeMs` and `size`, and its summary.
struct MemoFile {
    mtime_ms: f64,
    size: f64,
    summary: Arc<FileSummary>,
}

/// A dir's cache file as last read or written: its stamp, and its `files`
/// in `Object.values` order.
struct DirMemo {
    stamp: Stamp,
    files: IndexMap<String, MemoFile>,
    /// The cache file is exactly [`cache_text`]`(files)`.
    exact: bool,
}

/// `JSON.stringify(cache)` with these `files`, in pieces.
fn cache_text(files: &IndexMap<String, MemoFile>) -> impl Iterator<Item = String> {
    let start = format!("{{\"version\":{CACHE_VERSION},\"files\":{{");
    let entries = files.iter().enumerate().map(|(i, (path, f))| {
        let entry = entry_json(&f.summary, f.mtime_ms, f.size);
        let comma = if i == 0 { "" } else { "," };
        let path = js_string::stringify(&Value::String(path.clone()));
        format!("{comma}{path}:{}", js_string::stringify(&entry))
    });
    std::iter::once(start)
        .chain(entries)
        .chain(std::iter::once("}}".to_owned()))
}

/// Whether `text` is exactly [`cache_text`]`(files)`.
fn is_cache_text(files: &IndexMap<String, MemoFile>, text: &str) -> bool {
    let mut rest = text;
    for piece in cache_text(files) {
        let Some(after) = rest.strip_prefix(piece.as_str()) else {
            return false;
        };
        rest = after;
    }
    rest.is_empty()
}

impl DirMemo {
    /// The summaries, when `stats` (each transcript's path, `mtimeMs` and
    /// `size`; the paths are distinct) are exactly the remembered entries.
    fn hit(&self, stats: &[(String, f64, f64)]) -> Option<Vec<Arc<FileSummary>>> {
        if stats.len() != self.files.len() {
            return None;
        }
        for (path, mtime, size) in stats {
            let f = self.files.get(path)?;
            if f.mtime_ms != *mtime || f.size != *size {
                return None;
            }
        }
        Some(self.files.values().map(|f| f.summary.clone()).collect())
    }

    /// The entries once `stats` are the transcripts: the unchanged ones from
    /// memory, the others parsed, in the order the TS's path leaves them in.
    /// `None` when one of them doesn't read back as it is, or when the cache
    /// file isn't what the entries say.
    fn updated(
        &self,
        stats: &[(String, f64, f64)],
        tz: &TimeZone,
        limits: Limits,
    ) -> Result<Option<IndexMap<String, MemoFile>>, Thrown> {
        if !self.exact {
            return Ok(None);
        }
        let mut now: HashMap<&str, MemoFile> = HashMap::with_capacity(stats.len());
        let mut added = Vec::new();
        for (path, mtime_ms, size) in stats {
            let (mtime_ms, size) = (*mtime_ms, *size);
            let old = self.files.get(path);
            let summary = match old {
                Some(f) if f.mtime_ms == mtime_ms && f.size == size => f.summary.clone(),
                _ => {
                    let (summary, _) = summarize_file(path, mtime_ms, size, tz, limits)?;
                    if !round_trips(&summary) {
                        return Ok(None);
                    }
                    Arc::new(summary)
                }
            };
            if old.is_none() {
                added.push(path);
            }
            let file = MemoFile {
                mtime_ms,
                size,
                summary,
            };
            now.insert(path, file);
        }
        let mut files = IndexMap::with_capacity(stats.len());
        for path in self.files.keys().chain(added) {
            if let Some(f) = now.remove(path.as_str()) {
                files.insert(path.clone(), f);
            }
        }
        Ok(Some(files))
    }
}

/// Every dir's memo, by the dir as given.
static MEMOS: LazyLock<Mutex<HashMap<String, Arc<DirMemo>>>> = LazyLock::new(Default::default);

fn memos() -> std::sync::MutexGuard<'static, HashMap<String, Arc<DirMemo>>> {
    MEMOS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Whether a summary reads back from `JSON.stringify` as it is: a
/// non-finite number is written as `null` (read back as 0, or as no cost)
/// and -0 as 0; everything else a summary holds survives.
fn round_trips(s: &FileSummary) -> bool {
    let plain = |x: f64| x.is_finite() && !(x == 0.0 && x.is_sign_negative());
    plain(s.first_seen_ms)
        && plain(s.last_seen_ms)
        && s.rows
            .iter()
            .all(|r| [r.i, r.o, r.cr, r.cw, r.cw1h].into_iter().all(plain) && r.u.is_none_or(plain))
}

/// A cache entry as a read of the file just written gives it back.
fn reread(v: &Value) -> Option<FileSummary> {
    let text = js_string::stringify(&settings::plain(v));
    cached_summary(&db_agents::json_parse_js(&text).ok()?)
}

/// `summarizeProjectDir(dir)`: the summaries of every transcript in `dir`
/// (`Object.values(cache.files)`), `None` when `dir` is missing or not a
/// directory. Any other `readdir` failure throws. Answered from the dir's
/// memo when nothing changed (see above).
pub fn summarize_project_dir(
    dir: &str,
    tz: &TimeZone,
) -> Result<Option<Vec<Arc<FileSummary>>>, Thrown> {
    summarize_dir(dir, tz, Limits::NODE, true)
}

/// [`summarize_project_dir`] with every file (the cache and each
/// transcript) read under `limits`, without the memo.
#[cfg(test)]
fn summarize_dir_with(
    dir: &str,
    tz: &TimeZone,
    limits: Limits,
) -> Result<Option<Vec<FileSummary>>, Thrown> {
    Ok(summarize_dir(dir, tz, limits, false)?.map(|out| {
        out.into_iter()
            .map(|s| Arc::try_unwrap(s).unwrap_or_else(|s| (*s).clone()))
            .collect()
    }))
}

/// [`summarize_dir_with`], through the dir's memo when `memo`.
fn summarize_dir(
    dir: &str,
    tz: &TimeZone,
    limits: Limits,
    memo: bool,
) -> Result<Option<Vec<Arc<FileSummary>>>, Thrown> {
    let entries = match node_fs::readdir(dir) {
        Ok(e) => e,
        Err(e) => {
            let fe = node_fs::FsError::new(&e, "scandir", Some(dir), None);
            if matches!(fe.code.as_deref(), Some("ENOENT" | "ENOTDIR")) {
                if memo {
                    memos().remove(dir);
                }
                return Ok(None);
            }
            return Err(fe.message);
        }
    };
    let cache_path = node_path::join(&[dir, CACHE_FILE]);
    // Stamped before the read: a write after it is a new stamp next time.
    let stamp = if memo { Stamp::of(&cache_path) } else { None };

    let mut transcripts = Vec::new();
    for name in &entries {
        let Some(id) = name.strip_suffix(".jsonl") else {
            continue;
        };
        transcripts.push(node_path::join(&[dir, name]));
        transcripts.extend(usage_seed::subagent_transcripts(Path::new(dir), id));
    }
    // Each transcript's `fs.stat`: its `mtimeMs` and `size`. One that fails
    // isn't seen.
    let stats: Vec<(String, f64, f64)> = transcripts
        .into_iter()
        .filter_map(|path| {
            let meta = std::fs::metadata(&path).ok()?;
            let mtime = meta.modified().map_or(0.0, node_fs::mtime_ms);
            Some((path, mtime, meta.len() as f64))
        })
        .collect();

    if let Some(stamp) = stamp {
        let remembered = memos().get(dir).cloned();
        if let Some(m) = remembered
            && m.stamp == stamp
        {
            if let Some(out) = m.hit(&stats) {
                return Ok(Some(out));
            }
            if let Some(files) = m.updated(&stats, tz, limits)? {
                let out = files.values().map(|f| f.summary.clone()).collect();
                let text: String = cache_text(&files).collect();
                let wrote = write_cache(&cache_path, &text);
                remember(
                    dir,
                    files,
                    true,
                    wrote.then(|| Stamp::of(&cache_path)).flatten(),
                );
                return Ok(Some(out));
            }
        }
    }

    let (mut cache, read) = read_cache(&cache_path, limits);
    // Every entry is made here, so what's written is the memory's text
    // (unless an entry doesn't read back as it is).
    let mut all_made = read.is_none();
    let seen: HashMap<&str, (f64, f64)> = stats
        .iter()
        .map(|(p, mtime, size)| (p.as_str(), (*mtime, *size)))
        .collect();
    let mut dirty = false;

    // Taken out and put back in place: `JSON.stringify` keeps the parsed
    // key order.
    let mut files = cache
        .get_mut("files")
        .map(std::mem::take)
        .unwrap_or_default();
    let text_files = db_agents::as_str(&files).is_some_and(|s| !s.is_empty());
    // The summaries parsed now, and the hits' (an array cache keeps the
    // parsed ones as its own properties, which `JSON.stringify` doesn't
    // write).
    let mut fresh: HashMap<String, FileSummary> = HashMap::new();
    let mut kept: HashMap<&str, FileSummary> = HashMap::new();
    let mut array_props: Vec<FileSummary> = Vec::new();
    for (path, mtime, size) in &stats {
        let (mtime, size) = (*mtime, *size);
        match &mut files {
            Value::Object(m) => {
                let cached = m.get(path);
                if is_hit(cached, mtime, size)
                    && let Some(s) = cached.and_then(cached_summary)
                {
                    kept.insert(path, s);
                    continue;
                }
                let (summary, value) = summarize_file(path, mtime, size, tz, limits)?;
                m.insert(path.clone(), value);
                fresh.insert(path.clone(), summary);
            }
            Value::Array(_) => {
                let (summary, _) = summarize_file(path, mtime, size, tz, limits)?;
                array_props.push(summary);
            }
            other => {
                summarize_file(path, mtime, size, tz, limits)?;
                let (kind, text) = primitive_text(other);
                return Err(format!(
                    "Cannot create property '{path}' on {kind} '{text}'"
                ));
            }
        }
        dirty = true;
    }

    // What to remember: every entry, as the next read of the file gives it.
    let mut keep_files: Option<IndexMap<String, MemoFile>> = None;
    let out: Vec<Arc<FileSummary>> = match &mut files {
        Value::Object(m) => {
            let gone: Vec<String> = js::own_keys_order(m)
                .into_iter()
                .map(|(k, _)| k.clone())
                .filter(|k| !seen.contains_key(k.as_str()))
                .collect();
            for k in gone {
                m.shift_remove(&k);
                dirty = true;
            }
            let order = js::own_keys_order(m);
            let mut out = Vec::with_capacity(order.len());
            let mut keep = memo.then(|| IndexMap::with_capacity(order.len()));
            for (k, v) in order {
                let Some(summary) = fresh
                    .remove(k)
                    .or_else(|| kept.remove(k.as_str()))
                    .or_else(|| cached_summary(v))
                    .map(Arc::new)
                else {
                    continue;
                };
                if let Some(files) = &mut keep {
                    // Unchanged, the file reads back as it was read; written,
                    // as `JSON.stringify` left it.
                    let back = if dirty && !round_trips(&summary) {
                        all_made = false;
                        reread(v).map(Arc::new)
                    } else {
                        Some(summary.clone())
                    };
                    match (back, seen.get(k.as_str())) {
                        (Some(summary), Some(&(mtime_ms, size))) => {
                            files.insert(
                                k.clone(),
                                MemoFile {
                                    mtime_ms,
                                    size,
                                    summary,
                                },
                            );
                        }
                        _ => keep = None,
                    }
                }
                out.push(summary);
            }
            keep_files = keep;
            out
        }
        Value::Array(items) => {
            // Every index is deleted (none is a transcript path); the array
            // keeps its length, so it's written as that many `null`s.
            if !items.is_empty() {
                dirty = true;
                items.iter_mut().for_each(|v| *v = Value::Null);
            }
            array_props.into_iter().map(Arc::new).collect()
        }
        _ if text_files => {
            return Err("Cannot delete property '0' of [object String]".into());
        }
        _ => Vec::new(),
    };
    if let Some(slot) = cache.get_mut("files") {
        *slot = files;
    }

    let written = dirty.then(|| js_string::stringify(&settings::plain(&Value::Object(cache))));
    let wrote = (written.as_ref()).is_some_and(|text| write_cache(&cache_path, text));
    if memo {
        // Unchanged, the file is as stamped before the read; written, as
        // stamped now. A failed write leaves nothing to remember.
        let stamp = match (dirty, wrote) {
            (false, _) => stamp,
            (true, true) => Stamp::of(&cache_path),
            (true, false) => None,
        };
        match keep_files {
            Some(files) => {
                let text = if dirty { written } else { read };
                let exact = text.is_some_and(|text| all_made || is_cache_text(&files, &text));
                remember(dir, files, exact, stamp);
            }
            None => drop(memos().remove(dir)),
        }
    }
    Ok(Some(out))
}

/// Keeps `dir`'s memo, or drops it when its cache file has no `stamp`.
fn remember(dir: &str, files: IndexMap<String, MemoFile>, exact: bool, stamp: Option<Stamp>) {
    match stamp {
        Some(stamp) => {
            let memo = DirMemo {
                stamp,
                files,
                exact,
            };
            memos().insert(dir.to_owned(), Arc::new(memo));
        }
        None => drop(memos().remove(dir)),
    }
}

/// The sort key `(a, b) => a.firstSeenMs - b.firstSeenMs ||
/// a.path.localeCompare(b.path)`.
pub(crate) fn file_order(a: &FileSummary, b: &FileSummary) -> f64 {
    let d = a.first_seen_ms - b.first_seen_ms;
    if truthy_num(d) {
        d
    } else {
        ordering(collate::locale_compare(&a.path, &b.path))
    }
}

fn ordering(o: std::cmp::Ordering) -> f64 {
    match o {
        std::cmp::Ordering::Less => -1.0,
        std::cmp::Ordering::Equal => 0.0,
        std::cmp::Ordering::Greater => 1.0,
    }
}

/// `localeCompare` as a sort result.
pub(crate) fn locale_order(a: &str, b: &str) -> f64 {
    ordering(collate::locale_compare(a, b))
}

/// `sessionIdForTranscript(dir, path)`: the first segment of the path
/// relative to `dir`, without a trailing `.jsonl`.
pub fn session_id_for_transcript(dir: &str, path: &str) -> String {
    let rel = node_path::relative(dir, path);
    let first = rel.split('/').next().unwrap_or("");
    first.strip_suffix(".jsonl").unwrap_or(first).to_owned()
}

/// A model pricing error's `message` (V8's `TypeError: ` prefix dropped).
pub(crate) fn message(e: mpo::Thrown) -> Thrown {
    e.strip_prefix("TypeError: ")
        .map_or_else(|| e.clone(), str::to_owned)
}

/// `rowUsd(row, table, pricing)`.
pub fn row_usd(row: &Row, table: &PricingTable, pricing: Option<&Value>) -> Result<f64, Thrown> {
    Pricer::new(table).row_usd(row, pricing)
}

/// [`row_usd`] over one call's rows, with one table: each model's list
/// price (`priceForModel`, which may scan the whole table) looked up once.
pub(crate) struct Pricer<'t> {
    table: &'t PricingTable,
    prices: HashMap<String, Option<LiteLlmPricing>>,
}

impl<'t> Pricer<'t> {
    pub(crate) fn new(table: &'t PricingTable) -> Pricer<'t> {
        Pricer {
            table,
            prices: HashMap::new(),
        }
    }

    /// `priceForModel(model, table)`.
    fn price(&mut self, model: &str) -> Option<LiteLlmPricing> {
        if let Some(p) = self.prices.get(model) {
            return *p;
        }
        let p = litellm_pricing::price_for_model(Some(model), self.table);
        self.prices.insert(model.to_owned(), p);
        p
    }

    /// `rowUsd(row, table, pricing)`.
    pub(crate) fn row_usd(&mut self, row: &Row, pricing: Option<&Value>) -> Result<f64, Thrown> {
        let base = match row.u {
            Some(u) => u,
            None => {
                let price = self.price(&row.m);
                litellm_pricing::cost_from_usage(
                    price.as_ref(),
                    &Usage {
                        input: row.i,
                        output: row.o,
                        cache_read: row.cr,
                        cache_creation: row.cw,
                        cache_creation_1h: Some(row.cw1h),
                    },
                ) * inference_geo_multiplier(row.geo.as_deref())
            }
        };
        with_override(base, row, pricing)
    }
}

/// `rowUsd`'s last step: the `modelPricing` override over `base`.
fn with_override(base: f64, row: &Row, pricing: Option<&Value>) -> Result<f64, Thrown> {
    let Some(pricing) = pricing.filter(|p| js::truthy(p)) else {
        return Ok(base);
    };
    mpo::apply_model_pricing(
        base,
        &row.m,
        &OverrideTokens {
            input: row.i,
            output: row.o,
            cache_read: row.cr,
            cache_write: row.cw,
            cache_write_1h: Some(row.cw1h),
        },
        Some(pricing),
    )
    .map_err(message)
}

/// `resolvePricing(cwd)`: a truthy managed `modelPricing`, else the user
/// settings' (`undefined` when they don't read).
pub fn resolve_pricing(cwd: &str) -> Option<Value> {
    let user = settings::read_settings_twin(Scope::User, cwd)
        .ok()
        .map(|v| js_string::lossy_value(&v))
        .and_then(|v| {
            settings::get_twin(&v, "modelPricing")
                .ok()
                .flatten()
                .cloned()
        });
    managed_settings::resolve_managed_model_pricing(cwd)
        .filter(js::truthy)
        .or(user)
}

/// `hasModelPricingOverride(pricing)`.
pub fn has_override(pricing: Option<&Value>) -> Result<bool, Thrown> {
    mpo::has_model_pricing_override(pricing).map_err(message)
}

/// `homedir()/.claude/projects/<encodeProjectDir(cwd)>`.
pub fn project_dir(cwd: &str) -> String {
    let home = paths::home_dir().to_string_lossy().into_owned();
    node_path::join(&[
        &home,
        ".claude",
        "projects",
        &paths::encode_project_dir(cwd),
    ])
}

/// The today / rolling-week / rolling-month sums over `(day, usd)`s in
/// their order. The windows step calendar days (`trailingDays`,
/// `lib/shared/trailing-days.ts`): 24-hour steps skip or repeat one where
/// the clocks change.
pub(crate) fn windows<'a>(
    days: impl Iterator<Item = (&'a str, f64)>,
    clock: &Clock,
) -> (f64, f64, f64) {
    let day = local_day(clock.now_ms, &clock.tz);
    let key = |i: i64| day.map_or_else(|| "NaN-NaN-NaN".into(), |d| key_of_day(d - i));
    let today = key(0);
    let week: HashSet<String> = (0..7).map(key).collect();
    let month: HashSet<String> = (0..30).map(key).collect();
    let (mut t, mut w, mut m) = (0.0, 0.0, 0.0);
    for (date, usd) in days {
        if date == today {
            t += usd;
        }
        if week.contains(date) {
            w += usd;
        }
        if month.contains(date) {
            m += usd;
        }
    }
    (t, w, m)
}

/// rustc's FxHash, for the sets and maps one call builds over its rows
/// (turn ids, days, models, projects): SipHash was half the warm overview's
/// time. Their keys come from the user's own transcripts, which nobody
/// crafts to collide.
#[derive(Clone, Copy, Default)]
pub(crate) struct FxHasher(u64);

impl FxHasher {
    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

impl std::hash::Hasher for FxHasher {
    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for c in &mut chunks {
            self.add(u64::from_le_bytes(c.try_into().unwrap_or_default()));
        }
        let rest = chunks.remainder();
        if !rest.is_empty() {
            let mut last = [0u8; 8];
            last[..rest.len()].copy_from_slice(rest);
            self.add(u64::from_le_bytes(last));
        }
    }

    fn write_u8(&mut self, i: u8) {
        self.add(u64::from(i));
    }

    fn write_usize(&mut self, i: usize) {
        self.add(i as u64);
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

/// [`FxHasher`]'s builder.
pub(crate) type Fx = std::hash::BuildHasherDefault<FxHasher>;
/// An insertion-ordered map keyed through [`Fx`].
pub(crate) type FxIndexMap<K, V> = IndexMap<K, V, Fx>;

/// `map[key]`, inserted as `V::default()` when new: the key is copied only
/// then.
pub(crate) fn slot<'m, V: Default, S: std::hash::BuildHasher>(
    map: &'m mut IndexMap<String, V, S>,
    key: &str,
) -> &'m mut V {
    match map.get_index_of(key) {
        Some(i) => &mut map[i],
        None => map.entry(key.to_owned()).or_default(),
    }
}

/// A plain object's keys in JS order: array indices ascending, then the
/// rest in insertion order.
fn js_order<S>(m: &IndexMap<String, f64, S>) -> Vec<(&String, f64)> {
    let (mut indexed, named): (Vec<_>, Vec<_>) = m
        .iter()
        .map(|(k, v)| (k, *v))
        .partition(|(k, _)| js::array_index(k).is_some());
    indexed.sort_by_key(|(k, _)| js::array_index(k));
    indexed.into_iter().chain(named).collect()
}

struct SessionAcc {
    first: f64,
    last: f64,
    usd: f64,
    turns: f64,
    hist: FxIndexMap<String, f64>,
}

/// `emptyReport()`.
pub fn empty_report() -> Value {
    json!({
        "totalUsd": 0,
        "todayUsd": 0,
        "weekUsd": 0,
        "monthUsd": 0,
        "byDay": [],
        "bySession": [],
        "byModel": [],
        "pricingOverrideActive": false,
        "accountsConfigured": 0,
        "note": NOTE_EMPTY,
    })
}

/// `aggregate(cwd)`: the Cost page's report. `table` is `getPricingTable()`,
/// called once the project dir has been read (not for an empty report).
pub fn aggregate(
    cwd: &str,
    clock: &Clock,
    table: &mut dyn FnMut() -> Arc<PricingTable>,
) -> Result<Value, Thrown> {
    let own = project_dir(cwd);
    // The TS looks only in the first (GF506).
    let mut dirs: Vec<String> = project_folders::of(&workspace_relocate::projects_base(), cwd)
        .map_or(vec![], |all| {
            all.into_iter().skip(1).map(|f| f.dir).collect()
        });
    dirs.insert(0, own);
    let mut found = Vec::new();
    for dir in &dirs {
        if let Some(summaries) = summarize_project_dir(dir, &clock.tz)? {
            found.push((dir, summaries));
        }
    }
    if found.is_empty() {
        return Ok(empty_report());
    }
    let table = table();
    let pricing = resolve_pricing(cwd);

    let mut files: Vec<(&String, &FileSummary)> = found
        .iter()
        .flat_map(|(dir, all)| all.iter().map(|f| (*dir, &**f)))
        .filter(|(_, f)| !f.rows.is_empty())
        .collect();
    v8_sort(&mut files, |a, b| file_order(a.1, b.1));

    let mut pricer = Pricer::new(&table);
    let mut dedup: HashSet<&str, Fx> = HashSet::default();
    let mut by_day: FxIndexMap<String, [f64; 3]> = IndexMap::default();
    let mut by_model: FxIndexMap<String, [f64; 5]> = IndexMap::default();
    let mut sessions: IndexMap<String, SessionAcc> = IndexMap::new();
    let mut total = 0.0;

    for (dir, file) in &files {
        let mut session_usd = 0.0;
        let mut session_turns = 0.0;
        let mut hist: FxIndexMap<String, f64> = IndexMap::default();
        for row in &file.rows {
            if let Some(k) = &row.k
                && !dedup.insert(k)
            {
                continue;
            }
            let usd = pricer.row_usd(row, pricing.as_ref())?;
            total += usd;
            let day = slot(&mut by_day, &row.d);
            day[0] += usd;
            day[1] += row.i;
            day[2] += row.o;
            let mb = slot(&mut by_model, &row.m);
            mb[0] += usd;
            mb[1] += row.i;
            mb[2] += row.o;
            mb[3] += row.cr;
            mb[4] += row.cw;
            session_usd += usd;
            session_turns += 1.0;
            // `modelHist[row.m] = (modelHist[row.m] ?? 0) + 1` on a plain
            // object: an inherited property makes it a string (or, for
            // `__proto__`, nothing), which never wins the vote.
            if !OBJECT_PROTOTYPE_KEYS.contains(&row.m.as_str()) {
                *slot(&mut hist, &row.m) += 1.0;
            }
        }
        if session_turns == 0.0 {
            continue; // fully duplicated elsewhere
        }
        let id = session_id_for_transcript(dir, &file.path);
        match sessions.get_mut(&id) {
            None => {
                sessions.insert(
                    id,
                    SessionAcc {
                        first: file.first_seen_ms,
                        last: file.last_seen_ms,
                        usd: session_usd,
                        turns: session_turns,
                        hist,
                    },
                );
            }
            Some(acc) => {
                acc.first = js_min(acc.first, file.first_seen_ms);
                acc.last = js_max(acc.last, file.last_seen_ms);
                acc.usd += session_usd;
                acc.turns += session_turns;
                for (m, n) in js_order(&hist) {
                    *acc.hist.entry(m.clone()).or_insert(0.0) += n;
                }
            }
        }
    }

    #[derive(Clone)]
    struct Session {
        id: String,
        first: f64,
        last: f64,
        turns: f64,
        usd: f64,
        model: Option<String>,
        title: Option<String>,
        account: Option<session_accounts::SessionAccountRef>,
    }
    let mut by_session: Vec<Session> = sessions
        .into_iter()
        .map(|(id, acc)| {
            let mut best = None;
            let mut best_n = 0.0;
            for (m, n) in js_order(&acc.hist) {
                if n > best_n {
                    best = Some(m.clone());
                    best_n = n;
                }
            }
            Session {
                id,
                first: acc.first,
                last: acc.last,
                turns: acc.turns,
                usd: acc.usd,
                model: best,
                title: None,
                account: None,
            }
        })
        .collect();

    let mut days: Vec<(String, [f64; 3])> = by_day.into_iter().collect();
    v8_sort(&mut days, |a, b| locale_order(&a.0, &b.0));
    let mut models: Vec<(String, [f64; 5])> = by_model.into_iter().collect();
    v8_sort(&mut models, |a, b| b.1[0] - a.1[0]);
    v8_sort(&mut by_session, |a, b| b.last - a.last);

    let ids: Vec<String> = by_session.iter().map(|s| s.id.clone()).collect();
    let pairs: Vec<(Option<&str>, &str)> = ids.iter().map(|id| (Some(cwd), id.as_str())).collect();
    // Title lookup is best-effort: a failure leaves every row untitled.
    if let Ok(titles) = sessions_db::get_session_titles_by_cwd(&pairs) {
        let found: Vec<Option<String>> = by_session
            .iter()
            .map(|s| {
                titles
                    .get(&format!("{cwd}:{}", s.id))
                    .or_else(|| titles.get(&format!("*:{}", s.id)))
                    .filter(|t| !t.is_empty())
                    .cloned()
            })
            .collect();
        for (s, t) in by_session.iter_mut().zip(found) {
            s.title = t;
        }
    }
    let (by_key, accounts_configured) =
        session_accounts::resolve_session_accounts(&AccountsStore::from_env(), &pairs);
    let accounts: Vec<_> = by_session
        .iter()
        .map(|s| session_accounts::lookup_session_account(&by_key, Some(cwd), &s.id).cloned())
        .collect();
    for (s, a) in by_session.iter_mut().zip(accounts) {
        s.account = a;
    }

    let (today, week, month) = windows(days.iter().map(|(d, v)| (d.as_str(), v[0])), clock);
    let active = has_override(pricing.as_ref())?;
    let by_session: Vec<Value> = by_session
        .into_iter()
        .map(|s| {
            let mut o = Map::new();
            o.insert("sessionId".into(), json!(s.id));
            o.insert("firstSeenMs".into(), js_num(s.first));
            o.insert("lastSeenMs".into(), js_num(s.last));
            o.insert("numTurns".into(), js_num(s.turns));
            o.insert("totalUsd".into(), js_num(s.usd));
            if let Some(m) = s.model {
                o.insert("model".into(), json!(m));
            }
            if let Some(t) = s.title {
                o.insert("title".into(), json!(t));
            }
            if let Some(a) = s.account {
                o.insert("accountId".into(), json!(a.account_id));
                o.insert("accountLabel".into(), json!(a.account_label));
            }
            Value::Object(o)
        })
        .collect();
    Ok(json!({
        "totalUsd": js_num(total),
        "todayUsd": js_num(today),
        "weekUsd": js_num(week),
        "monthUsd": js_num(month),
        "byDay": days.iter().map(|(date, v)| json!({
            "date": date,
            "usd": js_num(v[0]),
            "inputTokens": js_num(v[1]),
            "outputTokens": js_num(v[2]),
        })).collect::<Vec<_>>(),
        "bySession": by_session,
        "byModel": models.iter().map(|(model, v)| json!({
            "model": model,
            "usd": js_num(v[0]),
            "inputTokens": js_num(v[1]),
            "outputTokens": js_num(v[2]),
            "cacheReadTokens": js_num(v[3]),
            "cacheWriteTokens": js_num(v[4]),
        })).collect::<Vec<_>>(),
        "pricingOverrideActive": active,
        "accountsConfigured": accounts_configured,
        "note": if active { NOTE_OVERRIDE } else { NOTE_LIST },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn day_keys_print_the_year_as_get_full_year() {
        let utc = TimeZone::UTC;
        assert_eq!(day_key_in(0.0, &utc), "1970-01-01");
        assert_eq!(day_key_in(-62198755200000.0, &utc), "-1-01-01");
        assert_eq!(day_key_in(8.64e15, &utc), "275760-09-13");
        assert_eq!(day_key_in(f64::NAN, &utc), "NaN-NaN-NaN");
    }

    /// GF107: around both clock changes every day counts exactly once.
    #[test]
    fn the_windows_have_every_day_when_the_clocks_change() {
        // 2026-03-09 00:30 EDT (after the 23-hour day) and 2026-11-01 23:30
        // EST (the end of the 25-hour day).
        for (now_ms, today) in [
            (1_773_030_600_000_i64, "2026-03-09"),
            (1_793_593_800_000, "2026-11-01"),
        ] {
            let clock = Clock {
                now_ms: now_ms as f64,
                tz: TimeZone::get("America/New_York").unwrap(),
            };
            let day = local_day(clock.now_ms, &clock.tz).unwrap();
            assert_eq!(key_of_day(day), today);
            let days: Vec<String> = (0..40).map(|i| key_of_day(day - i)).collect();
            let sums = windows(days.iter().map(|d| (d.as_str(), 1.0)), &clock);
            assert_eq!(sums, (1.0, 7.0, 30.0), "{today}");
        }
    }

    /// One assistant turn at `ts`, as Claude Code writes it.
    fn turn(id: &str, ts: &str) -> String {
        format!(
            r#"{{"type":"assistant","timestamp":"{ts}","requestId":"r","message":{{"id":"{id}","model":"m","usage":{{"input_tokens":1}}}}}}"#
        )
    }

    /// `2001-02-03T04:05:06Z`.
    const TS: f64 = 981_173_106_000.0;

    /// The summaries of `dir` under `limits`, by file name: `firstSeenMs`
    /// and the rows' models.
    fn summaries(dir: &Path, limits: Limits) -> Vec<(String, f64, Vec<String>)> {
        let d = dir.to_string_lossy();
        let mut out: Vec<_> = summarize_dir_with(&d, &TimeZone::UTC, limits)
            .unwrap()
            .unwrap()
            .into_iter()
            .map(|s| {
                let name = s.path.strip_prefix(&format!("{d}/")).unwrap().to_owned();
                (
                    name,
                    s.first_seen_ms,
                    s.rows.into_iter().map(|r| r.m).collect(),
                )
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// node's `readFile` limits make a transcript an empty summary, as a
    /// missing one is (the `catch`: `firstSeenMs` 0, `lastSeenMs` 0, no
    /// rows); its `mtimeMs` and `size` are kept for the cache.
    #[test]
    fn a_transcript_node_cannot_read_is_an_empty_summary() {
        let dir = tempfile::tempdir().unwrap();
        // The turn's line, then a filler of `fill` up to `units` UTF-16
        // units.
        let put = |name: &str, fill: &[u8], units: usize| {
            let mut bytes = format!("{}\n", turn("a", "2001-02-03T04:05:06Z")).into_bytes();
            let per = String::from_utf8_lossy(fill).encode_utf16().count();
            while String::from_utf8_lossy(&bytes).encode_utf16().count() + per <= units {
                bytes.extend_from_slice(fill);
            }
            while String::from_utf8_lossy(&bytes).encode_utf16().count() < units {
                bytes.push(b' ');
            }
            assert_eq!(
                String::from_utf8_lossy(&bytes).encode_utf16().count(),
                units
            );
            let p = dir.path().join(name).to_string_lossy().into_owned();
            std::fs::write(&p, &bytes).unwrap();
            (p, bytes.len() as u64)
        };
        let read = |p: &str, limits| {
            let (s, v) = summarize_file(p, 5.0, 7.0, &TimeZone::UTC, limits).unwrap();
            assert_eq!(s.path, p);
            assert_eq!(v["rows"].as_array().map(Vec::len), Some(s.rows.len()));
            (s.first_seen_ms, s.last_seen_ms, s.rows.len())
        };
        let units = |max_units| Limits {
            io_max: 1 << 20,
            max_units,
        };
        let bytes = |io_max| Limits {
            io_max,
            max_units: 1 << 20,
        };
        let fills: [&[u8]; 5] = [
            b" ",
            "😀".as_bytes(),
            "€".as_bytes(),
            b"\xed\xa0\x80",
            b"\xff",
        ];
        for (n, fill) in fills.into_iter().enumerate() {
            let (at, at_bytes) = put(&format!("at-{n}.jsonl"), fill, 200);
            let (over, _) = put(&format!("over-{n}.jsonl"), fill, 201);
            assert_eq!(read(&at, units(200)), (TS, TS, 1), "fill {n}");
            assert_eq!(read(&over, units(200)), (0.0, 0.0, 0), "fill {n}");
            assert_eq!(read(&over, Limits::NODE), (TS, TS, 1), "fill {n}");
            assert_eq!(read(&at, bytes(at_bytes)), (TS, TS, 1), "fill {n}");
            assert_eq!(read(&at, bytes(at_bytes - 1)), (0.0, 0.0, 0), "fill {n}");
        }
        // Each invalid byte is one unit, so the `ff` fill is 200 bytes too.
        assert_eq!(put("ff.jsonl", b"\xff", 200).1, 200);
        let missing = dir.path().join("missing.jsonl");
        assert_eq!(
            read(&missing.to_string_lossy(), Limits::NODE),
            (0.0, 0.0, 0)
        );
        let folder = dir.path().join("folder.jsonl");
        std::fs::create_dir(&folder).unwrap();
        assert_eq!(read(&folder.to_string_lossy(), Limits::NODE), (0.0, 0.0, 0));
        // An endless file is read until the text is too long, not forever.
        let zero = dir.path().join("zero.jsonl");
        std::os::unix::fs::symlink("/dev/zero", &zero).unwrap();
        assert_eq!(read(&zero.to_string_lossy(), units(200)), (0.0, 0.0, 0));
        // The cache entry, as `JSON.stringify` writes it.
        let (over, _) = put("over.jsonl", b" ", 201);
        let (s, v) = summarize_file(&over, 5.0, 7.0, &TimeZone::UTC, units(200)).unwrap();
        assert_eq!(
            s,
            FileSummary {
                path: over.clone(),
                first_seen_ms: 0.0,
                last_seen_ms: 0.0,
                rows: Vec::new(),
            }
        );
        assert_eq!(
            v.to_string(),
            format!(
                r#"{{"path":{},"mtimeMs":5,"size":7,"firstSeenMs":0,"lastSeenMs":0,"rows":[]}}"#,
                Value::from(over)
            )
        );
    }

    /// The empty summary is cached by `mtimeMs` and `size` like any other,
    /// so the file isn't read again, even where node could, until it
    /// changes.
    #[test]
    fn an_unreadable_transcript_is_cached_until_it_changes() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.jsonl");
        let b = dir.path().join("b.jsonl");
        std::fs::write(&a, format!("{}\n", turn("a", "2001-02-03T04:05:06Z"))).unwrap();
        let b_line = turn("b", "2001-02-04T04:05:06Z");
        std::fs::write(&b, format!("{b_line}\n{}", " ".repeat(100))).unwrap();
        let tb = TS + 86_400_000.0;
        // `b` is one unit over, `a` well under.
        let limits = Limits {
            io_max: 1 << 20,
            max_units: b_line.len() + 100,
        };
        let empty = || {
            vec![
                ("a.jsonl".to_owned(), TS, vec!["m".to_owned()]),
                ("b.jsonl".to_owned(), 0.0, vec![]),
            ]
        };
        assert_eq!(summaries(dir.path(), limits), empty());
        let cache: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.path().join(CACHE_FILE)).unwrap())
                .unwrap();
        let meta = std::fs::metadata(&b).unwrap();
        let b_path = b.to_string_lossy().into_owned();
        assert_eq!(
            cache["files"][&b_path],
            json!({
                "path": b_path,
                "mtimeMs": js_num(meta.modified().map_or(0.0, node_fs::mtime_ms)),
                "size": meta.len(),
                "firstSeenMs": 0,
                "lastSeenMs": 0,
                "rows": [],
            })
        );
        assert_eq!(summaries(dir.path(), Limits::NODE), empty());
        // A changed size is read again.
        std::fs::write(
            &b,
            format!("{b_line}\n{}\n", turn("b2", "2001-02-04T04:05:06Z")),
        )
        .unwrap();
        assert_eq!(
            summaries(dir.path(), Limits::NODE),
            vec![
                ("a.jsonl".to_owned(), TS, vec!["m".to_owned()]),
                (
                    "b.jsonl".to_owned(),
                    tb,
                    vec!["m".to_owned(), "m".to_owned()]
                ),
            ]
        );
    }

    /// `readCache`'s `readFile` is inside its `try`: a cache file node
    /// can't read into a string is a fresh cache, so every transcript is
    /// parsed again and the cache rewritten.
    #[test]
    fn a_cache_file_node_cannot_read_is_a_fresh_cache() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.jsonl");
        std::fs::write(&a, format!("{}\n", turn("a", "2001-02-03T04:05:06Z"))).unwrap();
        let cache_path = dir.path().join(CACHE_FILE);
        assert_eq!(summaries(dir.path(), Limits::NODE)[0].2, ["m"]);
        // The cached row renamed, so a hit shows; the pad makes the cache
        // longer than the transcript, in units and more so in bytes.
        let mut cache: Value =
            serde_json::from_str(&std::fs::read_to_string(&cache_path).unwrap()).unwrap();
        let entry = cache["files"]
            .as_object_mut()
            .unwrap()
            .values_mut()
            .next()
            .unwrap();
        entry["rows"][0]["m"] = json!("cached");
        cache["pad"] = json!("€".repeat(200));
        let text = cache.to_string();
        let (bytes, units) = (text.len() as u64, text.encode_utf16().count());
        let model = |limits| {
            std::fs::write(&cache_path, &text).unwrap();
            let mut got = summaries(dir.path(), limits);
            assert_eq!(got.len(), 1);
            got.remove(0).2
        };
        let by_units = |max_units| Limits {
            io_max: 1 << 20,
            max_units,
        };
        let by_bytes = |io_max| Limits {
            io_max,
            max_units: 1 << 20,
        };
        assert_eq!(model(by_units(units)), ["cached"]);
        // A hit isn't written back.
        assert_eq!(std::fs::read_to_string(&cache_path).unwrap(), text);
        assert_eq!(model(by_units(units - 1)), ["m"]);
        let rewritten: Value =
            serde_json::from_str(&std::fs::read_to_string(&cache_path).unwrap()).unwrap();
        assert_eq!(rewritten.get("pad"), None);
        assert_eq!(rewritten["files"].as_object().map(Map::len), Some(1));
        assert_eq!(model(by_bytes(bytes)), ["cached"]);
        assert_eq!(model(by_bytes(bytes - 1)), ["m"]);
        assert_eq!(model(Limits::NODE), ["cached"]);
    }

    /// The other `files` shapes read under the limits too: an array keeps
    /// the summaries as its own properties, a string throws at the
    /// assignment, after `summarizeFile` ran; a line it can read throws
    /// first (a number `model`, at `startsWith`).
    #[test]
    fn odd_cache_shapes_read_under_the_limits() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().to_string_lossy().into_owned();
        let a = dir.path().join("a.jsonl");
        let a_path = a.to_string_lossy().into_owned();
        let files = |files: Value| {
            let cache = json!({"version": 3, "files": files});
            std::fs::write(dir.path().join(CACHE_FILE), cache.to_string()).unwrap();
        };
        // `text` and a newline: one unit over.
        let put = |text: &str| {
            std::fs::write(&a, format!("{text}\n")).unwrap();
            Limits {
                io_max: 1 << 20,
                max_units: text.len(),
            }
        };
        let line = turn("a", "2001-02-03T04:05:06Z");
        let over = put(&line);
        files(json!([]));
        assert_eq!(
            summaries(dir.path(), over),
            [("a.jsonl".to_owned(), 0.0, vec![])]
        );
        files(json!([]));
        assert_eq!(
            summaries(dir.path(), Limits::NODE),
            [("a.jsonl".to_owned(), TS, vec!["m".to_owned()])]
        );
        let over = put(&line.replace(r#""model":"m""#, r#""model":1"#));
        files(json!([]));
        assert_eq!(
            summaries(dir.path(), over),
            [("a.jsonl".to_owned(), 0.0, vec![])]
        );
        let summarize = |limits| summarize_dir_with(&d, &TimeZone::UTC, limits);
        files(json!("x"));
        assert_eq!(
            summarize(over),
            Err(format!("Cannot create property '{a_path}' on string 'x'"))
        );
        files(json!("x"));
        assert_eq!(
            summarize(Limits::NODE),
            Err("model.startsWith is not a function".into())
        );
        files(json!({}));
        assert_eq!(
            summarize(Limits::NODE),
            Err("model.startsWith is not a function".into())
        );
        assert_eq!(
            summaries(dir.path(), over),
            [("a.jsonl".to_owned(), 0.0, vec![])]
        );
    }

    #[test]
    fn session_ids_come_from_the_first_segment() {
        assert_eq!(session_id_for_transcript("/p", "/p/abc.jsonl"), "abc");
        assert_eq!(
            session_id_for_transcript("/p", "/p/abc/subagents/agent-1.jsonl"),
            "abc"
        );
        assert_eq!(
            session_id_for_transcript("/p", "/p/a.jsonl.jsonl"),
            "a.jsonl"
        );
    }

    // ───── the memo ─────

    /// One turn with `usage` (the fields inside its braces) and `rest`
    /// (more fields, each with a leading comma).
    fn turn_with(id: &str, model: &str, usage: &str, rest: &str) -> String {
        format!(
            r#"{{"type":"assistant","timestamp":"2001-02-03T04:05:06Z","requestId":"r"{rest},"message":{{"id":"{id}","model":"{model}","usage":{{{usage}}}}}}}"#
        )
    }

    fn append(p: &Path, line: &str) {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().append(true).open(p).unwrap();
        writeln!(f, "{line}").unwrap();
    }

    /// `summarizeProjectDir(dir)` through the memo.
    fn through_memo(dir: &Path) -> Vec<Arc<FileSummary>> {
        summarize_dir(&dir.to_string_lossy(), &TimeZone::UTC, Limits::NODE, true)
            .unwrap()
            .unwrap()
    }

    /// Whether `b` is `a` itself: the same allocations, an answer from
    /// memory.
    fn same(a: &[Arc<FileSummary>], b: &[Arc<FileSummary>]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(x, y)| Arc::ptr_eq(x, y))
    }

    /// The summaries in order as text, -0 told from 0 and NaN equal to
    /// itself, the dir as `$D`.
    fn text<S: std::borrow::Borrow<FileSummary>>(dir: &Path, out: &[S]) -> String {
        let d = dir.to_string_lossy();
        out.iter()
            .map(|s| format!("{:?}\n", s.borrow()).replace(&*d, "$D"))
            .collect()
    }

    /// Each summary's file name and its rows' models.
    fn models(dir: &Path, out: &[Arc<FileSummary>]) -> Vec<(String, Vec<String>)> {
        let d = format!("{}/", dir.to_string_lossy());
        out.iter()
            .map(|s| {
                let name = s.path.strip_prefix(&d).unwrap().to_owned();
                (name, s.rows.iter().map(|r| r.m.clone()).collect())
            })
            .collect()
    }

    fn cache_text(dir: &Path) -> String {
        std::fs::read_to_string(dir.join(CACHE_FILE)).unwrap()
    }

    /// The memo's answer, which must be the TS's on the same files: the
    /// path without the memo, reading the cache file the call left (which
    /// it then has no reason to rewrite).
    fn check(dir: &Path) -> Vec<Arc<FileSummary>> {
        let got = through_memo(dir);
        let left = cache_text(dir);
        let want = summarize_dir_with(&dir.to_string_lossy(), &TimeZone::UTC, Limits::NODE)
            .unwrap()
            .unwrap();
        assert_eq!(text(dir, &got), text(dir, &want));
        assert_eq!(cache_text(dir), left, "the file was up to date");
        got
    }

    fn mtime(p: &Path) -> std::time::SystemTime {
        std::fs::metadata(p).unwrap().modified().unwrap()
    }

    fn set_mtime(p: &Path, t: std::time::SystemTime) {
        std::fs::File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_modified(t)
            .unwrap();
    }

    fn pairs(list: &[(&str, &[&str])]) -> Vec<(String, Vec<String>)> {
        list.iter()
            .map(|(n, ms)| {
                (
                    (*n).to_owned(),
                    ms.iter().map(|m| (*m).to_owned()).collect(),
                )
            })
            .collect()
    }

    /// The memo answers while the cache file and every transcript are as
    /// it saw them, and any change sends the call down the TS's path: the
    /// answer is always the TS's.
    #[test]
    fn the_memo_answers_only_while_nothing_changed() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let d = dir.to_string_lossy().into_owned();
        let (a, b, c) = (
            dir.join("a.jsonl"),
            dir.join("b.jsonl"),
            dir.join("c.jsonl"),
        );
        let cache = dir.join(CACHE_FILE);
        std::fs::write(&a, "").unwrap();
        append(&a, &turn_with("a1", "m1", "", ""));
        std::fs::write(&b, "").unwrap();
        append(&b, &turn_with("b1", "m1", "", ""));

        let first = check(dir);
        assert_eq!(
            models(dir, &first),
            pairs(&[("a.jsonl", &["m1"]), ("b.jsonl", &["m1"])])
        );
        // Nothing changed: from memory.
        let mut last = check(dir);
        assert!(same(&first, &last));

        let mut step = |what: &str, change: &dyn Fn(), want: &[(&str, &[&str])], fresh: bool| {
            change();
            let got = check(dir);
            assert_eq!(models(dir, &got), pairs(want), "{what}");
            assert_eq!(!same(&last, &got), fresh, "{what}: answered anew");
            let again = check(dir);
            assert!(same(&got, &again), "{what}: then from memory");
            last = again;
        };
        step(
            "a transcript appended",
            &|| append(&a, &turn_with("a2", "m2", "", "")),
            &[("a.jsonl", &["m1", "m2"]), ("b.jsonl", &["m1"])],
            true,
        );
        step(
            "a new transcript",
            &|| std::fs::write(&c, format!("{}\n", turn_with("c1", "m3", "", ""))).unwrap(),
            &[
                ("a.jsonl", &["m1", "m2"]),
                ("b.jsonl", &["m1"]),
                ("c.jsonl", &["m3"]),
            ],
            true,
        );
        step(
            "a new subagent transcript",
            &|| {
                let sub = dir.join("c/subagents");
                std::fs::create_dir_all(&sub).unwrap();
                let line = turn_with("s1", "m4", "", "");
                std::fs::write(sub.join("agent-1.jsonl"), format!("{line}\n")).unwrap();
            },
            &[
                ("a.jsonl", &["m1", "m2"]),
                ("b.jsonl", &["m1"]),
                ("c.jsonl", &["m3"]),
                ("c/subagents/agent-1.jsonl", &["m4"]),
            ],
            true,
        );
        step(
            "a transcript deleted",
            &|| std::fs::remove_file(&b).unwrap(),
            &[
                ("a.jsonl", &["m1", "m2"]),
                ("c.jsonl", &["m3"]),
                ("c/subagents/agent-1.jsonl", &["m4"]),
            ],
            true,
        );
        let now = &[
            ("a.jsonl", &["m1", "m2"][..]),
            ("c.jsonl", &["m3"][..]),
            ("c/subagents/agent-1.jsonl", &["m4"][..]),
        ];
        step(
            "a transcript touched",
            &|| set_mtime(&a, mtime(&a) - std::time::Duration::from_secs(60)),
            now,
            true,
        );
        step(
            "a transcript appended with its mtime put back",
            &|| {
                let t = mtime(&a);
                append(&a, &turn_with("a3", "m3", "", ""));
                set_mtime(&a, t);
            },
            &[
                ("a.jsonl", &["m1", "m2", "m3"]),
                ("c.jsonl", &["m3"]),
                ("c/subagents/agent-1.jsonl", &["m4"]),
            ],
            true,
        );
        let now = &[
            ("a.jsonl", &["m1", "m2", "m3"][..]),
            ("c.jsonl", &["m3"][..]),
            ("c/subagents/agent-1.jsonl", &["m4"][..]),
        ];
        // The TS sees the same mtime and size, keeps its entry and so
        // doesn't see the edit; neither does the memo.
        step(
            "a transcript edited with its size and mtime put back",
            &|| {
                let t = mtime(&a);
                let edited = std::fs::read_to_string(&a).unwrap().replace("m1", "m8");
                std::fs::write(&a, edited).unwrap();
                set_mtime(&a, t);
            },
            now,
            false,
        );
        // The TS reads the edited file.
        step(
            "the cache file edited with its size and mtime put back",
            &|| {
                let t = mtime(&cache);
                std::fs::write(&cache, cache_text(dir).replace("\"m2\"", "\"x2\"")).unwrap();
                set_mtime(&cache, t);
            },
            &[
                ("a.jsonl", &["m1", "x2", "m3"]),
                ("c.jsonl", &["m3"]),
                ("c/subagents/agent-1.jsonl", &["m4"]),
            ],
            true,
        );
        step(
            "the cache file replaced by one of the same size and mtime",
            &|| {
                let next = dir.join("next.json");
                std::fs::write(&next, cache_text(dir).replace("\"x2\"", "\"y2\"")).unwrap();
                set_mtime(&next, mtime(&cache));
                std::fs::rename(&next, &cache).unwrap();
            },
            &[
                ("a.jsonl", &["m1", "y2", "m3"]),
                ("c.jsonl", &["m3"]),
                ("c/subagents/agent-1.jsonl", &["m4"]),
            ],
            true,
        );
        // Every transcript parsed again: now the edit shows.
        step(
            "the cache file removed",
            &|| std::fs::remove_file(&cache).unwrap(),
            &[
                ("a.jsonl", &["m8", "m2", "m3"]),
                ("c.jsonl", &["m3"]),
                ("c/subagents/agent-1.jsonl", &["m4"]),
            ],
            true,
        );

        // A dir that's gone is `None`, and forgotten.
        assert!(memos().contains_key(&d));
        std::fs::remove_dir_all(dir).unwrap();
        let gone = summarize_dir(&d, &TimeZone::UTC, Limits::NODE, true).unwrap();
        assert!(gone.is_none());
        assert!(!memos().contains_key(&d));
    }

    /// `JSON.stringify` writes NaN and the infinities as `null` and -0 as
    /// 0. The call that parses a transcript answers its numbers as parsed;
    /// the memo then holds them as the written file reads back, as the
    /// TS's next call reads them. So does an entry kept through a rewrite.
    #[test]
    fn the_memo_holds_what_the_written_file_reads_back() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (a, b) = (dir.join("a.jsonl"), dir.join("b.jsonl"));
        let odd = turn_with(
            "a1",
            "m",
            r#""input_tokens":"x","output_tokens":-0,"cache_read_input_tokens":1e400"#,
            r#","costUSD":1e400"#,
        );
        std::fs::write(&a, format!("{odd}\n")).unwrap();
        std::fs::write(
            &b,
            format!("{}\n", turn_with("b1", "m", "", r#","costUSD":2"#)),
        )
        .unwrap();
        let first = through_memo(dir);
        let row = &first[0].rows[0];
        assert!(row.i.is_nan());
        assert!(row.o == 0.0 && row.o.is_sign_negative());
        assert_eq!((row.cr, row.u), (f64::INFINITY, Some(f64::INFINITY)));
        let second = check(dir);
        assert!(same(&second, &through_memo(dir)));
        let row = &second[0].rows[0];
        assert_eq!((row.i, row.cr, row.u), (0.0, 0.0, None));
        assert!(row.o.is_sign_positive());
        // -0 alone, in a new transcript.
        let c = dir.join("c.jsonl");
        let zero = turn_with("c1", "m", r#""output_tokens":-0"#, "");
        std::fs::write(&c, format!("{zero}\n")).unwrap();
        assert!(through_memo(dir)[2].rows[0].o.is_sign_negative());
        let back = check(dir);
        assert!(same(&back, &through_memo(dir)));
        assert!(back[2].rows[0].o.is_sign_positive());
        std::fs::remove_file(&c).unwrap();
        check(dir);

        // Another writer's entry for `b` with an infinite cost, read as a
        // hit while `a` changed: the rewrite writes it as `null`.
        let edited = cache_text(dir).replace(r#""u":2"#, r#""u":1e400"#);
        assert_ne!(edited, cache_text(dir));
        std::fs::write(dir.join(CACHE_FILE), edited).unwrap();
        append(&a, &turn_with("a2", "m", "", ""));
        let third = through_memo(dir);
        assert_eq!(third[1].rows[0].u, Some(f64::INFINITY));
        let fourth = check(dir);
        assert!(same(&fourth, &through_memo(dir)));
        assert_eq!(fourth[1].rows[0].u, None);

        // An infinite `firstSeenMs` is written as `null`, which isn't a
        // summary: the TS parses that transcript again on its next call, so
        // nothing is remembered.
        let d = dir.to_string_lossy().into_owned();
        let seen = r#""firstSeenMs":981173106000"#;
        let edited = cache_text(dir).replacen(seen, r#""firstSeenMs":1e400"#, 1);
        std::fs::write(dir.join(CACHE_FILE), edited).unwrap();
        append(&b, &turn_with("b2", "m", "", ""));
        let fifth = through_memo(dir);
        assert_eq!(fifth[0].first_seen_ms, f64::INFINITY);
        assert!(!memos().contains_key(&d));
        // That call parses `a` again (answering its odd numbers as parsed)
        // and rewrites the file; the next one is from memory.
        let sixth = through_memo(dir);
        assert_eq!(sixth[0].first_seen_ms, TS);
        assert!(sixth[0].rows[0].i.is_nan());
        let seventh = check(dir);
        assert!(same(&seventh, &through_memo(dir)));
        assert_eq!(seventh[0].rows[0].i, 0.0);
    }

    /// A cache file that can't be written stays stale, so the TS parses the
    /// changed transcript on every call and answers it as parsed: nothing
    /// is remembered.
    #[test]
    fn a_cache_file_that_cannot_be_written_is_not_remembered() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let d = dir.to_string_lossy().into_owned();
        let a = dir.join("a.jsonl");
        std::fs::write(&a, format!("{}\n", turn_with("a1", "m", "", ""))).unwrap();
        through_memo(dir);
        assert!(memos().contains_key(&d));
        let cache = dir.join(CACHE_FILE);
        std::fs::set_permissions(&cache, std::fs::Permissions::from_mode(0o444)).unwrap();
        append(&a, &turn_with("a2", "m", r#""input_tokens":"x""#, ""));
        for _ in 0..3 {
            let got = through_memo(dir);
            assert!(got[0].rows[1].i.is_nan());
            assert!(!memos().contains_key(&d));
        }
        std::fs::set_permissions(&cache, std::fs::Permissions::from_mode(0o644)).unwrap();
    }

    /// Lines that may hold a turn are parsed, the rest skipped unparsed:
    /// `"assistant"` and `"usage"` spelled with `\u` escapes still count.
    #[test]
    fn escaped_turns_are_still_turns() {
        let utc = TimeZone::UTC;
        let models = |line: &str| parse_line(line, &utc).unwrap().map(|(r, _)| r.m);
        let plain = turn_with("a", "m", "", "");
        assert_eq!(models(&plain).as_deref(), Some("m"));
        let typed = plain.replace(r#""assistant""#, r#""\u0061ssistant""#);
        assert_eq!(models(&typed).as_deref(), Some("m"));
        let keyed = plain.replace(r#""usage""#, r#""\u0075sage""#);
        assert_eq!(models(&keyed).as_deref(), Some("m"));
        assert_eq!(models(&plain.replace("assistant", "user")), None);
        assert_eq!(models(&plain.replace("usage", "usages")), None);
        // Skipped, so not parsed: no throw.
        let bad = turn_with("a", "m", "", "").replace(r#""model":"m""#, r#""model":1"#);
        assert!(parse_line(&bad, &utc).is_err());
        assert_eq!(models(&bad.replace("assistant", "user")), None);
    }

    /// A large transcript is parsed in parts on several threads, with the
    /// same rows in the same order as one loop over its lines, and the
    /// first line that throws answers.
    #[test]
    fn a_large_transcript_parses_in_parts_as_one() {
        let utc = TimeZone::UTC;
        let mut lines = Vec::new();
        let mut len = 0;
        let mut n = 0;
        while len < 3 << 20 {
            let t = turn_with(
                &format!("t{n}"),
                &format!("m{}", n % 7),
                r#""input_tokens":1"#,
                "",
            );
            let filler = "x".repeat(n * 37 % 5000);
            len += t.len() + filler.len() + 2;
            lines.push(t);
            lines.push(filler);
            n += 1;
        }
        let one_loop = |text: &str| -> Result<Vec<(Row, f64)>, Thrown> {
            let mut out = Vec::new();
            for line in text.split('\n') {
                if let Some(r) = parse_line(line, &utc)? {
                    out.push(r);
                }
            }
            Ok(out)
        };
        let text = lines.join("\n");
        assert!(text.len() / CHUNK_MIN >= 8);
        let got = parse_lines(&text, &utc).unwrap();
        assert_eq!(got.len(), n);
        assert_eq!(got, one_loop(&text).unwrap());
        // With a trailing newline too.
        let text = format!("{text}\n");
        assert_eq!(parse_lines(&text, &utc).unwrap(), got);

        let model = turn_with("bad", "m", "", "").replace(r#""model":"m""#, r#""model":1"#);
        let object = turn_with("bad", "m", r#""input_tokens":{"toString":1}"#, "");
        let with = |early: &str, late: &str| {
            let mut l = lines.clone();
            let at = l.len();
            l[at * 2 / 5] = early.to_owned();
            l[at * 4 / 5] = late.to_owned();
            l.join("\n")
        };
        for (early, late) in [(&model, &object), (&object, &model)] {
            let text = with(early, late);
            let want = one_loop(&text).unwrap_err();
            assert_eq!(parse_lines(&text, &utc).unwrap_err(), want);
        }
        assert_ne!(
            one_loop(&with(&model, &object)).unwrap_err(),
            one_loop(&with(&object, &model)).unwrap_err()
        );
    }
}
