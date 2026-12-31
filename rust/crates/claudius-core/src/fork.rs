//! `forkSession` core: SDK 0.3.327's `jUe`/`Nj` (load) + `$j` (build
//! entries) + `qUe`/`YUe` (compaction trimming) + `ZUe`/`uv`/`Lj`
//! (compaction-aware slicing) + `Gz`/`JUe`/`Kz` (uuid rewrites) + `Ij` (the
//! request session). Minified names are in brackets so the next SDK bump can
//! be diffed function by function (0.3.312's names: `Awe`/`W0`, `Z0`, `vwe`,
//! `kwe`/`Pwe`). The file lookup, title and write live in
//! [`crate::sessions_store::fork`].
//!
//! The data-flow records and `derived-from` (`lv`/`cv`/`Pj`/`Mj`, `kj`/`Wp`,
//! `Dj`/`av`) are [`data_flow`]'s, and the marks a chat carries [`marks`]'.
//!
//! A fork copies the main transcript into a new session. Every message gets a
//! fresh uuid, the parent chain is kept (progress entries are dropped and
//! bridged over), the copy is optionally sliced at `upToMessageId`, and
//! trailer entries are appended (content replacements, ATIS latch, the tools
//! used, the data-flow records and where the session derived from, relocated
//! cwd, a `custom-title`).

pub mod data_flow;
mod marks;
mod tail;

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use crate::chain_rules;
use crate::transcript::{Obj, link, resolve_chain};

/// Entry types kept as transcript messages (`eTe`).
const TRANSCRIPT_TYPES: [&str; 5] = ["user", "assistant", "attachment", "system", "progress"];

/// `nP` (with `U4`), minus `isSidechain: false`: keys a fork sets to
/// `undefined`, which `JSON.stringify` drops. `turnAttributionKey` joined
/// them in SDK 0.3.312, `sentAsUuid` in 0.3.327; `entrypointInherited`,
/// `nestedSession` and `askedToGoOn` are in 0.3.352's and 0.3.358's.
const RESET_KEYS: [&str; 12] = [
    "sessionKind",
    "entrypointInherited",
    "nestedSession",
    "teamName",
    "agentName",
    "slug",
    "sourceToolAssistantUUID",
    "summarizedTurnPromptUuids",
    "droppedPromptUuids",
    "sentAsUuid",
    "turnAttributionKey",
    "askedToGoOn",
];

/// `wc` (0.3.352) — known `api-request-route` providers.
const KNOWN_PROVIDERS: [&str; 8] = [
    "anthropic",
    "customEndpoint",
    "bedrock",
    "vertex",
    "foundry",
    "anthropicAws",
    "mantle",
    "gateway",
];

/// `J2e` (0.3.352) — known `api-request-route` credentials.
const KNOWN_CREDENTIALS: [&str; 6] = ["login", "key", "token", "cloud", "gateway", "none"];

/// `yY` (0.3.352) — normalized `(provider, credential)` from an `api-request-route` line.
fn read_request_route(e: &Obj) -> Option<(&'static str, &'static str)> {
    let provider = str_field(e, "provider")?;
    let credential = str_field(e, "credential")?;
    if provider == "unrecorded" && credential == "unrecorded" {
        return Some(("unrecorded", "unrecorded"));
    }
    let p = KNOWN_PROVIDERS
        .iter()
        .copied()
        .find(|&k| k == provider)
        .unwrap_or("other");
    let c = KNOWN_CREDENTIALS
        .iter()
        .copied()
        .find(|&k| k == credential)
        .unwrap_or("other");
    Some((p, c))
}

/// What `jUe` (0.3.312's `Awe`) pulls out of a source transcript.
#[derive(Debug, Default)]
pub struct Loaded {
    pub transcript: Vec<Obj>,
    pub content_replacements: Vec<Value>,
    pub relocated_cwd: Option<String>,
    pub history_suppressed: bool,
    pub atis_latch: Option<String>,
    /// The `tools-used` trailer's `tools`, kept to non-empty strings (SDK
    /// 0.3.312). `None` until a trailer names them; a trailer with an empty
    /// (or all-blank) array still counts, and forks an empty list on.
    pub tools_used: Option<Vec<String>>,
    /// The same lines' `stated`, a new one last (SDK 0.3.358).
    tools_stated: Option<Vec<String>>,
    marks: marks::Marks,
    /// `dataFlow` (`Mj`): every session's records merged, when the forked
    /// session has data-flow state.
    pub data_flow: Option<data_flow::DataFlow>,
    /// `derivedFrom`: the forked session's `derived-from` sessions, when a
    /// line named them.
    pub derived_from: Option<Vec<Value>>,
    /// `requestRoutes` (0.3.352): deduplicated `(provider, credential)` pairs
    /// from `api-request-route` lines, in first-seen order.
    pub request_routes: Vec<(&'static str, &'static str)>,
    /// The rows [`claudius_agent::js::Read::cut`] took a part from. [`build`]
    /// refuses to copy one: the copy would silently lose that part.
    cut_rows: HashSet<String>,
    /// The same, for `content_replacements`.
    cut_replacements: bool,
}

