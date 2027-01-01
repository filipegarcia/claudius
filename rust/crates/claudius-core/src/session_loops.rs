//! Session-only loops: what the agent armed with the harness's `CronCreate`
//! and `ScheduleWakeup` tools, reconstructed from the SDK message stream
//! (`trackScheduledLoops` in `lib/server/session.ts`, the shape and readers
//! in `lib/shared/session-loops.ts`, `isScheduleWakeupStop` in
//! `lib/shared/stop-self-paced-loop.ts`).
//!
//! The tracker is pure: database writes come back as [`LoopEffect`]s for the
//! session to run (`recordLoopTick` / `attachLoopTickTokens`), since only it
//! knows the cwd and title.

use std::sync::LazyLock;

use claudius_agent::js;
use indexmap::{IndexMap, IndexSet};
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::js_num;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoopKind {
    Cron,
    Wakeup,
}

impl LoopKind {
    pub fn as_str(self) -> &'static str {
        match self {
            LoopKind::Cron => "cron",
            LoopKind::Wakeup => "wakeup",
        }
    }
}

/// `SessionLoop`.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionLoop {
    pub kind: LoopKind,
    /// The cron id (from CronCreate's result) or the wake-up's tool_use id.
    pub id: String,
    pub tool_use_id: String,
    pub cron: Option<String>,
    pub human_schedule: Option<String>,
    pub delay_seconds: Option<f64>,
    pub prompt: String,
    pub reason: Option<String>,
    pub recurring: bool,
    /// False when CronCreate's result said "session-only".
    pub durable: bool,
    /// When it was armed (the transcript's timestamp on a replay).
    pub started_at: i64,
    /// Epoch ms of the cron's next run, from the structured `CronCreate`
    /// result (SDK 0.3.299 `CronCreateOutput.nextFireAt`). A snapshot taken
    /// when the job was created: it is not updated after the job fires.
    pub next_fire_at: Option<f64>,
    /// Age at which a recurring cron ends, in ms from `started_at` (SDK 0.3.332
    /// `CronCreateOutput.maxAgeMs`, or the result text's `"Auto-expires after N
    /// days"`). Absent when neither says; `loop_ends_at` then uses the engine's
    /// 7-day default. Read with [`read_cron_max_age_ms`].
    pub max_age_ms: Option<f64>,
    /// `noop: true` on the ScheduleWakeup call; `noop_streak` counts this
    /// quiet tick and the quiet ones it superseded (0 when not `noop`).
    pub noop: bool,
    pub noop_streak: u64,
    /// CC 2.1.330 — armed by a message copied from the source session of a
    /// fork (`forkedFrom`). Shown muted, never counted as armed.
    pub inherited: bool,
    pub cancelled: bool,
}

impl SessionLoop {
    /// The wire shape, in the key order the TS objects end up with
    /// (`reason` only when a string, `noop` / `noopStreak` only for a quiet
    /// tick, `nextFireAt` last since it's added after the fact).
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("kind".into(), json!(self.kind.as_str()));
        m.insert("id".into(), json!(self.id));
        m.insert("toolUseId".into(), json!(self.tool_use_id));
        m.insert("cron".into(), json!(self.cron));
        m.insert("humanSchedule".into(), json!(self.human_schedule));
        m.insert(
            "delaySeconds".into(),
            self.delay_seconds.map_or(Value::Null, js_num),
        );
        m.insert("prompt".into(), json!(self.prompt));
        if let Some(r) = &self.reason {
            m.insert("reason".into(), json!(r));
        }
        m.insert("recurring".into(), json!(self.recurring));
        m.insert("durable".into(), json!(self.durable));
        m.insert("startedAt".into(), json!(self.started_at));
        m.insert("cancelled".into(), json!(self.cancelled));
        if self.noop {
            m.insert("noop".into(), json!(true));
            m.insert("noopStreak".into(), json!(self.noop_streak));
        }
        if self.inherited {
            m.insert("inherited".into(), json!(true));
        }
        if let Some(n) = self.next_fire_at {
            m.insert("nextFireAt".into(), js_num(n));
        }
        if let Some(n) = self.max_age_ms {
            m.insert("maxAgeMs".into(), js_num(n));
        }
        Value::Object(m)
    }
}

