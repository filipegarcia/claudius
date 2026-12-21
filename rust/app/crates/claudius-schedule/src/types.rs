//! The JSON the Schedule page reads (`Job`, `Run` with its `attached`,
//! `SessionLoopListItem`), and the page's small pure rules: `fmtRel`,
//! `fmtUsd`, the run line, `isScheduleDue`, `activeSkip`, the loop chip's
//! cadence, `CRON_PRESETS` and the en-US `toLocale…` texts.

use chrono::{DateTime, Datelike as _, TimeZone, Timelike as _};
use claudius_agent::js;
use claudius_core::schedule_skip::SKIP_PREVIOUS_RUN;
use claudius_core::session_loops::{LoopKind, SessionLoop, is_stale_wakeup};
use claudius_status::line::to_fixed;
use serde_json::Value;

/// CC 2.1.337 (`182b6eec`): SDK run ended with `is_error: true` when auto mode
/// could not check an action.
pub const RUN_AUTO_MODE_UNCHECKED: &str = "auto_mode_unchecked";
/// CC 2.1.337 (`182b6eec`): final result had `is_error: true` with no error text.
pub const RUN_ENDED_ON_ERROR: &str = "result_is_error";
/// CC 2.1.347 (`fa22b9bf`, `d7b6ccb6`): run stopped on an `AskUserQuestion`
/// nobody was there to answer.
pub const RUN_ENDED_WITH_QUESTION: &str = "ended_with_question";

/// `runNoteText(note)` (`lib/shared/schedule-skip.ts`, CC 2.1.337 & 2.1.347):
/// readable text for a known run note; unknown notes pass through unchanged.
pub fn run_note_text(note: &str) -> &str {
    match note {
        RUN_AUTO_MODE_UNCHECKED => "Auto mode couldn't check an action, so it was refused",
        RUN_ENDED_ON_ERROR => "The run ended on an error",
        RUN_ENDED_WITH_QUESTION => "Claude stopped on a question nobody was there to answer",
        other => claudius_core::schedule_skip::run_note_text(other),
    }
}

/// `RunStatus` (scheduler-store.ts:37; CC 2.1.347 adds `needs_input`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunStatus {
    Running,
    Success,
    Error,
    Cancelled,
    Skipped,
    NeedsInput,
}

impl RunStatus {
    pub fn parse(s: &str) -> Option<RunStatus> {
        Some(match s {
            "running" => RunStatus::Running,
            "success" => RunStatus::Success,
            "error" => RunStatus::Error,
            "cancelled" => RunStatus::Cancelled,
            "skipped" => RunStatus::Skipped,
            "needs_input" => RunStatus::NeedsInput,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            RunStatus::Running => "running",
            RunStatus::Success => "success",
            RunStatus::Error => "error",
            RunStatus::Cancelled => "cancelled",
            RunStatus::Skipped => "skipped",
            RunStatus::NeedsInput => "needs_input",
        }
    }

    /// `STATUS_TONES` (page.tsx:46): the Tailwind palette, `None` for
    /// `skipped`'s panel-and-muted.
    pub fn tone(self) -> Option<&'static str> {
        match self {
            RunStatus::Running => Some("sky"),
            RunStatus::Success => Some("emerald"),
            RunStatus::Error => Some("red"),
            RunStatus::Cancelled => Some("amber"),
            RunStatus::Skipped => None,
            RunStatus::NeedsInput => Some("blue"),
        }
    }
}

fn str_of(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn num_of(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(Value::as_f64)
}

/// `Job` (scheduler-store.ts:7), as the page reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub id: String,
    pub name: String,
    pub cron: String,
    pub prompt: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub cwd: String,
    pub enabled: bool,
    pub created_at: Option<f64>,
    pub updated_at: Option<f64>,
    pub last_run_at: Option<f64>,
    pub next_run_at: Option<f64>,
    pub last_status: Option<String>,
    pub last_skip_reason: Option<String>,
    pub last_skip_at: Option<f64>,
}

