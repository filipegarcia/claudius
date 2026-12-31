//! `forkSession`'s data-flow records and `derived-from` (SDK 0.3.327, R14l2).
//!
//! Minified names are in brackets for the next SDK bump.
//!
//! ## Reading the source transcript (`Nj`, line by line, in file order)
//!
//! * A transcript entry (`user` / `assistant` / `attachment` / `system` /
//!   `progress` with a string `uuid`):
//!   - a `system` / `compact_boundary` one whose `isSidechain` isn't `true`
//!     marks its `sessionId` uncovered (`dataFlowBoundaryUncovered`);
//!   - one whose `dataFlowOn` isn't `true` and that isn't a (truthy)
//!     sidechain marks every data-flow state read *so far* incomplete.
//! * A `data-flow-records` / `data-flow-incomplete` line with a string
//!   `sessionId` and no `agentId` key goes to that session's state (made on
//!   first sight, in order; `cv`), merged as below (`lv`). A
//!   `data-flow-records` line with `snapshot: true` or a `delta` object then
//!   marks its session covered again, whatever the merge made of it.
//! * A `derived-from` line of the forked session (`kj`): with `v` other than
//!   1 or a non-array `sessions`, nothing is read and it is *lost*; else each
//!   session is read (`HUe`: `type` `claude_code_session` with an id, or
//!   `unknown` with `id: null`; a known `via`; `started` kept when it is an
//!   id) and any that doesn't read makes it lost. A lost line adds its
//!   sessions to those read so far (deduplicated) and marks the forked
//!   session's state incomplete (making it); any other replaces them.
//!
//! An "id" (`Dn`) is a string of 1 to 256 UTF-16 units without C0 controls
//! or DEL. A `response_id` (`xj`) is `msg_`, optionally `staging_` /
//! `local_`, then 1 to 64 ASCII letters or digits.
//!
//! ## A record (`FUe`)
//!
//! A non-object is invalid. With a `response_id` key it is a response
//! record, valid only for a response id: `{response_id, listed, mark_sent_by?}`
//! (`listed` keeps its response ids, `[]` for a non-array). Otherwise a tool
//! record, built key by key: `tool_name` (any string), `tool_use_id`,
//! `event_id` (ids); invalid without either id; `tool_name: ""` when there
//! is a `tool_use_id` but no name (so it lands *after* the ids);
//! `inner_call_index` (when present: a safe integer in `[0, 2^31)`, else
//! invalid); `no_message` / `implicit` / `carried` when `true`; `server`
//! (when present: `anthropic` / `claude_ai_connector` / `client_configured`
//! read strictly, anything else `{type: "unknown"}`; a connector id
//! `…_01<22 base58 chars>` becomes the UUID it encodes); `mcp_tool_name`
//! (an id); `source` (when present: `{type: id, id: id | null}`, else
//! invalid); `touched` (when present: `{kind, id: id | null, action, to?}`,
//! else invalid). A record's key (`fr`) is its call (`tool_use_id`, and
//! with an `inner_call_index` that and the name) or event (`event_id`, name,
//! index), then its source and what it touched.
//!
//! ## Merging a line into a state (`lv`)
//!
//! 1. `data-flow-incomplete`: incomplete. `v !== 1` or a non-array
//!    `records`: incomplete, nothing merged.
//! 2. The records are read; any invalid one makes the state incomplete.
//! 3. The state's trailing response records (after its last tool record)
//!    come off into a map by `response_id`; a snapshot or a delta drops them.
//! 4. Each response record of the line drops the ids it `listed` from that
//!    map, then sets itself (a new id goes last, a known one keeps its
//!    place). When some were listed, every state (all sessions, when read
//!    from a file) whose last record that is a tool record or a listed
//!    response is a listed response loses all listed responses.
//! 5. A snapshot replaces the records: its tool records, the first of each
//!    key, then the map. Otherwise each tool record of the line merges by
//!    key: a new key is appended; a refused call is replaced by one that
//!    isn't, and a `carried` record by a non-carried one (`KH`); a
//!    `no_message` one marks the kept one `no_message`, and a `web` one gives
//!    it its `web`. Then the map is appended.
//! 6. A delta (0.3.358) says what it follows: unless its `total` records are
//!    there, over all sessions, and the one `after` names is among them, the
//!    state is incomplete.
//!
//! ## What the fork carries (`Mj`, `Pj`)
//!
//! Only when the forked session has a state: all states' records, in the
//! order the sessions were first seen, merged as one non-snapshot line into
//! an empty state (so records are read again, key order included, and every
//! response record ends up last); incomplete when any state is, or any
//! session with a state is uncovered.
//!
//! ## What the fork writes (in `$j`, after `tools-used`)
//!
//! * with records: `{type: "data-flow-incomplete", v: 1, sessionId}` when
//!   incomplete, then `{type: "data-flow-records", v: 1, sessionId, records,
//!   snapshot: true}`;
//! * with records or a `derived-from` read: `{type: "derived-from", v: 1,
//!   sessionId, sessions}`: the sessions read (deduplicated), then, for each
//!   transcript entry of the source (sidechains and progress included, the
//!   whole file whatever `upToMessageId`) whose `forkedFrom.sessionId` is an
//!   id not yet named, `{type: "claude_code_session", id, via: "fork"}`, then
//!   the forked session itself the same way, deduplicated by `(type, id,
//!   via, started)` (`Wp`, `Aa`).