/// A database write the tracker asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum LoopEffect {
    /// `recordLoopTick` for a wake-up just armed (the caller adds the
    /// session id and title).
    RecordTick {
        tool_use_id: String,
        prompt: String,
        fired_at: i64,
        noop: bool,
    },
    /// `attachLoopTickTokens`: the usage of the turn a tick was armed in.
    AttachTokens { tool_use_id: String, tokens: f64 },
}

/// `finiteMs`: a positive number.
fn finite_ms(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64)
        .filter(|f| f.is_finite() && *f > 0.0)
}

/// `readCronNextFireAt(toolUseResult)` (SDK 0.3.299): the `nextFireAt` on
/// the `tool_use_result` riding the user message that carries a
/// `CronCreate` tool_result. A non-object, a missing field and anything
/// but a finite positive number read as none.
pub fn read_cron_next_fire_at(tool_use_result: Option<&Value>) -> Option<f64> {
    finite_ms(tool_use_result?.get("nextFireAt"))
}

/// `readEndedLoopWakeup(toolUseResult)` (SDK 0.3.321
/// `CronDeleteOutput.endedLoopWakeup`): whether the id a `CronDelete`
/// deleted was the session's self-paced (`ScheduleWakeup`) wake-up rather
/// than a cron job. Only a literal `true` on an object counts (R14c).
pub fn read_ended_loop_wakeup(tool_use_result: Option<&Value>) -> bool {
    tool_use_result
        .and_then(Value::as_object)
        .and_then(|o| o.get("endedLoopWakeup"))
        == Some(&Value::Bool(true))
}

/// `isForkedCopy(msg)` (`lib/shared/session-loops.ts`, CC 2.1.330): true for
/// a replayed message the server marked as copied from the source session of a
/// fork (`forkedFrom` is an object); loops it arms are `inherited`.
pub fn is_forked_copy(msg: &Value) -> bool {
    msg.get("forkedFrom").is_some_and(Value::is_object)
}

/// `isScheduleWakeupStop`: a strict `stop: true`.
pub fn is_schedule_wakeup_stop(input: Option<&Value>) -> bool {
    input.and_then(|i| i.get("stop")) == Some(&Value::Bool(true))
}

/// `readCancelledLoopWakeups(receipt)` (CC 2.1.346): numeric positive
/// `cancelled_loop_wakeups` on the interrupt receipt, floored; `0` when
/// absent or non-positive.
pub fn read_cancelled_loop_wakeups(receipt: Option<&Value>) -> u64 {
    receipt
        .and_then(Value::as_object)
        .and_then(|o| o.get("cancelled_loop_wakeups"))
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite() && *n > 0.0)
        .map_or(0, |n| n.floor() as u64)
}

/// `LOOP_DEFAULT_MAX_AGE_MS` (CC 2.1.330): 7 days in ms, the engine's default
/// age limit for recurring crons created without an explicit `maxAgeMs`.
pub const LOOP_DEFAULT_MAX_AGE_MS: f64 = 7.0 * 24.0 * 60.0 * 60.0 * 1000.0;

/// `LOOP_RECURRING_MAX_AGE_MS` (CC 2.1.330 / SDK 0.3.332): 30 days in ms, the
/// ceiling to which `maxAgeMs: 0` ("never") is held.
pub const LOOP_RECURRING_MAX_AGE_MS: f64 = 30.0 * 24.0 * 60.0 * 60.0 * 1000.0;

/// `/Auto-expires after (\d+) days?/i` as V8 runs it (ASCII-only folding).
static AUTO_EXPIRES_DAYS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"[aA][uU][tT][oO]-[eE][xX][pP][iI][rR][eE][sS] [aA][fF][tT][eE][rR] ([0-9]+) [dD][aA][yY][sS]?",
    )
    .unwrap()
});

