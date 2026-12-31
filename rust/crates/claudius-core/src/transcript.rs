//! Transcript reconstruction — port of the SDK's `getSessionMessages`
//! pipeline (SDK 0.3.299 minified names in brackets, so the next bump can be
//! diffed function-by-function; checked against 0.3.312, whose only changes
//! here are one more interrupt text in `AD` and `taskKind` in `dE`):
//!
//! 1. parse entries + queued-command delivery bookkeeping   [`xve`/`aU`/`lU`]
//! 2. resolve the main chain root→leaf (compact relinks)    [`Pu`]
//! 3. splice parallel tool-call siblings back in            [`Ove`]
//! 4. collect trailing queued commands after the leaf       [`Mve`]
//! 5. local-command / queued-command synthesis              [`SA`/`Pve`/`kve`/`Ive`/`Dve`]
//! 6. filter + map to `SessionMessage`                      [`Lve`/`EA`]
//!
//! Checked against 0.3.327 (its names: `VMe`/`xB`/`kB`, `Bp` + `qMe`, `eNe`,
//! `GT`/`ZMe`/`YMe`/`JMe`/`XMe`, `QMe`/`WT`), which adds: `ep`'s voice-call
//! rewrite at line parse ([`voice_call`]); `zz`, a voice-call `fold.command`
//! as a queued command ([`queued_field`]); `voice-call` as a kind that keeps
//! `isMeta` visible (`NLe`); trailing non-messages grouped under their raw
//! and their relinked parent (`eNe`, 0.3.323); `tool_result_meta` (`WT`);
//! two interrupt texts (`AF`).
//!
//! The chain (steps 2 and 3) checked against 0.3.358 (`od`, `xI`), which
//! adds the rules in [`crate::chain_rules`]: late tool results, results a
//! compaction overtook, and ids reused after one.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use claudius_agent::js;
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::chain_rules::{self, Turn};

pub type Obj = Map<String, Value>;

static RUN_ID_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_.:-]{1,128}$").unwrap());

/// `MG` (0.3.358; 0.3.312 `aL`, 0.3.327 `AF`) — synthetic tool_result /
/// user texts that count as a "reply". 0.3.312 added the second one (a
/// subagent cut off by the session's end), 0.3.322 the fourth, 0.3.327 the
/// third, and 0.3.352 the unsettled auto-mode permission.
pub(crate) const INTERRUPT_PREFIXES: &[&str] = &[
    "[Request interrupted by user]",
    "[Request interrupted: the session ended before this agent finished. Nobody asked it to stop.]",
    "[This turn ended before it finished.]",
    "[Agent call interrupted: the process running this conversation stopped before this agent finished, so it returned no result. Nobody asked it to stop.]",
    "[Request interrupted by user for tool use]",
    "[Tool call did not complete: the turn was ended to deliver the message that follows. Nothing refused it; re-run it if still needed.]",
    "[Tool call interrupted: the session ended before this call's result was recorded, so its outcome is unknown. Check whether it took effect before relying on it or running it again.]",
    "[Tool call result not in this copy: this session was copied from another session before that session recorded this call's result. The call may have finished there, may still be running there, or may never have run. Check whether it took effect before relying on it or running it again.]",
    "The user doesn't want to take this action right now. STOP what you are doing and wait for the user to tell you how to proceed.",
    "Permission for this action was not settled: auto mode flagged it, and a new message ended the turn. The action did not run, and the user did not decline it. In auto mode, a re-run is judged again.",
    "[Tool call skipped: the turn was stopped before this call ran, by the check whose denial is on another call in this batch. Nothing refused this call and it had no effects; re-run it if still needed.]",
    "[Tool call skipped: the turn ended to deliver the message that follows before this call ran. Nothing refused it; re-run it if still needed.]",
];

// ---------- small accessors ----------

pub(crate) fn s<'a>(o: &'a Obj, k: &str) -> Option<&'a str> {
    o.get(k).and_then(Value::as_str)
}
pub(crate) fn uuid(o: &Obj) -> &str {
    s(o, "uuid").unwrap_or_default()
}
pub(crate) fn ty(o: &Obj) -> Option<&str> {
    s(o, "type")
}
pub(crate) fn is_true(o: &Obj, k: &str) -> bool {
    o.get(k) == Some(&Value::Bool(true))
}
/// JS truthiness for a field.
pub(crate) fn truthy(o: &Obj, k: &str) -> bool {
    o.get(k).is_some_and(claudius_agent::js::truthy)
}
fn parent(o: &Obj) -> Option<&str> {
    s(o, "parentUuid").filter(|p| !p.is_empty())
}
pub(crate) fn is_turn(o: &Obj) -> bool {
    matches!(ty(o), Some("user" | "assistant"))
}
fn ts(o: &Obj) -> &str {
    s(o, "timestamp").unwrap_or("")
}

/// `Tm` — assistant `message.id`.
fn msg_id(o: &Obj) -> Option<&str> {
    if ty(o) != Some("assistant") {
        return None;
    }
    o.get("message")?.get("id")?.as_str()
}

/// `ku` — string fields of content blocks of a given type.
fn block_ids<'a>(o: &'a Obj, block_type: &str, field: &str) -> Vec<&'a str> {
    o.get("message")
        .and_then(|m| m.get("content"))
        .and_then(Value::as_array)
        .map(|blocks| {
            blocks
                .iter()
                .filter(|b| b.get("type").and_then(Value::as_str) == Some(block_type))
                .filter_map(|b| b.get(field).and_then(Value::as_str))
                .collect()
        })
        .unwrap_or_default()
}

/// `cU` — a user tool_result entry with a parent.
fn is_tool_result_user(o: &Obj) -> bool {
    ty(o) == Some("user")
        && parent(o).is_some()
        && o.get("message")
            .and_then(|m| m.get("content"))
            .and_then(Value::as_array)
            .is_some_and(|c| {
                c.iter()
                    .any(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"))
            })
}

/// `vD` — synthetic interrupt/denial user message.
fn is_interrupt_user(o: &Obj) -> bool {
    if ty(o) != Some("user") {
        return false;
    }
    let starts = |t: &str| INTERRUPT_PREFIXES.iter().any(|p| t.starts_with(p));
    match o.get("message").and_then(|m| m.get("content")) {
        Some(Value::String(t)) => starts(t),
        Some(Value::Array(blocks)) => {
            !blocks.is_empty()
                && blocks.iter().all(|b| {
                    let text = match b.get("type").and_then(Value::as_str) {
                        Some("text") => b.get("text").and_then(Value::as_str),
                        Some("tool_result") if b.get("is_error") == Some(&Value::Bool(true)) => {
                            b.get("content").and_then(Value::as_str)
                        }
                        _ => None,
                    };
                    text.is_some_and(starts)
                })
        }
        _ => false,
    }
}

/// `AN` — string field of a `queued_command` attachment. The delivery
/// bookkeeping (`xB`) asks it of `{type, uuid, attachment}` only, so a
/// voice-call `fold.command` never counts there (see [`queued_field`]).
pub(crate) fn queued_attr<'a>(o: &'a Obj, field: &str) -> Option<&'a str> {
    if ty(o) != Some("attachment") {
        return None;
    }
    let a = o.get("attachment")?.as_object()?;
    if a.get("type").and_then(Value::as_str) != Some("queued_command") {
        return None;
    }
    a.get(field)
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty())
}

/// `Bz` over `zz` (0.3.327) — string field of the queued command an entry
/// carries: a `queued_command` attachment, or a `voice_call_talk` system
/// entry's object `fold.command` (one `ep` left as it is). The delivery
/// verdicts (`JMe`) read whole entries through it.
pub(crate) fn queued_field<'a>(o: &'a Obj, field: &str) -> Option<&'a str> {
    if ty(o) == Some("system") && s(o, "subtype") == Some("voice_call_talk") {
        return o
            .get("fold")?
            .as_object()?
            .get("command")?
            .as_object()?
            .get(field)
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty());
    }
    queued_attr(o, field)
}

/// `NLe` with `udsInboxEnabled` (0.3.327; `pA` before): the origin kinds
/// that keep an `isMeta` entry visible. 0.3.327 adds `voice-call`.
pub(crate) const META_ORIGIN_KINDS: &[&str] = &[
    "channel",
    "observer",
    "observer-activity",
    "slack-ping",
    "voice-call",
    "peer",
];

/// `pA` / `FT` — origins that keep an `isMeta` entry visible.
pub(crate) fn origin_keeps_meta(origin: Option<&Value>) -> bool {
    origin
        .and_then(|o| o.get("kind"))
        .and_then(Value::as_str)
        .is_some_and(|k| META_ORIGIN_KINDS.contains(&k))
}