impl Job {
    pub fn from_json(v: &Value) -> Job {
        Job {
            id: v
                .get("id")
                .map(|x| js::to_string(Some(x)))
                .unwrap_or_default(),
            name: str_of(v, "name").unwrap_or_default(),
            cron: str_of(v, "cron").unwrap_or_default(),
            prompt: str_of(v, "prompt").unwrap_or_default(),
            model: str_of(v, "model"),
            effort: str_of(v, "effort"),
            cwd: str_of(v, "cwd").unwrap_or_default(),
            enabled: v.get("enabled").is_some_and(js::truthy),
            created_at: num_of(v, "createdAt"),
            updated_at: num_of(v, "updatedAt"),
            last_run_at: num_of(v, "lastRunAt"),
            next_run_at: num_of(v, "nextRunAt"),
            last_status: str_of(v, "lastStatus"),
            last_skip_reason: str_of(v, "lastSkipReason"),
            last_skip_at: num_of(v, "lastSkipAt"),
        }
    }

    /// The job page's Effort stat (`job-effort`, page.tsx:625-627):
    /// `job.effort &&`, so a job left on "Default" (no effort, or an empty
    /// one) has no stat.
    pub fn effort_stat(&self) -> Option<&str> {
        self.effort.as_deref().filter(|e| !e.is_empty())
    }
}

/// `RunWithLive` (page.tsx:44): a stored `Run` plus the runs route's
/// `attached`.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub id: String,
    pub job_id: String,
    pub started_at: f64,
    pub ended_at: Option<f64>,
    pub status: RunStatus,
    pub note: Option<String>,
    pub cost_usd: Option<f64>,
    pub input_tokens: Option<f64>,
    pub output_tokens: Option<f64>,
    /// The captured events, as stored.
    pub transcript: Vec<Value>,
    pub attached: bool,
}

impl Run {
    pub fn from_json(v: &Value) -> Run {
        Run {
            id: v
                .get("id")
                .map(|x| js::to_string(Some(x)))
                .unwrap_or_default(),
            job_id: str_of(v, "jobId").unwrap_or_default(),
            started_at: num_of(v, "startedAt").unwrap_or(f64::NAN),
            ended_at: num_of(v, "endedAt"),
            status: v
                .get("status")
                .and_then(Value::as_str)
                .and_then(RunStatus::parse)
                .unwrap_or(RunStatus::Error),
            note: str_of(v, "note"),
            cost_usd: num_of(v, "costUsd"),
            input_tokens: num_of(v, "inputTokens"),
            output_tokens: num_of(v, "outputTokens"),
            transcript: v
                .get("transcript")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            attached: v.get("attached").is_some_and(js::truthy),
        }
    }

    /// The run line's duration (page.tsx:664, :709): `endedAt - startedAt`
    /// as `${Math.round(dur / 100) / 10}s`, `—` without an end (or a zero
    /// span).
    pub fn duration_text(&self) -> String {
        let dur = match self.ended_at {
            Some(e) if e != 0.0 => e - self.started_at,
            _ => 0.0,
        };
        if dur == 0.0 || dur.is_nan() {
            return "—".into();
        }
        format!("{}s", js::number_to_string(js_round(dur / 100.0) / 10.0))
    }

    /// The run line's second row (page.tsx:708-711).
    pub fn line(&self) -> String {
        let mut s = format!("{} · {}", self.duration_text(), fmt_usd(self.cost_usd));
        if let Some(n) = self.note.as_deref().filter(|n| !n.is_empty()) {
            s.push_str(" · ");
            s.push_str(run_note_text(n));
        }
        s
    }