/// `readCronMaxAgeMs(toolUseResult, text)` (`lib/shared/session-loops.ts`,
/// SDK 0.3.332 / CC 2.1.330): structured `tool_use_result.maxAgeMs` first
/// (`0` resolves to [`LOOP_RECURRING_MAX_AGE_MS`]), then the result text's
/// `"Auto-expires after N days"` (for `N > 0`). `None` when neither says.
pub fn read_cron_max_age_ms(tool_use_result: Option<&Value>, text: &str) -> Option<f64> {
    if let Some(v) = tool_use_result
        .and_then(Value::as_object)
        .and_then(|o| o.get("maxAgeMs"))
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v >= 0.0)
    {
        return Some(if v == 0.0 {
            LOOP_RECURRING_MAX_AGE_MS
        } else {
            v
        });
    }
    if let Some(caps) = AUTO_EXPIRES_DAYS_RE.captures(text)
        && let Ok(days) = caps[1].parse::<f64>()
        && days > 0.0
    {
        return Some(days * 24.0 * 60.0 * 60.0 * 1000.0);
    }
    None
}

/// `readCronRecurring` (`lib/shared/session-loops.ts`): whether a `CronCreate`
/// job repeats, from `tool_use_result.recurring` first, then the result text
/// ("Scheduled recurring job" / "Scheduled one-shot task").
pub fn read_cron_recurring(tool_use_result: Option<&Value>, text: &str) -> Option<bool> {
    if let Some(v) = tool_use_result
        .and_then(Value::as_object)
        .and_then(|o| o.get("recurring"))
        .and_then(Value::as_bool)
    {
        return Some(v);
    }
    let lower = text.to_ascii_lowercase();
    if lower.contains("scheduled recurring job") {
        return Some(true);
    }
    if lower.contains("scheduled one-shot task") {
        return Some(false);
    }
    None
}

/// `WAKEUP_STALE_GRACE_MS`: how long past its fire moment a wake-up still
/// shows.
pub const WAKEUP_STALE_GRACE_MS: f64 = 60_000.0;

/// `isStaleWakeup(loop, now)`: a wake-up (with a delay) whose fire moment,
/// `startedAt + delaySeconds * 1000` in JS doubles, is more than
/// [`WAKEUP_STALE_GRACE_MS`] before `now`. A cron never is.
pub fn is_stale_wakeup(l: &SessionLoop, now: f64) -> bool {
    if l.kind != LoopKind::Wakeup {
        return false;
    }
    let Some(delay) = l.delay_seconds else {
        return false;
    };
    let fire_at = l.started_at as f64 + delay * 1000.0;
    now > fire_at + WAKEUP_STALE_GRACE_MS
}

/// `scheduledLoopCancelPrompt(loop)` (`lib/shared/stop-self-paced-loop.ts`):
/// what the user side sends to have the agent cancel a loop. A cron is
/// deleted by its id; a self-paced loop is stopped with `ScheduleWakeup`'s
/// `stop: true`.
pub fn cancel_prompt(l: &SessionLoop) -> String {
    match l.kind {
        LoopKind::Wakeup => "Please stop the self-paced loop by calling `ScheduleWakeup` with `stop: true`. Reply with one short line confirming it's stopped \u{2014} don't run any other tools.".to_owned(),
        LoopKind::Cron => format!(
            "Please cancel the scheduled loop with id `{}` by calling `CronDelete` on it. Reply with one short line confirming it's cancelled \u{2014} don't run any other tools.",
            l.id
        ),
    }
}

/// `tool_use_result.id` / `.humanSchedule` (SDK `CronCreateOutput`). The TS
/// reads only the text, as a repeated job's (GF795).
pub fn read_cron_text(tool_use_result: Option<&Value>, key: &str) -> Option<String> {
    let text = tool_use_result?.get(key)?.as_str()?;
    (!text.is_empty()).then(|| text.to_owned())
}