fn str_field<'a>(o: &'a Obj, k: &str) -> Option<&'a str> {
    o.get(k).and_then(Value::as_str)
}
fn uuid(o: &Obj) -> &str {
    str_field(o, "uuid").unwrap_or_default()
}
fn ty(o: &Obj) -> Option<&str> {
    str_field(o, "type")
}
/// `e.parentUuid ? … : undefined`
fn parent(o: &Obj) -> Option<&str> {
    str_field(o, "parentUuid").filter(|p| !p.is_empty())
}
fn truthy(o: &Obj, k: &str) -> bool {
    o.get(k).is_some_and(claudius_agent::js::truthy)
}
fn is_system(o: &Obj, subtype: &str) -> bool {
    ty(o) == Some("system") && str_field(o, "subtype") == Some(subtype)
}

/// `jUe(buf, sessionId)`: one JSON value per line (leading bytes <= 0x20
/// skipped, unparseable lines ignored), routed like `Nj`. A line is read as
/// `JSON.parse` reads it: a number past the `f64` range is `null` (JS
/// `Infinity`, which the fork writes as `null`), a lone-surrogate escape a
/// [`crate::js_string`] stand-in, and nesting is read to any depth.
pub fn load(buf: &[u8], session_id: &str) -> Loaded {
    let mut out = Loaded::default();
    let mut flow = data_flow::Reader::default();
    for raw in buf.split(|b| *b == b'\n') {
        let Some(start) = raw.iter().position(|b| *b > 32) else {
            continue;
        };
        let line = String::from_utf8_lossy(&raw[start..]);
        let read = crate::js_string::read(&line).or_else(|e| {
            // A byte-order mark isn't JSON, but a mark behind one still counts.
            let bare = line.strip_prefix('\u{feff}').map(crate::js_string::read);
            match bare {
                Some(Ok(r)) if marks::is_mark(r.value.get("type").and_then(Value::as_str)) => Ok(r),
                _ => Err(e),
            }
        });
        let Ok(claudius_agent::js::Read {
            value: Value::Object(e),
            cut,
        }) = read
        else {
            continue;
        };
        let same_session = str_field(&e, "sessionId") == Some(session_id);
        match ty(&e) {
            Some(t)
                if TRANSCRIPT_TYPES.contains(&t) && e.get("uuid").is_some_and(Value::is_string) =>
            {
                flow.entry(&e);
                if cut {
                    out.cut_rows.insert(uuid(&e).to_owned());
                }
                out.transcript.push(e);
            }
            Some("history-suppression") => out.history_suppressed = true,
            Some("atis-latch") if same_session => {
                // `/^[\x21-\x7e]*$/`
                if let Some(a) =
                    str_field(&e, "atis").filter(|a| a.bytes().all(|b| (0x21..=0x7e).contains(&b)))
                {
                    out.atis_latch = Some(a.to_owned());
                }
            }
            // SDK 0.3.352 `RY`: union new non-empty tools in front of previous
            // ones, deduplicated in first-seen order.
            Some("tools-used") if same_session => {
                if let Some(Value::Array(tools)) = e.get("tools") {
                    let prev = out.tools_used.take().unwrap_or_default();
                    let mut merged = Vec::new();
                    for t in tools
                        .iter()
                        .filter_map(Value::as_str)
                        .filter(|t| !t.is_empty())
                        .map(str::to_owned)
                        .chain(prev)
                    {
                        if !merged.contains(&t) {
                            merged.push(t);
                        }
                    }
                    out.tools_used = Some(merged);
                    if let Some(Value::Array(stated)) = e.get("stated") {
                        let all = out.tools_stated.get_or_insert_default();
                        for t in stated.iter().filter_map(Value::as_str) {
                            if !all.iter().any(|known| known == t) {
                                all.push(t.to_owned());
                            }
                        }
                    }
                }
            }
            // 0.3.327 keeps only the object replacements (`filter(B)`).
            Some("content-replacement") if same_session => {
                if let Some(Value::Array(r)) = e.get("replacements") {
                    out.cut_replacements |= cut;
                    out.content_replacements
                        .extend(r.iter().filter(|v| v.is_object()).cloned());
                }
            }
            Some("api-request-route") => {
                if let Some(route) = read_request_route(&e)
                    && !out.request_routes.contains(&route)
                {
                    out.request_routes.push(route);
                }
            }
            Some("relocated") if same_session => {
                if let Some(cwd) = str_field(&e, "relocatedCwd").filter(|c| !c.is_empty()) {
                    out.relocated_cwd = Some(cwd.to_owned());
                }
            }
            _ if out.marks.line(&e, cut, session_id) => {}
            _ => {
                flow.line(&e, session_id);
            }
        }
    }
    (out.data_flow, out.derived_from) = flow.finish(session_id);
    out
}

/// `zz(e)`: the queued command an entry carries: a `voice_call_talk` system
/// entry's `fold.command` (0.3.327), or a `queued_command` attachment.
fn queued_command(e: &Obj) -> Option<&Obj> {
    if is_system(e, "voice_call_talk") {
        return e.get("fold")?.as_object()?.get("command")?.as_object();
    }
    if ty(e) != Some("attachment") {
        return None;
    }
    let att = e.get("attachment")?.as_object()?;
    (att.get("type").and_then(Value::as_str) == Some("queued_command")).then_some(att)
}

