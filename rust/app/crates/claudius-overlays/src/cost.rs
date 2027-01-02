//! The session cost & usage overlay's rules (`CostOverlay.tsx`, `/cost`):
//! - Session stat grid (`fmtUsd`, `fmtMs`, `fmtTokens`, 8 stats)
//! - Prompt cache ratios (`lib/shared/prompt-cache.ts`: `computePromptCacheStats`)
//! - Plan rate-limit windows (`WINDOW_LABELS`, `fmtUtilization` with `clampPct`,
//!   `fmtResetsAt`, `fmtAsOf`, stale dimming, `modelScoped`, gateway `spendLimit`,
//!   usage-credits `extraUsage`, `UsageBar` tone & fill)
//! - Usage behaviours & recommendations (`lib/shared/usage-behaviors.ts`:
//!   `filterUsageFlags`, `usageFlagCopy`, `extractUsageBehaviors`, Day/Week period)
//! - Account attribution (`Billed to`, `driftFromActive`, hidden at `<= 1` accounts)
//! - Footer model note + `"View all cost →"` link to `/cost`.
//!
//! [`crate::view::cost::CostOverlayView`] draws it.

use chrono::TimeZone;
use claudius_core::image_size::js_round;
use claudius_locale::Style;
use serde_json::Value;

use crate::context::to_fixed;
use crate::data::Reply;

/// `<Overlay title="Session cost & usage" subtitle="/cost · /usage · /stats" width={520}>`.
pub const TITLE: &str = "Session cost & usage";
pub const SUBTITLE: &str = "/cost · /usage · /stats";
pub const WIDTH: f32 = 520.0;

/// Missing value placeholder (`CostOverlay.tsx:63, :147-154, :180, :184, :287, :310, :351`).
pub const NONE: &str = "—";

/// The CLI's `/usage` only warns about behaviours at or above this share
/// (`lib/shared/usage-behaviors.ts:75`).
pub const USAGE_FLAG_THRESHOLD_PCT: f64 = 10.0;

pub const VIEW_ALL_COST_HREF: &str = "/cost";
pub const VIEW_ALL_COST_LABEL: &str = "View all cost →";
pub const STALE_TOOLTIP: &str =
    "The usage endpoint didn't respond on the last attempt — showing the last known values.";
pub const RATE_LIMITS_UNAVAILABLE: &str = "Plan rate limits not available for this session type.";
pub const GATEWAY_SPEND_LIMIT_CAPTION: &str = "Enforced by your organization's Claude apps gateway — separate from Anthropic's own rate-limit windows above and from Claudius's client-side caps under the Cost page's Limits tab.";
/// The caption under the credits row once the monthly limit is used up.
pub const EXTRA_USAGE_AT_LIMIT_CAPTION: &str = "Monthly limit reached.";

pub const EXTRA_USAGE_CAPTION: &str =
    "Extra-usage credits spent this month beyond your plan's included limits.";
pub const BEHAVIORS_HEADING: &str = "What's contributing to your limits usage?";
pub const BEHAVIORS_SUBTITLE: &str = "Approximate, based on local sessions on this machine — does not include other devices or claude.ai";
pub const BEHAVIORS_EMPTY: &str = "Nothing over 10% in this period — try the other window.";
pub const FOOTER_NOTE: &str =
    "totals persist across restarts; live turns update as estimates until the turn completes.";

/// `SessionUsage` (`lib/shared/events.ts:822-833`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionUsage {
    pub total_cost_usd: f64,
    pub num_turns: f64,
    pub duration_ms: f64,
    pub duration_api_ms: f64,
    pub input_tokens: f64,
    pub output_tokens: f64,
    pub cache_read_input_tokens: f64,
    pub cache_creation_input_tokens: f64,
}

impl SessionUsage {
    /// Parses `ChatState.usage` (returns `None` when null/non-object).
    pub fn from_json(v: &Value) -> Option<Self> {
        let obj = v.as_object()?;
        Some(SessionUsage {
            total_cost_usd: finite_num(obj.get("totalCostUsd")),
            num_turns: finite_num(obj.get("numTurns")),
            duration_ms: finite_num(obj.get("durationMs")),
            duration_api_ms: finite_num(obj.get("durationApiMs")),
            input_tokens: finite_num(obj.get("inputTokens")),
            output_tokens: finite_num(obj.get("outputTokens")),
            cache_read_input_tokens: finite_num(obj.get("cacheReadInputTokens")),
            cache_creation_input_tokens: finite_num(obj.get("cacheCreationInputTokens")),
        })
    }
}

/// One utilization window from `planUsage.rateLimits` (`lib/client/types.ts:768-771`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlanUsageWindow {
    pub utilization: Option<f64>,
    /// SDK 0.3.335 — one-decimal utilization percentage when sent by the server
    /// (display only; the progress bar keeps using `utilization`).
    pub utilization_precise: Option<f64>,
    pub resets_at: Option<String>,
}

/// One per-model weekly window (`lib/client/types.ts:799`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelScopedWindow {
    pub display_name: String,
    pub utilization: Option<f64>,
    /// SDK 0.3.335 — one-decimal utilization percentage when sent by the server.
    pub utilization_precise: Option<f64>,
    pub resets_at: Option<String>,
}

/// Gateway-enforced org spend limit (`lib/client/types.ts:808-813`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpendLimit {
    pub limit_usd: Option<f64>,
    pub used_usd: Option<f64>,
    pub utilization: Option<f64>,
    pub currency: Option<String>,
}

/// Usage-credits ("extra usage") spend (`lib/client/types.ts:818-824`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExtraUsage {
    pub is_enabled: bool,
    pub monthly_limit: Option<f64>,
    pub used_credits: Option<f64>,
    pub utilization: Option<f64>,
    pub currency: Option<String>,
}