/// `tool_use_result.durable`.
pub fn read_cron_durable(tool_use_result: Option<&Value>) -> Option<bool> {
    tool_use_result?.get("durable")?.as_bool()
}

/// `/(?:job|task)\s+([a-z0-9]+)\s*\(([^)]+)\)/i` (the TS has only `job`) as V8 runs it: `\s` is JS
/// whitespace (U+FEFF yes, U+0085 no) and, without the `u` flag, case
/// folding never maps a non-ASCII letter onto ASCII.
static JOB_RE: LazyLock<Regex> = LazyLock::new(|| {
    const WS: &str = r"[\t\n\x0B\x0C\r \u{A0}\u{1680}\u{2000}-\u{200A}\u{2028}\u{2029}\u{202F}\u{205F}\u{3000}\u{FEFF}]";
    Regex::new(&format!(
        r"(?:[jJ][oO][bB]|[tT][aA][sS][kK]){WS}+([a-zA-Z0-9]+){WS}*\(([^)]+)\)"
    ))
    .unwrap()
});

/// `/session[- ]only/i` (ASCII-only folding, as above).
fn says_session_only(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("session-only") || lower.contains("session only")
}

/// A tool_result's text: a string, or its truthy `text` blocks joined.
fn result_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(blocks)) => {
            let mut text = String::new();
            for c in blocks {
                if c.get("type").and_then(Value::as_str) == Some("text")
                    && let Some(t) = c.get("text").filter(|t| js::truthy(t))
                {
                    text.push_str(&js::to_string(Some(t)));
                }
            }
            text
        }
        _ => String::new(),
    }
}

/// The per-session loop state.
#[derive(Clone, Debug, Default)]
pub struct LoopTracker {
    /// By stable loop id, in JS `Map` order (a replaced value keeps its
    /// slot; a deleted key's slot goes).
    loops: IndexMap<String, SessionLoop>,
    /// CronCreate calls awaiting their result, by tool_use id.
    pending: IndexMap<String, SessionLoop>,
    /// `ScheduleWakeup { stop: true }` calls, and `CronDelete` calls whose
    /// result ended the wake-up, already applied.
    applied_wakeup_stops: IndexSet<String>,
    /// `CronDelete` calls awaiting their result (SDK 0.3.321
    /// `endedLoopWakeup`), by tool_use id.
    pending_cron_deletes: IndexSet<String>,
    /// Ticks armed this turn, awaiting the turn's `result`.
    pending_tick_attribution: Vec<String>,
}

impl LoopTracker {
    /// `getScheduledLoops`.
    pub fn loops(&self) -> Vec<SessionLoop> {
        self.loops.values().cloned().collect()
    }

    /// CronCreate calls still waiting for their result.
    pub fn pending(&self) -> Vec<SessionLoop> {
        self.pending.values().cloned().collect()
    }

    pub fn applied_wakeup_stops(&self) -> Vec<String> {
        self.applied_wakeup_stops.iter().cloned().collect()
    }

    pub fn pending_tick_attribution(&self) -> &[String] {
        &self.pending_tick_attribution
    }

    /// What `end()` drops.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The wake-up of ours that is still to come.
    pub fn pending_wakeup(&self, now: i64) -> Option<SessionLoop> {
        let to_come = |l: &&SessionLoop| {
            l.kind == LoopKind::Wakeup
                && !l.cancelled
                && !l.inherited
                && l.started_at <= now
                && l.delay_seconds
                    .is_some_and(|d| l.started_at as f64 + d * 1000.0 > now as f64)
        };
        self.loops.values().rfind(to_come).cloned()
    }

    /// Ends the live wake-ups armed at or before `observed_at` (a stop, or
    /// a CronDelete that ended the loop). Returns how many entries flipped.
    pub fn cancel_wakeups_up_to(&mut self, observed_at: i64) -> usize {
        let mut n = 0;
        for v in self.loops.values_mut() {
            if v.kind == LoopKind::Wakeup && !v.cancelled && v.started_at <= observed_at {
                v.cancelled = true;
                n += 1;
            }
        }
        n
    }