use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use serde_json::{Value, json};

use crate::js_string;
use crate::transcript::Obj;

/// `iv`: the version of the lines read and written.
const VERSION: f64 = 1.0;
/// `PUe`: an id's longest length, in UTF-16 units.
const MAX_ID_UNITS: usize = 256;
/// `MUe`: the bound on `inner_call_index`.
const INNER_CALL_INDEX_BOUND: f64 = 2_147_483_648.0;
/// `pL`: the derived-from session types.
const ORIGIN_TYPES: [&str; 2] = ["claude_code_session", "unknown"];
/// `dL`: how a session derived from another.
const VIAS: [&str; 12] = [
    "clear",
    "fork",
    "branch",
    "background",
    "cloud",
    "teleport",
    "teammate",
    "launch",
    "subprocess",
    "resume",
    "import",
    "compact",
];
/// `DUe`'s alphabet.
const BASE58: &str = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

/// `Dn(v)`: a string of 1 to 256 UTF-16 units without C0 controls or DEL.
fn id(v: Option<&Value>) -> Option<&str> {
    let s = v?.as_str()?;
    let n = js_string::len16(s);
    (n > 0 && n <= MAX_ID_UNITS && !s.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}')).then_some(s)
}

/// `Dn(v) || v === null`: an id, or `null`.
fn id_or_null(v: Option<&Value>) -> Option<Value> {
    match v {
        Some(Value::Null) => Some(Value::Null),
        v => id(v).map(|s| json!(s)),
    }
}

/// `xj(v)`: `/^msg_(?:staging_|local_)?[A-Za-z0-9]{1,64}$/`.
fn is_response_id(v: &Value) -> bool {
    let Some(rest) = v.as_str().and_then(|s| s.strip_prefix("msg_")) else {
        return false;
    };
    let alnum =
        |s: &str| (1..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric());
    alnum(rest)
        || ["staging_", "local_"]
            .iter()
            .any(|p| rest.strip_prefix(p).is_some_and(alnum))
}

/// `sv(id)`: the UUID a `…_01<22 base58 chars>` id encodes, if it fits in
/// 128 bits.
fn tagged_uuid(s: &str) -> Option<String> {
    let tail = &s[s.rfind('_')? + 1..];
    let digits = tail.strip_prefix("01")?;
    if digits.chars().count() != 22 {
        return None;
    }
    let mut n: u128 = 0;
    for c in digits.chars() {
        let d = BASE58.find(c)?;
        n = n.checked_mul(58)?.checked_add(d as u128)?;
    }
    let h = format!("{n:032x}");
    Some(format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    ))
}

/// `i_(server)`: a server read strictly, or `None`.
fn known_server(v: &Value) -> Option<Value> {
    let e = v.as_object()?;
    let mut out = Obj::new();
    match e.get("type").and_then(Value::as_str)? {
        "anthropic" => {
            let i = id(e.get("id"))?;
            out.insert("type".into(), json!("anthropic"));
            out.insert("id".into(), json!(i));
        }
        "claude_ai_connector" => {
            let i = id(e.get("id"))?;
            let dir = id_or_null(e.get("directory_id"))?;
            out.insert("type".into(), json!("claude_ai_connector"));
            out.insert("id".into(), json!(tagged_uuid(i).as_deref().unwrap_or(i)));
            out.insert("directory_id".into(), dir);
        }
        "client_configured" => {
            let transport = e
                .get("transport")
                .and_then(Value::as_str)
                .filter(|t| matches!(*t, "stdio" | "http" | "in_process"))?;
            let hash = match e.get("plugin_id_hash") {
                None => None,
                h => Some(id(h)?),
            };
            out.insert("type".into(), json!("client_configured"));
            out.insert("transport".into(), json!(transport));
            if let Some(h) = hash {
                out.insert("plugin_id_hash".into(), json!(h));
            }
            if let Some(dir) = e
                .get("directory_id")
                .and_then(Value::as_str)
                .filter(|s| is_nonzero_uuid(s))
            {
                out.insert("directory_id".into(), json!(dir));
            }
            if let Some(pid) = e
                .get("plugin_id")
                .and_then(Value::as_str)
                .filter(|s| is_plugin_id(s))
            {
                out.insert("plugin_id".into(), json!(pid));
            } else if hash.is_some() || e.contains_key("plugin_id") {
                out.insert("plugin_id".into(), json!("unknown"));
            }
        }
        _ => return None,
    }
    Some(Value::Object(out))
}

/// `uY` (0.3.352): lowercase hex UUID with at least one non-zero digit.
fn is_nonzero_uuid(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 36 {
        return false;
    }
    let mut nonzero = false;
    for (i, &c) in b.iter().enumerate() {
        if matches!(i, 8 | 13 | 18 | 23) {
            if c != b'-' {
                return false;
            }
        } else if matches!(c, b'0'..=b'9' | b'a'..=b'f') {
            if c != b'0' {
                nonzero = true;
            }
        } else {
            return false;
        }
    }
    nonzero
}