impl ExtraUsage {
    /// `extraUsageAtMonthlyLimit` (`plan-usage.ts`, CC 2.1.329): the server
    /// also turns credits off once the monthly limit is used up.
    pub fn at_monthly_limit(&self) -> bool {
        !self.is_enabled
            && self
                .used_credits
                .zip(self.monthly_limit)
                .is_some_and(|(used, limit)| used >= limit)
    }

    /// Whether `/cost` shows the row.
    pub fn shown(&self) -> bool {
        self.is_enabled || self.at_monthly_limit()
    }

    /// The row's `$used / $limit[ CURRENCY]`.
    pub fn spend_pair(&self) -> String {
        let currency = self.currency.as_deref();
        fmt_spend_pair(
            Some(credits_to_major_units(
                self.used_credits.unwrap_or(0.0),
                currency,
            )),
            self.monthly_limit
                .map(|l| credits_to_major_units(l, currency)),
            currency,
        )
    }

    pub fn caption(&self) -> &'static str {
        if self.at_monthly_limit() {
            EXTRA_USAGE_AT_LIMIT_CAPTION
        } else {
            EXTRA_USAGE_CAPTION
        }
    }
}

/// `creditsToMajorUnits` (`plan-usage.ts`): credits are minor units (cents),
/// of a currency that has any.
pub fn credits_to_major_units(amount: f64, currency: Option<&str>) -> f64 {
    match currency.unwrap_or("USD").to_uppercase().as_str() {
        "JPY" | "KRW" | "VND" => amount,
        _ => amount / 100.0,
    }
}

/// `PlanRateLimits` (`lib/client/types.ts:783-835`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlanRateLimits {
    pub subscription_type: Option<String>,
    pub rate_limits_available: bool,
    /// Ordered `(key, window)` pairs from `planUsage.rateLimits` (null entries omitted).
    pub rate_limits: Vec<(String, PlanUsageWindow)>,
    pub model_scoped: Vec<ModelScopedWindow>,
    pub spend_limit: Option<SpendLimit>,
    pub extra_usage: Option<ExtraUsage>,
    pub fetched_at: Option<f64>,
    pub stale: bool,
}

impl PlanRateLimits {
    /// Parses `ChatState.plan_usage` (returns `None` when null/non-object).
    pub fn from_json(v: &Value) -> Option<Self> {
        let obj = v.as_object()?;
        let subscription_type = obj
            .get("subscriptionType")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let rate_limits_available = obj
            .get("rateLimitsAvailable")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut rate_limits = Vec::new();
        if rate_limits_available && let Some(rl) = obj.get("rateLimits").and_then(Value::as_object)
        {
            for (k, w) in rl {
                if let Some(w_obj) = w.as_object() {
                    rate_limits.push((
                        k.clone(),
                        PlanUsageWindow {
                            utilization: opt_finite_num(w_obj.get("utilization")),
                            utilization_precise: opt_finite_num(
                                w_obj
                                    .get("utilizationPrecise")
                                    .or_else(|| w_obj.get("utilization_precise")),
                            ),
                            resets_at: opt_non_empty_str(w_obj.get("resetsAt")),
                        },
                    ));
                }
            }
        }
        let mut model_scoped = Vec::new();
        if let Some(arr) = obj.get("modelScoped").and_then(Value::as_array) {
            for item in arr {
                if let Some(m) = item.as_object() {
                    model_scoped.push(ModelScopedWindow {
                        display_name: m
                            .get("displayName")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                        utilization: opt_finite_num(m.get("utilization")),
                        utilization_precise: opt_finite_num(
                            m.get("utilizationPrecise")
                                .or_else(|| m.get("utilization_precise")),
                        ),
                        resets_at: opt_non_empty_str(m.get("resetsAt")),
                    });
                }
            }
        }
        let spend_limit = obj
            .get("spendLimit")
            .and_then(Value::as_object)
            .map(|s| SpendLimit {
                limit_usd: opt_finite_num(s.get("limitUsd")),
                used_usd: opt_finite_num(s.get("usedUsd")),
                utilization: opt_finite_num(s.get("utilization")),
                currency: opt_non_empty_str(s.get("currency")),
            });
        let extra_usage = obj
            .get("extraUsage")
            .and_then(Value::as_object)
            .map(|e| ExtraUsage {
                is_enabled: e.get("isEnabled").and_then(Value::as_bool).unwrap_or(false),
                monthly_limit: opt_finite_num(e.get("monthlyLimit")),
                used_credits: opt_finite_num(e.get("usedCredits")),
                utilization: opt_finite_num(e.get("utilization")),
                currency: opt_non_empty_str(e.get("currency")),
            });
        let fetched_at = opt_finite_num(obj.get("fetchedAt"));
        let stale = obj.get("stale").and_then(Value::as_bool).unwrap_or(false);
        Some(PlanRateLimits {
            subscription_type,
            rate_limits_available,
            rate_limits,
            model_scoped,
            spend_limit,
            extra_usage,
            fetched_at,
            stale,
        })
    }

    /// Whether the rate-limits list has any windows to display
    /// (`CostOverlay.tsx:225`).
    pub fn has_windows(&self) -> bool {
        self.rate_limits_available
            && (!self.rate_limits.is_empty() || !self.model_scoped.is_empty())
    }
}

/// Account reference (`{ id, label }`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountRef {
    pub id: String,
    pub label: String,
}

/// Account attribution for the session (`CostOverlay.tsx:28`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CostAccount {
    pub id: String,
    pub label: String,
    pub drift_from_active: Option<AccountRef>,
}

/// All props `ChatSurface` hands to `CostOverlay` (`ChatSurface.tsx:3027-3035`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CostFacts {
    pub usage: Option<SessionUsage>,
    pub model: Option<String>,
    pub plan_usage: Option<PlanRateLimits>,
    pub account: Option<CostAccount>,
    pub accounts_configured: usize,
    pub session_id: Option<String>,
}