    /// `trackScheduledLoops(message, at)`, `observed_at` being `at` or now.
    ///
    /// Where the TS method would throw (a `null` content block, a tool_use
    /// whose `input` is `null` or missing), this skips the block; blocks
    /// without a string id are skipped too (TS keys them by the raw value).
    pub fn track(&mut self, message: &Value, observed_at: i64) -> Vec<LoopEffect> {
        let mut effects = Vec::new();
        let mtype = message.get("type").and_then(Value::as_str);
        if mtype == Some("result") {
            if !self.pending_tick_attribution.is_empty() {
                let usage = message.get("usage");
                let field = |k: &str| {
                    usage
                        .and_then(|u| u.get(k))
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0)
                };
                let tokens = field("input_tokens")
                    + field("output_tokens")
                    + field("cache_creation_input_tokens")
                    + field("cache_read_input_tokens");
                for tool_use_id in std::mem::take(&mut self.pending_tick_attribution) {
                    effects.push(LoopEffect::AttachTokens {
                        tool_use_id,
                        tokens,
                    });
                }
            }
            return effects;
        }
        let Some(content) = message
            .get("message")
            .and_then(|m| m.get("content"))
            .and_then(Value::as_array)
        else {
            return effects;
        };
        match mtype {
            Some("assistant") => {
                let inherited = is_forked_copy(message);
                for block in content {
                    if block.get("type").and_then(Value::as_str) != Some("tool_use") {
                        continue;
                    }
                    let Some(id) = block.get("id").and_then(Value::as_str) else {
                        continue;
                    };
                    let input = block.get("input");
                    let prop = |k: &str| input.and_then(|i| i.get(k));
                    let str_prop = |k: &str| prop(k).and_then(Value::as_str);
                    match block.get("name").and_then(Value::as_str) {
                        Some("CronCreate") => {
                            let cron = str_prop("cron").unwrap_or("");
                            if cron.is_empty() || self.pending.contains_key(id) {
                                continue;
                            }
                            self.pending.insert(
                                id.to_owned(),
                                SessionLoop {
                                    kind: LoopKind::Cron,
                                    id: id.to_owned(),
                                    tool_use_id: id.to_owned(),
                                    cron: Some(cron.to_owned()),
                                    human_schedule: None,
                                    delay_seconds: None,
                                    prompt: str_prop("prompt").unwrap_or("").to_owned(),
                                    reason: None,
                                    // CronCreateInput.recurring: "true (default)" — omitted means recurring.
                                    recurring: prop("recurring") != Some(&Value::Bool(false)),
                                    durable: false,
                                    started_at: observed_at,
                                    next_fire_at: None,
                                    max_age_ms: None,
                                    noop: false,
                                    noop_streak: 0,
                                    inherited,
                                    cancelled: false,
                                },
                            );
                        }
                        Some("CronDelete") => {
                            let Some(target) = str_prop("id").filter(|s| !s.is_empty()) else {
                                continue;
                            };
                            if let Some(entry) = self.loops.get_mut(target) {
                                entry.cancelled = true;
                            }
                            // The id may be the self-paced wake-up's (the
                            // CLI's id, not the tool_use id it's keyed by
                            // here): the result's `endedLoopWakeup` says so.
                            self.pending_cron_deletes.insert(id.to_owned());
                        }
                        Some("ScheduleWakeup") => {
                            if is_schedule_wakeup_stop(input) {
                                // Once per stop, and only for wake-ups armed
                                // at or before it, so a replayed stop can't
                                // end a newer loop.
                                if self.applied_wakeup_stops.insert(id.to_owned()) {
                                    self.cancel_wakeups_up_to(observed_at);
                                }
                                continue;
                            }
                            if self.loops.contains_key(id) {
                                continue;
                            }
                            let noop = prop("noop") == Some(&Value::Bool(true));
                            // A fresh wake-up supersedes the live ones,
                            // carrying the quiet streak across.
                            let mut streak = 0;
                            let superseded: Vec<String> = self
                                .loops
                                .iter()
                                .filter(|(_, v)| v.kind == LoopKind::Wakeup && !v.cancelled)
                                .map(|(k, v)| {
                                    if noop {
                                        streak = streak.max(v.noop_streak + 1);
                                    }
                                    k.clone()
                                })
                                .collect();
                            for k in superseded {
                                self.loops.shift_remove(&k);
                            }
                            if noop && streak == 0 {
                                streak = 1;
                            }
                            let prompt = str_prop("prompt").unwrap_or("").to_owned();
                            self.loops.insert(
                                id.to_owned(),
                                SessionLoop {
                                    kind: LoopKind::Wakeup,
                                    id: id.to_owned(),
                                    tool_use_id: id.to_owned(),
                                    cron: None,
                                    human_schedule: None,
                                    delay_seconds: prop("delaySeconds").and_then(Value::as_f64),
                                    prompt: prompt.clone(),
                                    reason: str_prop("reason").map(str::to_owned),
                                    recurring: false,
                                    durable: false,
                                    started_at: observed_at,
                                    next_fire_at: None,
                                    max_age_ms: None,
                                    noop,
                                    noop_streak: if noop { streak } else { 0 },
                                    inherited,
                                    cancelled: false,
                                },
                            );
                            effects.push(LoopEffect::RecordTick {
                                tool_use_id: id.to_owned(),
                                prompt,
                                fired_at: observed_at,
                                noop,
                            });
                            self.pending_tick_attribution.push(id.to_owned());
                        }
                        _ => {}
                    }
                }
            }
            Some("user") => {
                let tool_use_result = message.get("tool_use_result");
                for block in content {
                    if block.get("type").and_then(Value::as_str) != Some("tool_result") {
                        continue;
                    }
                    let Some(tid) = block.get("tool_use_id").and_then(Value::as_str) else {
                        continue;
                    };
                    let is_error = block.get("is_error").is_some_and(js::truthy);
                    if self.pending_cron_deletes.shift_remove(tid) {
                        // SDK 0.3.321: the CronDelete ended the wake-up. As
                        // a stop: once per tool_use id, and only wake-ups
                        // armed at or before this message.
                        if !is_error
                            && read_ended_loop_wakeup(tool_use_result)
                            && self.applied_wakeup_stops.insert(tid.to_owned())
                        {
                            self.cancel_wakeups_up_to(observed_at);
                        }
                        continue;
                    }
                    let Some(pending) = self.pending.shift_remove(tid) else {
                        continue;
                    };
                    if is_error {
                        continue; // the tool failed: drop it
                    }
                    let text = result_text(block.get("content"));
                    let caps = JOB_RE.captures(&text);
                    let group = |i: usize| caps.as_ref().map(|c| c[i].to_owned());
                    let cron_id = read_cron_text(tool_use_result, "id")
                        .or_else(|| group(1))
                        .unwrap_or_else(|| pending.tool_use_id.clone());
                    let human_schedule =
                        read_cron_text(tool_use_result, "humanSchedule").or_else(|| group(2));
                    let durable = read_cron_durable(tool_use_result)
                        .unwrap_or_else(|| !says_session_only(&text));
                    let next_fire_at = read_cron_next_fire_at(tool_use_result);
                    let recurring =
                        read_cron_recurring(tool_use_result, &text).unwrap_or(pending.recurring);
                    let max_age_ms = if recurring {
                        read_cron_max_age_ms(tool_use_result, &text)
                    } else {
                        None
                    };
                    self.loops.insert(
                        cron_id.clone(),
                        SessionLoop {
                            id: cron_id,
                            human_schedule,
                            durable,
                            recurring,
                            next_fire_at: next_fire_at.or(pending.next_fire_at),
                            max_age_ms,
                            ..pending
                        },
                    );
                }
            }
            _ => {}
        }
        effects
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_job_regex_reads_like_v8() {
        let id = |t: &str| {
            JOB_RE
                .captures(t)
                .map(|c| (c[1].to_owned(), c[2].to_owned()))
        };
        assert_eq!(id("job abc (x)"), Some(("abc".into(), "x".into())));
        // GF795.
        assert_eq!(
            id("Scheduled one-shot task ab12 (Jan 5)."),
            Some(("ab12".into(), "Jan 5".into()))
        );
        assert_eq!(
            id("JOB AbC1 (Every minute)"),
            Some(("AbC1".into(), "Every minute".into()))
        );
        assert_eq!(id("job\u{feff}a (b)"), Some(("a".into(), "b".into())));
        assert_eq!(id("job\u{85}a (b)"), None);
        assert_eq!(id("job \u{212a}x (k)"), None);
        assert_eq!(id("\u{17f}job a (b)"), Some(("a".into(), "b".into())));
        assert!(!says_session_only("\u{17f}ession-only"));
        assert!(says_session_only("SESSION ONLY"));
    }