/// `ep` (0.3.327) — a voice-call talk line is read as the entry it stands
/// for: a `system` / `voice_call_talk` entry with a string `content` and an
/// object `origin` of kind `voice-call`. Without a `fold` it is the user's
/// turn (`blocks` as the content when it's an array); with an object
/// `fold.command` it is a `queued_command` attachment built from that
/// command. Any other line is kept as it is. The keys go as the SDK's
/// spreads leave them: a key already present keeps its place.
pub(crate) fn voice_call(e: Obj) -> Obj {
    if ty(&e) != Some("system") || s(&e, "subtype") != Some("voice_call_talk") {
        return e;
    }
    let voice = e
        .get("origin")
        .and_then(Value::as_object)
        .is_some_and(|o| o.get("kind").and_then(Value::as_str) == Some("voice-call"));
    if !e.get("content").is_some_and(Value::is_string) || !voice {
        return e;
    }
    // `{a, b, ...rest} = o`: `o` without those keys, in order.
    let rest = |o: &Obj, drop: &[&str]| -> Obj {
        o.iter()
            .filter(|(k, _)| !drop.contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    };
    let content = match e.get("blocks") {
        Some(b @ Value::Array(_)) => b.clone(),
        _ => e.get("content").cloned().unwrap_or(Value::Null),
    };
    let a = rest(
        &e,
        &["subtype", "level", "msgV", "content", "blocks", "fold"],
    );
    let Some(fold) = e.get("fold") else {
        // `{...a, type: "user", message: {role: "user", content}}`
        let mut out = a;
        out.insert("type".into(), json!("user"));
        out.insert(
            "message".into(),
            json!({"role": "user", "content": content}),
        );
        return out;
    };
    let Some((fold, command)) = fold
        .as_object()
        .and_then(|f| Some((f, f.get("command")?.as_object()?)))
    else {
        return e;
    };
    // `{...fold without command, ...a without isMeta / origin, type,
    // attachment: {...command, type, prompt, origin}}`
    let mut out = rest(fold, &["command"]);
    out.extend(rest(&a, &["isMeta", "origin"]));
    out.insert("type".into(), json!("attachment"));
    let mut att = command.clone();
    att.insert("type".into(), json!("queued_command"));
    att.insert("prompt".into(), content);
    att.insert(
        "origin".into(),
        a.get("origin").cloned().unwrap_or(Value::Null),
    );
    out.insert("attachment".into(), Value::Object(att));
    out
}

/// `qc`
fn valid_run_id(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str)
        .filter(|s| RUN_ID_RE.is_match(s))
        .map(str::to_owned)
}

/// `Number.isInteger(v)` for a JSON value.
fn js_integer(v: Option<&Value>) -> Option<f64> {
    v?.as_f64().filter(|x| x.is_finite() && x.fract() == 0.0)
}

/// `Number.isSafeInteger(v)` for a JSON value.
fn js_safe_integer(v: Option<&Value>) -> Option<f64> {
    js_integer(v).filter(|x| x.abs() <= 9_007_199_254_740_991.0)
}

/// `fk` (0.3.358; 0.3.312 `yb`) — normalize a task-notification origin:
/// `taskKind` only when it's exactly `"mcp-task"`, a valid `runId`, and the
/// validated `failure` / `mcpTask` / `turnLimit` / `noReportNote`.
fn normalize_origin(origin: &Value) -> Value {
    if origin.get("kind").and_then(Value::as_str) != Some("task-notification") {
        return origin.clone();
    }
    let mut m = Obj::new();
    m.insert("kind".into(), json!("task-notification"));
    for k in ["subkind", "fireReason"] {
        if let Some(v) = origin.get(k) {
            m.insert(k.into(), v.clone());
        }
    }
    if origin.get("sentBySession") == Some(&Value::Bool(true)) {
        m.insert("sentBySession".into(), json!(true));
    }
    if let Some(v) = origin.get("producer") {
        m.insert("producer".into(), v.clone());
    }
    if let Some(r) = valid_run_id(origin.get("runId")) {
        m.insert("runId".into(), json!(r));
    }
    // `PW`
    let failure = origin.get("failure");
    if let (Some(Value::String(msg)), Some(Value::String(details))) =
        (js::prop(failure, "message"), js::prop(failure, "details"))
    {
        m.insert(
            "failure".into(),
            json!({"message": msg, "details": details}),
        );
    }
    if origin.get("taskKind").and_then(Value::as_str) == Some("mcp-task") {
        m.insert("taskKind".into(), json!("mcp-task"));
    }
    let task = origin.get("mcpTask");
    if let Some(Value::String(d)) = js::prop(task, "description") {
        let mut t = Obj::new();
        t.insert("description".into(), json!(d));
        if let Some(Value::String(r)) = js::prop(task, "reason") {
            t.insert("reason".into(), json!(r));
        }
        m.insert("mcpTask".into(), Value::Object(t));
    }
    let limit = origin.get("turnLimit");
    if let (Some(Value::String(note)), Some(turns)) = (
        js::prop(limit, "note"),
        js::prop(limit, "turns").filter(|t| js_integer(Some(t)).is_some()),
    ) {
        m.insert("turnLimit".into(), json!({"turns": turns, "note": note}));
    }
    if let Some(Value::String(n)) = origin.get("noReportNote") {
        m.insert("noReportNote".into(), json!(n));
    }
    Value::Object(m)
}

// ---------- 1. parse + delivery bookkeeping ----------

#[derive(Clone, Default)]
pub(crate) struct Delivery {
    counts: HashMap<String, i64>,
    copies: HashMap<String, String>,
    mixed: HashSet<String>,
    delivery_copies: Vec<(String, Vec<String>)>,
    delivery_copy_uuids: HashSet<String>,
}

impl Delivery {
    /// `aU`
    pub(crate) fn observe(&mut self, e: &Obj) {
        if ty(e) == Some("queue-operation")
            && s(e, "operation") == Some("remove")
            && s(e, "reason") == Some("absorbed_mid_turn")
        {
            let key = match (e.get("deliveryId"), e.get("commandUuid")) {
                (Some(Value::String(d)), _) if !d.is_empty() => Some(format!("delivery:{d}")),
                (_, Some(Value::String(c))) => Some(format!("uuid:{c}")),
                _ => None,
            };
            if (e.get("deliveryId").is_some_and(Value::is_string)
                || e.get("commandUuid").is_some_and(Value::is_string))
                && let Some(k) = key
            {
                *self.counts.entry(k).or_default() += 1;
            }
            return;
        }
        if !(e.get("type").is_some_and(Value::is_string)
            && e.get("uuid").is_some_and(Value::is_string))
        {
            return;
        }
        if let Some(d) = queued_attr(e, "delivery_id") {
            let u = uuid(e).to_owned();
            if self.delivery_copy_uuids.insert(u.clone()) {
                let key = format!("delivery:{d}");
                match self.delivery_copies.iter_mut().find(|(k, _)| *k == key) {
                    Some((_, v)) => v.push(u),
                    None => self.delivery_copies.push((key, vec![u])),
                }
            }
            return;
        }
        let Some(src) = queued_attr(e, "source_uuid") else {
            return;
        };
        // `JSON.stringify(e.attachment)`: copies compare as JS prints them
        // (`1.0` is `1`, array-index keys first).
        let body = claudius_agent::js::stringify(e.get("attachment").unwrap_or(&Value::Null));
        match self.copies.get(src) {
            None => {
                self.copies.insert(src.to_owned(), body);
            }
            Some(prev) if *prev != body => {
                self.mixed.insert(src.to_owned());
            }
            _ => {}
        }
    }

    /// `lU`
    pub(crate) fn finish(&self) -> HashMap<String, i64> {
        let mut counts = self.counts.clone();
        for m in &self.mixed {
            counts.remove(&format!("uuid:{m}"));
        }
        for (key, uuids) in &self.delivery_copies {
            let r = counts.get(key).copied().unwrap_or(0).max(0) as usize;
            for u in &uuids[uuids.len().saturating_sub(r)..] {
                counts.insert(format!("entry:{u}"), 1);
            }
        }
        counts
    }
}

/// `JSON.parse(line)` for a transcript line ([`js::read`]), or `None` where
/// it throws. A row the SDK reads is never dropped, since that would hide
/// all the history above it.
///
/// [`js::read`]: claudius_agent::js::read
pub(crate) fn read_line(line: &str) -> Option<Value> {
    claudius_agent::js::read(line).ok().map(|read| read.value)
}

pub struct Parsed {
    pub entries: Vec<Obj>,
    delivered: HashMap<String, i64>,
}

/// `xve` (0.3.327 `VMe`, each line through [`voice_call`] first)
pub fn parse(text: &str) -> Parsed {
    let mut entries = Vec::new();
    let mut d = Delivery::default();
    for line in text.split('\n') {
        let line = line.trim_start_matches(|c: char| (c as u32) <= 32);
        if line.is_empty() {
            continue;
        }
        let Some(Value::Object(o)) = read_line(line) else {
            continue;
        };
        let o = voice_call(o);
        if matches!(
            ty(&o),
            Some("user" | "assistant" | "progress" | "system" | "attachment")
        ) && o.get("uuid").is_some_and(Value::is_string)
        {
            entries.push(o.clone());
        }
        d.observe(&o);
    }
    Parsed {
        entries,
        delivered: d.finish(),
    }
}