/// `Up(e)`: the queued command's non-empty `source_uuid`.
fn source_uuid(e: &Obj) -> Option<&str> {
    queued_command(e)?
        .get("source_uuid")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

/// `L4(e)`: an assistant entry's request session, the first string of its
/// own `requestSessionId`, its `forkedFrom.sessionId` and its `sessionId`.
/// SDK 0.3.358: a `session_cron_carry` attachment `forCalls` has one too.
fn request_session_id(e: &Obj) -> Option<&str> {
    let cron_carry = e
        .get("attachment")
        .and_then(Value::as_object)
        .is_some_and(|a| {
            a.get("type").and_then(Value::as_str) == Some("session_cron_carry")
                && a.get("forCalls") == Some(&Value::Bool(true))
        });
    if ty(e) != Some("assistant") && !cron_carry {
        return None;
    }
    let forked = e
        .get("forkedFrom")
        .and_then(Value::as_object)
        .and_then(|f| f.get("sessionId"));
    [e.get("requestSessionId"), forked, e.get("sessionId")]
        .into_iter()
        .flatten()
        .find_map(Value::as_str)
}

/// `dA(list, id)`: index by `uuid`, else by queued-command `source_uuid`.
fn find_index(list: &[&Obj], id: &str) -> Option<usize> {
    list.iter()
        .position(|e| uuid(e) == id)
        .or_else(|| list.iter().position(|e| source_uuid(e) == Some(id)))
}

/// First index of each uuid (`if (!m.has(uuid)) m.set(uuid, i)`).
fn first_index(list: &[Obj]) -> HashMap<String, usize> {
    let mut m = HashMap::new();
    for (i, e) in list.iter().enumerate() {
        m.entry(uuid(e).to_owned()).or_insert(i);
    }
    m
}

/// `{...e, ...GU}`
fn reset(e: &Obj) -> Obj {
    let mut o = e.clone();
    o.insert("isSidechain".into(), Value::Bool(false));
    for k in RESET_KEYS {
        o.shift_remove(k);
    }
    o
}

/// `Kh`: the uuids a compact boundary preserves (strings only: they are
/// only ever matched against an entry's uuid).
fn preserved_uuids(b: &Obj) -> Vec<&str> {
    let Some(meta) = b.get("compactMetadata").and_then(Value::as_object) else {
        return vec![];
    };
    let mut out: Vec<&str> = meta
        .get("preservedMessages")
        .and_then(Value::as_object)
        .and_then(|pm| pm.get("uuids"))
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if let Some(seg) = meta.get("preservedSegment").and_then(Value::as_object) {
        out.extend(
            ["headUuid", "tailUuid"]
                .iter()
                .filter_map(|k| seg.get(*k).and_then(Value::as_str)),
        );
    }
    out
}

/// `a_(e)?.anchorUuid`: the anchor of the boundary's `preservedMessages`
/// (or, when that is nullish, of its `preservedSegment`). Only a string can
/// equal an entry's uuid.
fn anchor_uuid(e: &Obj) -> Option<&str> {
    let meta = e.get("compactMetadata")?.as_object()?;
    match meta.get("preservedMessages") {
        None | Some(Value::Null) => meta.get("preservedSegment"),
        pm => pm,
    }?
    .as_object()?
    .get("anchorUuid")?
    .as_str()
}

/// `a_(e)?.anchorUuid === id`.
fn anchored_at(e: &Obj, id: &str) -> bool {
    anchor_uuid(e) == Some(id)
}

/// `zj(e)`: a boundary that took no time and anchors on itself.
fn instant_self_anchored(e: &Obj) -> bool {
    e.get("compactMetadata")
        .and_then(Value::as_object)
        .and_then(|m| m.get("durationMs"))
        .and_then(Value::as_f64)
        == Some(0.0)
        && anchored_at(e, uuid(e))
}

/// `Bj(e)`: a compact boundary that is not [`instant_self_anchored`].
fn real_boundary(e: &Obj) -> bool {
    is_system(e, "compact_boundary") && !instant_self_anchored(e)
}

/// `qUe(slice)` (SDK 0.3.327): a slice that ends in a compaction (a real
/// boundary after its last user / assistant entry) is cut back to before
/// that boundary, at the last entry the boundary preserves or names as its
/// logical parent (or, when that entry is one the previous boundary
/// preserves, at that boundary's anchor). A cut that would leave only
/// progress entries keeps the slice as it was.
fn trim_compaction(e: Vec<Obj>) -> Vec<Obj> {
    let last_turn = e
        .iter()
        .rposition(|p| matches!(ty(p), Some("user" | "assistant")));
    let Some(n) = e
        .iter()
        .enumerate()
        .position(|(f, p)| last_turn.is_none_or(|t| f > t) && real_boundary(p))
    else {
        return e;
    };
    let r = &e[n];
    let o = &e[..n];
    let mut named: HashSet<&str> = HashSet::new();
    if !anchored_at(r, uuid(r)) {
        named.extend(preserved_uuids(r));
        named.extend(str_field(r, "logicalParentUuid"));
    }
    let i = o.iter().rposition(|p| named.contains(uuid(p)));
    let l = match (i, o.iter().rev().find(|p| is_system(p, "compact_boundary"))) {
        (Some(i), Some(a))
            if !instant_self_anchored(a) && preserved_uuids(a).contains(&uuid(&o[i])) =>
        {
            o.iter().rposition(|p| anchored_at(a, uuid(p)))
        }
        _ => None,
    };
    let keep = i.max(l).map_or(n, |c| c + 1);
    if e[..keep].iter().any(|p| ty(p) != Some("progress")) {
        let mut e = e;
        e.truncate(keep);
        e
    } else {
        e
    }
}

/// `YUe(target, slice)` (SDK 0.3.327): a real boundary anchored at the fork
/// point loses `preservedMessages`, `preservedSegment` and `postTokens`.
fn unanchor_at(target: &str, mut e: Vec<Obj>) -> Vec<Obj> {
    for n in &mut e {
        if !(real_boundary(n) && anchored_at(n, target)) {
            continue;
        }
        if let Some(Value::Object(meta)) = n.get_mut("compactMetadata") {
            for k in ["preservedMessages", "preservedSegment", "postTokens"] {
                meta.shift_remove(k);
            }
        }
    }
    e
}

/// The `vwe` working state (`{slice, byUuid, live, index, start, leftOut}`).
struct Slice<'a> {
    slice: &'a [Obj],
    by_uuid: HashMap<&'a str, &'a Obj>,
    live: HashSet<&'a str>,
    index: HashMap<String, usize>,
    start: usize,
    left_out: HashSet<String>,
}