    #[test]
    fn read_cancelled_loop_wakeups_handles_receipts() {
        assert_eq!(read_cancelled_loop_wakeups(None), 0);
        assert_eq!(read_cancelled_loop_wakeups(Some(&json!(null))), 0);
        assert_eq!(read_cancelled_loop_wakeups(Some(&json!({}))), 0);
        assert_eq!(
            read_cancelled_loop_wakeups(Some(&json!({"cancelled_loop_wakeups": 0}))),
            0
        );
        assert_eq!(
            read_cancelled_loop_wakeups(Some(&json!({"cancelled_loop_wakeups": -2}))),
            0
        );
        assert_eq!(
            read_cancelled_loop_wakeups(Some(&json!({"cancelled_loop_wakeups": 2.9}))),
            2
        );
        assert_eq!(
            read_cancelled_loop_wakeups(Some(&json!({"cancelled_loop_wakeups": "2"}))),
            0
        );
    }

    #[test]
    fn read_cron_max_age_ms_handles_structured_and_text_inputs() {
        const DAY_MS: f64 = 24.0 * 60.0 * 60.0 * 1000.0;
        assert_eq!(read_cron_max_age_ms(None, ""), None);
        assert_eq!(read_cron_max_age_ms(Some(&json!(null)), "no expiry"), None);
        assert_eq!(read_cron_max_age_ms(Some(&json!({})), "no expiry"), None);
        // Structured `maxAgeMs`: 0 resolves to the 30-day ceiling; positive passes through.
        assert_eq!(
            read_cron_max_age_ms(Some(&json!({"maxAgeMs": 0})), ""),
            Some(LOOP_RECURRING_MAX_AGE_MS)
        );
        assert_eq!(
            read_cron_max_age_ms(Some(&json!({"maxAgeMs": 86_400_000})), ""),
            Some(DAY_MS)
        );
        // Structured takes precedence over text.
        assert_eq!(
            read_cron_max_age_ms(
                Some(&json!({"maxAgeMs": 3.0 * DAY_MS})),
                "Auto-expires after 7 days."
            ),
            Some(3.0 * DAY_MS)
        );
        // Invalid structured values fall back to text.
        assert_eq!(
            read_cron_max_age_ms(
                Some(&json!({"maxAgeMs": -1})),
                "Auto-expires after 30 days."
            ),
            Some(30.0 * DAY_MS)
        );
        assert_eq!(
            read_cron_max_age_ms(Some(&json!({"maxAgeMs": "30"})), "auto-expires after 1 day"),
            Some(DAY_MS)
        );
        // Non-positive day counts and non-ASCII case folding do not match.
        assert_eq!(
            read_cron_max_age_ms(None, "Auto-expires after 0 days"),
            None
        );
        assert_eq!(
            read_cron_max_age_ms(None, "Auto-expire\u{17f} after 7 days"),
            None
        );
    }