// ---------- 2. chain ----------

/// Insertion-ordered uuid → entry map (JS `Map` semantics).
struct OrderedMap {
    order: Vec<String>,
    map: HashMap<String, Obj>,
}

impl OrderedMap {
    fn get(&self, k: &str) -> Option<&Obj> {
        self.map.get(k)
    }
    fn values(&self) -> impl Iterator<Item = &Obj> {
        self.order.iter().filter_map(|k| self.map.get(k))
    }
}

pub struct Chain {
    pub messages: Vec<Obj>,
    pub leaf: Option<Obj>,
    /// `found.terminal`: the main-chain terminal whose walk reached the
    /// leaf. `None` when the leaf came from the roots fallback.
    pub terminal: Option<Obj>,
    /// `found.relinked` (0.3.327): uuid → entry after the compact relinks.
    /// Empty without a leaf (the SDK leaves it unset then).
    pub relinked: HashMap<String, Obj>,
}

/// `WG`: a compaction that kept no messages.
fn is_restart(o: &Obj) -> bool {
    ty(o) == Some("system")
        && s(o, "subtype") == Some("compact_boundary")
        && chain_rules::keeps_nothing(o.get("compactMetadata"))
}

/// What `Gc` reads of an entry.
pub(crate) fn link(o: &Obj) -> chain_rules::Link<'_> {
    chain_rules::Link {
        restart: is_restart(o),
        parent: parent(o),
        source: s(o, "sourceToolAssistantUUID"),
        timestamp: ts(o),
    }
}

/// The entry as `od`'s ranking reads it (see [`chain_rules::ranks`]).
fn turn(o: &Obj) -> Option<Turn<'_>> {
    if truthy(o, "isSidechain") || truthy(o, "teamName") {
        return None;
    }
    match ty(o) {
        Some("user") if !truthy(o, "isMeta") || o.contains_key("wakeupText") => Some(Turn::Prompt),
        Some("assistant") if s(o, "madeBy") == Some("model") => Some(Turn::Model(msg_id(o))),
        _ => None,
    }
}

fn tags_along(o: &Obj) -> bool {
    chain_rules::tags_along(
        ty(o) == Some("attachment"),
        s(o, "subtype").is_some_and(|t| chain_rules::TAGGING_SUBTYPES.contains(&t)),
        s(o, "rowSource") == Some("harness"),
        o.contains_key("promptSource"),
    )
}

/// `{...e, parentUuid: v}`, a missing `v` (`undefined`) as no key: it then
/// compares like a `parentUuid` the entry never had.
fn set_parent(e: &mut Obj, v: Option<Value>) {
    match v {
        Some(v) => {
            e.insert("parentUuid".into(), v);
        }
        None => {
            e.shift_remove("parentUuid");
        }
    }
}

/// `Pu` + `Ove` (0.3.358 `od` + `xI`)
pub fn resolve_chain(entries: &[Obj]) -> Chain {
    let mut n = OrderedMap {
        order: Vec::new(),
        map: HashMap::new(),
    };
    for e in entries {
        let id = uuid(e).to_owned();
        if !n.map.contains_key(&id) {
            n.order.push(id.clone());
        }
        n.map.insert(id, e.clone());
    }

    // `Gc`, then the compact-boundary relinks. `moved`: the uuids whose
    // entry either replaced (`od` tells them by object identity).
    let mut moved: HashSet<String> = HashSet::new();
    for i in chain_rules::overtaken(n.values().map(link)) {
        let (before, id) = (n.order[i - 1].clone(), n.order[i].clone());
        set_parent(n.map.get_mut(&id).unwrap(), Some(Value::String(before)));
        moved.insert(id);
    }
    let boundaries: Vec<Obj> = n
        .values()
        .filter(|e| ty(e) == Some("system") && s(e, "subtype") == Some("compact_boundary"))
        .cloned()
        .collect();
    for b in boundaries {
        let meta = b.get("compactMetadata");
        // Deliberate difference: the SDK's `Bp` throws (a TypeError, so the
        // whole read or fork fails) on a truthy `preservedMessages` without an
        // array `uuids` (`5`, `"x"`, `true`, `[]`, `{}`, `{"uuids":"abc"}`).
        // The CLI never writes one; here a non-object falls to
        // `preservedSegment` and an object without uuids is skipped.
        if let Some(pm) = meta
            .and_then(|m| m.get("preservedMessages"))
            .filter(|v| v.is_object())
        {
            // A uuid that isn't a string is in no entry, so it skips the
            // boundary like a missing one (`b.uuids.some(w => !n.has(w))`).
            let uuids: Vec<String> = pm
                .get("uuids")
                .and_then(Value::as_array)
                .and_then(|a| {
                    a.iter()
                        .map(|v| v.as_str().map(str::to_owned))
                        .collect::<Option<_>>()
                })
                .unwrap_or_default();
            if uuids.is_empty() || uuids.iter().any(|u| !n.map.contains_key(u)) {
                continue;
            }
            // A missing `anchorUuid` is `undefined`: it matches only an
            // entry without a `parentUuid`, never a `null` one.
            let anchor = pm.get("anchorUuid").cloned();
            let mut prev = anchor.clone();
            for u in &uuids {
                set_parent(n.map.get_mut(u).unwrap(), prev);
                moved.insert(u.clone());
                prev = Some(Value::String(u.clone()));
            }
            let (first, last) = (uuids[0].clone(), uuids.last().unwrap().clone());
            for id in n.order.clone() {
                let e = n.map.get_mut(&id).unwrap();
                if e.get("parentUuid") == anchor.as_ref() && id != first {
                    e.insert("parentUuid".into(), json!(last));
                    moved.insert(id);
                }
            }
        } else if let Some(seg) = meta
            .and_then(|m| m.get("preservedSegment"))
            .filter(|v| v.is_object())
        {
            let head = seg
                .get("headUuid")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let anchor = seg.get("anchorUuid").cloned();
            let tail = seg.get("tailUuid").cloned();
            if let Some(h) = &head
                && let Some(e) = n.map.get_mut(h)
            {
                set_parent(e, anchor.clone());
                moved.insert(h.clone());
            }
            for id in n.order.clone() {
                let e = n.map.get_mut(&id).unwrap();
                if e.get("parentUuid") == anchor.as_ref() && Some(&id) != head.as_ref() {
                    set_parent(e, tail.clone());
                    moved.insert(id);
                }
            }
        }
    }

    let slots: HashMap<&str, usize> = n
        .order
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();
    let mut last_copy = vec![0; n.order.len()];
    for (i, e) in entries.iter().enumerate() {
        last_copy[slots[uuid(e)]] = i;
    }
    let ranks = chain_rules::ranks(
        n.order.len(),
        entries.iter().enumerate().map(|(i, e)| {
            let slot = slots[uuid(e)];
            chain_rules::Row {
                slot,
                parent: s(e, "parentUuid").and_then(|p| slots.get(p).copied()),
                untouched: last_copy[slot] == i && !moved.contains(uuid(e)),
                tool_result: is_tool_result_user(e),
                tags_along: tags_along(e),
                turn: turn(e),
                timestamp: ts(e),
            }
        }),
        |slot| ts(&entries[last_copy[slot]]),
    );
    let rank_of = |e: &Obj| ranks[slots[uuid(e)]];
    let is_main = |e: &Obj| {
        !truthy(e, "isSidechain")
            && !truthy(e, "teamName")
            && ty(e) != Some("progress")
            && !(ty(e) == Some("attachment")
                && e.get("attachment")
                    .and_then(|a| a.get("type"))
                    .and_then(Value::as_str)
                    == Some("fork_briefing"))
    };
    let all_parents: HashSet<&str> = n.values().filter_map(parent).collect();
    let roots: Vec<&Obj> = n
        .values()
        .filter(|e| !all_parents.contains(uuid(e)))
        .collect();
    let main_parents: HashSet<&str> = n
        .values()
        .filter(|e| is_main(e))
        .filter_map(parent)
        .collect();
    let mut terminals: Vec<&Obj> = n
        .values()
        .filter(|e| is_main(e) && !main_parents.contains(uuid(e)))
        .collect();
    terminals.sort_by_key(|e| std::cmp::Reverse(rank_of(e)));

    let mut dead: HashSet<String> = HashSet::new();
    let mut found: Option<Obj> = None;
    let mut terminal: Option<Obj> = None;
    for t in terminals {
        let mut walked = Vec::new();
        let mut local = HashSet::new();
        let mut cur = Some(t);
        while let Some(c) = cur {
            let id = uuid(c).to_owned();
            if dead.contains(&id) || local.contains(&id) {
                break;
            }
            if is_turn(c) {
                found = Some(c.clone());
                terminal = Some(t.clone());
                break;
            }
            local.insert(id.clone());
            walked.push(id);
            cur = parent(c).and_then(|p| n.get(p));
        }
        if found.is_some() {
            break;
        }
        dead.extend(walked);
    }
    let leaf = match found {
        Some(l) => l,
        None => {
            let mut cands: Vec<&Obj> = Vec::new();
            for r in &roots {
                let mut cur = Some(*r);
                let mut seen = HashSet::new();
                while let Some(c) = cur {
                    if !seen.insert(uuid(c).to_owned()) {
                        break;
                    }
                    if is_turn(c) {
                        cands.push(c);
                        break;
                    }
                    cur = parent(c).and_then(|p| n.get(p));
                }
            }
            if cands.is_empty() {
                return Chain {
                    messages: vec![],
                    leaf: None,
                    terminal: None,
                    relinked: HashMap::new(),
                };
            }
            let clean: Vec<&Obj> = cands
                .iter()
                .copied()
                .filter(|e| {
                    !truthy(e, "isSidechain") && !truthy(e, "teamName") && !truthy(e, "isMeta")
                })
                .collect();
            let pool = if clean.is_empty() { cands } else { clean };
            // The highest rank, the first of equal ones.
            let mut best = pool[0];
            for e in &pool[1..] {
                if rank_of(e) > rank_of(best) {
                    best = e;
                }
            }
            best.clone()
        }
    };

    let mut chain = Vec::new();
    let mut visited: HashSet<String> = HashSet::new();
    let mut cur = n.get(uuid(&leaf)).cloned();
    while let Some(c) = cur {
        if !visited.insert(uuid(&c).to_owned()) {
            break;
        }
        cur = parent(&c).and_then(|p| n.get(p)).cloned();
        chain.push(c);
    }
    chain.reverse();
    let messages = splice_parallel(&n, chain, &mut visited);
    Chain {
        messages,
        leaf: Some(leaf),
        terminal,
        relinked: n.map,
    }
}