impl Slice<'_> {
    /// `FR`: not on a live path, and not before the chain's first entry.
    fn droppable(&self, id: &str) -> bool {
        !self.live.contains(id) && self.index.get(id).copied().unwrap_or(self.start) >= self.start
    }

    /// `G0`: drop a dead branch from `id` towards the root, then (one forward
    /// pass in file order) everything parented on a dropped entry.
    fn leave_out(&mut self, id: &str) {
        let mut cur = self.by_uuid.get(id).copied();
        while let Some(e) = cur {
            if !self.droppable(uuid(e)) || self.left_out.contains(uuid(e)) {
                break;
            }
            self.left_out.insert(uuid(e).to_owned());
            cur = parent(e).and_then(|p| self.by_uuid.get(p).copied());
        }
        for e in self.slice {
            if parent(e).is_some_and(|p| self.left_out.contains(p)) {
                self.left_out.insert(uuid(e).to_owned());
            }
        }
    }
}

/// `ZUe(slice)` (0.3.312's `vwe`): drop branches that a slice ending mid-transcript leaves
/// dead, so they aren't copied into the fork: compact boundaries off the
/// live path, and whatever made the resolved chain differ from the one that
/// ends at the slice's last entry.
fn prune_slice(e: Vec<Obj>, new_uuid: &mut dyn FnMut() -> String) -> Vec<Obj> {
    let Some(last) = e.last() else {
        return e;
    };
    let reset_all: Vec<Obj> = e.iter().map(reset).collect();
    let mut probe_input = reset_all.clone();
    let mut probe = Obj::new();
    probe.insert("type".into(), json!("system"));
    probe.insert("uuid".into(), json!(new_uuid()));
    probe.insert("parentUuid".into(), json!(uuid(last)));
    for k in ["sessionId", "timestamp"] {
        if let Some(v) = last.get(k) {
            probe.insert(k.into(), v.clone());
        }
    }
    probe_input.push(probe);
    let chain = resolve_chain(&probe_input).messages;
    let index = first_index(&e);
    let Some(start) = chain.first().and_then(|r0| index.get(uuid(r0)).copied()) else {
        return e;
    };
    let chain_ids: Vec<String> = chain.iter().map(|c| uuid(c).to_owned()).collect();
    let chain_set: HashSet<&str> = chain_ids.iter().map(String::as_str).collect();

    let mut by_uuid: HashMap<&str, &Obj> = HashMap::new();
    for x in &e {
        by_uuid.insert(uuid(x), x);
    }
    let mut live: HashSet<&str> = HashSet::new();
    for start_id in std::iter::once(uuid(last)).chain(chain_ids.iter().map(String::as_str)) {
        let mut cur = by_uuid.get(start_id).copied();
        while let Some(x) = cur {
            if !live.insert(uuid(x)) {
                break;
            }
            cur = parent(x).and_then(|p| by_uuid.get(p).copied());
        }
    }
    let mut st = Slice {
        slice: &e,
        by_uuid,
        live,
        index,
        start,
        left_out: HashSet::new(),
    };
    for b in &e {
        if is_system(b, "compact_boundary")
            && st.droppable(uuid(b))
            && !preserved_uuids(b).iter().any(|u| st.live.contains(u))
        {
            st.leave_out(uuid(b));
        }
    }
    loop {
        let kept: Vec<Obj> = reset_all
            .iter()
            .filter(|m| !st.left_out.contains(uuid(m)))
            .cloned()
            .collect();
        let found = resolve_chain(&kept);
        if found.messages.len() == chain_set.len()
            && found.messages.iter().all(|m| chain_set.contains(uuid(m)))
        {
            break;
        }
        let Some(terminal) = found.terminal else {
            break;
        };
        if !st.droppable(uuid(&terminal)) {
            break;
        }
        let before = st.left_out.len();
        st.leave_out(uuid(&terminal));
        // Can't happen (the terminal came from the kept set, so it's new),
        // but never spin.
        if st.left_out.len() == before {
            break;
        }
    }
    let left_out = st.left_out;
    if left_out.is_empty() {
        e
    } else {
        e.into_iter()
            .filter(|x| !left_out.contains(uuid(x)))
            .collect()
    }
}

/// `EVe` (0.3.358): an attachment's type, and its fields that name rows.
const ROW_FIELDS: [(&str, &[&str]); 7] = [
    ("hook_additional_context", &["answersRow"]),
    ("attachment_answer", &["rowUuid"]),
    ("blocked_prompts_withdrawn", &["prompts", "rest"]),
    ("opened_file_in_ide", &["promptUuid"]),
    ("deferred_tools_record", &["nameOnlyAnnouncements"]),
    ("message_sent_at", &["promptUuid"]),
    ("prompt_as_file", &["promptUuid"]),
];