/// `Xv` (0.3.352): known `plugin_id` sentinel or `name@marketplace`.
fn is_plugin_id(s: &str) -> bool {
    if matches!(s, "third_party" | "local" | "unknown") {
        return true;
    }
    let Some((left, right)) = s.split_once('@') else {
        return false;
    };
    let ok = |part: &str, max: usize| {
        !part.is_empty()
            && part.len() <= max
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    };
    ok(left, 128) && ok(right, 64)
}

/// `refused.call` (`UH`): the name of a call that was refused.
const REFUSED: &str = "refused.call";

/// `$H(v)` (0.3.358): a record's `web`, 1 to 8 entries of a kind: `[0]` to
/// `[4]`, or `[0 | 1, 0, 1 | 2]`.
fn is_web(v: &Value) -> bool {
    let entry = |v: &Value| {
        let numbers: Option<Vec<f64>> = v
            .as_array()
            .map(|a| a.iter().map(|n| n.as_f64().unwrap_or(-1.0)).collect());
        match numbers.as_deref() {
            Some([a]) => [0.0, 1.0, 2.0, 3.0, 4.0].contains(a),
            Some([a, b, c]) => [0.0, 1.0].contains(a) && *b == 0.0 && [1.0, 2.0].contains(c),
            _ => false,
        }
    };
    v.as_array()
        .is_some_and(|a| (1..=8).contains(&a.len()) && a.iter().all(entry))
}

/// `GI`: `/^memver_[A-Za-z0-9_-]{1,120}$/`.
fn is_memory_version(v: &Value) -> bool {
    v.as_str()
        .and_then(|s| s.strip_prefix("memver_"))
        .is_some_and(|s| {
            (1..=120).contains(&s.len())
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        })
}

/// A record's `touched`, or `None` when it's invalid, and the record with it.
fn read_touched(v: &Value) -> Option<Obj> {
    let r = v.as_object()?;
    let word = |k: &str, known: &[&str]| {
        let word = r.get(k).and_then(Value::as_str);
        word.filter(|w| known.contains(w)).map(|w| json!(w))
    };
    let mut touched = Obj::new();
    touched.insert(
        "kind".into(),
        word("kind", &["artifact", "memory", "session"])?,
    );
    touched.insert("id".into(), id_or_null(r.get("id"))?);
    touched.insert("action".into(), word("action", &["read", "write", "copy"])?);
    if let Some(to) = r.get("to") {
        touched.insert("to".into(), json!(id(Some(to))?));
    }
    // A memory's versions and what it is (0.3.358).
    let memory = touched["kind"] == "memory" && !touched["id"].is_null();
    let write = memory && touched["action"] == "write";
    let version = r.get("version");
    let previous = r.get("previous_version");
    let created = r.get("created");
    if let Some(v) = version {
        if !(memory && touched["action"] != "copy" && is_memory_version(v)) {
            return None;
        }
        touched.insert("version".into(), v.clone());
    }
    if (previous.is_some() || created.is_some()) && (!write || version.is_none()) {
        return None;
    }
    match (previous, created) {
        (Some(_), Some(_)) => return None,
        (Some(v), None) if is_memory_version(v) && previous != version => {
            touched.insert("previous_version".into(), v.clone());
        }
        (None, Some(v @ Value::Bool(true))) => {
            touched.insert("created".into(), v.clone());
        }
        (None, None) => {}
        _ => return None,
    }
    if r.contains_key("resource_kind") {
        let known = [
            "memory_preferences",
            "memory_profile",
            "memory_index",
            "memory",
        ];
        let kind = word("resource_kind", &known).filter(|_| memory)?;
        touched.insert("resource_kind".into(), kind);
    }
    Some(touched)
}

/// `FUe(v)`: a record read, or `None` when it is invalid. A response record
/// keeps its `listed` here; [`merge`] takes it off.
fn read_record(v: &Value) -> Option<Obj> {
    let e = v.as_object()?;
    let mut t = Obj::new();
    if let Some(r) = e.get("response_id") {
        if !is_response_id(r) {
            return None;
        }
        let listed = match e.get("listed") {
            Some(Value::Array(a)) => a.iter().filter(|x| is_response_id(x)).cloned().collect(),
            _ => Vec::new(),
        };
        t.insert("response_id".into(), r.clone());
        t.insert("listed".into(), Value::Array(listed));
        if let Some(m) = id(e.get("mark_sent_by")) {
            t.insert("mark_sent_by".into(), json!(m));
        }
        return Some(t);
    }
    if let Some(n @ Value::String(_)) = e.get("tool_name") {
        t.insert("tool_name".into(), n.clone());
    }
    for k in ["tool_use_id", "event_id"] {
        if let Some(i) = id(e.get(k)) {
            t.insert(k.into(), json!(i));
        }
    }
    if !t.contains_key("tool_use_id") && !t.contains_key("event_id") {
        return None;
    }
    if t.contains_key("tool_use_id") && !t.contains_key("tool_name") {
        t.insert("tool_name".into(), json!(""));
    }
    if let Some(i) = e.get("inner_call_index") {
        let n = i
            .as_f64()
            .filter(|n| n.fract() == 0.0 && *n >= 0.0 && *n < INNER_CALL_INDEX_BOUND)?;
        t.insert("inner_call_index".into(), json!(n as u64));
    }
    for k in ["no_message", "implicit", "carried", "no_edge", "no_content"] {
        if e.get(k) == Some(&Value::Bool(true)) {
            t.insert(k.into(), Value::Bool(true));
        }
    }
    if let Some(s) = e.get("server") {
        let server = known_server(s).unwrap_or_else(|| json!({"type": "unknown"}));
        t.insert("server".into(), server);
    }
    if let Some(m) = id(e.get("mcp_tool_name")) {
        t.insert("mcp_tool_name".into(), json!(m));
    }
    if let Some(web) = e.get("web").filter(|w| is_web(w)) {
        t.insert("web".into(), web.clone());
    }
    if let Some(p) = e.get("plugin_id") {
        let known = p.as_str().filter(|p| is_plugin_id(p));
        t.insert("plugin_id".into(), json!(known.unwrap_or("unknown")));
    }
    if let Some(r) = e.get("source") {
        let r = r.as_object()?;
        let ty = id(r.get("type"))?;
        let sid = id_or_null(r.get("id"))?;
        t.insert("source".into(), json!({"type": ty, "id": sid}));
        if ty == "claude_code_session"
            && let Some(f @ ("transcript" | "other")) = e.get("file").and_then(Value::as_str)
        {
            t.insert("file".into(), json!(f));
        }
    }
    if let Some(r) = e.get("touched") {
        t.insert("touched".into(), Value::Object(read_touched(r)?));
    }
    Some(t)
}