/// `Ove` — re-insert parallel tool_use siblings / tool_results that the
/// single-parent walk skipped, right after their chain assistant. Message
/// and tool ids count within one compaction (`GG`).
fn splice_parallel(e: &OrderedMap, t: Vec<Obj>, n: &mut HashSet<String>) -> Vec<Obj> {
    let r: Vec<&Obj> = t.iter().filter(|x| ty(x) == Some("assistant")).collect();
    if r.is_empty() {
        return t;
    }
    let scopes: HashMap<&str, u32> = e
        .order
        .iter()
        .map(String::as_str)
        .zip(chain_rules::scopes(e.values().map(is_restart)))
        .collect();
    let scoped = |x: &Obj, id: &str| (scopes[uuid(x)], id.to_owned());
    let msg_key = |x: &Obj| msg_id(x).filter(|c| !c.is_empty()).map(|c| scoped(x, c));
    type Key = (u32, String);
    let mut o: HashMap<Key, String> = HashMap::new(); // message → last chain assistant uuid
    for x in &r {
        if let Some(c) = msg_key(x) {
            o.insert(c, uuid(x).to_owned());
        }
    }
    let mut by_msg: HashMap<Key, Vec<&Obj>> = HashMap::new(); // `s`
    let mut tool_owner: HashMap<Key, Option<&Obj>> = HashMap::new(); // `a`
    let mut results: Vec<&Obj> = Vec::new(); // `l`
    for x in e.values() {
        if let Some(c) = msg_key(x) {
            for id in block_ids(x, "tool_use", "id") {
                let id = scoped(x, id);
                let next = match tool_owner.get(&id) {
                    None => Some(x),
                    Some(Some(prev)) if msg_key(prev).as_ref() == Some(&c) => Some(x),
                    Some(_) => None,
                };
                tool_owner.insert(id, next);
            }
            by_msg.entry(c).or_default().push(x);
        } else if is_tool_result_user(x) {
            results.push(x);
        }
    }
    let same_thread = |a: &Obj, b: &Obj| {
        let side = |o: &Obj| {
            o.get("isSidechain")
                .cloned()
                .filter(|v| !v.is_null())
                .unwrap_or(Value::Bool(false))
        };
        side(a) == side(b) && a.get("agentId") == b.get("agentId")
    };
    let mut edges: Vec<(String, &Obj)> = Vec::new();
    for x in &results {
        let p = parent(x).unwrap_or_default().to_owned();
        edges.push((p.clone(), x));
        if let Some(src) = s(x, "sourceToolAssistantUUID").filter(|v| Some(*v) != parent(x))
            && let Some(c) = e.get(src)
            && same_thread(x, c)
        {
            edges.push((uuid(c).to_owned(), x));
        }
        for id in block_ids(x, "tool_result", "tool_use_id") {
            if let Some(Some(owner)) = tool_owner.get(&scoped(x, id))
                && same_thread(x, owner)
            {
                edges.push((uuid(owner).to_owned(), x));
            }
        }
    }
    // `i` — parent uuid → result children, deduped per (parent, child) edge (`d`).
    let mut child_lists: HashMap<String, Vec<&Obj>> = HashMap::new();
    let mut seen_edges: HashSet<(String, String)> = HashSet::new();
    for (p, c) in edges {
        if seen_edges.insert((p.clone(), uuid(c).to_owned())) {
            child_lists.entry(p).or_default().push(c);
        }
    }

    let mut answered: HashSet<String> = HashSet::new(); // `f`
    for x in &t {
        for id in block_ids(x, "tool_result", "tool_use_id") {
            answered.insert(id.to_owned());
        }
    }
    let file_pos: HashMap<&str, usize> = e
        .order
        .iter()
        .enumerate()
        .map(|(i, k)| (k.as_str(), i))
        .collect();
    let g = |x: &Obj| file_pos.get(uuid(x)).copied().unwrap_or(usize::MAX);

    let mut done: HashSet<Key> = HashSet::new();
    let mut inserts: HashMap<String, Vec<Obj>> = HashMap::new();
    let mut total = 0usize;
    for x in &r {
        let Some(c) = msg_key(x) else { continue };
        if !done.insert(c.clone()) {
            continue;
        }
        let group: Vec<&Obj> = by_msg.get(&c).cloned().unwrap_or_else(|| vec![x]);
        let group_ids: HashSet<&str> = group.iter().map(|g| uuid(g)).collect();
        let mut siblings: Vec<&Obj> = group
            .iter()
            .copied()
            .filter(|d| !n.contains(uuid(d)))
            .collect();
        let (mut direct, mut indirect): (Vec<&Obj>, Vec<&Obj>) = (Vec::new(), Vec::new());
        let mut de: HashSet<&str> = HashSet::new();
        for d in &group {
            for k in child_lists.get(uuid(d)).map(Vec::as_slice).unwrap_or(&[]) {
                if n.contains(uuid(k)) || !de.insert(uuid(k)) {
                    continue;
                }
                if parent(k).is_some_and(|p| group_ids.contains(p)) {
                    direct.push(k);
                } else {
                    indirect.push(k);
                }
            }
        }
        if !indirect.is_empty() {
            let mut covered = answered.clone();
            for k in &direct {
                for id in block_ids(k, "tool_result", "tool_use_id") {
                    covered.insert(id.to_owned());
                }
            }
            indirect.sort_by_key(|k| g(k));
            for k in indirect {
                let ids = block_ids(k, "tool_result", "tool_use_id");
                let wanted = ids.iter().any(|id| {
                    !covered.contains(*id)
                        && matches!(tool_owner.get(&scoped(k, id)), Some(Some(owner)) if group_ids.contains(uuid(owner)))
                });
                if !wanted {
                    continue;
                }
                covered.extend(ids.iter().map(|s| s.to_string()));
                direct.push(k);
            }
        }
        if siblings.is_empty() && direct.is_empty() {
            continue;
        }
        siblings.sort_by(|a, b| ts(a).cmp(ts(b)));
        direct.sort_by(|a, b| ts(a).cmp(ts(b)));
        let out: Vec<Obj> = siblings.into_iter().chain(direct).cloned().collect();
        for d in &out {
            n.insert(uuid(d).to_owned());
        }
        total += out.len();
        inserts.insert(o[&c].clone(), out);
    }
    if total == 0 {
        return t;
    }
    let mut b = Vec::with_capacity(t.len() + total);
    for x in t {
        let extra = inserts.remove(uuid(&x));
        b.push(x);
        if let Some(extra) = extra {
            b.extend(extra);
        }
    }
    b
}

// ---------- 4. trailing queued commands ----------