    #[test]
    fn tracker_populates_max_age_ms_only_for_recurring_crons() {
        let mut tracker = LoopTracker::default();
        // 1. Recurring cron with structured `maxAgeMs: 0` (30d ceiling) and `nextFireAt`.
        tracker.track(
            &json!({
                "type": "assistant",
                "message": {
                    "role": "assistant",
                    "content": [{
                        "type": "tool_use",
                        "id": "tu_r30",
                        "name": "CronCreate",
                        "input": {"cron": "*/5 * * * *", "prompt": "check"}
                    }]
                }
            }),
            1_000,
        );
        tracker.track(
            &json!({
                "type": "user",
                "tool_use_result": {"maxAgeMs": 0, "nextFireAt": 2_000},
                "message": {
                    "role": "user",
                    "content": [{
                        "type": "tool_result",
                        "tool_use_id": "tu_r30",
                        "content": "Scheduled recurring job c30 (Every 5 minutes)."
                    }]
                }
            }),
            1_100,
        );

        // 2. Recurring cron with text-only "Auto-expires after 14 days."
        tracker.track(
            &json!({
                "type": "assistant",
                "message": {
                    "role": "assistant",
                    "content": [{
                        "type": "tool_use",
                        "id": "tu_r14",
                        "name": "CronCreate",
                        "input": {"cron": "0 * * * *", "prompt": "hourly", "recurring": true}
                    }]
                }
            }),
            2_000,
        );
        tracker.track(
            &json!({
                "type": "user",
                "message": {
                    "role": "user",
                    "content": [{
                        "type": "tool_result",
                        "tool_use_id": "tu_r14",
                        "content": "Scheduled recurring job c14 (Every hour). Auto-expires after 14 days."
                    }]
                }
            }),
            2_100,
        );

        // 3. One-shot cron never stores `maxAgeMs` even if the result carries one.
        tracker.track(
            &json!({
                "type": "assistant",
                "message": {
                    "role": "assistant",
                    "content": [{
                        "type": "tool_use",
                        "id": "tu_once",
                        "name": "CronCreate",
                        "input": {"cron": "0 9 * * *", "prompt": "once", "recurring": false}
                    }]
                }
            }),
            3_000,
        );
        tracker.track(
            &json!({
                "type": "user",
                "tool_use_result": {"maxAgeMs": 86_400_000, "recurring": false},
                "message": {
                    "role": "user",
                    "content": [{
                        "type": "tool_result",
                        "tool_use_id": "tu_once",
                        "content": "Scheduled one-shot task once1 (At 9:00 AM). Auto-expires after 7 days."
                    }]
                }
            }),
            3_100,
        );

        let loops = tracker.loops();
        assert_eq!(loops.len(), 3);
        assert_eq!(loops[0].id, "c30");
        assert_eq!(loops[0].max_age_ms, Some(LOOP_RECURRING_MAX_AGE_MS));
        let j0 = loops[0].to_json();
        assert_eq!(j0["maxAgeMs"], json!(2_592_000_000i64));
        // Key order: `maxAgeMs` follows `nextFireAt` (matches TS object spread).
        let keys: Vec<&str> = j0.as_object().unwrap().keys().map(String::as_str).collect();
        let nf_idx = keys.iter().position(|k| *k == "nextFireAt").unwrap();
        let ma_idx = keys.iter().position(|k| *k == "maxAgeMs").unwrap();
        assert_eq!(ma_idx, nf_idx + 1, "keys: {keys:?}");

        assert_eq!(loops[1].id, "c14");
        assert_eq!(
            loops[1].max_age_ms,
            Some(14.0 * 24.0 * 60.0 * 60.0 * 1000.0)
        );
        assert_eq!(loops[1].to_json()["maxAgeMs"], json!(1_209_600_000i64));

        assert_eq!(loops[2].id, "once1");
        assert!(!loops[2].recurring);
        assert_eq!(loops[2].max_age_ms, None);
        assert!(loops[2].to_json().get("maxAgeMs").is_none());
    }
}