/// `${v ?? ""}` for the values a read record holds.
fn text(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => claudius_agent::js::to_string(Some(other)),
    }
}

/// `fr(record)`: a tool record's merge key (`None` for a response record).
fn record_key(c: &Obj) -> Option<String> {
    let name = || text(c.get("tool_name"));
    let head = if let Some(call) = c.get("tool_use_id") {
        match c.get("inner_call_index") {
            None => format!("call\n{}\n", text(Some(call))),
            Some(i) => format!("call\n{}\n{}\n{}", text(Some(call)), text(Some(i)), name()),
        }
    } else {
        format!(
            "event\n{}\n{}\n{}",
            text(Some(c.get("event_id")?)),
            name(),
            text(c.get("inner_call_index"))
        )
    };
    let sub = |o: &str, k: &str| text(c.get(o).and_then(|v| v.get(k)));
    let mut key = vec![
        head,
        sub("source", "type"),
        sub("source", "id"),
        sub("touched", "kind"),
        sub("touched", "id"),
        sub("touched", "action"),
        sub("touched", "to"),
    ];
    let touched = |k: &str| c.get("touched").and_then(|t| t.get(k));
    key.extend(touched("version").map(|v| text(Some(v))));
    key.extend(touched("previous_version").map(|v| format!("previous {}", text(Some(v)))));
    key.extend(touched("created").map(|_| "created".to_owned()));
    key.extend(touched("resource_kind").map(|v| text(Some(v))));
    Some(key.join("\n"))
}

fn response_id(c: &Obj) -> Option<&str> {
    c.get("response_id").and_then(Value::as_str)
}

/// `qU` / `ku` / `Ah` (0.3.352) — `data-flow-incomplete` reason codes.
const CODE_UNCOVERED_TURN: u8 = 11;
const CODE_MALFORMED: u8 = 12;
const CODE_BOUNDARY_UNCOVERED: u8 = 13;

/// `ZU(codes)` (0.3.352) — sanitize a `data-flow-incomplete` line's `codes`.
fn parse_codes(v: Option<&Value>) -> Vec<u8> {
    let mut out = Vec::new();
    if let Some(Value::Array(arr)) = v {
        for item in arr {
            let code = item
                .as_f64()
                .filter(|n| n.is_finite() && n.fract() == 0.0 && *n >= 1.0 && *n <= 255.0)
                .map_or(1u8, |n| n as u8);
            if !out.contains(&code) {
                out.push(code);
            }
        }
    }
    if out.is_empty() {
        out.push(1);
    }
    out
}

/// A session's data-flow state (`{records, incomplete}`).
#[derive(Debug, Default, Clone)]
pub struct DataFlow {
    pub records: Vec<Obj>,
    pub incomplete: Vec<u8>,
}

impl DataFlow {
    fn mark_incomplete(&mut self, codes: &[u8]) {
        for &c in codes {
            if !self.incomplete.contains(&c) {
                self.incomplete.push(c);
            }
        }
    }
}