/// `Mve` (0.3.327 `eNe`): the queued commands hanging off the leaf. Since
/// 0.3.323 a non-message entry is a child of its raw parent and of its
/// parent after the compact relinks (`relinked`), so a queued command
/// anchored on a compaction is found under the preserved tail.
fn trailing_queued(
    e: &[Obj],
    relinked: &HashMap<String, Obj>,
    chain: &[Obj],
    leaf: Option<&Obj>,
) -> Vec<Obj> {
    let Some(leaf) = leaf else { return vec![] };
    let mut kids: HashMap<&str, Vec<&Obj>> = HashMap::new();
    for d in e {
        if is_turn(d) {
            continue;
        }
        // `new Set([d.parentUuid, relinked.get(d.uuid)?.parentUuid])`
        let raw = parent(d);
        let moved = relinked.get(uuid(d)).and_then(parent);
        for p in [raw, moved.filter(|m| Some(*m) != raw)]
            .into_iter()
            .flatten()
        {
            kids.entry(p).or_default().push(d);
        }
    }
    let mut s_: HashSet<String> = chain.iter().map(|c| uuid(c).to_owned()).collect();
    let by_id: HashMap<&str, &Obj> = e.iter().map(|d| (uuid(d), d)).collect();
    let mut ancestors: HashSet<String> = HashSet::new();
    for d in e {
        if is_turn(d)
            && !truthy(d, "isSidechain")
            && !truthy(d, "teamName")
            && !s_.contains(uuid(d))
        {
            let mut p = parent(d).and_then(|p| by_id.get(p).copied());
            while let Some(pp) = p {
                if s_.contains(uuid(pp)) || ancestors.contains(uuid(pp)) {
                    break;
                }
                ancestors.insert(uuid(pp).to_owned());
                p = parent(pp).and_then(|q| by_id.get(q).copied());
            }
        }
    }
    let mut out = Vec::new();
    let mut stack: Vec<(&Obj, bool)> = vec![(leaf, true)];
    while let Some((d, is_leaf)) = stack.pop() {
        if !is_leaf {
            if s_.contains(uuid(d)) {
                continue;
            }
            s_.insert(uuid(d).to_owned());
            let is_q = ty(d) == Some("attachment")
                && d.get("attachment")
                    .and_then(|a| a.get("type"))
                    .and_then(Value::as_str)
                    == Some("queued_command");
            if is_q && !ancestors.contains(uuid(d)) {
                out.push(d.clone());
            }
        }
        let mut f: Vec<&Obj> = kids.get(uuid(d)).cloned().unwrap_or_default();
        if f.len() > 1 {
            f.sort_by(|a, b| ts(a).cmp(ts(b)));
        }
        for k in f.iter().rev() {
            if !s_.contains(uuid(k)) {
                stack.push((k, false));
            }
        }
    }
    out
}

// ---------- 5. SA ----------

/// `TN` — local-command tag kind of the last text.
fn local_command_kind(o: &Obj) -> Option<&'static str> {
    let content = o.get("message")?.get("content")?;
    let text = match content {
        Value::Array(a) => a
            .iter()
            .rev()
            .find(|b| b.get("type").and_then(Value::as_str) == Some("text"))?
            .get("text")?
            .as_str()?,
        Value::String(s) => s.as_str(),
        _ => return None,
    };
    LOCAL_COMMAND_TAGS
        .iter()
        .find(|(p, _)| text.starts_with(p))
        .map(|(_, k)| *k)
}

/// `TN`'s tags: the text prefix and the kind it marks.
pub(crate) const LOCAL_COMMAND_TAGS: &[(&str, &str)] = &[
    ("<command-name>", "record"),
    ("<local-command-stdout>", "output"),
    ("<local-command-stderr>", "output"),
    ("<local-command-caveat>", "caveat"),
];

/// `Pve` — indices of completed local-command records/outputs.
fn completed_local_commands(e: &[Obj]) -> HashSet<usize> {
    let kind = |r: &Obj| {
        if r.get("promptSource").is_none() {
            local_command_kind(r)
        } else {
            None
        }
    };
    let mut t = HashSet::new();
    for (o, r) in e.iter().enumerate() {
        if ty(r) != Some("user") || !truthy(r, "isMeta") || kind(r) != Some("caveat") {
            continue;
        }
        let mut seen_record = false;
        for (i, a) in e.iter().enumerate().skip(o + 1) {
            if ty(a) == Some("assistant") {
                break;
            }
            if ty(a) != Some("user") || truthy(a, "isMeta") {
                continue;
            }
            let l = kind(a);
            if l == Some("record") && !seen_record {
                seen_record = true;
            } else if l != Some("output") || !seen_record {
                break;
            }
            t.insert(i);
        }
    }
    t
}

/// `kve` — is each entry followed by a reply before the next prompt?
fn followed_by_reply(e: &[Obj], completed: &HashSet<usize>) -> Vec<bool> {
    let mut out = vec![false; e.len()];
    let mut state: Option<&str> = None;
    for i in (0..e.len()).rev() {
        let x = &e[i];
        out[i] = state == Some("reply");
        if ty(x) == Some("assistant") || is_tool_result_user(x) || is_interrupt_user(x) {
            state = Some("reply");
        } else if ty(x) == Some("user")
            && !truthy(x, "isMeta")
            && !truthy(x, "isCompactSummary")
            && !completed.contains(&i)
        {
            state = Some("prompt");
        }
    }
    out
}

/// `Ive` — delivery-map verdicts per index.
fn delivery_verdicts(e: &[Obj], delivered: &HashMap<String, i64>) -> HashMap<usize, bool> {
    let mut out = HashMap::new();
    if delivered.is_empty() {
        return out;
    }
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    for (idx, x) in e.iter().enumerate() {
        let key = queued_field(x, "delivery_id")
            .map(|d| format!("delivery:{d}"))
            .or_else(|| queued_field(x, "source_uuid").map(|u| format!("uuid:{u}")));
        let Some(key) = key.filter(|k| delivered.contains_key(k)) else {
            continue;
        };
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, v)) => v.push(idx),
            None => groups.push((key, vec![idx])),
        }
    }
    for (key, idxs) in groups {
        if key.starts_with("delivery:") {
            for a in idxs {
                out.insert(a, delivered.contains_key(&format!("entry:{}", uuid(&e[a]))));
            }
            continue;
        }
        let count = delivered[&key];
        let len = idxs.len() as i64;
        for (l, a) in idxs.into_iter().enumerate() {
            out.insert(a, l as i64 >= len - count);
        }
    }
    out
}

/// `Dve` + `CN` + `WI` — turn a delivered queued_command into a user message.
fn synthesize_queued(
    x: &Obj,
    delivered: bool,
    uuids: &mut HashSet<String>,
    keep_meta: bool,
) -> Obj {
    synthesized_queued(x, delivered, uuids, keep_meta).unwrap_or_else(|| x.clone())
}

/// `bY` (0.3.352) — a string prompt a plugin queued (not as the user) is
/// shown wrapped in `NW`'s note, naming the plugin (`tqe`: `unnamed` unless
/// its `name` is 1–40 of `[\w.@:-]`).
fn plugin_prompt(origin: Option<&Value>, prompt: &Value) -> Value {
    let Some(text) = prompt.as_str() else {
        return prompt.clone();
    };
    let Some(o) = origin.filter(|o| o.get("kind").and_then(Value::as_str) == Some("plugin")) else {
        return prompt.clone();
    };
    if o.get("asUser") == Some(&Value::Bool(true)) {
        return prompt.clone();
    }
    let name = o
        .get("name")
        .and_then(Value::as_str)
        .filter(|n| {
            (1..=40).contains(&n.len())
                && n.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_.@:-".contains(&c))
        })
        .unwrap_or("unnamed");
    Value::String(format!(
        "The {name} plugin sent a message while you were working:\n{text}\n\nThis is how Claude Code \
         surfaces prompts a plugin submits mid-turn — within the running turn, often alongside \
         the next tool result. Address the message above as you continue this turn."
    ))
}

/// [`synthesize_queued`]'s user message, or `None` where it keeps `x`.
pub(crate) fn synthesized_queued(
    x: &Obj,
    delivered: bool,
    uuids: &mut HashSet<String>,
    keep_meta: bool,
) -> Option<Obj> {
    if !delivered || ty(x) != Some("attachment") {
        return None;
    }
    let att = x.get("attachment").and_then(Value::as_object)?;
    let origin = att
        .get("origin")
        .filter(|o| o.get("kind").is_some_and(Value::is_string));
    let prompt = att.get("prompt");
    if att.get("type").and_then(Value::as_str) != Some("queued_command")
        || (truthy(att, "isMeta") && !keep_meta && !origin_keeps_meta(origin))
        || !prompt.is_some_and(|p| p.is_string() || p.is_array())
    {
        return None;
    }
    // `bN`: forwarded intents are not shown.
    if att
        .get("forwardedIntent")
        .and_then(|f| f.get("lineage"))
        .and_then(Value::as_str)
        .is_some_and(|l| !l.is_empty())
    {
        return None;
    }
    let new_uuid = att
        .get("source_uuid")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(uuid(x))
        .to_owned();
    let command_mode = att.get("commandMode").and_then(Value::as_str);
    let mut norm_origin = origin.map(normalize_origin);
    if norm_origin.is_none() && command_mode == Some("task-notification") {
        norm_origin = Some(json!({"kind": "task-notification"}));
    }
    if let Some(run) = valid_run_id(att.get("runId"))
        && let Some(Value::Object(o)) = &mut norm_origin
        && o.get("kind").and_then(Value::as_str) == Some("task-notification")
        && !o.contains_key("runId")
    {
        o.insert("runId".into(), json!(run));
    }
    if new_uuid != uuid(x) && uuids.contains(&new_uuid) {
        return None;
    }
    uuids.insert(new_uuid.clone());
    let mut m = Obj::new();
    m.insert("type".into(), json!("user"));
    m.insert("uuid".into(), json!(new_uuid));
    for k in ["parentUuid", "sessionId", "timestamp"] {
        if let Some(v) = x.get(k) {
            m.insert(k.into(), v.clone());
        }
    }
    let content = plugin_prompt(origin, prompt.unwrap());
    m.insert(
        "message".into(),
        json!({"role": "user", "content": content}),
    );
    m.insert("isMeta".into(), json!(truthy(att, "isMeta")));
    if let Some(o) = norm_origin {
        m.insert("origin".into(), o);
    }
    // `R9e` (0.3.352)
    if is_true(att, "resultEndsInWaitingNote") {
        m.insert("resultEndsInWaitingNote".into(), json!(true));
    }
    if let Some(v) = att.get("reportPointer") {
        m.insert("reportPointer".into(), v.clone());
    }
    m.insert("isQueuedCommand".into(), json!(true));
    for k in ["isSidechain", "teamName"] {
        if let Some(v) = x.get(k) {
            m.insert(k.into(), v.clone());
        }
    }
    Some(m)
}