impl CostFacts {
    /// Attribution row is shown only when `account` is present and
    /// `accounts_configured > 1` (`CostOverlay.tsx:333`).
    pub fn show_account_attribution(&self) -> bool {
        self.account.is_some() && self.accounts_configured > 1
    }
}

/// One cell in the 2-column stat grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatCell {
    pub label: &'static str,
    pub value: String,
}

/// The 8 main stats in exact `CostOverlay.tsx:147-154` order.
pub fn stat_grid(usage: Option<&SessionUsage>) -> [StatCell; 8] {
    [
        StatCell {
            label: "Total cost",
            value: usage.map_or_else(|| NONE.into(), |u| fmt_usd(u.total_cost_usd)),
        },
        StatCell {
            label: "Turns",
            value: usage.map_or_else(|| NONE.into(), |u| crate::js::number(u.num_turns)),
        },
        StatCell {
            label: "API time",
            value: usage.map_or_else(|| NONE.into(), |u| fmt_ms(u.duration_api_ms)),
        },
        StatCell {
            label: "Wall time",
            value: usage.map_or_else(|| NONE.into(), |u| fmt_ms(u.duration_ms)),
        },
        StatCell {
            label: "Input tokens",
            value: usage.map_or_else(|| NONE.into(), |u| fmt_tokens(u.input_tokens)),
        },
        StatCell {
            label: "Output tokens",
            value: usage.map_or_else(|| NONE.into(), |u| fmt_tokens(u.output_tokens)),
        },
        StatCell {
            label: "Cache read",
            value: usage.map_or_else(|| NONE.into(), |u| fmt_tokens(u.cache_read_input_tokens)),
        },
        StatCell {
            label: "Cache writes",
            value: usage.map_or_else(
                || NONE.into(),
                |u| fmt_tokens(u.cache_creation_input_tokens),
            ),
        },
    ]
}

/// `PromptCacheStats` (`lib/shared/prompt-cache.ts:31-46`).
#[derive(Clone, Debug, PartialEq)]
pub struct PromptCacheStats {
    pub hit_ratio_pct: Option<f64>,
    pub miss_ratio_pct: Option<f64>,
    pub tokens_recached: f64,
    pub cache_write_tokens: f64,
    pub warm: bool,
}

/// `computePromptCacheStats` (`lib/shared/prompt-cache.ts:48-67`).
pub fn compute_prompt_cache_stats(usage: &SessionUsage) -> PromptCacheStats {
    let input = usage.input_tokens.max(0.0);
    let cache_read = usage.cache_read_input_tokens.max(0.0);
    let cache_creation = usage.cache_creation_input_tokens.max(0.0);
    let total = input + cache_read + cache_creation;
    let hit_ratio_pct = if total > 0.0 {
        Some((cache_read / total) * 100.0)
    } else {
        None
    };
    PromptCacheStats {
        hit_ratio_pct,
        miss_ratio_pct: hit_ratio_pct.map(|h| 100.0 - h),
        tokens_recached: cache_read,
        cache_write_tokens: cache_creation,
        warm: cache_read > 0.0,
    }
}

/// Formats `hitRatioPct` or `missRatioPct` as `CostOverlay.tsx:180, :184` does.
pub fn fmt_cache_ratio(pct: Option<f64>) -> String {
    match pct {
        None => NONE.into(),
        Some(v) => format!("{}%", js_round(v) as i64),
    }
}

/// `fmtUsd` (`CostOverlay.tsx:43-47`).
pub fn fmt_usd(n: f64) -> String {
    if n == 0.0 {
        return "$0.00".into();
    }
    if n < 0.01 {
        return format!("${}", to_fixed(n, 4));
    }
    format!("${}", to_fixed(n, 3))
}

/// `fmtMs` (`CostOverlay.tsx:49-54`).
pub fn fmt_ms(ms: f64) -> String {
    if ms < 1000.0 {
        return format!("{}ms", crate::js::number(ms));
    }
    let s = ms / 1000.0;
    if s < 60.0 {
        return format!("{}s", to_fixed(s, 1));
    }
    format!("{}m {}s", (s / 60.0).floor() as i64, to_fixed(s % 60.0, 0))
}

/// `fmtTokens` (`CostOverlay.tsx:56-60`).
pub fn fmt_tokens(n: f64) -> String {
    if n < 1000.0 {
        return crate::js::number(n);
    }
    if n < 1_000_000.0 {
        return format!("{}K", to_fixed(n / 1000.0, 1));
    }
    format!("{}M", to_fixed(n / 1_000_000.0, 2))
}

/// `clampPct` (`lib/shared/usage-pct.ts:16-19`).
pub fn clamp_pct(pct: f64) -> f64 {
    if !pct.is_finite() {
        return 0.0;
    }
    pct.clamp(0.0, 100.0)
}

/// `fmtUtilization` (`CostOverlay.tsx:62-67`).
pub fn fmt_utilization(pct: Option<f64>) -> String {
    match pct {
        None => NONE.into(),
        Some(p) => format!("{}%", clamp_pct(js_round(p)) as u64),
    }
}

/// `formatPlanUtilization` (`lib/shared/plan-usage.ts:81-91`, SDK 0.3.335):
/// prefers the one-decimal `utilization_precise` ("42.7%") and falls back to
/// the rounded whole `utilization`. Clamped to 0–100; null/non-finite
/// utilization with no precise value reads "—".
pub fn format_plan_utilization(utilization: Option<f64>, precise: Option<f64>) -> String {
    if let Some(p) = precise.filter(|v| v.is_finite()) {
        let c = p.clamp(0.0, 100.0);
        return format!("{}%", to_fixed(c, 1));
    }
    match utilization.filter(|v| v.is_finite()) {
        None => NONE.into(),
        Some(u) => format!("{}%", js_round(u).clamp(0.0, 100.0) as u64),
    }
}