/// `lv(e, flows[at], sweep ? flows : [])`: merge a data-flow line into a
/// state (see the module doc).
fn merge(e: &Obj, flows: &mut [DataFlow], at: usize, sweep: bool) {
    match e.get("type").and_then(Value::as_str) {
        Some("data-flow-incomplete") => {
            let codes = parse_codes(e.get("codes"));
            flows[at].mark_incomplete(&codes);
            return;
        }
        Some("data-flow-records") => {}
        _ => return,
    }
    if e.get("v").and_then(Value::as_f64) != Some(VERSION) {
        flows[at].mark_incomplete(&[CODE_MALFORMED]);
        return;
    }
    let Some(Value::Array(raw)) = e.get("records") else {
        flows[at].mark_incomplete(&[CODE_MALFORMED]);
        return;
    };
    let read: Vec<Obj> = raw.iter().filter_map(read_record).collect();
    if read.len() < raw.len() {
        flows[at].mark_incomplete(&[CODE_MALFORMED]);
    }
    let snapshot = e.get("snapshot") == Some(&Value::Bool(true));
    let delta = e.get("delta").and_then(Value::as_object);
    let t = &mut flows[at];
    let cut = t
        .records
        .iter()
        .rposition(|c| response_id(c).is_none())
        .map_or(0, |i| i + 1);
    let tail = t.records.split_off(cut);
    let mut responses: IndexMap<String, Obj> = IndexMap::new();
    if !snapshot && delta.is_none() {
        for c in tail {
            let k = response_id(&c).unwrap_or_default().to_owned();
            responses.insert(k, c);
        }
    }
    let mut tools: Vec<Obj> = Vec::new();
    let mut listed_all: HashSet<String> = HashSet::new();
    for mut c in read {
        let Some(rid) = response_id(&c).map(str::to_owned) else {
            tools.push(c);
            continue;
        };
        if let Some(Value::Array(listed)) = c.shift_remove("listed") {
            for f in listed.iter().filter_map(Value::as_str) {
                responses.shift_remove(f);
                listed_all.insert(f.to_owned());
            }
        }
        responses.insert(rid, c);
    }
    if sweep && !listed_all.is_empty() {
        let listed = |c: &Obj| response_id(c).is_some_and(|r| listed_all.contains(r));
        for flow in flows.iter_mut() {
            let last = flow
                .records
                .iter()
                .rev()
                .find(|c| response_id(c).is_none() || listed(c));
            if last.is_some_and(|c| response_id(c).is_some()) {
                flow.records.retain(|c| !listed(c));
            }
        }
    }
    let t = &mut flows[at];
    if snapshot {
        let mut seen: HashSet<String> = HashSet::new();
        t.records = tools
            .into_iter()
            .filter(|c| record_key(c).is_none_or(|k| seen.insert(k)))
            .chain(responses.into_values())
            .collect();
        return;
    }
    if !tools.is_empty() {
        let mut at_key: HashMap<String, usize> = HashMap::new();
        for (d, c) in t.records.iter().enumerate() {
            if let Some(k) = record_key(c) {
                at_key.insert(k, d);
            }
        }
        for c in tools {
            let key = record_key(&c);
            let Some(p) = key.as_ref().and_then(|k| at_key.get(k)).copied() else {
                t.records.push(c);
                if let Some(k) = key {
                    at_key.insert(k, t.records.len() - 1);
                }
                continue;
            };
            let is_true = |o: &Obj, k: &str| o.get(k) == Some(&Value::Bool(true));
            let refused = |o: &Obj| o.get("tool_name").and_then(Value::as_str) == Some(REFUSED);
            let f = &mut t.records[p];
            if !refused(&c) && (refused(f) || (is_true(f, "carried") && !is_true(&c, "carried"))) {
                *f = c;
                continue;
            }
            if is_true(&c, "no_message") {
                f.insert("no_message".into(), Value::Bool(true));
            }
            if let Some(web) = c.get("web") {
                f.insert("web".into(), web.clone());
            }
        }
    }
    t.records.extend(responses.into_values());
    if let Some(delta) = delta {
        let known: HashSet<String> = flows
            .iter()
            .flat_map(|f| f.records.iter().filter_map(record_key))
            .collect();
        let total = delta.get("total").and_then(Value::as_f64);
        let after = delta.get("after").and_then(read_record);
        let follows = total.is_some_and(|n| known.len() as f64 >= n)
            && after
                .and_then(|r| record_key(&r))
                .is_some_and(|k| known.contains(&k));
        if !follows {
            flows[at].mark_incomplete(&[CODE_BOUNDARY_UNCOVERED]);
        }
    }
}

/// `HUe(v)`: one derived-from session, or `None` when it doesn't read.
fn read_origin(v: &Value) -> Option<Value> {
    let e = v.as_object()?;
    let ty = e
        .get("type")
        .and_then(Value::as_str)
        .filter(|t| ORIGIN_TYPES.contains(t))?;
    let via = e
        .get("via")
        .and_then(Value::as_str)
        .filter(|v| VIAS.contains(v))?;
    let origin_id = if ty == "unknown" {
        (e.get("id") == Some(&Value::Null)).then_some(Value::Null)?
    } else {
        json!(id(e.get("id"))?)
    };
    let mut out = Obj::new();
    out.insert("type".into(), json!(ty));
    out.insert("id".into(), origin_id);
    out.insert("via".into(), json!(via));
    if let Some(s) = id(e.get("started")) {
        out.insert("started".into(), json!(s));
    }
    Some(Value::Object(out))
}