// ---------- public pipeline ----------

/// The text [`session_messages`] reads, as the SDK reads it: the whole file
/// at once (`readFile` into a Buffer, not a line stream; [`parse`] then
/// splits it at `\n` like `parseTranscriptEntries`), each line decoded with
/// `toString("utf-8")`. Invalid UTF-8 is U+FFFD, never a failed read; a
/// line break is ASCII, so decoding the whole file first changes nothing.
/// A read that fails (a directory, an unreadable file) is `[]` to the SDK,
/// whose read catches: callers take an `Err` as no messages.
pub fn read_file(path: &std::path::Path) -> std::io::Result<String> {
    let bytes = std::fs::read(path)?;
    crate::read_meter::whole(path, bytes.len());
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Full `getSessionMessages` pipeline over raw JSONL text, run by
/// [`crate::transcript_index`] (one light record per line, the messages
/// built from their own lines only).
pub fn session_messages(text: &str, include_system: bool) -> Vec<Value> {
    crate::transcript_index::messages_from_text(text, include_system)
}

/// [`session_messages`] the way it ran before F03: a `Value` per line,
/// cloned through each step. Kept as the oracle the indexed pipeline is
/// tested against (`transcript_index`'s differential tests); an SDK bump
/// changes both, and those tests fail until they agree.
#[doc(hidden)]
pub fn reference_session_messages(text: &str, include_system: bool) -> Vec<Value> {
    let Parsed { entries, delivered } = parse(text);
    let Chain {
        messages: chain,
        leaf,
        relinked,
        ..
    } = resolve_chain(&entries);
    let trailing = trailing_queued(&entries, &relinked, &chain, leaf.as_ref());
    let trailing_ids: HashSet<String> = trailing.iter().map(|t| uuid(t).to_owned()).collect();
    let mut all = chain;
    all.extend(trailing);

    // SA
    let completed = completed_local_commands(&all);
    let replied = followed_by_reply(&all, &completed);
    let verdicts = delivery_verdicts(&all, &delivered);
    let mut uuids: HashSet<String> = all.iter().map(|x| uuid(x).to_owned()).collect();
    let synthesized: Vec<Obj> = all
        .iter()
        .enumerate()
        .map(|(c, x)| {
            if completed.contains(&c) {
                let mut y = x.clone();
                y.insert("isCompletedLocalCommand".into(), json!(true));
                return y;
            }
            let delivered = verdicts
                .get(&c)
                .copied()
                .unwrap_or(replied[c] || trailing_ids.contains(uuid(x)));
            synthesize_queued(x, delivered, &mut uuids, false)
        })
        .collect();

    synthesized
        .into_iter()
        .filter(|x| kept(x, include_system))
        .map(session_message)
        .collect()
}

/// `DB` — the text of an assistant reply that only closes a quiet turn.
pub(crate) const NO_RESPONSE_REQUESTED: &str = "No response requested.";

/// `vY` (0.3.352) — an assistant entry marked `closesQuietTurn` whose content
/// is one text block (`oqe`) that is empty or [`NO_RESPONSE_REQUESTED`].
fn closes_quiet_turn(x: &Obj) -> bool {
    if ty(x) != Some("assistant") || !is_true(x, "closesQuietTurn") {
        return false;
    }
    match x.get("message").and_then(|m| m.as_object()?.get("content")) {
        Some(Value::Array(blocks)) => match blocks.as_slice() {
            [b] if b.get("type").and_then(Value::as_str) == Some("text") => b
                .get("text")
                .and_then(Value::as_str)
                .is_some_and(|t| t.is_empty() || t == NO_RESPONSE_REQUESTED),
            _ => false,
        },
        _ => false,
    }
}

/// `pE` (0.3.358; `Lve` before) — the entries `getSessionMessages` returns.
pub(crate) fn kept(x: &Obj, include_system: bool) -> bool {
    let kind_ok = is_turn(x) || (ty(x) == Some("system") && include_system);
    kind_ok
        && !closes_quiet_turn(x)
        && !(truthy(x, "isMeta") && !origin_keeps_meta(x.get("origin").filter(|o| !o.is_null())))
        && !truthy(x, "isSidechain")
        && !truthy(x, "teamName")
}

/// `OF` (0.3.327) — the `toolDenialKind`s a lone tool result reports as
/// `tool_result_meta`.
const NON_EXECUTION_KINDS: &[&str] = &[
    "user-rejected",
    "permission-rule",
    "automode-blocked",
    "automode-unavailable",
    "automode-parsing-error",
    "interrupted",
    "cancelled",
];

/// `VK` (0.3.352) — the auto-mode `toolDenialKind`s.
fn is_automode_denial(kind: &str) -> bool {
    matches!(
        kind,
        "automode-blocked" | "automode-unavailable" | "automode-parsing-error"
    )
}

/// `YK` (0.3.352) — who refused a tool call (`refused_by` in `tool_result_meta`).
fn refused_by(x: &Obj, kind: Option<&str>) -> Option<&'static str> {
    if truthy(x, "toolDenialFromHost") {
        return None;
    }
    if kind.is_some_and(is_automode_denial) {
        return Some("auto_mode");
    }
    let pd = x.get("permissionDecision").and_then(Value::as_object)?;
    if s(pd, "decision") != Some("reject") {
        return None;
    }
    let r = s(pd, "reasonType");
    if r == Some("hook") || s(pd, "source") == Some("hook") {
        return Some("hook");
    }
    if truthy(x, "toolDenialAfterRun") {
        return None;
    }
    if r == Some("mode") && s(pd, "reasonCode") == Some("mode:dontAsk") {
        return Some("dont_ask");
    }
    if (r == Some("rule") || (r == Some("subcommandResults") && s(pd, "ruleSource").is_some()))
        && !truthy(pd, "notByDenyRule")
    {
        return Some("rule");
    }
    None
}

/// `YG` (0.3.352) — the `toolCallEnded` values `tool_result_meta` reports.
const CALL_ENDED: &[&str] = &[
    "not_started",
    "refused",
    "stopped_before_run",
    "stopped_during_run",
    "task_stopped",
    "target_unavailable",
    "end_unknown",
];

/// `n1e` — `check_failed` remedies' `check_failure`.
const CHECK_FAILURES: &[&str] = &[
    "timed_out",
    "rate_limited",
    "overloaded",
    "server_error",
    "connection_failed",
    "response_ended",
    "other",
];

/// `r1e` — `removal_refused` remedies' `removal_risk`.
const REMOVAL_RISKS: &[&str] = &[
    "top_folder",
    "working_folder",
    "variable_target",
    "command_output",
    "unknown_target",
    "unread_command",
];

/// `s9e` — `toolResultFileRefusal` reasons.
const FILE_REFUSALS: &[&str] = &[
    "changed_since_read",
    "not_read",
    "text_not_found",
    "text_repeated",
    "no_change",
    "file_not_found",
    "folder_not_found",
    "path_not_found",
    "too_large",
    "part_too_large",
    "is_folder",
    "not_text",
    "no_worktree",
];

/// `RZ` — `toolResultParts` kinds.
const PART_KINDS: &[&str] = &[
    "wording",
    "empty",
    "question",
    "answer",
    "response",
    "note",
    "report",
    "files",
    "hits",
    "counts",
    "past_end",
    "limit",
    "total_matches",
    "total_files",
    "other",
];

/// `bVe` — `executedInput.sources` that make `input_changed`.
const INPUT_SOURCES: &[&str] = &["mod", "settings-hook", "permission-answer"];