/// `fmtResetsAt` (`CostOverlay.tsx:69-74`).
pub fn fmt_resets_at<Tz: TimeZone>(iso: Option<&str>, tz: &Tz) -> String
where
    Tz::Offset: std::fmt::Display,
{
    let Some(iso) = iso.filter(|s| !s.is_empty()) else {
        return String::new();
    };
    let Some(ms) = claudius_core::js_date::date_parse(iso) else {
        return String::new();
    };
    match tz.timestamp_millis_opt(ms).single() {
        Some(dt) => format!(
            " · resets {}",
            claudius_locale::format(&dt, Style::DayHourMinute)
        ),
        None => String::new(),
    }
}

/// `fmtAsOf` (`CostOverlay.tsx:76-80`).
pub fn fmt_as_of<Tz: TimeZone>(epoch_ms: Option<f64>, tz: &Tz) -> String
where
    Tz::Offset: std::fmt::Display,
{
    let Some(ms) = epoch_ms.filter(|m| m.is_finite()) else {
        return String::new();
    };
    match tz.timestamp_millis_opt(ms as i64).single() {
        Some(dt) => claudius_locale::format(&dt, Style::DayHourMinute),
        None => String::new(),
    }
}

/// `WINDOW_LABELS[key] ?? key` (`CostOverlay.tsx:96-102, :236`).
pub fn window_label(key: &str) -> &str {
    match key {
        "fiveHour" => "5-hour",
        "sevenDay" => "7-day",
        "sevenDayOpus" => "7-day (Opus)",
        "sevenDaySonnet" => "7-day (Sonnet)",
        "sevenDayOauthApps" => "7-day (OAuth apps)",
        other => other,
    }
}

/// `UsageBar` fill color (`CostOverlay.tsx:82-94`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarTone {
    /// `< 70%`: `bg-emerald-500`.
    Ok,
    /// `70%..90%`: `bg-amber-400`.
    Warn,
    /// `>= 90%`: `bg-red-500`.
    Danger,
}

impl BarTone {
    pub fn tailwind_step(self) -> &'static str {
        match self {
            BarTone::Ok => "emerald-500",
            BarTone::Warn => "amber-400",
            BarTone::Danger => "red-500",
        }
    }
}

/// `UsageBar`'s tone from raw utilization (`CostOverlay.tsx:83-85`).
pub fn bar_tone(utilization: Option<f64>) -> BarTone {
    let pct = utilization.unwrap_or(0.0);
    if pct >= 90.0 {
        BarTone::Danger
    } else if pct >= 70.0 {
        BarTone::Warn
    } else {
        BarTone::Ok
    }
}

/// `UsageBar`'s width fraction in `0.0..=1.0` (`CostOverlay.tsx:90`).
pub fn bar_fraction(utilization: Option<f64>) -> f32 {
    let pct = utilization.unwrap_or(0.0);
    if !pct.is_finite() {
        return 0.0;
    }
    (pct.clamp(0.0, 100.0) / 100.0) as f32
}

/// Formats `$used / $limit[ CURRENCY]` for gateway spend limit & usage credits
/// (`CostOverlay.tsx:287-288, :309-311`).
pub fn fmt_spend_pair(used: Option<f64>, limit: Option<f64>, currency: Option<&str>) -> String {
    let used_s = fmt_usd(used.unwrap_or(0.0));
    let limit_s = limit.map_or_else(|| NONE.into(), fmt_usd);
    let suffix = match currency {
        Some(c) if !c.is_empty() && c != "USD" => format!(" {c}"),
        _ => String::new(),
    };
    format!("{used_s} / {limit_s}{suffix}")
}

/// Capitalizes the first character (`capitalize` on `subscriptionType` badge,
/// `CostOverlay.tsx:202`).
pub fn capitalize_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
    }
}

/// Period toggle in `UsageBehaviorsSection` (`CostOverlay.tsx:375`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UsagePeriod {
    #[default]
    Day,
    Week,
}

impl UsagePeriod {
    pub fn label(self) -> &'static str {
        match self {
            UsagePeriod::Day => "Day",
            UsagePeriod::Week => "Week",
        }
    }

    pub fn window_note(self) -> &'static str {
        match self {
            UsagePeriod::Day => {
                "Last 24h · these are independent characteristics of your usage, not a breakdown"
            }
            UsagePeriod::Week => {
                "Last 7d · these are independent characteristics of your usage, not a breakdown"
            }
        }
    }
}

/// `UsageBehaviorKey` (`lib/shared/usage-behaviors.ts:19-28`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UsageBehaviorKey {
    CacheMiss,
    LongContext,
    SubagentHeavy,
    HighParallel,
    Cron,
    MaxEffort,
    Workflow,
    AlwaysOnContext,
    LargeToolResults,
}

impl UsageBehaviorKey {
    pub fn from_str_key(s: &str) -> Option<Self> {
        Some(match s {
            "cache_miss" => Self::CacheMiss,
            "long_context" => Self::LongContext,
            "subagent_heavy" => Self::SubagentHeavy,
            "high_parallel" => Self::HighParallel,
            "cron" => Self::Cron,
            "max_effort" => Self::MaxEffort,
            "workflow" => Self::Workflow,
            "always_on_context" => Self::AlwaysOnContext,
            "large_tool_results" => Self::LargeToolResults,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::CacheMiss => "cache_miss",
            Self::LongContext => "long_context",
            Self::SubagentHeavy => "subagent_heavy",
            Self::HighParallel => "high_parallel",
            Self::Cron => "cron",
            Self::MaxEffort => "max_effort",
            Self::Workflow => "workflow",
            Self::AlwaysOnContext => "always_on_context",
            Self::LargeToolResults => "large_tool_results",
        }
    }
}

/// `UsageBehaviorStat` (`lib/shared/usage-behaviors.ts:31-37`).
#[derive(Clone, Debug, PartialEq)]
pub struct UsageBehaviorStat {
    pub key: UsageBehaviorKey,
    pub pct: f64,
    pub count: f64,
}

/// `UsageRecommendation` (`lib/shared/usage-behaviors.ts:45-53`).
#[derive(Clone, Debug, PartialEq)]
pub struct UsageRecommendation {
    pub key: String,
    pub pct: f64,
    pub title: String,
    pub detail: Option<String>,
}

/// `UsageBehaviorWindow` (`lib/shared/usage-behaviors.ts:55-67`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UsageBehaviorWindow {
    pub request_count: f64,
    pub session_count: f64,
    pub behaviors: Vec<UsageBehaviorStat>,
    pub recommendations: Vec<UsageRecommendation>,
}