/// `Aa(origin)`: `type`, `id`, `via` and `started`, one per line.
fn origin_key(o: &Value) -> String {
    ["type", "id", "via", "started"]
        .iter()
        .map(|k| text(o.get(*k)))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `Wp(origins)`: the first of each [`origin_key`].
fn dedupe_origins(origins: Vec<Value>) -> Vec<Value> {
    let mut seen = HashSet::new();
    origins
        .into_iter()
        .filter(|o| seen.insert(origin_key(o)))
        .collect()
}

/// `kj(line)`: a derived-from line's sessions and whether any was lost.
fn read_derived_from(e: &Obj) -> (Vec<Value>, bool) {
    let Some(Value::Array(sessions)) = e
        .get("sessions")
        .filter(|_| e.get("v").and_then(Value::as_f64) == Some(VERSION))
    else {
        return (Vec::new(), true);
    };
    let read: Vec<Option<Value>> = sessions.iter().map(read_origin).collect();
    let lost = read.iter().any(Option::is_none);
    (dedupe_origins(read.into_iter().flatten().collect()), lost)
}

/// `av(id, via)`.
fn origin(id: &str, via: &str) -> Value {
    json!({"type": "claude_code_session", "id": id, "via": via})
}

/// The data-flow and derived-from part of `Nj`'s state for one source
/// transcript.
#[derive(Debug, Default)]
pub struct Reader {
    /// Session id → index into `flows`, in first-seen order.
    sessions: IndexMap<String, usize>,
    flows: Vec<DataFlow>,
    uncovered: HashSet<String>,
    derived_from: Option<Vec<Value>>,
}

impl Reader {
    /// `cv(dataFlow, sid)`: the session's state, made on first sight.
    fn state(&mut self, sid: &str) -> usize {
        if let Some(i) = self.sessions.get(sid) {
            return *i;
        }
        self.flows.push(DataFlow::default());
        self.sessions.insert(sid.to_owned(), self.flows.len() - 1);
        self.flows.len() - 1
    }

    /// A transcript entry: a compact boundary leaves its session uncovered,
    /// and an entry written without data flow on leaves every state so far
    /// incomplete.
    pub fn entry(&mut self, e: &Obj) {
        let field = |k: &str| e.get(k).and_then(Value::as_str);
        if field("type") == Some("system")
            && field("subtype") == Some("compact_boundary")
            && e.get("isSidechain") != Some(&Value::Bool(true))
            && let Some(sid) = field("sessionId")
        {
            self.uncovered.insert(sid.to_owned());
        }
        let sidechain = e.get("isSidechain").is_some_and(claudius_agent::js::truthy);
        if e.get("dataFlowOn") != Some(&Value::Bool(true)) && !sidechain {
            for f in &mut self.flows {
                f.mark_incomplete(&[CODE_UNCOVERED_TURN]);
            }
        }
    }

    /// Any other line: `true` when it was a data-flow or derived-from line
    /// this reader took.
    pub fn line(&mut self, e: &Obj, session_id: &str) -> bool {
        let ty = e.get("type").and_then(Value::as_str);
        let sid = e.get("sessionId").and_then(Value::as_str);
        match (ty, sid) {
            (Some(t @ ("data-flow-records" | "data-flow-incomplete")), Some(sid))
                if !e.contains_key("agentId") =>
            {
                let at = self.state(sid);
                merge(e, &mut self.flows, at, true);
                // `JI`
                let whole = e.get("snapshot") == Some(&Value::Bool(true))
                    || e.get("delta").is_some_and(Value::is_object);
                if t == "data-flow-records" && whole {
                    self.uncovered.remove(sid);
                }
                true
            }
            (Some("derived-from"), Some(sid)) if sid == session_id => {
                let (sessions, lost) = read_derived_from(e);
                self.derived_from = Some(if lost {
                    let mut all = self.derived_from.take().unwrap_or_default();
                    all.extend(sessions);
                    dedupe_origins(all)
                } else {
                    sessions
                });
                if lost {
                    let at = self.state(session_id);
                    self.flows[at].mark_incomplete(&[CODE_MALFORMED]);
                }
                true
            }
            _ => false,
        }
    }

    /// `Mj` (and `Pj`): what the fork carries, `None` when the forked
    /// session has no state; and the derived-from sessions read.
    pub fn finish(self, session_id: &str) -> (Option<DataFlow>, Option<Vec<Value>>) {
        if !self.sessions.contains_key(session_id) {
            return (None, self.derived_from);
        }
        let all: Vec<Value> = self
            .flows
            .iter()
            .flat_map(|f| f.records.iter().cloned().map(Value::Object))
            .collect();
        let mut line = Obj::new();
        line.insert("type".into(), json!("data-flow-records"));
        line.insert("v".into(), json!(1));
        line.insert("records".into(), Value::Array(all));
        let mut merged = vec![DataFlow::default()];
        merge(&line, &mut merged, 0, false);
        let mut out = merged.pop().unwrap_or_default();
        for f in &self.flows {
            out.mark_incomplete(&f.incomplete);
        }
        if self.sessions.keys().any(|s| self.uncovered.contains(s)) {
            out.mark_incomplete(&[CODE_BOUNDARY_UNCOVERED]);
        }
        (Some(out), self.derived_from)
    }
}

/// `Dj(entry)`: the session an entry was forked from, when it is an id.
fn forked_from(e: &Obj) -> Option<&str> {
    id(e.get("forkedFrom")?.as_object()?.get("sessionId"))
}

/// The lines `$j` writes for them, after `tools-used` (see the module doc).
pub fn trailers(
    data_flow: Option<&DataFlow>,
    derived_from: Option<&[Value]>,
    transcript: &[Obj],
    source_id: &str,
    fork_id: &str,
) -> Vec<Value> {
    let mut out = Vec::new();
    if let Some(df) = data_flow {
        if !df.incomplete.is_empty() {
            out.push(json!({"type": "data-flow-incomplete", "v": 1, "sessionId": fork_id, "codes": df.incomplete}));
        }
        let records: Vec<Value> = df.records.iter().cloned().map(Value::Object).collect();
        out.push(
            json!({"type": "data-flow-records", "v": 1, "sessionId": fork_id,
                        "records": records, "snapshot": true}),
        );
    }
    if data_flow.is_none() && derived_from.is_none() {
        return out;
    }
    let mut sessions = dedupe_origins(derived_from.unwrap_or_default().to_vec());
    let mut named: HashSet<String> = sessions
        .iter()
        .filter_map(|s| s.get("id").and_then(Value::as_str).map(str::to_owned))
        .collect();
    for e in transcript {
        if let Some(sid) = forked_from(e)
            && named.insert(sid.to_owned())
        {
            sessions.push(origin(sid, "fork"));
        }
    }
    sessions.push(origin(source_id, "fork"));
    out.push(json!({"type": "derived-from", "v": 1, "sessionId": fork_id,
                    "sessions": dedupe_origins(sessions)}));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_ids() {
        for ok in [
            "msg_a",
            "msg_staging_a",
            "msg_local_Z9",
            "msg_staging",
            &format!("msg_{}", "a".repeat(64)),
        ] {
            assert!(is_response_id(&json!(ok)), "{ok}");
        }
        for bad in [
            "msg_",
            "msg_staging_",
            "msg_a_b",
            "msg_a\n",
            "MSG_a",
            &format!("msg_{}", "a".repeat(65)),
            "msg_\u{e9}",
        ] {
            assert!(!is_response_id(&json!(bad)), "{bad}");
        }
        assert!(!is_response_id(&json!(5)));
    }

    #[test]
    fn ids_count_utf16_units_and_refuse_controls() {
        assert!(id(Some(&json!("a".repeat(256)))).is_some());
        assert!(id(Some(&json!("a".repeat(257)))).is_none());
        assert!(id(Some(&json!("\u{1f600}".repeat(128)))).is_some());
        assert!(id(Some(&json!(format!("{}a", "\u{1f600}".repeat(128))))).is_none());
        assert!(id(Some(&json!(""))).is_none());
        assert!(id(Some(&json!("a\u{7f}"))).is_none());
        assert!(id(Some(&json!("a\u{1f}"))).is_none());
        assert!(id(Some(&json!("a\u{80}"))).is_some());
    }

    #[test]
    fn connector_ids_decode_to_uuids_within_128_bits() {
        let ones = |n: usize| "1".repeat(n);
        assert_eq!(
            tagged_uuid(&format!("x_01{}", ones(22))).as_deref(),
            Some("00000000-0000-0000-0000-000000000000")
        );
        assert_eq!(
            tagged_uuid(&format!("a_b_01{}2", ones(21))).as_deref(),
            Some("00000000-0000-0000-0000-000000000001")
        );
        // 58^22 - 1 doesn't fit in 128 bits.
        assert_eq!(tagged_uuid(&format!("x_01{}", "z".repeat(22))), None);
        assert_eq!(tagged_uuid(&format!("x_01{}", ones(21))), None);
        assert_eq!(tagged_uuid(&format!("x_01{}", ones(23))), None);
        assert_eq!(tagged_uuid(&format!("x_02{}", ones(22))), None);
        assert_eq!(tagged_uuid(&format!("01{}", ones(22))), None);
        // `0` isn't base58.
        assert_eq!(tagged_uuid(&format!("x_01{}0", ones(21))), None);
    }

    const S: &str = "0b1e2a3c-4d5e-4f60-8a7b-9c0d1e2f3a4b";
    const OTHER: &str = "22222222-2222-4222-8222-222222222222";

    /// The records and codes a fork of `S` carries after these lines.
    fn carried(lines: &[Value]) -> (Value, Vec<u8>) {
        let mut reader = Reader::default();
        for line in lines {
            let line = line.as_object().unwrap();
            if line["type"] == "system" {
                reader.entry(line);
            } else {
                assert!(reader.line(line, S));
            }
        }
        let flow = reader.finish(S).0.unwrap();
        (json!(flow.records), flow.incomplete)
    }

    fn records(sid: &str, records: Value, more: Value) -> Value {
        let mut line =
            json!({"type": "data-flow-records", "v": 1, "sessionId": sid, "records": records});
        let more = more.as_object().cloned().unwrap_or_default();
        line.as_object_mut().unwrap().extend(more);
        line
    }

    fn call(id: &str) -> Value {
        json!({"tool_name": "Bash", "tool_use_id": id})
    }

    /// GF160: a delta follows what it says it does, or the list is
    /// incomplete.
    #[test]
    fn a_delta_is_checked_against_what_came_before() {
        let delta = |total: Value, after: Value| json!({"delta": {"total": total, "after": after}});
        let reply = json!({"response_id": "msg_a"});
        let first = records(S, json!([call("t1"), reply]), json!({}));
        let boundary = json!({"type": "system", "subtype": "compact_boundary", "sessionId": S, "dataFlowOn": true});
        let both = json!([call("t1"), call("t2")]);
        for (more, codes) in [
            (delta(json!(2), call("t2")), vec![]),
            (delta(json!(1), call("t1")), vec![]),
            (delta(json!(3), call("t2")), vec![13]),
            (delta(json!(2), call("t3")), vec![13]),
            (delta(json!("2"), call("t2")), vec![13]),
            (delta(json!(2), json!({"response_id": "msg_a"})), vec![13]),
            (json!({"delta": {"total": 2}}), vec![13]),
        ] {
            let lines = [
                first.clone(),
                boundary.clone(),
                records(S, json!([call("t2")]), more.clone()),
            ];
            // The reply that waited is dropped, as before a snapshot.
            assert_eq!(carried(&lines), (both.clone(), codes), "{more}");
        }
        // Another session's records count.
        let lines = [
            records(OTHER, json!([call("o1")]), json!({})),
            first.clone(),
            records(S, json!([call("t2")]), delta(json!(3), call("o1"))),
        ];
        assert_eq!(carried(&lines).1, [0u8; 0]);
        // Without a delta the boundary leaves it incomplete.
        let lines = [
            first,
            boundary,
            records(S, json!([call("t2")]), json!({"delta": 5})),
        ];
        assert_eq!(carried(&lines).1, [13]);
    }

    /// The fields 0.3.358 reads, in its order.
    #[test]
    fn a_record_keeps_what_it_says() {
        let full = json!({
            "tool_name": "Bash", "tool_use_id": "t", "no_edge": true, "no_content": true,
            "mcp_tool_name": "m", "web": [[0], [1, 0, 2]], "plugin_id": "a@b",
            "source": {"type": "claude_code_session", "id": null}, "file": "transcript",
            "touched": {"kind": "memory", "id": "m", "action": "write", "to": "x",
                "version": "memver_2", "previous_version": "memver_1", "resource_kind": "memory_index"},
        });
        let read = |v: &Value| read_record(v).map(Value::Object);
        assert_eq!(read(&full).unwrap().to_string(), full.to_string());
        let with = |k: &str, v: Value| {
            let mut e = full.clone();
            e[k] = v;
            read(&e).unwrap().get(k).cloned()
        };
        // An odd value is dropped, or `unknown`.
        for web in [
            json!([]),
            json!([[5]]),
            json!([[2, 0, 1]]),
            json!([[0, 1, 1]]),
            json!([[0, 0]]),
            json!(vec![[0]; 9]),
            json!([["0"]]),
            json!(0),
        ] {
            assert_eq!(with("web", web.clone()), None, "{web}");
        }
        assert_eq!(with("web", json!(vec![[4]; 8])), Some(json!(vec![[4]; 8])));
        assert_eq!(with("plugin_id", json!(5)), Some(json!("unknown")));
        assert_eq!(with("file", json!("else")), None);
        assert_eq!(with("no_edge", json!(1)), None);
        // One in `touched` makes the record invalid.
        for touched in [
            json!({"kind": "memory", "id": "m", "action": "read", "version": "memver_"}),
            json!({"kind": "memory", "id": "m", "action": "copy", "version": "memver_1"}),
            json!({"kind": "memory", "id": null, "action": "read", "version": "memver_1"}),
            json!({"kind": "session", "id": "m", "action": "read", "version": "memver_1"}),
            json!({"kind": "memory", "id": "m", "action": "write", "previous_version": "memver_1"}),
            json!({"kind": "memory", "id": "m", "action": "write", "version": "memver_1", "previous_version": "memver_1"}),
            json!({"kind": "memory", "id": "m", "action": "read", "version": "memver_2", "previous_version": "memver_1"}),
            json!({"kind": "memory", "id": "m", "action": "write", "version": "memver_2", "previous_version": "memver_1", "created": true}),
            json!({"kind": "memory", "id": "m", "action": "write", "version": "memver_1", "created": false}),
            json!({"kind": "memory", "id": "m", "action": "write", "created": true}),
            json!({"kind": "memory", "id": "m", "action": "read", "resource_kind": "other"}),
            json!({"kind": "artifact", "id": "m", "action": "read", "resource_kind": "memory"}),
        ] {
            let mut e = full.clone();
            e["touched"] = touched.clone();
            assert_eq!(read(&e), None, "{touched}");
        }
    }

    #[test]
    fn records_of_one_key_merge() {
        let refused = json!({"tool_name": "refused.call", "tool_use_id": "t"});
        let seen = json!({"tool_name": "WebFetch", "tool_use_id": "t", "web": [[1]]});
        let quiet = json!({"tool_name": "WebFetch", "tool_use_id": "t", "carried": true, "no_message": true});
        for (before, after, want) in [
            // A call that was refused and then made.
            (&refused, &quiet, quiet.clone()),
            (&quiet, &refused, quiet.clone()),
            (
                &seen,
                &quiet,
                json!({"tool_name": "WebFetch", "tool_use_id": "t", "web": [[1]], "no_message": true}),
            ),
            (&quiet, &seen, seen.clone()),
            (
                &json!({"tool_name": "WebFetch", "tool_use_id": "t"}),
                &seen,
                seen.clone(),
            ),
        ] {
            let lines = [
                records(S, json!([before]), json!({})),
                records(S, json!([after]), json!({})),
            ];
            assert_eq!(carried(&lines), (json!([want]), vec![]), "{before} {after}");
        }
        // Two versions of a memory are two records.
        let memory = |v: &str| json!({"tool_name": "x", "tool_use_id": "t", "touched": {"kind": "memory", "id": "m", "action": "read", "version": v}});
        let both = json!([memory("memver_1"), memory("memver_2")]);
        assert_eq!(carried(&[records(S, both.clone(), json!({}))]).0, both);
    }
}