    /// `runStatusLabel(status)` (page.tsx:62, CC 2.1.347): `Live` while
    /// running, `Needs input` for `needs_input`, else the status code.
    pub fn chip(&self) -> &'static str {
        match self.status {
            RunStatus::Running => "Live",
            RunStatus::NeedsInput => "Needs input",
            _ => self.status.as_str(),
        }
    }

    /// `${run.id}:${run.status}`: the transcript's live buffer resets when
    /// it changes (page.tsx:749).
    pub fn key(&self) -> String {
        format!("{}:{}", self.id, self.status.as_str())
    }

    /// The runs list's `run-live-kind-<id>` chip (page.tsx:686-705, CC
    /// 2.1.221): only a running run has one, and it says whether a tab has
    /// the run's live stream open.
    pub fn live_kind(&self) -> Option<LiveKind> {
        if self.status != RunStatus::Running {
            return None;
        }
        Some(if self.attached {
            LiveKind {
                label: "attached",
                tooltip: "Attached — a tab has this run's live stream open",
                icon: "Eye",
            }
        } else {
            LiveKind {
                label: "unattended",
                tooltip: "Unattended — running with no live viewer",
                icon: "EyeOff",
            }
        })
    }

    /// `RunTranscript`'s stats, in order (page.tsx:811-821): the selector's
    /// suffix, the label and the value. `attached` is deliberately not one
    /// of them (page.tsx:801-810): opening the pane is what attaches.
    pub fn stats<Tz: TimeZone>(&self, tz: &Tz) -> Vec<RunStat> {
        let mut out = vec![RunStat {
            key: "started",
            label: "Started",
            value: locale_string(tz, self.started_at),
        }];
        // `run.endedAt &&`: 0 is falsy.
        if let Some(e) = self.ended_at.filter(|e| *e != 0.0) {
            out.push(RunStat {
                key: "ended",
                label: "Ended",
                value: locale_string(tz, e),
            });
        }
        out.push(RunStat {
            key: "status",
            label: "Status",
            value: self.chip().into(),
        });
        if self.cost_usd.is_some() {
            out.push(RunStat {
                key: "cost",
                label: "Cost",
                value: fmt_usd(self.cost_usd),
            });
        }
        if let Some(n) = self.input_tokens {
            out.push(RunStat {
                key: "in",
                label: "In tok",
                value: locale_number(n),
            });
        }
        if let Some(n) = self.output_tokens {
            out.push(RunStat {
                key: "out",
                label: "Out tok",
                value: locale_number(n),
            });
        }
        out
    }
}

/// A live run's chip: see [`Run::live_kind`]. `label` is drawn upper-cased
/// (`uppercase`), `tooltip` is the `title`, `icon` the lucide name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveKind {
    pub label: &'static str,
    pub tooltip: &'static str,
    pub icon: &'static str,
}

/// One of a run's stats: see [`Run::stats`]. Drawn as
/// `schedule-stat-<key>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunStat {
    pub key: &'static str,
    pub label: &'static str,
    pub value: String,
}

/// `Math.round`: half up, toward +∞.
pub fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// `SessionLoopListItem` (session-loops.ts): the loop and its session.
#[derive(Clone, Debug, PartialEq)]
pub struct LoopItem {
    pub inner: SessionLoop,
    pub session_id: String,
    pub session_title: Option<String>,
}

impl LoopItem {
    pub fn from_json(v: &Value) -> LoopItem {
        let kind = if v.get("kind").and_then(Value::as_str) == Some("wakeup") {
            LoopKind::Wakeup
        } else {
            LoopKind::Cron
        };
        LoopItem {
            inner: SessionLoop {
                kind,
                id: str_of(v, "id").unwrap_or_default(),
                tool_use_id: str_of(v, "toolUseId").unwrap_or_default(),
                cron: str_of(v, "cron"),
                human_schedule: str_of(v, "humanSchedule"),
                delay_seconds: num_of(v, "delaySeconds"),
                prompt: str_of(v, "prompt").unwrap_or_default(),
                reason: str_of(v, "reason"),
                recurring: v.get("recurring").is_some_and(js::truthy),
                durable: v.get("durable").is_some_and(js::truthy),
                started_at: num_of(v, "startedAt").unwrap_or(0.0) as i64,
                next_fire_at: num_of(v, "nextFireAt"),
                max_age_ms: num_of(v, "maxAgeMs"),
                noop: v.get("noop").is_some_and(js::truthy),
                noop_streak: num_of(v, "noopStreak").unwrap_or(0.0).max(0.0) as u64,
                cancelled: v.get("cancelled").is_some_and(js::truthy),
                inherited: v.get("inherited").is_some_and(js::truthy),
            },
            session_id: str_of(v, "sessionId").unwrap_or_default(),
            session_title: str_of(v, "sessionTitle"),
        }
    }

    /// `${loop.sessionId}:${loop.id}`: the cancelling marker's key.
    pub fn key(&self) -> String {
        format!("{}:{}", self.session_id, self.inner.id)
    }