/// `UsageBehaviors` (`lib/shared/usage-behaviors.ts:69`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UsageBehaviors {
    pub day: UsageBehaviorWindow,
    pub week: UsageBehaviorWindow,
}

impl UsageBehaviors {
    pub fn window(&self, period: UsagePeriod) -> &UsageBehaviorWindow {
        match period {
            UsagePeriod::Day => &self.day,
            UsagePeriod::Week => &self.week,
        }
    }

    /// Whether either window has any flagged behaviour (`>= 10%`) or
    /// recommendation (`CostOverlay.tsx:413`).
    pub fn has_visible_content(&self) -> bool {
        !filter_usage_flags(&self.day.behaviors, USAGE_FLAG_THRESHOLD_PCT).is_empty()
            || !filter_usage_flags(&self.week.behaviors, USAGE_FLAG_THRESHOLD_PCT).is_empty()
            || !self.day.recommendations.is_empty()
            || !self.week.recommendations.is_empty()
    }
}

/// Rendered headline + body for a flagged behaviour.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsageFlagCopy {
    pub headline: String,
    pub body: &'static str,
}

/// `filterUsageFlags` (`lib/shared/usage-behaviors.ts:184-191`):
/// filtered on raw unrounded `pct >= threshold`, sorted highest share first.
pub fn filter_usage_flags(
    behaviors: &[UsageBehaviorStat],
    threshold: f64,
) -> Vec<UsageBehaviorStat> {
    let mut out: Vec<UsageBehaviorStat> = behaviors
        .iter()
        .filter(|b| b.pct.is_finite() && b.pct >= threshold)
        .cloned()
        .collect();
    out.sort_by(|a, b| b.pct.total_cmp(&a.pct));
    out
}

/// `usageFlagCopy` (`lib/shared/usage-behaviors.ts:78-119, :194-197`), verbatim
/// from the CLI 2.1.299 / 2.1.323 copy.
pub fn usage_flag_copy(stat: &UsageBehaviorStat) -> UsageFlagCopy {
    let pct = js_round(stat.pct) as i64;
    match stat.key {
        UsageBehaviorKey::CacheMiss => UsageFlagCopy {
            headline: format!("{pct}% of your usage hit a >100k-token cache miss"),
            body: "Uncached input is expensive, and often happens when sending a message to a session that has gone idle. /compact before stepping away keeps the cold-start small.",
        },
        UsageBehaviorKey::LongContext => UsageFlagCopy {
            headline: format!("{pct}% of your usage was at >150k context"),
            body: "Longer sessions are more expensive even when cached. /compact mid-task, /clear when switching to new tasks.",
        },
        UsageBehaviorKey::SubagentHeavy => UsageFlagCopy {
            headline: format!("{pct}% of your usage came from subagent-heavy sessions"),
            body: "Each subagent runs its own requests. Be deliberate about spawning them — and consider configuring a cheaper model for simpler subagents.",
        },
        UsageBehaviorKey::HighParallel => UsageFlagCopy {
            headline: format!("{pct}% of your usage was while 4+ sessions ran in parallel"),
            body: "All sessions share one limit. If you don't need them all at once, queueing uses it more evenly.",
        },
        UsageBehaviorKey::Cron => UsageFlagCopy {
            headline: format!(
                "{pct}% of your usage came from sessions with requests in 8 or more separate hours"
            ),
            body: "These are often background/loop sessions. Continuous usage can add up quickly so make sure it is intentional.",
        },
        UsageBehaviorKey::MaxEffort => UsageFlagCopy {
            headline: format!("{pct}% of your usage was at max effort"),
            body: "Max effort thinks much longer on every step. Save it for the hardest tasks and use a lower level for everyday work (/effort).",
        },
        UsageBehaviorKey::Workflow => UsageFlagCopy {
            headline: format!("{pct}% of your usage came from workflows"),
            body: "A workflow fans a task out to many agents, and each one runs its own requests. Save them for big tasks. Ultracode starts one on every task; /effort turns it off.",
        },
        UsageBehaviorKey::AlwaysOnContext => UsageFlagCopy {
            headline: format!("{pct}% of your usage went to always-on context over 40k tokens"),
            body: "CLAUDE.md files, MCP tools, skills and memory are sent with every request. Run /context to see what takes up space, then trim or turn off what you don't need.",
        },
        UsageBehaviorKey::LargeToolResults => UsageFlagCopy {
            headline: format!("{pct}% of your usage went to tool results over 10k tokens"),
            body: "A large result is paid for again on every later request until it's compacted or cleared. Ask for narrower reads, searches and command output, or hand noisy work to a subagent.",
        },
    }
}

/// Parses the response body of `GET /api/sessions/<id>/usage-behaviors`
/// (`CostOverlay.tsx:396-403`). Any HTTP error, malformed JSON, or null
/// `behaviors` returns `None` so the section stays hidden.
pub fn parse_usage_behaviors_response(reply: &Reply) -> Option<UsageBehaviors> {
    if !reply.ok() {
        return None;
    }
    let val = reply.json().ok()?;
    extract_usage_behaviors(&val)
}