/// `ids.get(v) ?? v`
fn renamed(v: &Value, ids: &HashMap<String, String>) -> Value {
    let new = v.as_str().and_then(|s| ids.get(s));
    new.map_or_else(|| v.clone(), |n| json!(n))
}

/// `zG`: an attachment whose fields name rows, with the new uuids. A name
/// that isn't a copied row's stays, except in a `deferred_tools_record`'s
/// list.
fn remap_attachment(e: &Obj, ids: &HashMap<String, String>) -> Option<Value> {
    if ty(e) != Some("attachment") {
        return None;
    }
    let att = e.get("attachment")?.as_object()?;
    let kind = att.get("type").and_then(Value::as_str)?;
    let (_, fields) = ROW_FIELDS.iter().find(|(t, _)| *t == kind)?;
    let known = |v: &&Value| v.as_str().is_some_and(|s| ids.contains_key(s));
    let mut out = att.clone();
    for field in *fields {
        let next = match att.get(*field) {
            Some(v @ Value::String(_)) => renamed(v, ids),
            Some(Value::Array(list)) => list
                .iter()
                .filter(|v| kind != "deferred_tools_record" || known(v))
                .map(|v| renamed(v, ids))
                .collect(),
            _ => continue,
        };
        out.insert((*field).into(), next);
    }
    Some(Value::Object(out))
}

/// `jG`: the rows a voice call's `origin` names, or else those its answer was
/// spoken on: the key to replace, and its value.
fn remap_voice(e: &Obj, ids: &HashMap<String, String>) -> Option<(&'static str, Value)> {
    let field = |k: &str| e.get(k).and_then(Value::as_object);
    if let Some(origin) = field("origin")
        && origin.get("kind").and_then(Value::as_str) == Some("voice-call")
    {
        let mut origin = origin.clone();
        for k in ["requestUuid", "inReplyToUuid"] {
            if let Some(v) = origin.get_mut(k) {
                *v = renamed(v, ids);
            }
        }
        return Some(("origin", Value::Object(origin)));
    }
    let mut spoken = field("spokenOnCall")?.clone();
    let lines: Vec<Value> = spoken
        .get("lineUuids")?
        .as_array()?
        .iter()
        .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
        .map(|v| renamed(v, ids))
        .collect();
    if lines.is_empty() {
        return None;
    }
    spoken.insert("lineUuids".into(), Value::Array(lines));
    Some(("spokenOnCall", Value::Object(spoken)))
}

/// `kwe`: a system entry's `compactMetadata` with preserved uuids mapped to
/// the new ones (unknown strings kept) and `runningTurnSends` dropped. The
/// rest keeps its order; `preservedMessages` / `preservedSegment` move last.
fn remap_compact_metadata(e: &Obj, ids: &HashMap<&str, &str>) -> Option<Value> {
    if ty(e) != Some("system") {
        return None;
    }
    let meta = e.get("compactMetadata")?.as_object()?;
    let (pm, seg) = (meta.get("preservedMessages"), meta.get("preservedSegment"));
    if pm.is_none() && seg.is_none() && !meta.contains_key("runningTurnSends") {
        return None;
    }
    let map_one = |v: &Value| match v {
        Value::String(s) => json!(ids.get(s.as_str()).copied().unwrap_or(s)),
        other => other.clone(),
    };
    let rewrite = |v: &Value, keys: &[&str]| -> Value {
        let Value::Object(o) = v else {
            return v.clone();
        };
        let mut o = o.clone();
        for k in keys {
            if let Some(cur) = o.get(*k) {
                let next = match cur {
                    Value::Array(a) => Value::Array(a.iter().map(map_one).collect()),
                    other => map_one(other),
                };
                o.insert((*k).into(), next);
            }
        }
        Value::Object(o)
    };
    let mut out: Obj = meta
        .iter()
        .filter(|(k, _)| {
            !matches!(
                k.as_str(),
                "preservedMessages" | "preservedSegment" | "runningTurnSends"
            )
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if let Some(pm) = pm {
        out.insert(
            "preservedMessages".into(),
            rewrite(pm, &["anchorUuid", "uuids", "allUuids"]),
        );
    }
    if let Some(seg) = seg {
        out.insert(
            "preservedSegment".into(),
            rewrite(seg, &["headUuid", "anchorUuid", "tailUuid"]),
        );
    }
    Some(Value::Object(out))
}

/// `W4`'s first step (SDK 0.3.358): the rows' parents as `Gc` leaves them,
/// every copy of a uuid with its last copy's.
fn settle_parents(rows: &mut [Obj]) {
    let mut slot_of: HashMap<&str, usize> = HashMap::new();
    let mut last: Vec<usize> = Vec::new();
    let slots: Vec<usize> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let slot = *slot_of.entry(uuid(r)).or_insert(last.len());
            if slot == last.len() {
                last.push(i);
            } else {
                last[slot] = i;
            }
            slot
        })
        .collect();
    let overtaken = chain_rules::overtaken(last.iter().map(|&i| link(&rows[i])));
    if overtaken.is_empty() && last.len() == rows.len() {
        return;
    }
    let mut parents: Vec<Option<Value>> = last
        .iter()
        .map(|&i| rows[i].get("parentUuid").cloned())
        .collect();
    for slot in overtaken {
        parents[slot] = Some(json!(uuid(&rows[last[slot - 1]])));
    }
    for (row, slot) in rows.iter_mut().zip(slots) {
        match &parents[slot] {
            Some(p) => {
                row.insert("parentUuid".into(), p.clone());
            }
            // The last copy has no `parentUuid`: the SDK keeps this one's
            // key, as `undefined`, and writes it `null` in its place.
            None => {
                if let Some(p) = row.get_mut("parentUuid") {
                    *p = Value::Null;
                }
            }
        }
    }
}