/// `xW ?? vW ?? DW ?? IW` — a valid `toolResultRemedy`.
fn remedy(v: Option<&Value>) -> Option<Value> {
    let o = v?.as_object()?;
    match s(o, "kind")? {
        "allow_rule" => {
            // `/^[\w-]{1,128}$/`
            let tool = s(o, "tool").filter(|t| {
                (1..=128).contains(&t.len())
                    && t.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
            })?;
            Some(json!({"kind": "allow_rule", "tool": tool}))
        }
        "check_failed" => {
            let f = s(o, "check_failure").filter(|f| CHECK_FAILURES.contains(f))?;
            Some(json!({"kind": "check_failed", "check_failure": f}))
        }
        "advice_to_claude" if is_true(o, "long_sleep") => {
            Some(json!({"kind": "advice_to_claude", "long_sleep": true}))
        }
        "advice_to_claude" => Some(json!({"kind": "advice_to_claude"})),
        "removal_refused" => {
            let r = s(o, "removal_risk").filter(|r| REMOVAL_RISKS.contains(r))?;
            Some(json!({"kind": "removal_refused", "removal_risk": r}))
        }
        _ => None,
    }
}

/// `CZ` — a valid `toolResultFileRefusal`.
fn file_refusal(v: Option<&Value>) -> Option<Value> {
    let o = v?.as_object()?;
    let reason = s(o, "reason").filter(|r| FILE_REFUSALS.contains(r))?;
    let mut m = Obj::new();
    m.insert("reason".into(), json!(reason));
    match reason {
        "text_repeated" => {
            let n = o.get("matches")?;
            js_safe_integer(Some(n)).filter(|&x| x > 1.0)?;
            m.insert("matches".into(), n.clone());
        }
        "too_large" => {
            let n = o.get("bytes")?;
            js_safe_integer(Some(n)).filter(|&x| x >= 0.0)?;
            m.insert("bytes".into(), n.clone());
        }
        "file_not_found" | "folder_not_found" | "path_not_found" => {
            if let Some(v @ Value::String(_)) = o.get("suggestion") {
                m.insert("suggestion".into(), v.clone());
            }
        }
        _ => {}
    }
    Some(Value::Object(m))
}

/// `AZ` — `toolResultForClaude`: 1–16 non-empty strings of at most 2000
/// UTF-16 units.
fn for_claude(v: Option<&Value>) -> Option<Value> {
    let items = v?.as_array()?;
    let ok = (1..=16).contains(&items.len())
        && items.iter().all(|t| {
            t.as_str()
                .is_some_and(|t| !t.is_empty() && t.encode_utf16().count() <= 2000)
        });
    ok.then(|| v.unwrap().clone())
}

/// `TZ` — `toolRefusal`'s non-empty `lead` / `advice` and a `true`
/// `only_names_call`.
fn denial_words(v: Option<&Value>) -> Option<Value> {
    let o = v?.as_object()?;
    let mut m = Obj::new();
    for k in ["lead", "advice"] {
        if let Some(t) = s(o, k).filter(|t| !t.is_empty()) {
            m.insert(k.into(), json!(t));
        }
    }
    if is_true(o, "only_names_call") {
        m.insert("only_names_call".into(), json!(true));
    }
    (!m.is_empty()).then_some(Value::Object(m))
}

/// `OZ` — `toolResultParts`: each `{kind, length}` with a known kind and an
/// integer length ≥ 0.
fn parts(v: Option<&Value>) -> Option<Value> {
    let items = v?.as_array()?;
    let mut out = Vec::with_capacity(items.len());
    for t in items {
        let kind = t
            .get("kind")
            .and_then(Value::as_str)
            .filter(|k| PART_KINDS.contains(k))?;
        let length = t.get("length")?;
        js_integer(Some(length)).filter(|&x| x >= 0.0)?;
        out.push(json!({"kind": kind, "length": length}));
    }
    (!out.is_empty()).then_some(Value::Array(out))
}

/// `VG` — `executedInput.sources` all hook / mod / answer sources.
fn input_changed(v: Option<&Value>) -> bool {
    js::prop(v, "sources")
        .and_then(Value::as_array)
        .is_some_and(|t| {
            !t.is_empty()
                && t.iter()
                    .all(|n| n.as_str().is_some_and(|n| INPUT_SOURCES.contains(&n)))
        })
}

/// `fE`'s `tool_result_meta` (0.3.358): an entry for each string
/// `tool_use_id` of the content's `tool_result` blocks. Every field but
/// `rewritten_by_plugin` needs exactly one of them; a plugin rewrite
/// (`toolResultRewritten`) drops the fields that describe the result.
/// `hook_framing` (0.3.358) rides on a hook's refusal.
fn tool_result_meta(x: &Obj) -> Option<Value> {
    let ids: Vec<Option<&Value>> =
        match x.get("message").and_then(|m| m.as_object()?.get("content")) {
            Some(Value::Array(blocks)) => blocks
                .iter()
                .filter_map(Value::as_object)
                .filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"))
                .map(|b| b.get("tool_use_id"))
                .collect(),
            _ => Vec::new(),
        };
    let one = ids.len() == 1;
    let rewritten = truthy(x, "toolResultRewritten");
    let result = one && !rewritten;
    let denial = s(x, "toolDenialKind").filter(|k| NON_EXECUTION_KINDS.contains(k));
    let kind = denial.filter(|_| one);
    let ended = s(x, "toolCallEnded").filter(|k| one && CALL_ENDED.contains(k));
    let refused = one.then(|| refused_by(x, denial)).flatten();
    let lead = js::prop(js::prop(x.get("permissionDecision"), "hookFraming"), "lead")
        .and_then(Value::as_str);
    let remedy = result.then(|| remedy(x.get("toolResultRemedy"))).flatten();
    let file = result
        .then(|| file_refusal(x.get("toolResultFileRefusal")))
        .flatten();
    let write_kind =
        s(x, "toolResultWriteKind").filter(|k| result && matches!(*k, "create" | "update"));
    let input_invalid = result && is_true(x, "toolInputInvalid");
    let for_claude = result
        .then(|| for_claude(x.get("toolResultForClaude")))
        .flatten();
    let words = result.then(|| denial_words(x.get("toolRefusal"))).flatten();
    let parts = (result && !is_true(x, "remoteSourced"))
        .then(|| parts(x.get("toolResultParts")))
        .flatten();
    let changed = one && input_changed(x.get("executedInput"));
    let any = kind.is_some()
        || ended.is_some()
        || refused.is_some()
        || remedy.is_some()
        || file.is_some()
        || write_kind.is_some()
        || input_invalid
        || for_claude.is_some()
        || words.is_some()
        || parts.is_some()
        || rewritten
        || changed;
    if !any {
        return None;
    }
    let items: Vec<Value> = ids
        .iter()
        .filter_map(|id| id.and_then(Value::as_str))
        .map(|id| {
            let mut item = Obj::new();
            item.insert("id".into(), json!(id));
            if let Some(k) = kind {
                item.insert("non_execution_kind".into(), json!(k));
            }
            if let Some(e) = ended {
                item.insert("call_ended".into(), json!(e));
            }
            if let Some(r) = refused {
                item.insert("refused_by".into(), json!(r));
                if let (Some(lead), "hook") = (lead, r) {
                    item.insert("hook_framing".into(), json!({"lead": lead}));
                }
            }
            for (k, v) in [("remedy", &remedy), ("file_refusal", &file)] {
                if let Some(v) = v {
                    item.insert(k.into(), v.clone());
                }
            }
            if let Some(w) = write_kind {
                item.insert("write_kind".into(), json!(w));
            }
            if input_invalid {
                item.insert("input_invalid".into(), json!(true));
            }
            for (k, v) in [
                ("for_claude", &for_claude),
                ("denial_words", &words),
                ("parts", &parts),
            ] {
                if let Some(v) = v {
                    item.insert(k.into(), v.clone());
                }
            }
            if rewritten {
                item.insert("rewritten_by_plugin".into(), json!(true));
            }
            if changed {
                item.insert("input_changed".into(), json!(true));
            }
            Value::Object(item)
        })
        .collect();
    (!items.is_empty()).then_some(Value::Array(items))
}

/// `sqe` — the url of a `toolUseResult` that opened or made something.
fn screened_url(v: Option<&Value>) -> Option<&Value> {
    let o = v?.as_object()?;
    let made = is_true(o, "opened")
        || is_true(o, "created_from_type")
        || (o.get("updated").is_some_and(Value::is_boolean) && !o.contains_key("type"));
    o.get("url").filter(|u| made && u.is_string())
}

/// `DY` — `artifact_link`: an artifact's url that the entry's one
/// `tool_result` text names, unless a plugin rewrote the result.
fn artifact_link(x: &Obj) -> Option<Value> {
    let (url, opened) = if x.get("toolResultScreened").is_some_and(Value::is_boolean) {
        let r = x.get("toolUseResult");
        (screened_url(r), js::prop(r, "opened"))
    } else {
        let link = x.get("teleportedArtifactLink");
        (js::prop(link, "url"), js::prop(link, "opened"))
    };
    let url = url.and_then(Value::as_str)?;
    if truthy(x, "toolResultRewritten") {
        return None;
    }
    // `[message?.content].flat()`
    let content = js::prop(x.get("message"), "content");
    let blocks: Vec<&Value> = match content {
        Some(Value::Array(items)) => items.iter().collect(),
        Some(v) => vec![v],
        None => Vec::new(),
    };
    let results: Vec<&Value> = blocks
        .into_iter()
        .filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"))
        .collect();
    let [only] = results.as_slice() else {
        return None;
    };
    let text = only.get("content").and_then(Value::as_str)?;
    text.contains(url)
        .then(|| json!({"url": url, "opened": opened == Some(&Value::Bool(true))}))
}