/// Extracts `UsageBehaviors` from `{ behaviors: { day, week } }`
/// (`lib/shared/usage-behaviors.ts:169-177`). Accepts both camelCase
/// (`requestCount`/`sessionCount`, as returned by `/api/sessions/[id]/usage-behaviors`)
/// and snake_case (`request_count`/`session_count`, raw SDK shape).
pub fn extract_usage_behaviors(raw: &Value) -> Option<UsageBehaviors> {
    let behaviors = raw.get("behaviors")?.as_object()?;
    let day = extract_window(behaviors.get("day")?)?;
    let week = extract_window(behaviors.get("week")?)?;
    Some(UsageBehaviors { day, week })
}

fn extract_window(raw: &Value) -> Option<UsageBehaviorWindow> {
    let w = raw.as_object()?;
    let mut behaviors = Vec::new();
    if let Some(arr) = w.get("behaviors").and_then(Value::as_array) {
        for b in arr {
            let Some(obj) = b.as_object() else { continue };
            let Some(key) = obj
                .get("key")
                .and_then(Value::as_str)
                .and_then(UsageBehaviorKey::from_str_key)
            else {
                continue;
            };
            let Some(pct) = opt_finite_num(obj.get("pct")) else {
                continue;
            };
            let count = finite_num(obj.get("count"));
            behaviors.push(UsageBehaviorStat { key, pct, count });
        }
    }
    let mut recommendations = Vec::new();
    if let Some(arr) = w.get("recommendations").and_then(Value::as_array) {
        for r in arr {
            let Some(obj) = r.as_object() else { continue };
            let Some(key) = obj.get("key").and_then(Value::as_str) else {
                continue;
            };
            let Some(title) = obj
                .get("title")
                .and_then(Value::as_str)
                .filter(|t| !crate::js::trim(t).is_empty())
            else {
                continue;
            };
            let Some(pct) = opt_finite_num(obj.get("pct")) else {
                continue;
            };
            let detail = obj
                .get("detail")
                .and_then(Value::as_str)
                .filter(|d| !crate::js::trim(d).is_empty())
                .map(str::to_owned);
            recommendations.push(UsageRecommendation {
                key: key.to_owned(),
                pct,
                title: title.to_owned(),
                detail,
            });
        }
    }
    let request_count = opt_finite_num(w.get("requestCount"))
        .or_else(|| opt_finite_num(w.get("request_count")))
        .unwrap_or(0.0);
    let session_count = opt_finite_num(w.get("sessionCount"))
        .or_else(|| opt_finite_num(w.get("session_count")))
        .unwrap_or(0.0);
    Some(UsageBehaviorWindow {
        request_count,
        session_count,
        behaviors,
        recommendations,
    })
}

fn finite_num(v: Option<&Value>) -> f64 {
    opt_finite_num(v).unwrap_or(0.0)
}

fn opt_finite_num(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64).filter(|n| n.is_finite())
}

