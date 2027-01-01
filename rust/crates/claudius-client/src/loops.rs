//! The loop helpers the hook calls: `lib/shared/stop-self-paced-loop.ts`
//! (`isScheduleWakeupStop`, `markWakeupsStopped`) and
//! `lib/shared/session-loops.ts` (`isForkedCopy`, `readCronNextFireAt`,
//! `readCronRecurring`, `readCronMaxAgeMs`, `loopEndsAt`), with the client's
//! `ScheduledLoop` shape (`lib/client/types.ts`).
//!
//! `isScheduleWakeupStop`, `isForkedCopy`, `readCronNextFireAt` and
//! `readEndedLoopWakeup` are the server's ports (`claudius_core::session_loops`),
//! which the server's loop reducer already pins against the TS.
//! `scheduledLoopCancelPrompt` and `isStaleWakeup` are the rail chip's and
//! the `/schedule` page's (also in `claudius_core::session_loops`).

use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::text::AsciiCi;
use crate::types::{JsRecord, num};

pub use claudius_core::session_loops::{
    is_forked_copy, is_schedule_wakeup_stop, read_cron_durable, read_cron_next_fire_at,
    read_cron_text, read_ended_loop_wakeup,
};

/// `LOOP_DEFAULT_MAX_AGE_MS` (CC 2.1.330): 7 days in ms, the engine's default
/// age limit for recurring crons created without an explicit `maxAgeMs`.
pub const LOOP_DEFAULT_MAX_AGE_MS: f64 = 7.0 * 24.0 * 60.0 * 60.0 * 1000.0;

/// `LOOP_RECURRING_MAX_AGE_MS` (CC 2.1.330 / SDK 0.3.332): 30 days in ms, the
/// ceiling to which `maxAgeMs: 0` ("never") is held.
pub const LOOP_RECURRING_MAX_AGE_MS: f64 = 30.0 * 24.0 * 60.0 * 60.0 * 1000.0;

static AUTO_EXPIRES_DAYS: LazyLock<AsciiCi> =
    LazyLock::new(|| AsciiCi::new(r"auto-expires after ([0-9]+) days?"));
static RECURRING_JOB: LazyLock<AsciiCi> = LazyLock::new(|| AsciiCi::new("scheduled recurring job"));
static ONE_SHOT_TASK: LazyLock<AsciiCi> = LazyLock::new(|| AsciiCi::new("scheduled one-shot task"));

/// `ScheduledLoop["kind"]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScheduledLoopKind {
    Cron,
    Wakeup,
}

/// `ScheduledLoop`: a `CronCreate` / `ScheduleWakeup` the agent armed.
/// `cron`, `humanSchedule` and `delaySeconds` are always there (`null`
/// when they don't apply).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledLoop {
    pub kind: ScheduledLoopKind,
    pub id: String,
    pub tool_use_id: String,
    #[serde(default)]
    pub cron: Option<String>,
    #[serde(default)]
    pub human_schedule: Option<String>,
    #[serde(default, with = "num::opt")]
    pub delay_seconds: Option<f64>,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub recurring: bool,
    pub durable: bool,
    #[serde(with = "num")]
    pub started_at: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub noop: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "num::opt")]
    pub noop_streak: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "num::opt")]
    pub next_fire_at: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "num::opt")]
    pub max_age_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherited: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancelled: Option<bool>,
}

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
    if let Some(caps) = AUTO_EXPIRES_DAYS.captures(text)
        && let Some((s, e)) = caps[1]
        && let Ok(days) = text[s..e].parse::<f64>()
        && days > 0.0
    {
        return Some(days * 24.0 * 60.0 * 60.0 * 1000.0);
    }
    None
}

/// `readCronRecurring(toolUseResult, text)` (`lib/shared/session-loops.ts`,
/// SDK 0.3.332 / CC 2.1.330): structured `tool_use_result.recurring` first,
/// then `"Scheduled recurring job"` (`true`) / `"Scheduled one-shot task"`
/// (`false`). `None` when neither says.
pub fn read_cron_recurring(tool_use_result: Option<&Value>, text: &str) -> Option<bool> {
    if let Some(b) = tool_use_result
        .and_then(Value::as_object)
        .and_then(|o| o.get("recurring"))
        .and_then(Value::as_bool)
    {
        return Some(b);
    }
    if RECURRING_JOB.is_match(text) {
        return Some(true);
    }
    if ONE_SHOT_TASK.is_match(text) {
        return Some(false);
    }
    None
}

/// `loopEndsAt(loop)` (`lib/shared/session-loops.ts`, CC 2.1.330): epoch ms at
/// which a recurring cron ends; `None` for wake-ups and one-shot crons.
pub fn loop_ends_at(l: &ScheduledLoop) -> Option<f64> {
    if l.kind != ScheduledLoopKind::Cron || !l.recurring {
        return None;
    }
    Some(l.started_at + l.max_age_ms.unwrap_or(LOOP_DEFAULT_MAX_AGE_MS))
}

/// `markWakeupsStopped(prev, stopAt)`: every live (not cancelled) wake-up
/// armed at or before `stop_at` (any, without one) is `cancelled: true`;
/// crons are left alone and every entry keeps its place.
pub fn mark_wakeups_stopped(loops: &mut JsRecord<ScheduledLoop>, stop_at: Option<f64>) -> bool {
    let mut changed = false;
    for l in loops.values_mut() {
        if l.kind != ScheduledLoopKind::Wakeup || l.cancelled == Some(true) {
            continue;
        }
        if stop_at.is_some_and(|at| l.started_at > at) {
            continue;
        }
        l.cancelled = Some(true);
        changed = true;
    }
    changed
}