    pub fn is_wakeup(&self) -> bool {
        self.inner.kind == LoopKind::Wakeup
    }

    /// The chip's headline (page.tsx:926-937).
    pub fn cadence(&self, now: f64) -> String {
        let l = &self.inner;
        if l.kind == LoopKind::Wakeup {
            if l.cancelled {
                return "stopped".into();
            }
            let Some(delay) = l.delay_seconds else {
                return "self-paced".into();
            };
            let elapsed = ((now - l.started_at as f64) / 1000.0).max(0.0);
            let remaining = delay - elapsed;
            if remaining <= 0.0 {
                return "due now".into();
            }
            return format!(
                "fires in {}",
                claudius_panels::format::fmt_elapsed_sec(remaining)
            );
        }
        l.human_schedule
            .clone()
            .or_else(|| l.cron.clone())
            .unwrap_or_else(|| "scheduled".into())
    }

    /// The prompt's first line (page.tsx:1003):
    /// `loop.prompt.trim().split("\n")[0]`.
    pub fn first_line(&self) -> String {
        js::trim(&self.inner.prompt)
            .split('\n')
            .next()
            .unwrap_or("")
            .to_owned()
    }

    /// `in ${loop.sessionTitle ?? loop.sessionId.slice(0, 8) + "…"}`
    /// (page.tsx:1010).
    pub fn session_text(&self) -> String {
        match &self.session_title {
            Some(t) => format!("in {t}"),
            None => {
                let units: Vec<u16> = self.session_id.encode_utf16().take(8).collect();
                format!("in {}…", String::from_utf16_lossy(&units))
            }
        }
    }

    /// The quiet-hold chip (page.tsx:961-970), when `noop`.
    pub fn quiet_hold(&self) -> Option<String> {
        if !self.inner.noop {
            return None;
        }
        Some(if self.inner.noop_streak > 1 {
            format!("quiet hold ×{}", self.inner.noop_streak)
        } else {
            "quiet hold".into()
        })
    }

    /// The cron under a humanized one (page.tsx:1006).
    pub fn cron_under(&self) -> Option<&str> {
        let l = &self.inner;
        (l.kind == LoopKind::Cron && l.human_schedule.is_some())
            .then_some(l.cron.as_deref())
            .flatten()
            .filter(|c| !c.is_empty())
    }

    /// `isStaleWakeup(loop, now)`.
    pub fn is_stale(&self, now: f64) -> bool {
        is_stale_wakeup(&self.inner, now)
    }
}

/// `CRON_PRESETS` (cron.ts:127).
pub const CRON_PRESETS: [(&str, &str); 6] = [
    ("Every 5 min", "*/5 * * * *"),
    ("Every 15 min", "*/15 * * * *"),
    ("Hourly", "0 * * * *"),
    ("Daily 9 AM", "0 9 * * *"),
    ("Weekdays 9 AM", "0 9 * * 1-5"),
    ("Mondays 9 AM", "0 9 * * 1"),
];

/// `isScheduleDue` (schedule-due.ts): present, finite and at/before `now`.
pub fn is_schedule_due(next_run_at: Option<f64>, now: f64) -> bool {
    next_run_at.is_some_and(|t| t.is_finite() && t <= now)
}

/// What `activeSkip` returns (schedule-skip.ts:42).
#[derive(Clone, Debug, PartialEq)]
pub struct Skip {
    pub reason: String,
    pub at: f64,
    pub text: String,
}

/// `activeSkip(job)` (schedule-skip.ts:42-50): the skip the job page
/// explains, or `None`.
pub fn active_skip(job: &Job) -> Option<Skip> {
    let reason = job.last_skip_reason.as_deref().filter(|r| !r.is_empty())?;
    let at = job.last_skip_at.filter(|a| a.is_finite())?;
    if job.last_run_at.is_some_and(|r| r > at) {
        return None;
    }
    if reason == SKIP_PREVIOUS_RUN && job.last_status.as_deref() != Some("running") {
        return None;
    }
    Some(Skip {
        reason: reason.to_owned(),
        at,
        text: run_note_text(reason).to_owned(),
    })
}