/// Inputs to [`build`] besides the loaded transcript.
pub struct ForkRequest<'a> {
    pub session_id: &'a str,
    pub up_to_message_id: Option<&'a str>,
    pub title: Option<&'a str>,
    /// `new Date().toISOString()` for this fork.
    pub now: String,
}

/// `Z0`: the forked session's entries and its new id. `derive_title` is only
/// called when `title` is missing or blank.
pub fn build(
    loaded: &Loaded,
    req: &ForkRequest<'_>,
    derive_title: impl FnOnce() -> String,
    new_uuid: &mut dyn FnMut() -> String,
) -> anyhow::Result<(Vec<Value>, String)> {
    let sid = req.session_id;
    let no_messages = || anyhow::anyhow!("Session {sid} has no messages to fork");
    let mut o: Vec<Obj> = loaded
        .transcript
        .iter()
        .filter(|g| !truthy(g, "isSidechain"))
        .cloned()
        .collect();
    if o.is_empty() {
        return Err(no_messages());
    }
    settle_parents(&mut o);
    if let Some(target) = req.up_to_message_id.filter(|s| !s.is_empty()) {
        let chain = resolve_chain(&o).messages;
        let index = first_index(&o);
        let after_chain = chain
            .iter()
            .filter_map(|c| index.get(uuid(c)))
            .map(|i| i + 1)
            .max()
            .unwrap_or(0);
        let search: Vec<&Obj> = chain.iter().chain(&o[after_chain..]).collect();
        let at = match find_index(&search, target) {
            Some(i) => index.get(uuid(search[i])).copied(),
            None => find_index(&o.iter().collect::<Vec<_>>(), target),
        };
        let Some(at) = at else {
            anyhow::bail!("Message {target} not found in session {sid}");
        };
        let at_uuid = uuid(&o[at]).to_owned();
        let after = o.split_off(at + 1);
        let compacted = at > 0 && tail::command(&o[at - 1]).is_some_and(|c| c.name == "/compact");
        o = prune_slice(unanchor_at(&at_uuid, trim_compaction(o)), new_uuid);
        tail::keep_state(&mut o, &after);
        if compacted {
            tail::keep_compacted(&mut o, &at_uuid, &after);
        }
    }

    let mut ids: HashMap<String, String> = HashMap::new();
    for g in &o {
        ids.insert(uuid(g).to_owned(), new_uuid());
    }
    let kept: Vec<&Obj> = o.iter().filter(|g| ty(g) != Some("progress")).collect();
    if kept.is_empty() {
        return Err(no_messages());
    }
    if loaded.cut_replacements
        || loaded.marks.cut
        || kept.iter().any(|g| loaded.cut_rows.contains(uuid(g)))
    {
        anyhow::bail!("Session {sid} has a message nested too deeply to copy");
    }
    let kept_ids: HashMap<&str, &str> = kept
        .iter()
        .map(|g| (uuid(g), ids[uuid(g)].as_str()))
        .collect();
    let mut by_uuid: HashMap<&str, &Obj> = HashMap::new();
    for g in &o {
        by_uuid.insert(uuid(g), g);
    }

    let fork_id = new_uuid();
    let now = &req.now;
    let mut out: Vec<Value> = Vec::new();
    if loaded.history_suppressed {
        out.push(json!({"type": "history-suppression", "sessionId": fork_id, "cause": "fork_inherit", "ts": now}));
    }
    out.extend(loaded.marks.before(&fork_id));
    if loaded.request_routes.is_empty() {
        out.push(json!({"type": "api-request-route", "provider": "unrecorded", "credential": "unrecorded", "sessionId": fork_id}));
    } else {
        for &(provider, credential) in &loaded.request_routes {
            out.push(json!({"type": "api-request-route", "provider": provider, "credential": credential, "sessionId": fork_id}));
        }
    }
    if loaded.marks.is_ended(&kept) {
        out.push(json!({"type": "ended-by-model", "sessionId": fork_id}));
    }
    for (n, e) in kept.iter().enumerate() {
        // Nearest non-progress ancestor; a progress-only cycle maps to the
        // repeated entry's (unwritten) new id, like the SDK.
        let mut parent_id = Value::Null;
        let mut cursor = parent(e);
        let mut seen: Option<HashSet<&str>> = None;
        while let Some(pid) = cursor {
            let Some(r) = by_uuid.get(pid) else {
                break;
            };
            if ty(r) != Some("progress") {
                parent_id = ids.get(pid).map_or(Value::Null, |n| json!(n));
                break;
            }
            let seen = seen.get_or_insert_with(HashSet::new);
            if !seen.insert(uuid(r)) {
                parent_id = ids.get(uuid(r)).map_or(Value::Null, |n| json!(n));
                break;
            }
            cursor = parent(r);
        }
        let logical = match e.get("logicalParentUuid") {
            None => None,
            Some(Value::Null) => Some(Value::Null),
            Some(v) => Some(
                v.as_str()
                    .and_then(|s| ids.get(s))
                    .map_or(Value::Null, |n| json!(n)),
            ),
        };

        // SDK 0.3.358 `qJe` then `F4`'s spread: `{...S, ...U4, sessionId,
        // requestSessionId, forkedFrom, ...nP, remaps…, uuid, parentUuid,
        // logicalParentUuid, timestamp}`. A key the entry lacks lands where
        // its spread first writes it: an undated last entry's `timestamp`
        // comes last (it came before `isSidechain` up to 0.3.352).
        let mut de = (*e).clone();
        // `W4` has set every row's `parentUuid` by now: the key comes after
        // the row's own ones where it had none.
        de.entry("parentUuid").or_insert(Value::Null);
        if is_system(e, "model_refusal_fallback") {
            de.insert("neutralizedByFork".into(), Value::Bool(true));
        }
        de.insert("isSidechain".into(), Value::Bool(false));
        de.insert("sessionId".into(), json!(fork_id));
        match request_session_id(e) {
            Some(s) => {
                de.insert("requestSessionId".into(), json!(s));
            }
            None => {
                de.shift_remove("requestSessionId");
            }
        }
        de.insert(
            "forkedFrom".into(),
            json!({"sessionId": sid, "messageUuid": uuid(e)}),
        );
        for k in RESET_KEYS {
            de.shift_remove(k);
        }
        if let Some(att) = remap_attachment(e, &ids) {
            de.insert("attachment".into(), att);
        }
        if let Some(meta) = remap_compact_metadata(e, &kept_ids) {
            de.insert("compactMetadata".into(), meta);
        }
        if let Some((key, voice)) = remap_voice(e, &ids) {
            de.insert(key.into(), voice);
        }
        if let Some(new_source) = source_uuid(e).and_then(|s| ids.get(s)) {
            if ty(e) == Some("attachment") {
                let mut att = e
                    .get("attachment")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                att.insert("source_uuid".into(), json!(new_source));
                de.insert("attachment".into(), Value::Object(att));
            } else {
                // `Kz`: `fold: {...fold, command: {...command, source_uuid}}`.
                let mut command = queued_command(e).cloned().unwrap_or_default();
                command.insert("source_uuid".into(), json!(new_source));
                let mut fold = e
                    .get("fold")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                fold.insert("command".into(), Value::Object(command));
                de.insert("fold".into(), Value::Object(fold));
            }
        }
        de.insert("uuid".into(), json!(ids[uuid(e)]));
        de.insert("parentUuid".into(), parent_id);
        match logical {
            Some(v) => {
                de.insert("logicalParentUuid".into(), v);
            }
            None => {
                de.shift_remove("logicalParentUuid");
            }
        }
        if n == kept.len() - 1 {
            de.insert("timestamp".into(), json!(now));
        }
        out.push(Value::Object(de));
    }
    if !loaded.content_replacements.is_empty() {
        out.push(json!({"type": "content-replacement", "sessionId": fork_id,
                        "replacements": loaded.content_replacements, "uuid": new_uuid(), "timestamp": now}));
    }
    if let Some(atis) = &loaded.atis_latch {
        out.push(json!({"type": "atis-latch", "sessionId": fork_id, "atis": atis}));
    }
    if let Some(tools) = &loaded.tools_used {
        let mut line = json!({"type": "tools-used", "sessionId": fork_id, "tools": tools});
        if let Some(stated) = &loaded.tools_stated {
            line["stated"] = json!(stated);
        }
        out.push(line);
    }
    out.extend(data_flow::trailers(
        loaded.data_flow.as_ref(),
        loaded.derived_from.as_deref(),
        &loaded.transcript,
        sid,
        &fork_id,
    ));
    if let Some(cwd) = &loaded.relocated_cwd {
        out.push(json!({"type": "relocated", "sessionId": fork_id, "relocatedCwd": cwd}));
    }
    out.extend(loaded.marks.after(&fork_id, &ids));
    let title = match req
        .title
        .map(claudius_agent::js::trim)
        .filter(|t| !t.is_empty())
    {
        Some(t) => t.to_owned(),
        None => {
            let derived = derive_title();
            let base = if derived.is_empty() {
                "Forked session"
            } else {
                derived.as_str()
            };
            format!("{base} (fork)")
        }
    };
    out.push(
        json!({"type": "custom-title", "sessionId": fork_id, "customTitle": title,
                    "uuid": new_uuid(), "timestamp": now}),
    );
    Ok((out, fork_id))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use crate::sessions_store::fork_text;

    const S: &str = "0b1e2a3c-4d5e-4f60-8a7b-9c0d1e2f3a4b";

    /// Rows a, b, c, d in a chain, b holding `odd`; forked up to `at`.
    fn fork(odd: &str, at: Option<&str>) -> anyhow::Result<String> {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(format!("{S}.jsonl"));
        let row = |ty: &str, id: &str, parent: &str, odd: &str| {
            format!(
                r#"{{"type":"{ty}","uuid":"{id}","parentUuid":{parent},"sessionId":"{S}","odd":{odd},"message":{{"role":"{ty}","content":"{id}"}}}}"#
            )
        };
        let rows = [
            row("user", "a", "null", "0"),
            row("assistant", "b", r#""a""#, odd),
            row("user", "c", r#""b""#, "0"),
            row("assistant", "d", r#""c""#, "0"),
        ];
        fork_text(&file, rows.join("\n").as_bytes(), S, at, Some("t")).map(|(text, _)| text)
    }

    fn nested(n: usize) -> String {
        format!("{}1{}", "[".repeat(n), "]".repeat(n))
    }

    /// GF152: the copy on disk keeps the row, with its value as the SDK
    /// writes it: whole nesting, `null` for JS `Infinity`, and U+FFFD for a
    /// lone surrogate (0.3.352's `vp`).
    #[test]
    fn a_copy_keeps_rows_only_v8_reads() {
        for (odd, want) in [
            (nested(200), nested(200)),
            ("1e400".into(), "null".into()),
            (r#""x \ud83d y""#.into(), "\"x \u{fffd} y\"".into()),
        ] {
            let text = fork(&odd, None).unwrap();
            let rows: Vec<&str> = text.lines().filter(|l| l.contains("\"odd\"")).collect();
            assert_eq!(rows.len(), 4, "{odd:.20}");
            assert!(rows[1].contains(&format!("\"odd\":{want},")), "{}", rows[1]);
        }
    }

    /// GF155: the rows other rows name are the fork's own (0.3.358's `zG` and
    /// `jG`). A name that isn't a copied row's stays, except in a
    /// `deferred_tools_record`'s list.
    #[test]
    fn names_of_rows_are_the_forks_own() {
        let att = |fields: Value| json!({"type": "attachment", "attachment": fields});
        for (row, at, want) in [
            (
                att(json!({"type": "hook_additional_context", "answersRow": "a"})),
                "/attachment/answersRow",
                json!("A"),
            ),
            (
                att(json!({"type": "attachment_answer", "rowUuid": "a"})),
                "/attachment/rowUuid",
                json!("A"),
            ),
            (
                att(json!({"type": "blocked_prompts_withdrawn", "prompts": ["a", "zz", 5]})),
                "/attachment/prompts",
                json!(["A", "zz", 5]),
            ),
            (
                att(json!({"type": "blocked_prompts_withdrawn", "rest": ["a"]})),
                "/attachment/rest",
                json!(["A"]),
            ),
            (
                att(json!({"type": "opened_file_in_ide", "promptUuid": "a"})),
                "/attachment/promptUuid",
                json!("A"),
            ),
            (
                att(json!({"type": "message_sent_at", "promptUuid": "zz"})),
                "/attachment/promptUuid",
                json!("zz"),
            ),
            (
                att(json!({"type": "prompt_as_file", "promptUuid": "a"})),
                "/attachment/promptUuid",
                json!("A"),
            ),
            (
                att(
                    json!({"type": "deferred_tools_record", "nameOnlyAnnouncements": ["a", "zz", 5]}),
                ),
                "/attachment/nameOnlyAnnouncements",
                json!(["A"]),
            ),
            (
                att(json!({"type": "deferred_tools_record", "nameOnlyAnnouncements": "a"})),
                "/attachment/nameOnlyAnnouncements",
                json!("A"),
            ),
            (
                att(json!({"type": "something_else", "promptUuid": "a"})),
                "/attachment/promptUuid",
                json!("a"),
            ),
            (
                json!({"type": "user", "origin": {"kind": "voice-call", "requestUuid": "a", "inReplyToUuid": "zz"}, "spokenOnCall": {"lineUuids": ["a"]}}),
                "/origin/requestUuid",
                json!("A"),
            ),
            (
                json!({"type": "user", "origin": {"kind": "voice-call"}, "spokenOnCall": {"lineUuids": ["a"]}}),
                "/spokenOnCall/lineUuids",
                json!(["a"]),
            ),
            (
                json!({"type": "user", "origin": {"kind": "human", "requestUuid": "a"}}),
                "/origin/requestUuid",
                json!("a"),
            ),
            (
                json!({"type": "assistant", "spokenOnCall": {"lineUuids": ["a", "", "zz", 5]}}),
                "/spokenOnCall/lineUuids",
                json!(["A", "zz"]),
            ),
            (
                json!({"type": "assistant", "spokenOnCall": {"lineUuids": ["", 5]}}),
                "/spokenOnCall/lineUuids",
                json!(["", 5]),
            ),
        ] {
            let mut row = row;
            row["uuid"] = json!("b");
            row["parentUuid"] = json!("a");
            let first = json!({"type": "user", "uuid": "a", "parentUuid": null, "message": {"content": "a"}});
            let file = std::path::Path::new("/none/x.jsonl");
            let (text, _) = fork_text(
                file,
                format!("{first}\n{row}").as_bytes(),
                S,
                None,
                Some("t"),
            )
            .unwrap();
            let rows: Vec<Value> = text
                .lines()
                .filter(|l| l.contains("forkedFrom"))
                .map(|l| serde_json::from_str(l).unwrap())
                .collect();
            let new = rows[0]["uuid"].as_str().unwrap();
            let got = rows[1].pointer(at).unwrap().to_string().replace(new, "A");
            assert_eq!(got, want.to_string(), "{row}");
        }
    }

    /// Past the depth that is read whole, a fork fails instead of writing a
    /// copy with a part missing; one that leaves the row out still works.
    #[test]
    fn a_row_nested_too_deeply_is_never_half_copied() {
        let odd = nested(100_000);
        let err = fork(&odd, None).unwrap_err().to_string();
        assert!(err.contains("nested too deeply"), "{err}");
        assert!(fork(&odd, Some("a")).is_ok());
    }
}