/// `fE` (0.3.358; 0.3.352 `lE`, 0.3.327 `WT`) — an entry as a
/// `SessionMessage` (it takes the entry's `message`). 0.3.358 adds
/// `api_error_params` for an assistant entry that ran out of context with
/// everything already compacted, and `hook_framing` in `tool_result_meta`.
pub(crate) fn session_message(mut x: Obj) -> Value {
    let meta = tool_result_meta(&x);
    let link = artifact_link(&x);
    let content = js::prop(x.get("message"), "content");
    let is_assistant = ty(&x) == Some("assistant");
    let names_plan_file = s(&x, "namesPlanFile")
        .filter(|l| matches!(*l, "in_default_directory" | "in_project"))
        .filter(|_| {
            is_assistant
                && content
                    .and_then(Value::as_array)
                    .is_some_and(|c| c.len() == 1)
        })
        .map(str::to_owned);
    let spoken: Vec<Value> = js::prop(x.get("spokenOnCall"), "lineUuids")
        .and_then(Value::as_array)
        .map(|l| {
            l.iter()
                .filter(|u| u.as_str().is_some_and(|u| !u.is_empty()))
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let mut m = Obj::new();
    m.insert("type".into(), x.get("type").cloned().unwrap_or(Value::Null));
    m.insert("uuid".into(), x.get("uuid").cloned().unwrap_or(Value::Null));
    if let Some(v) = x.get("sessionId") {
        m.insert("session_id".into(), v.clone());
    }
    if let Some(v) = x.remove("message") {
        m.insert("message".into(), v);
    }
    m.insert("parent_tool_use_id".into(), Value::Null);
    m.insert("parent_agent_id".into(), Value::Null);
    if is_true(&x, "interruptedByShutdown") {
        m.insert("interruptedByShutdown".into(), json!(true));
    }
    if s(&x, "toolDenialUnanswered") == Some("stream-closed") {
        m.insert("toolDenialUnanswered".into(), json!("stream-closed"));
    }
    if let Some(meta) = meta {
        m.insert("tool_result_meta".into(), meta);
    }
    if let Some(link) = link {
        m.insert("artifact_link".into(), link);
    }
    if let Some(l) = names_plan_file {
        m.insert("names_plan_file".into(), json!(l));
    }
    if is_assistant
        && js::prop(x.get("apiErrorParams"), "context_full").and_then(Value::as_str)
            == Some("fully_compacted")
    {
        m.insert(
            "api_error_params".into(),
            json!({"context_full": "fully_compacted"}),
        );
    }
    if is_true(&x, "isCompactSummary") {
        m.insert("isCompactSummary".into(), json!(true));
    }
    if is_true(&x, "isMeta")
        || is_true(&x, "isCompactSummary")
        || is_true(&x, "isVisibleInTranscriptOnly")
    {
        m.insert("is_meta".into(), json!(true));
    }
    if is_true(&x, "isQueuedCommand") {
        m.insert("isQueuedCommand".into(), json!(true));
    }
    if is_true(&x, "resultEndsInWaitingNote") {
        m.insert("resultEndsInWaitingNote".into(), json!(true));
    }
    if let Some(v) = x.get("reportPointer") {
        m.insert("reportPointer".into(), v.clone());
    }
    if is_true(&x, "queueTranscriptOnly") {
        m.insert("queueTranscriptOnly".into(), json!(true));
    }
    if !spoken.is_empty() {
        m.insert("spoken_line_uuids".into(), Value::Array(spoken));
    }
    if is_true(&x, "isCompletedLocalCommand") {
        m.insert("isCompletedLocalCommand".into(), json!(true));
        if is_true(&x, "noCommandRan") {
            m.insert("noCommandRan".into(), json!(true));
        }
    }
    if let Some(v) = x.get("timestamp") {
        m.insert("timestamp".into(), v.clone());
    }
    if let Some(o) = x.get("origin").filter(|o| !o.is_null()) {
        let n = normalize_origin(o);
        let truthy_origin = !matches!(n, Value::Null | Value::Bool(false))
            && !(n.is_string() && n.as_str() == Some(""))
            && !(n.is_number() && n.as_f64() == Some(0.0));
        if truthy_origin {
            m.insert("origin".into(), n);
        }
    }
    Value::Object(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obj(v: Value) -> Obj {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn parallel_tool_results_are_spliced() {
        // assistant message `m1` split into two entries (two tool_uses);
        // results hang off each; the chain walk only follows one.
        let lines = [
            json!({"type":"user","uuid":"u0","parentUuid":null,"sessionId":"s","timestamp":"1","message":{"role":"user","content":"go"}}),
            json!({"type":"assistant","uuid":"a1","parentUuid":"u0","timestamp":"2","message":{"id":"m1","content":[{"type":"tool_use","id":"t1"}]}}),
            json!({"type":"assistant","uuid":"a2","parentUuid":"a1","timestamp":"3","message":{"id":"m1","content":[{"type":"tool_use","id":"t2"}]}}),
            json!({"type":"user","uuid":"r1","parentUuid":"a1","timestamp":"4","message":{"content":[{"type":"tool_result","tool_use_id":"t1"}]}}),
            json!({"type":"user","uuid":"r2","parentUuid":"a2","timestamp":"5","message":{"content":[{"type":"tool_result","tool_use_id":"t2"}]}}),
            json!({"type":"assistant","uuid":"a3","parentUuid":"r2","timestamp":"6","message":{"id":"m2","content":[{"type":"text","text":"done"}]}}),
        ];
        let text = lines
            .iter()
            .map(|l| l.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        let ids: Vec<String> = session_messages(&text, false)
            .iter()
            .map(|m| m["uuid"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(ids, vec!["u0", "a1", "a2", "r1", "r2", "a3"]);
    }

    #[test]
    fn delivered_queued_command_becomes_user_message() {
        let lines = [
            json!({"type":"user","uuid":"u0","parentUuid":null,"timestamp":"1","message":{"role":"user","content":"go"}}),
            json!({"type":"attachment","uuid":"q1","parentUuid":"u0","timestamp":"2","attachment":{"type":"queued_command","prompt":"also this"}}),
            json!({"type":"assistant","uuid":"a1","parentUuid":"q1","timestamp":"3","message":{"id":"m1","content":[{"type":"text","text":"ok"}]}}),
        ];
        let text = lines
            .iter()
            .map(|l| l.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        let out = session_messages(&text, false);
        assert_eq!(out.len(), 3);
        assert_eq!(out[1]["isQueuedCommand"], true);
        assert_eq!(out[1]["message"]["content"], "also this");
        let _ = obj(json!({}));
    }

    /// `ep`'s output, key for key, as the SDK's own `ep` prints it (lifted
    /// from 0.3.327's bundle and run on these lines).
    #[test]
    fn voice_call_rewrite_keeps_the_sdks_key_order() {
        let cases = [
            (
                r#"{"parentUuid":"p","type":"system","subtype":"voice_call_talk","level":"info","content":"hi","msgV":1,"origin":{"kind":"voice-call"},"message":{"old":1},"uuid":"t1"}"#,
                r#"{"parentUuid":"p","type":"user","origin":{"kind":"voice-call"},"message":{"role":"user","content":"hi"},"uuid":"t1"}"#,
            ),
            (
                r#"{"isMeta":true,"type":"system","subtype":"voice_call_talk","content":"hi","uuid":"t2","origin":{"kind":"voice-call","n":1},"fold":{"x":1,"command":{"prompt":"old","source_uuid":"s"},"uuid":"f"},"attachment":5,"blocks":[{"type":"text"}]}"#,
                r#"{"x":1,"uuid":"t2","type":"attachment","attachment":{"prompt":[{"type":"text"}],"source_uuid":"s","type":"queued_command","origin":{"kind":"voice-call","n":1}}}"#,
            ),
            (
                r#"{"type":"system","subtype":"voice_call_talk","content":"hi","uuid":"t3","origin":{"kind":"voice-call"},"fold":{"command":{}},"timestamp":"t"}"#,
                r#"{"type":"attachment","uuid":"t3","timestamp":"t","attachment":{"type":"queued_command","prompt":"hi","origin":{"kind":"voice-call"}}}"#,
            ),
        ];
        for (line, want) in cases {
            let e: Obj = serde_json::from_str(line).unwrap();
            assert_eq!(serde_json::to_string(&voice_call(e)).unwrap(), want);
        }
    }
}