/// `fmtUsd(n)` (page.tsx:63).
pub fn fmt_usd(n: Option<f64>) -> String {
    match n {
        None => "—".into(),
        Some(0.0) => "$0.00".into(),
        Some(n) if n < 0.01 => format!("${}", to_fixed(n, 4)),
        Some(n) => format!("${}", to_fixed(n, 3)),
    }
}

/// `fmtRel(ms)` (page.tsx:54) at `now`, the date in `tz`.
pub fn fmt_rel<Tz: TimeZone>(ms: Option<f64>, now: f64, tz: &Tz) -> String {
    let ms = match ms {
        Some(m) if m != 0.0 && !m.is_nan() => m,
        _ => return "—".into(),
    };
    let diff = now - ms;
    if diff < 60_000.0 {
        return format!("{}s ago", js::number_to_string((diff / 1000.0).floor()));
    }
    if diff < 3_600_000.0 {
        return format!("{}m ago", js::number_to_string((diff / 60_000.0).floor()));
    }
    if diff < 86_400_000.0 {
        return format!(
            "{}h ago",
            js::number_to_string((diff / 3_600_000.0).floor())
        );
    }
    locale_date(tz, ms)
}

/// The jobs list's `next …` (page.tsx:379): `—`, `Due`, or the local time.
pub fn next_short<Tz: TimeZone>(next: Option<f64>, now: f64, tz: &Tz) -> String {
    match next {
        None => "—".into(),
        Some(_) if is_schedule_due(next, now) => "Due".into(),
        Some(t) => locale_time(tz, t),
    }
}

/// The detail's `Next` stat (page.tsx:613-621): `—`, `Due`, or the local
/// date and time.
pub fn next_long<Tz: TimeZone>(next: Option<f64>, now: f64, tz: &Tz) -> String {
    match next {
        None => "—".into(),
        Some(_) if is_schedule_due(next, now) => "Due".into(),
        Some(t) => locale_string(tz, t),
    }
}

fn at<Tz: TimeZone>(tz: &Tz, ms: f64) -> Option<DateTime<Tz>> {
    if !ms.is_finite() || ms.abs() > 8.64e15 {
        return None;
    }
    tz.timestamp_millis_opt(ms as i64).single()
}

/// `new Date(ms).toLocaleDateString()` in en-US: `11/26/2026`.
pub fn locale_date<Tz: TimeZone>(tz: &Tz, ms: f64) -> String {
    match at(tz, ms) {
        Some(d) => format!("{}/{}/{}", d.month(), d.day(), d.year()),
        None => "Invalid Date".into(),
    }
}

/// `new Date(ms).toLocaleTimeString()` in en-US: `8:00:00 PM`.
pub fn locale_time<Tz: TimeZone>(tz: &Tz, ms: f64) -> String {
    let Some(d) = at(tz, ms) else {
        return "Invalid Date".into();
    };
    let (pm, h) = d.hour12();
    format!(
        "{h}:{:02}:{:02} {}",
        d.minute(),
        d.second(),
        if pm { "PM" } else { "AM" }
    )
}

/// `new Date(ms).toLocaleString()` in en-US: `11/26/2026, 8:00:00 PM`.
pub fn locale_string<Tz: TimeZone>(tz: &Tz, ms: f64) -> String {
    match at(tz, ms) {
        Some(d) => format!(
            "{}/{}/{}, {}",
            d.month(),
            d.day(),
            d.year(),
            locale_time(tz, ms)
        ),
        None => "Invalid Date".into(),
    }
}

/// `n.toLocaleString()` in en-US (the token counts), as the rail ports it.
pub fn locale_number(n: f64) -> String {
    claudius_panels::format::locale_number(n)
}

/// The header's count (page.tsx:307-308): `(N)`, or `(N · M live)` when
/// any session loop is listed (M counts the ones not cancelled, stale or
/// not).
pub fn header_count(jobs: usize, loops: &[LoopItem]) -> String {
    if loops.is_empty() {
        format!("({jobs})")
    } else {
        let live = loops.iter().filter(|l| !l.inner.cancelled).count();
        format!("({jobs} · {live} live)")
    }
}