fn opt_non_empty_str(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use chrono::FixedOffset;
    use serde_json::json;

    use super::*;

    #[test]
    fn fmt_usd_matches_cost_overlay() {
        assert_eq!(fmt_usd(0.0), "$0.00");
        assert_eq!(fmt_usd(-0.0), "$0.00");
        assert_eq!(fmt_usd(0.0042), "$0.0042");
        assert_eq!(fmt_usd(0.00999), "$0.0100");
        assert_eq!(fmt_usd(0.01), "$0.010");
        assert_eq!(fmt_usd(1.23456), "$1.235");
        assert_eq!(fmt_usd(12.5), "$12.500");
    }

    #[test]
    fn fmt_ms_matches_cost_overlay() {
        assert_eq!(fmt_ms(0.0), "0ms");
        assert_eq!(fmt_ms(450.0), "450ms");
        assert_eq!(fmt_ms(999.0), "999ms");
        assert_eq!(fmt_ms(1000.0), "1.0s");
        assert_eq!(fmt_ms(12_345.0), "12.3s");
        assert_eq!(fmt_ms(59_900.0), "59.9s");
        assert_eq!(fmt_ms(60_000.0), "1m 0s");
        assert_eq!(fmt_ms(125_000.0), "2m 5s");
    }

    #[test]
    fn fmt_tokens_matches_cost_overlay() {
        assert_eq!(fmt_tokens(0.0), "0");
        // `toFixed` rounds a tie up (GF291).
        assert_eq!(fmt_tokens(1_250.0), "1.3K");
        assert_eq!(fmt_usd(0.0625), "$0.063");
        assert_eq!(fmt_ms(1_250.0), "1.3s");
        assert_eq!(fmt_tokens(999.0), "999");
        assert_eq!(fmt_tokens(1_000.0), "1.0K");
        assert_eq!(fmt_tokens(45_678.0), "45.7K");
        assert_eq!(fmt_tokens(1_000_000.0), "1.00M");
        assert_eq!(fmt_tokens(2_345_678.0), "2.35M");
    }

    #[test]
    fn fmt_utilization_clamps_above_100_and_below_0() {
        assert_eq!(fmt_utilization(None), "—");
        assert_eq!(fmt_utilization(Some(0.0)), "0%");
        assert_eq!(fmt_utilization(Some(42.4)), "42%");
        assert_eq!(fmt_utilization(Some(42.5)), "43%");
        assert_eq!(fmt_utilization(Some(112.0)), "100%");
        assert_eq!(fmt_utilization(Some(-5.0)), "0%");
        assert_eq!(fmt_utilization(Some(f64::NAN)), "0%");
    }

    #[test]
    fn bar_tone_and_fraction_follow_thresholds() {
        assert_eq!(bar_tone(None), BarTone::Ok);
        assert_eq!(bar_tone(Some(69.9)), BarTone::Ok);
        assert_eq!(bar_tone(Some(70.0)), BarTone::Warn);
        assert_eq!(bar_tone(Some(89.9)), BarTone::Warn);
        assert_eq!(bar_tone(Some(90.0)), BarTone::Danger);
        assert_eq!(bar_tone(Some(120.0)), BarTone::Danger);

        assert_eq!(bar_fraction(None), 0.0);
        assert_eq!(bar_fraction(Some(50.0)), 0.5);
        assert_eq!(bar_fraction(Some(120.0)), 1.0);
        assert_eq!(bar_fraction(Some(-10.0)), 0.0);
    }

    #[test]
    fn prompt_cache_stats_handles_zero_and_ratios() {
        let zero = SessionUsage::default();
        let s = compute_prompt_cache_stats(&zero);
        assert_eq!(s.hit_ratio_pct, None);
        assert_eq!(s.miss_ratio_pct, None);
        assert!(!s.warm);
        assert_eq!(fmt_cache_ratio(s.hit_ratio_pct), "—");

        let used = SessionUsage {
            input_tokens: 1_000.0,
            cache_read_input_tokens: 8_000.0,
            cache_creation_input_tokens: 1_000.0,
            ..SessionUsage::default()
        };
        let s = compute_prompt_cache_stats(&used);
        assert_eq!(s.hit_ratio_pct, Some(80.0));
        assert_eq!(s.miss_ratio_pct, Some(20.0));
        assert!(s.warm);
        assert_eq!(fmt_cache_ratio(s.hit_ratio_pct), "80%");
        assert_eq!(fmt_cache_ratio(s.miss_ratio_pct), "20%");

        // Negative token inputs are clamped to 0.
        let neg = SessionUsage {
            input_tokens: -50.0,
            cache_read_input_tokens: 100.0,
            cache_creation_input_tokens: -10.0,
            ..SessionUsage::default()
        };
        let s = compute_prompt_cache_stats(&neg);
        assert_eq!(s.hit_ratio_pct, Some(100.0));
        assert_eq!(s.miss_ratio_pct, Some(0.0));
    }

    #[test]
    fn stat_grid_shows_dashes_without_usage_and_formatted_values_with_usage() {
        let empty = stat_grid(None);
        assert_eq!(empty.len(), 8);
        assert!(empty.iter().all(|c| c.value == "—"));

        let u = SessionUsage {
            total_cost_usd: 0.425,
            num_turns: 7.0,
            duration_ms: 95_000.0,
            duration_api_ms: 14_200.0,
            input_tokens: 12_500.0,
            output_tokens: 3_400.0,
            cache_read_input_tokens: 1_250_000.0,
            cache_creation_input_tokens: 800.0,
        };
        let cells = stat_grid(Some(&u));
        assert_eq!(
            cells[0],
            StatCell {
                label: "Total cost",
                value: "$0.425".into()
            }
        );
        assert_eq!(
            cells[1],
            StatCell {
                label: "Turns",
                value: "7".into()
            }
        );
        assert_eq!(
            cells[2],
            StatCell {
                label: "API time",
                value: "14.2s".into()
            }
        );
        assert_eq!(
            cells[3],
            StatCell {
                label: "Wall time",
                value: "1m 35s".into()
            }
        );
        assert_eq!(
            cells[4],
            StatCell {
                label: "Input tokens",
                value: "12.5K".into()
            }
        );
        assert_eq!(
            cells[5],
            StatCell {
                label: "Output tokens",
                value: "3.4K".into()
            }
        );
        assert_eq!(
            cells[6],
            StatCell {
                label: "Cache read",
                value: "1.25M".into()
            }
        );
        assert_eq!(
            cells[7],
            StatCell {
                label: "Cache writes",
                value: "800".into()
            }
        );
    }

    #[test]
    fn credits_are_minor_units_and_a_used_up_limit_keeps_the_row() {
        let credits = |enabled, used, limit, currency: &str| ExtraUsage {
            is_enabled: enabled,
            monthly_limit: Some(limit),
            used_credits: Some(used),
            utilization: None,
            currency: Some(currency.into()),
        };
        let usd = credits(true, 2500.0, 5000.0, "USD");
        assert_eq!(usd.spend_pair(), "$25.000 / $50.000");
        assert_eq!((usd.shown(), usd.caption()), (true, EXTRA_USAGE_CAPTION));
        for zero_decimal in ["JPY", "krw", "VND"] {
            let c = credits(true, 2500.0, 5000.0, zero_decimal);
            assert_eq!(
                c.spend_pair(),
                format!("$2500.000 / $5000.000 {zero_decimal}")
            );
        }
        let reached = credits(false, 5000.0, 5000.0, "USD");
        assert!(reached.shown());
        assert_eq!(reached.caption(), "Monthly limit reached.");
        assert!(!credits(false, 4999.0, 5000.0, "USD").shown());
    }

    #[test]
    fn fmt_spend_pair_handles_usd_and_non_usd_and_null_limit() {
        assert_eq!(
            fmt_spend_pair(Some(12.5), Some(100.0), Some("USD")),
            "$12.500 / $100.000"
        );
        assert_eq!(fmt_spend_pair(None, None, None), "$0.00 / —");
        assert_eq!(
            fmt_spend_pair(Some(5.0), Some(50.0), Some("EUR")),
            "$5.000 / $50.000 EUR"
        );
    }

    #[test]
    fn fmt_resets_at_and_fmt_as_of_format_dates_and_ignore_invalid() {
        let utc = FixedOffset::east_opt(0).unwrap();
        assert_eq!(fmt_resets_at(None, &utc), "");
        assert_eq!(fmt_resets_at(Some("not-a-date"), &utc), "");
        assert_eq!(
            fmt_resets_at(Some("2026-12-18T14:30:00Z"), &utc),
            " · resets Dec 18, 02:30 PM"
        );
        assert_eq!(fmt_as_of(None, &utc), "");
        assert_eq!(fmt_as_of(Some(f64::NAN), &utc), "");
        assert_eq!(
            fmt_as_of(Some(1_797_604_200_000.0), &utc),
            "Dec 18, 02:30 PM"
        );
    }

    #[test]
    fn usage_behaviors_filter_threshold_is_unrounded_and_sorts_descending() {
        let stats = vec![
            UsageBehaviorStat {
                key: UsageBehaviorKey::CacheMiss,
                pct: 9.6,
                count: 2.0,
            },
            UsageBehaviorStat {
                key: UsageBehaviorKey::LongContext,
                pct: 10.0,
                count: 3.0,
            },
            UsageBehaviorStat {
                key: UsageBehaviorKey::MaxEffort,
                pct: 44.6,
                count: 5.0,
            },
        ];
        let flags = filter_usage_flags(&stats, USAGE_FLAG_THRESHOLD_PCT);
        assert_eq!(flags.len(), 2);
        assert_eq!(flags[0].key, UsageBehaviorKey::MaxEffort);
        assert_eq!(flags[1].key, UsageBehaviorKey::LongContext);
        let copy = usage_flag_copy(&flags[0]);
        assert_eq!(copy.headline, "45% of your usage was at max effort");
        assert!(copy.body.contains("/effort"));
    }

    #[test]
    fn all_nine_behavior_keys_have_verbatim_copy() {
        let keys = [
            "cache_miss",
            "long_context",
            "subagent_heavy",
            "high_parallel",
            "cron",
            "max_effort",
            "workflow",
            "always_on_context",
            "large_tool_results",
        ];
        for raw in keys {
            let key = UsageBehaviorKey::from_str_key(raw).expect(raw);
            assert_eq!(key.as_str(), raw);
            let copy = usage_flag_copy(&UsageBehaviorStat {
                key,
                pct: 25.0,
                count: 1.0,
            });
            assert!(copy.headline.starts_with("25% of your usage"), "{raw}");
            assert!(!copy.body.is_empty(), "{raw}");
        }
        assert_eq!(UsageBehaviorKey::from_str_key("future_unknown"), None);
    }

    #[test]
    fn extract_usage_behaviors_parses_both_camel_and_snake_case_and_drops_unknown() {
        let body = json!({
            "behaviors": {
                "day": {
                    "requestCount": 12,
                    "sessionCount": 2,
                    "behaviors": [
                        { "key": "cache_miss", "pct": 31.4, "count": 4 },
                        { "key": "future_key", "pct": 99.0, "count": 9 }
                    ],
                    "recommendations": [
                        { "key": "mcp_server", "pct": 18.2, "title": "Disable unused MCP server", "detail": "linear (12 tools)" },
                        { "key": "bad", "pct": 5.0, "title": "   " }
                    ]
                },
                "week": {
                    "request_count": 80,
                    "session_count": 6,
                    "behaviors": [],
                    "recommendations": []
                }
            }
        });
        let parsed = extract_usage_behaviors(&body).expect("valid");
        assert_eq!(parsed.day.request_count, 12.0);
        assert_eq!(parsed.day.behaviors.len(), 1);
        assert_eq!(parsed.day.behaviors[0].key, UsageBehaviorKey::CacheMiss);
        assert_eq!(parsed.day.recommendations.len(), 1);
        assert_eq!(
            parsed.day.recommendations[0].detail.as_deref(),
            Some("linear (12 tools)")
        );
        assert_eq!(parsed.week.request_count, 80.0);
        assert!(parsed.has_visible_content());

        let reply = Reply::json_ok(&body);
        assert_eq!(parse_usage_behaviors_response(&reply), Some(parsed));
        let err = Reply {
            status: 500,
            body: "{}".into(),
        };
        assert_eq!(parse_usage_behaviors_response(&err), None);
    }

    #[test]
    fn plan_rate_limits_from_json_parses_all_sections() {
        let raw = json!({
            "subscriptionType": "max",
            "rateLimitsAvailable": true,
            "rateLimits": {
                "fiveHour": { "utilization": 42.3, "resetsAt": "2026-12-18T18:00:00Z" },
                "sevenDay": null,
                "sevenDaySonnet": { "utilization": 85.0, "resetsAt": null }
            },
            "modelScoped": [
                { "displayName": "Fable", "utilization": 15.0, "resetsAt": null }
            ],
            "spendLimit": { "limitUsd": 250.0, "usedUsd": 42.5, "utilization": 17.0, "currency": "USD" },
            "extraUsage": { "isEnabled": true, "monthlyLimit": 50.0, "usedCredits": 10.0, "utilization": 20.0, "currency": "USD" },
            "fetchedAt": 1797604200000.0,
            "stale": true
        });
        let p = PlanRateLimits::from_json(&raw).expect("plan");
        assert_eq!(p.subscription_type.as_deref(), Some("max"));
        assert!(p.has_windows());
        assert_eq!(p.rate_limits.len(), 2);
        assert_eq!(p.rate_limits[0].0, "fiveHour");
        assert_eq!(window_label(&p.rate_limits[0].0), "5-hour");
        assert_eq!(p.rate_limits[1].0, "sevenDaySonnet");
        assert_eq!(window_label(&p.rate_limits[1].0), "7-day (Sonnet)");
        assert_eq!(p.model_scoped.len(), 1);
        assert_eq!(p.model_scoped[0].display_name, "Fable");
        assert!(p.spend_limit.is_some());
        assert!(p.extra_usage.as_ref().unwrap().is_enabled);
        assert!(p.stale);
    }

    #[test]
    fn account_attribution_hidden_at_zero_or_one_accounts() {
        let acct = CostAccount {
            id: "a1".into(),
            label: "Work".into(),
            drift_from_active: Some(AccountRef {
                id: "a2".into(),
                label: "Personal".into(),
            }),
        };
        let f0 = CostFacts {
            account: Some(acct.clone()),
            accounts_configured: 0,
            ..Default::default()
        };
        let f1 = CostFacts {
            account: Some(acct.clone()),
            accounts_configured: 1,
            ..Default::default()
        };
        let f2 = CostFacts {
            account: Some(acct),
            accounts_configured: 2,
            ..Default::default()
        };
        assert!(!f0.show_account_attribution());
        assert!(!f1.show_account_attribution());
        assert!(f2.show_account_attribution());
    }
}
