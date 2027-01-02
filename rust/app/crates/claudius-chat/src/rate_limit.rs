//! The rate-limit pill's lines under its headline (`RateLimitPill`,
//! `components/chat/SystemPill.tsx:537-801`), as data: the overage / extra
//! usage line, the soft warning's "Slow your burn:" chips and the hard
//! stop's next steps. Pure; the view calls [`details`] with its clock as
//! it draws (a rejection whose reset has passed is an old message, so the
//! answer moves with time).
//!
//! U06e: the live countdown (`useResetCountdown`, `lib/client/use-countdown.ts`:
//! [`reset_countdown`], the pill's [`pill_countdown`]), and the panel under
//! an assistant message that *is* a hard rate-limit hit
//! (`RateLimitHitPanel.tsx`: [`hit_panel`]).

use claudius_client::{RateLimitHit, RateLimitInfo};
use claudius_gpui_theme::ThemeName;

use crate::rows::RateTone;

/// What the chat passes the pill besides its entry (`SystemPillLevers`):
/// the session's model and effort for the burn-down chips, and the plan
/// tier for "Get more usage". The chips show only when the host set the
/// lever they act on (`!!levers?.onSwitchToSonnet && !!levers.model`): a
/// host that can't switch the model leaves `model` unset.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Levers {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub subscription_type: Option<String>,
}

/// `PURCHASE_CREDITS_URL` (`RateLimitHitPanel.tsx:28`), also
/// `GET_MORE_USAGE_URL` (`:35`).
pub const PURCHASE_CREDITS_URL: &str = "https://claude.ai/settings/usage";
/// `UPGRADE_PLAN_URL` (`RateLimitHitPanel.tsx:21`).
pub const UPGRADE_PLAN_URL: &str = "https://claude.ai/upgrade/max";
/// `UPGRADE_TEAM_URL` (`RateLimitHitPanel.tsx:22`).
pub const UPGRADE_TEAM_URL: &str = "https://claude.ai/create/team";
/// The threshold chip's link (`SystemPill.tsx:736`).
pub const THRESHOLD_HREF: &str = "/settings#rate-limit-warning";
/// `LIMIT_RESET_NOTICE` (`lib/client/rate-limit-cta.ts:73`).
pub const LIMIT_RESET_NOTICE: &str = "This limit has reset.";
/// `EXTRA_USAGE_ON_COPY` (`SystemPill.tsx:525`).
pub const EXTRA_USAGE_ON_COPY: &str =
    "Extra usage is on — you'll keep going on extra usage after this limit.";
/// `EXTRA_USAGE_OFF_COPY` (`SystemPill.tsx:526`).
pub const EXTRA_USAGE_OFF_COPY: &str =
    "Extra usage is off — you'll be paused when this limit is reached.";
/// `EXTRA_USAGE_USED_UP_COPY` (`SystemPill.tsx`, CC 2.1.329).
pub const EXTRA_USAGE_USED_UP_COPY: &str =
    "Usage credits are used up — you'll be paused when this limit is reached.";
/// `ON_USAGE_CREDITS_COPY` (`SystemPill.tsx`, CC 2.1.329).
pub const ON_USAGE_CREDITS_COPY: &str = "You're now using usage credits.";

/// `OVERAGE_DISABLED_COPY[reason]` (`SystemPill.tsx:505-519`).
pub fn overage_disabled_copy(reason: &str) -> Option<&'static str> {
    Some(match reason {
        "out_of_credits" => "Out of credits — add funds to keep going.",
        "org_level_disabled" => "Your org has disabled extra usage.",
        // CC 2.1.329 — the engine treats this as the org's monthly limit being
        // reached, not as credits disabled.
        "org_level_disabled_until" => {
            "Your org's monthly usage-credit limit is reached for this period."
        }
        "seat_tier_level_disabled" => "Your seat tier doesn't allow extra usage.",
        "member_level_disabled" => "Extra usage isn't enabled for your account.",
        "seat_tier_zero_credit_limit" => "Your seat tier has a $0 extra-usage cap.",
        "group_zero_credit_limit" => "Your group has a $0 extra-usage cap.",
        "member_zero_credit_limit" => "Your account has a $0 extra-usage cap.",
        "org_service_level_disabled" => "Your org's service level disables extra usage.",
        "overage_not_provisioned" => "Extra usage isn't set up on this account.",
        "no_limits_configured" => "No usage allowance configured.",
        "fetch_error" => "Couldn't read your usage status — try again.",
        "unknown" => "Extra usage unavailable.",
        _ => return None,
    })
}

/// `ExtraUsageState` (`lib/shared/rate-limit-extra-usage.ts`, CC 2.1.329).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtraUsage {
    On,
    Off,
    /// Credits are turned on but spent (`out_of_credits`,
    /// `org_level_disabled_until`, or `overageEnabled` with a rejected
    /// overage bucket).
    UsedUp,
}

impl ExtraUsage {
    /// The `data-state` the TS puts on the line.
    pub fn as_str(self) -> &'static str {
        match self {
            ExtraUsage::On => "on",
            ExtraUsage::Off => "off",
            ExtraUsage::UsedUp => "used_up",
        }
    }
}

/// `extraUsageState(info)` (`lib/shared/rate-limit-extra-usage.ts`, CC 2.1.329):
/// whether the account goes on in extra usage past this limit; `None` when the
/// event doesn't say (or is about the overage bucket itself).
pub fn extra_usage_state(info: &RateLimitInfo) -> Option<ExtraUsage> {
    if info.rate_limit_type.as_deref() == Some("overage") {
        return None;
    }
    // `UNREADABLE_DISABLED_REASONS`: these say nothing about the setting.
    if let Some(reason) = info.overage_disabled_reason.as_deref()
        && !reason.is_empty()
        && reason != "fetch_error"
        && reason != "unknown"
    {
        if matches!(reason, "out_of_credits" | "org_level_disabled_until") {
            return Some(ExtraUsage::UsedUp);
        }
        return Some(ExtraUsage::Off);
    }
    let overage = info.overage_status.as_deref();
    if overage == Some("rejected") {
        if info.overage_enabled == Some(true) {
            return Some(ExtraUsage::UsedUp);
        }
        return Some(ExtraUsage::Off);
    }
    if info.overage_enabled == Some(false) {
        return Some(ExtraUsage::Off);
    }
    let on = info.overage_enabled == Some(true)
        || info.is_using_overage == Some(true)
        || info.overage_in_use == Some(true)
        || matches!(overage, Some("allowed" | "allowed_warning"));
    on.then_some(ExtraUsage::On)
}

/// `limitHasReset(resetsAtSec, nowMs)` (`rate-limit-cta.ts:67`): the reset
/// (epoch seconds) is at or before now; an unknown or zero reset never is.
pub fn limit_has_reset(resets_at_sec: Option<f64>, now_ms: f64) -> bool {
    match resets_at_sec {
        Some(r) if r.is_finite() && r > 0.0 => (r - now_ms / 1000.0).floor() <= 0.0,
        _ => false,
    }
}

/// `offersGetMoreUsage(subscriptionType)` (`rate-limit-cta.ts:56`).
pub fn offers_get_more_usage(subscription_type: Option<&str>) -> bool {
    matches!(subscription_type, Some("pro" | "max"))
}

/// The bordered line under the headline about overage billing
/// (`SystemPill.tsx:685-702`); its parts show in this order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverageLine {
    /// CC 2.1.329 — "You're now using usage credits." when the base limit is
    /// rejected but the session keeps going on usage credits.
    pub on_usage_credits: bool,
    /// "Need to keep going? Switch this session to pay-as-you-go billing
    /// in your cost settings." (`canSwitchToOverage`).
    pub switch_to_payg: bool,
    /// `overageBlockedCopy`, when no extra-usage line replaces it.
    pub blocked: Option<&'static str>,
    /// The soft warning's extra-usage line and its state.
    pub extra_usage: Option<(ExtraUsage, &'static str)>,
}

/// "Slow your burn:" (`SystemPill.tsx:714-743`): the soft warning's chips.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BurnChips {
    /// "try /model sonnet": the session is on Opus.
    pub sonnet: bool,
    /// "try /effort medium": effort is high, xhigh or max.
    pub effort: bool,
    /// "change the threshold": always on a soft warning.
    pub threshold: bool,
}

/// The hard stop's last line (`SystemPill.tsx:752-799`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NextSteps {
    /// `LIMIT_RESET_NOTICE`: the rejection's reset has passed.
    ResetNotice,
    /// "Credits required to continue:" and a link.
    BuyCredits { label: &'static str },
    /// "Credits required to continue — contact your administrator."
    CreditsContactAdmin,
    /// A pooled team budget (`limitScope: "group_pool"`).
    GroupPoolContactAdmin,
    /// "Out of usage?" and `RateLimitUpgradeLinks`.
    Upgrade {
        lead: &'static str,
        get_more_usage: bool,
    },
}

/// Every line under the headline.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Details {
    pub overage: Option<OverageLine>,
    pub burn: Option<BurnChips>,
    pub next_steps: Option<NextSteps>,
}

/// `HIGH_EFFORT_LEVELS` (`SystemPill.tsx:533`).
fn high_effort(e: &str) -> bool {
    matches!(e, "high" | "xhigh" | "max")
}

/// The lines under a pill whose status is `status` and whose live reset is
/// `live_reset` (seconds; the later window when both buckets are out), at
/// `now_ms`. Mirrors `RateLimitPill`'s render after its threshold gate.
pub fn details(
    info: &RateLimitInfo,
    live_reset: Option<f64>,
    now_ms: f64,
    levers: &Levers,
) -> Details {
    let status = info.status.as_deref().unwrap_or("allowed");
    let rejected = status == "rejected";
    let warning = status == "allowed_warning";
    // `useResetCountdown`'s `hasReset`: no reset (or 0) never resets.
    let has_reset = limit_has_reset(live_reset, now_ms);
    let rejected_and_reset = rejected && has_reset;
    let can_switch = !rejected_and_reset
        && rejected
        && matches!(
            info.overage_status.as_deref(),
            Some("allowed" | "allowed_warning")
        )
        && info.is_using_overage != Some(true);
    let blocked = info
        .overage_disabled_reason
        .as_deref()
        .filter(|r| !r.is_empty() && !rejected_and_reset)
        .and_then(overage_disabled_copy);
    let extra = if warning {
        extra_usage_state(info)
    } else {
        None
    };
    let extra_copy = extra.map(|e| match e {
        ExtraUsage::On => EXTRA_USAGE_ON_COPY,
        ExtraUsage::Off => blocked.unwrap_or(EXTRA_USAGE_OFF_COPY),
        ExtraUsage::UsedUp => blocked.unwrap_or(EXTRA_USAGE_USED_UP_COPY),
    });
    // CC 2.1.329 — base limit rejected, session keeps going on usage credits.
    let on_usage_credits = rejected
        && !rejected_and_reset
        && info.is_using_overage == Some(true)
        && info.overage_status.as_deref() != Some("rejected");
    let overage = (can_switch || blocked.is_some() || extra_copy.is_some() || on_usage_credits)
        .then(|| OverageLine {
            on_usage_credits,
            switch_to_payg: can_switch,
            blocked: blocked.filter(|_| extra_copy.is_none()),
            extra_usage: extra.zip(extra_copy),
        });
    let sonnet = warning
        && levers
            .model
            .as_deref()
            .is_some_and(|m| m.to_lowercase().contains("opus"));
    let effort = warning && levers.effort.as_deref().is_some_and(high_effort);
    let burn = warning.then_some(BurnChips {
        sonnet,
        effort,
        threshold: true,
    });
    let credits = rejected && info.error_code.as_deref() == Some("credits_required");
    let next_steps = if on_usage_credits {
        None
    } else if rejected_and_reset {
        Some(NextSteps::ResetNotice)
    } else if credits && info.can_user_purchase_credits != Some(false) {
        Some(NextSteps::BuyCredits {
            label: if info.has_chargeable_saved_payment_method == Some(true) {
                "Buy credits"
            } else {
                "Add payment method"
            },
        })
    } else if credits {
        Some(NextSteps::CreditsContactAdmin)
    } else if rejected && info.limit_scope.as_deref() == Some("group_pool") {
        Some(NextSteps::GroupPoolContactAdmin)
    } else if rejected {
        let more = offers_get_more_usage(levers.subscription_type.as_deref());
        Some(NextSteps::Upgrade {
            lead: if more {
                "Out of usage?"
            } else {
                "Out of usage? Upgrade to keep going:"
            },
            get_more_usage: more,
        })
    } else {
        None
    };
    Details {
        overage,
        burn,
        next_steps,
    }
}

/// `formatResetClock(resetsAtSec)` (`lib/client/use-countdown.ts:66`):
/// `toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" })`
/// in the user's language, en-US, local time ("6:30 PM").
pub fn format_reset_clock(resets_at_sec: f64) -> Option<String> {
    format_reset_clock_in(resets_at_sec, &chrono::Local)
}

/// [`format_reset_clock`] in `tz` (the golden records UTC). Past JS's
/// date range (±8.64e15 ms) `new Date` is invalid: "Invalid Date".
pub fn format_reset_clock_in<Tz: chrono::TimeZone>(resets_at_sec: f64, tz: &Tz) -> Option<String>
where
    Tz::Offset: std::fmt::Display,
{
    let ms = resets_at_sec * 1000.0;
    if !ms.is_finite() || ms.abs() > 8.64e15 {
        return Some("Invalid Date".into());
    }
    let at = tz.timestamp_millis_opt(ms as i64).single()?;
    Some(claudius_locale::format(
        &at,
        claudius_locale::Style::HourMinute,
    ))
}

/// `String(n)`: JS's number text (`NaN`, `Infinity` included).
fn js_number(n: f64) -> String {
    if n.is_nan() {
        "NaN".into()
    } else if n.is_infinite() {
        if n > 0.0 { "Infinity" } else { "-Infinity" }.into()
    } else {
        claudius_agent::js::number_to_string(n)
    }
}

/// `n.toString().padStart(2, "0")`.
fn pad2(n: f64) -> String {
    let s = js_number(n);
    if s.encode_utf16().count() < 2 {
        format!("0{s}")
    } else {
        s
    }
}

/// `formatRemaining(totalSec)` (`use-countdown.ts:48`): `05m 09s`,
/// `2h 05m 09s`, and past a day `3d 4h 05m` (JS's `%` and `Math.floor`,
/// so a negative or huge input reads as the TS's does).
pub fn format_remaining(total_sec: f64) -> String {
    let h = (total_sec / 3600.0).floor();
    let m = ((total_sec % 3600.0) / 60.0).floor();
    let s = total_sec % 60.0;
    if h > 0.0 {
        if h >= 24.0 {
            let d = (h / 24.0).floor();
            return format!("{}d {}h {}m", js_number(d), js_number(h % 24.0), pad2(m));
        }
        return format!("{}h {}m {}s", js_number(h), pad2(m), pad2(s));
    }
    format!("{}m {}s", pad2(m), pad2(s))
}

/// The countdown once the reset has passed (`use-countdown.ts:44`).
pub const AVAILABLE_NOW: &str = "Available now";

/// `useResetCountdown(resetsAtSec)` at `now_ms` (`use-countdown.ts:30`):
/// the live countdown (`None` without a reset) and whether the reset has
/// passed; both from the one clock, so they flip together.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResetCountdown {
    pub countdown: Option<String>,
    pub has_reset: bool,
}

/// `!resetsAtSec`'s negation: a reset that isn't 0 or `NaN`.
fn truthy(r: f64) -> bool {
    r != 0.0 && !r.is_nan()
}

/// [`ResetCountdown`] for `resets_at_sec` (epoch seconds) at `now_ms`.
pub fn reset_countdown(resets_at_sec: Option<f64>, now_ms: f64) -> ResetCountdown {
    let Some(r) = resets_at_sec.filter(|r| truthy(*r)) else {
        return ResetCountdown::default();
    };
    if limit_has_reset(Some(r), now_ms) {
        return ResetCountdown {
            countdown: Some(AVAILABLE_NOW.into()),
            has_reset: true,
        };
    }
    ResetCountdown {
        countdown: Some(format_remaining((r - now_ms / 1000.0).floor())),
        has_reset: false,
    }
}

/// `resetsAt ? formatResetClock(resetsAt) : null`: the head's "resets"
/// clock, through `fmt` ([`format_reset_clock`] in the app).
pub fn reset_clock(
    resets_at_sec: Option<f64>,
    fmt: impl FnOnce(f64) -> Option<String>,
) -> Option<String> {
    resets_at_sec.filter(|r| truthy(*r)).and_then(fmt)
}

/// Whether a countdown to `resets_at_sec` still changes after `now_ms` (the
/// hook ticks once a second while it has a reset; once the reset has
/// passed it reads "Available now" for good).
pub fn counting_down(resets_at_sec: Option<f64>, now_ms: f64) -> bool {
    resets_at_sec.is_some_and(truthy) && !limit_has_reset(resets_at_sec, now_ms)
}

/// `liveReset` (`SystemPill.tsx:551-554`): when both the plan and the
/// overage bucket are rejected, the later of their resets (none for 0);
/// else the plan's.
pub fn live_reset(info: &RateLimitInfo) -> Option<f64> {
    let status = info.status.as_deref().unwrap_or("allowed");
    if status == "rejected" && info.overage_status.as_deref() == Some("rejected") {
        Some(
            info.resets_at
                .unwrap_or(0.0)
                .max(info.overage_resets_at.unwrap_or(0.0)),
        )
        .filter(|t| truthy(*t))
    } else {
        info.resets_at
    }
}

/// The pill's countdown line (`SystemPill.tsx:678`): `countdown &&
/// !rejectedAndReset`. A warning past its reset keeps "Available now".
pub fn pill_countdown(
    info: &RateLimitInfo,
    live_reset: Option<f64>,
    now_ms: f64,
) -> Option<String> {
    let rejected = info.status.as_deref() == Some("rejected");
    let ResetCountdown {
        countdown,
        has_reset,
    } = reset_countdown(live_reset, now_ms);
    countdown.filter(|_| !(rejected && has_reset))
}

/// Plans whose `seven_day_sonnet` window is the account's weekly limit, so the
/// CLI calls it just "weekly limit" there (`lib/client/rate-limit-cta.ts`).
fn sonnet_window_is_weekly_limit(subscription_type: Option<&str>) -> bool {
    matches!(subscription_type, Some("pro" | "enterprise"))
}

/// `rateLimitTierLabel(rateLimitType, subscriptionType, { capitalized })`
/// (`lib/client/rate-limit-cta.ts`, CC 2.1.334 `28bc9da5`).
///
/// On Pro and Enterprise plans the CLI names `seven_day_sonnet` "weekly limit";
/// every other plan (Max, Team, unknown) keeps "weekly Sonnet limit".
pub fn rate_limit_tier_label(
    rate_limit_type: Option<&str>,
    subscription_type: Option<&str>,
    capitalized: bool,
) -> Option<&'static str> {
    let ty = rate_limit_type.filter(|s| !s.is_empty())?;
    let effective = if ty == "seven_day_sonnet" && sonnet_window_is_weekly_limit(subscription_type)
    {
        "seven_day"
    } else {
        ty
    };
    Some(match (effective, capitalized) {
        ("five_hour", _) => "5-hour limit",
        ("seven_day", false) => "weekly limit",
        ("seven_day", true) => "Weekly limit",
        ("seven_day_opus", false) => "weekly Opus limit",
        ("seven_day_opus", true) => "Weekly Opus limit",
        ("seven_day_sonnet", false) => "weekly Sonnet limit",
        ("seven_day_sonnet", true) => "Weekly Sonnet limit",
        ("seven_day_overage_included", false) => "weekly limit (overage incl.)",
        ("seven_day_overage_included", true) => "Weekly limit (overage incl.)",
        ("overage", false) => "extra-usage limit",
        ("overage", true) => "Extra-usage limit",
        _ => return None,
    })
}

/// `rateLimitTierLabel(hit.rateLimitType, hit.subscriptionType) ?? "usage limit"`
/// (`RateLimitHitPanel.tsx`, lower case where the pill's map capitalizes).
pub fn hit_tier_label(
    rate_limit_type: Option<&str>,
    subscription_type: Option<&str>,
) -> &'static str {
    rate_limit_tier_label(rate_limit_type, subscription_type, false).unwrap_or("usage limit")
}

/// `isTopPlan(subscriptionType)` (`rate-limit-cta.ts:30`): Team and
/// Enterprise.
pub fn is_top_plan(subscription_type: Option<&str>) -> bool {
    matches!(subscription_type, Some("team" | "enterprise"))
}

/// `RateLimitCtaKind` (`rate-limit-cta.ts:19`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CtaKind {
    ModelNeedsCredits,
    /// CC 2.1.328 — "You're out of usage credits" stop (not a plan window).
    CreditsExhausted,
    BuyCredits,
    ContactAdminCredits,
    ContactAdminPool,
    UsageCredits,
    Upgrade,
}

/// A string field the TS tests for truthiness.
fn nonempty(s: &Option<String>) -> Option<&str> {
    s.as_deref().filter(|s| !s.is_empty())
}

/// `rateLimitCtaKind(hit)` (`rate-limit-cta.ts:34`).
pub fn cta_kind(hit: &RateLimitHit) -> CtaKind {
    if nonempty(&hit.model_needs_credits).is_some() {
        CtaKind::ModelNeedsCredits
    } else if hit.credits_exhausted == Some(true) {
        if hit.can_user_purchase_credits == Some(false) {
            CtaKind::ContactAdminCredits
        } else {
            CtaKind::CreditsExhausted
        }
    } else if hit.error_code.as_deref() == Some("credits_required") {
        if hit.can_user_purchase_credits != Some(false) {
            CtaKind::BuyCredits
        } else {
            CtaKind::ContactAdminCredits
        }
    } else if hit.limit_scope.as_deref() == Some("group_pool") {
        CtaKind::ContactAdminPool
    } else if is_top_plan(hit.subscription_type.as_deref()) {
        CtaKind::UsageCredits
    } else {
        CtaKind::Upgrade
    }
}

/// `autoContinueNotice(autoContinue, resetClock)`
/// (`lib/client/auto-continue.ts:8`, CC 2.1.234).
pub fn auto_continue_notice(auto_continue: bool, reset_clock: Option<&str>) -> Option<String> {
    let clock = reset_clock.filter(|c| !c.is_empty() && auto_continue)?;
    Some(format!("Continuing automatically at {clock}"))
}

/// A piece of the panel's last line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    /// `<span className="opacity-70">`, with its `data-testid`.
    Muted {
        text: &'static str,
        testid: Option<&'static str>,
    },
    /// `<a target="_blank" className="font-medium underline">`.
    Link {
        text: &'static str,
        url: &'static str,
        testid: Option<&'static str>,
    },
}

/// The panel's last line: which branch, and what it says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NextLine {
    /// The branch (`LIMIT_RESET_NOTICE` is `None`).
    pub cta: Option<CtaKind>,
    /// The line's own `data-testid` (`model-needs-credits-options`).
    pub testid: Option<&'static str>,
    pub parts: Vec<Part>,
}

/// The panel's head.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HitTitle {
    /// CC 2.1.323: "<model> needs usage credits" (`model-needs-credits-title`),
    /// no tier or reset.
    NeedsCredits(String),
    /// CC 2.1.328: "Out of usage credits" (`credits-exhausted-title`),
    /// no tier or reset.
    CreditsExhausted,
    /// "You've hit your <tier>" and "· resets <clock>".
    Limit {
        text: String,
        reset_clock: Option<String>,
    },
}

/// `RateLimitHitPanel` (`RateLimitHitPanel.tsx:102`) at a time: every line
/// it shows, top to bottom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HitPanel {
    pub title: HitTitle,
    /// The live countdown line ("12m 05s until reset"), hidden once the
    /// limit has reset.
    pub countdown: Option<String>,
    /// "Now using <model>." (the per-model weekly tiers' fallback).
    pub fallback_model: Option<String>,
    /// "Continuing automatically at <clock>" and its Cancel.
    pub auto_continue: Option<String>,
    pub next: NextLine,
}

const UPGRADE_LINKS: [Part; 2] = [
    Part::Link {
        text: "Upgrade your plan",
        url: UPGRADE_PLAN_URL,
        testid: None,
    },
    Part::Link {
        text: "Upgrade to Team plan",
        url: UPGRADE_TEAM_URL,
        testid: None,
    },
];

/// `RateLimitUpgradeLinks({ subscriptionType })` (`RateLimitHitPanel.tsx:57`).
fn upgrade_links(subscription_type: Option<&str>) -> Vec<Part> {
    let mut v = Vec::new();
    if offers_get_more_usage(subscription_type) {
        v.push(Part::Link {
            text: "Get more usage",
            url: PURCHASE_CREDITS_URL,
            testid: Some("rate-limit-get-more-usage-link"),
        });
    }
    v.extend(UPGRADE_LINKS);
    v
}

/// The panel for `hit` at `now_ms`, with `autoContinueAtUsageLimit` on or
/// off; `clock` formats a reset (`formatResetClock`, local time in the app).
pub fn hit_panel(
    hit: &RateLimitHit,
    now_ms: f64,
    auto_continue: bool,
    clock: impl Fn(f64) -> Option<String>,
) -> HitPanel {
    let ResetCountdown {
        countdown,
        has_reset,
    } = reset_countdown(hit.resets_at, now_ms);
    let cta = cta_kind(hit);
    // CC 2.1.326 / 2.1.328: a hit past its reset is history; a credits-only
    // model or credits-exhausted stop isn't a plan window, so its options stay.
    let limit_reset =
        has_reset && cta != CtaKind::ModelNeedsCredits && hit.credits_exhausted != Some(true);
    let reset_clock = reset_clock(hit.resets_at, clock);
    let auto_continue = if limit_reset {
        None
    } else {
        auto_continue_notice(auto_continue, reset_clock.as_deref())
    };
    let title = match nonempty(&hit.model_needs_credits) {
        Some(model) if cta == CtaKind::ModelNeedsCredits => {
            HitTitle::NeedsCredits(format!("{model} needs usage credits"))
        }
        _ if hit.credits_exhausted == Some(true) => HitTitle::CreditsExhausted,
        _ => HitTitle::Limit {
            text: format!(
                "You've hit your {}",
                hit_tier_label(
                    nonempty(&hit.rate_limit_type),
                    nonempty(&hit.subscription_type),
                )
            ),
            reset_clock,
        },
    };
    let fallback_model = nonempty(&hit.fallback_model)
        .filter(|_| {
            matches!(
                hit.rate_limit_type.as_deref(),
                Some("seven_day_opus" | "seven_day_sonnet")
            )
        })
        .map(str::to_owned);
    let muted = |text, testid| Part::Muted { text, testid };
    let line = |cta, testid, parts| NextLine { cta, testid, parts };
    let sub = hit.subscription_type.as_deref();
    let next = if limit_reset {
        line(
            None,
            None,
            vec![muted(LIMIT_RESET_NOTICE, Some("rate-limit-reset-notice"))],
        )
    } else {
        let parts = match cta {
            CtaKind::ModelNeedsCredits if hit.can_user_purchase_credits == Some(false) => {
                vec![muted(
                    "Usage credits are managed by your administrator — ask them to turn them on, or switch models with /model.",
                    Some("model-needs-credits-contact-admin"),
                )]
            }
            CtaKind::ModelNeedsCredits => {
                let mut v = vec![
                    muted("Claude stopped here. To keep going:", None),
                    Part::Link {
                        text: "Turn on usage credits",
                        url: PURCHASE_CREDITS_URL,
                        testid: Some("model-needs-credits-turn-on-link"),
                    },
                ];
                if !is_top_plan(sub) {
                    v.extend(upgrade_links(None));
                }
                v.push(muted(
                    "or switch models with /model",
                    Some("model-needs-credits-switch-hint"),
                ));
                v
            }
            CtaKind::CreditsExhausted => vec![
                muted("To keep going:", None),
                Part::Link {
                    text: "Buy more usage credits",
                    url: PURCHASE_CREDITS_URL,
                    testid: Some("credits-exhausted-buy-link"),
                },
                muted("or switch models with /model", None),
            ],
            CtaKind::BuyCredits => vec![
                muted("Credits required to continue:", None),
                Part::Link {
                    text: if hit.has_chargeable_saved_payment_method == Some(true) {
                        "Buy credits"
                    } else {
                        "Add payment method"
                    },
                    url: PURCHASE_CREDITS_URL,
                    testid: Some("buy-credits-link"),
                },
            ],
            CtaKind::ContactAdminCredits => vec![muted(
                "Credits required to continue — contact your administrator.",
                Some("credits-contact-admin"),
            )],
            CtaKind::ContactAdminPool => vec![muted(
                "This is a shared team limit — contact your administrator to increase it.",
                Some("group-pool-contact-admin"),
            )],
            CtaKind::UsageCredits => vec![
                muted("Out of usage?", None),
                Part::Link {
                    text: "Set up usage credits",
                    url: PURCHASE_CREDITS_URL,
                    testid: Some("rate-limit-usage-credits-link"),
                },
            ],
            CtaKind::Upgrade => {
                let lead = if offers_get_more_usage(sub) {
                    "Out of usage?"
                } else {
                    "Out of usage? Upgrade to keep going:"
                };
                let mut v = vec![muted(lead, None)];
                v.extend(upgrade_links(sub));
                v
            }
        };
        let testid = (cta == CtaKind::ModelNeedsCredits).then_some("model-needs-credits-options");
        line(Some(cta), testid, parts)
    };
    HitPanel {
        title,
        countdown: countdown.filter(|_| !limit_reset),
        fallback_model,
        auto_continue,
        next,
    }
}

/// `OpusHighDemandPanel` (`components/chat/OpusHighDemandPanel.tsx:22`):
/// static text under the backend's "high demand for Opus 4" prose.
pub const OPUS_HIGH_DEMAND_TITLE: &str = "Opus 4 is experiencing high demand";
/// The panel's second line, around its `/model` chip.
pub const OPUS_HIGH_DEMAND_BODY: [&str; 3] = [
    "To continue immediately, use ",
    "/model",
    " to switch to another model and keep coding.",
];

/// The limit panels' text steps in `theme` (U22e1a): each tinted panel's
/// pale class and its `light-theme:` 800 step, as the TSX writes them.
/// `RateLimitHitPanel` (`text-red-200 light-theme:text-red-800`,
/// RateLimitHitPanel.tsx:131); its links and Cancel inherit it.
pub fn hit_panel_text(theme: ThemeName) -> &'static str {
    theme.light_theme("red-200", "red-800")
}

/// `OpusHighDemandPanel`'s (`text-amber-200 light-theme:text-amber-800`,
/// OpusHighDemandPanel.tsx:24).
pub fn opus_high_demand_text(theme: ThemeName) -> &'static str {
    theme.light_theme("amber-200", "amber-800")
}

/// `RateLimitPill`'s by tone (SystemPill.tsx:575-580); `None` is the plain
/// tone's `text-[var(--muted)]`.
pub fn pill_text(tone: RateTone, theme: ThemeName) -> Option<&'static str> {
    match tone {
        RateTone::Rejected => Some(theme.light_theme("red-200", "red-800")),
        RateTone::Warning => Some(theme.light_theme("amber-200", "amber-800")),
        RateTone::Plain => None,
    }
}

/// The "Slow your burn:" chips' own text (`light-theme:text-amber-900`,
/// SystemPill.tsx:733-751): on the dark themes they inherit the pill's
/// (`None`); on the light ones the 900 step, as the 800 step is under
/// 4.5:1 on their hovered `bg-current/20`. Their border and fill follow
/// it (`border-current/30 bg-current/10`).
pub fn pill_chip_text(theme: ThemeName) -> Option<&'static str> {
    theme.light_theme(None, Some("amber-900"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(status: &str) -> RateLimitInfo {
        RateLimitInfo {
            status: Some(status.into()),
            rate_limit_type: Some("five_hour".into()),
            ..Default::default()
        }
    }

    const NOW: f64 = 1_800_000_000_000.0;
    const LATER: f64 = 1_800_000_000.0 + 3600.0;
    const EARLIER: f64 = 1_800_000_000.0 - 60.0;

    fn opus_high() -> Levers {
        Levers {
            model: Some("claude-opus-4-5".into()),
            effort: Some("xhigh".into()),
            subscription_type: None,
        }
    }

    #[test]
    fn extra_usage_state_follows_the_shared_helper() {
        let mut i = info("allowed_warning");
        assert_eq!(extra_usage_state(&i), None);
        i.overage_status = Some("allowed".into());
        assert_eq!(extra_usage_state(&i), Some(ExtraUsage::On));
        i.overage_enabled = Some(false);
        assert_eq!(extra_usage_state(&i), Some(ExtraUsage::Off));
        i.overage_enabled = None;
        i.overage_disabled_reason = Some("fetch_error".into());
        assert_eq!(extra_usage_state(&i), Some(ExtraUsage::On), "unreadable");
        i.overage_disabled_reason = Some("out_of_credits".into());
        assert_eq!(extra_usage_state(&i), Some(ExtraUsage::UsedUp));
        i.rate_limit_type = Some("overage".into());
        assert_eq!(extra_usage_state(&i), None);
        let mut j = info("allowed_warning");
        j.overage_status = Some("rejected".into());
        j.overage_enabled = Some(true);
        assert_eq!(extra_usage_state(&j), Some(ExtraUsage::UsedUp));
        let mut k = info("allowed_warning");
        k.overage_in_use = Some(true);
        assert_eq!(extra_usage_state(&k), Some(ExtraUsage::On));
        k.overage_in_use = None;
        k.is_using_overage = Some(true);
        assert_eq!(extra_usage_state(&k), Some(ExtraUsage::On));
        k.is_using_overage = None;
        k.overage_enabled = Some(true);
        assert_eq!(extra_usage_state(&k), Some(ExtraUsage::On));
    }

    #[test]
    fn a_reset_is_past_only_when_known_and_not_in_the_future() {
        assert!(!limit_has_reset(None, NOW));
        assert!(!limit_has_reset(Some(0.0), NOW));
        assert!(!limit_has_reset(Some(f64::NAN), NOW));
        assert!(!limit_has_reset(Some(LATER), NOW));
        assert!(limit_has_reset(Some(EARLIER), NOW));
        // The same second counts as reset (`floor(r - now/1000) <= 0`).
        assert!(limit_has_reset(Some(NOW / 1000.0 + 0.5), NOW));
        assert!(!limit_has_reset(Some(NOW / 1000.0 + 1.0), NOW));
    }

    #[test]
    fn a_soft_warning_offers_the_burn_chips_its_levers_allow() {
        let d = details(&info("allowed_warning"), Some(LATER), NOW, &opus_high());
        assert_eq!(
            d.burn,
            Some(BurnChips {
                sonnet: true,
                effort: true,
                threshold: true
            })
        );
        assert_eq!(d.next_steps, None);
        let sonnet = Levers {
            model: Some("claude-sonnet-4-5".into()),
            effort: Some("medium".into()),
            ..Default::default()
        };
        let d = details(&info("allowed_warning"), None, NOW, &sonnet);
        assert_eq!(
            d.burn,
            Some(BurnChips {
                sonnet: false,
                effort: false,
                threshold: true
            })
        );
        let caps = Levers {
            model: Some("Claude-OPUS".into()),
            effort: Some("max".into()),
            ..Default::default()
        };
        let d = details(&info("allowed_warning"), None, NOW, &caps);
        assert!(d.burn.is_some_and(|b| b.sonnet && b.effort));
        // No chips on a rejection or a plain "allowed" event.
        assert_eq!(
            details(&info("rejected"), None, NOW, &opus_high()).burn,
            None
        );
        assert_eq!(
            details(&info("allowed"), None, NOW, &opus_high()).burn,
            None
        );
    }

    #[test]
    fn a_soft_warning_says_whether_extra_usage_carries_on() {
        let mut i = info("allowed_warning");
        i.overage_status = Some("allowed".into());
        let d = details(&i, None, NOW, &Levers::default());
        assert_eq!(
            d.overage,
            Some(OverageLine {
                on_usage_credits: false,
                switch_to_payg: false,
                blocked: None,
                extra_usage: Some((ExtraUsage::On, EXTRA_USAGE_ON_COPY)),
            })
        );
        // Off: the specific reason replaces the generic line, once.
        i.overage_disabled_reason = Some("org_level_disabled".into());
        let d = details(&i, None, NOW, &Levers::default());
        assert_eq!(
            d.overage,
            Some(OverageLine {
                on_usage_credits: false,
                switch_to_payg: false,
                blocked: None,
                extra_usage: Some((ExtraUsage::Off, "Your org has disabled extra usage.")),
            })
        );
        i.overage_disabled_reason = Some("no_such_reason".into());
        let d = details(&i, None, NOW, &Levers::default());
        assert_eq!(
            d.overage.unwrap().extra_usage,
            Some((ExtraUsage::Off, EXTRA_USAGE_OFF_COPY))
        );
        // No overage signal: no line.
        assert_eq!(
            details(&info("allowed_warning"), None, NOW, &Levers::default()).overage,
            None
        );
    }

    #[test]
    fn a_rejection_with_overage_left_offers_pay_as_you_go() {
        let mut i = info("rejected");
        i.overage_status = Some("allowed_warning".into());
        let d = details(&i, Some(LATER), NOW, &Levers::default());
        assert_eq!(
            d.overage,
            Some(OverageLine {
                on_usage_credits: false,
                switch_to_payg: true,
                blocked: None,
                extra_usage: None
            })
        );
        // CC 2.1.329 — rejected base limit carrying on with usage credits
        // says "You're now using usage credits." and drops hard-stop next steps.
        i.is_using_overage = Some(true);
        let on_credits = details(&i, Some(LATER), NOW, &Levers::default());
        assert_eq!(
            on_credits.overage,
            Some(OverageLine {
                on_usage_credits: true,
                switch_to_payg: false,
                blocked: None,
                extra_usage: None,
            })
        );
        assert_eq!(on_credits.next_steps, None);
        // A blocked reason shows next to it on a rejection.
        let mut b = info("rejected");
        b.overage_status = Some("allowed".into());
        b.overage_disabled_reason = Some("out_of_credits".into());
        assert_eq!(
            details(&b, Some(LATER), NOW, &Levers::default()).overage,
            Some(OverageLine {
                on_usage_credits: false,
                switch_to_payg: true,
                blocked: Some("Out of credits — add funds to keep going."),
                extra_usage: None
            })
        );
    }

    #[test]
    fn the_hard_stop_next_steps_in_the_ts_order() {
        let up = |sub: Option<&str>, i: &RateLimitInfo| {
            let l = Levers {
                subscription_type: sub.map(str::to_owned),
                ..Default::default()
            };
            details(i, Some(LATER), NOW, &l).next_steps
        };
        let plain = info("rejected");
        assert_eq!(
            up(None, &plain),
            Some(NextSteps::Upgrade {
                lead: "Out of usage? Upgrade to keep going:",
                get_more_usage: false
            })
        );
        assert_eq!(
            up(Some("max"), &plain),
            Some(NextSteps::Upgrade {
                lead: "Out of usage?",
                get_more_usage: true
            })
        );
        let mut credits = info("rejected");
        credits.error_code = Some("credits_required".into());
        assert_eq!(
            up(None, &credits),
            Some(NextSteps::BuyCredits {
                label: "Add payment method"
            })
        );
        credits.has_chargeable_saved_payment_method = Some(true);
        assert_eq!(
            up(None, &credits),
            Some(NextSteps::BuyCredits {
                label: "Buy credits"
            })
        );
        credits.can_user_purchase_credits = Some(false);
        assert_eq!(up(None, &credits), Some(NextSteps::CreditsContactAdmin));
        let mut pool = info("rejected");
        pool.limit_scope = Some("group_pool".into());
        assert_eq!(up(None, &pool), Some(NextSteps::GroupPoolContactAdmin));
        // A warning is not a wall.
        assert_eq!(up(None, &info("allowed_warning")), None);
    }

    #[test]
    fn a_rejection_past_its_reset_only_says_so() {
        let mut i = info("rejected");
        i.overage_status = Some("allowed".into());
        i.overage_disabled_reason = Some("out_of_credits".into());
        i.error_code = Some("credits_required".into());
        let d = details(&i, Some(EARLIER), NOW, &Levers::default());
        assert_eq!(d.next_steps, Some(NextSteps::ResetNotice));
        assert_eq!(d.overage, None, "no pay-as-you-go nor blocked copy");
        // An unknown reset keeps the next steps.
        let d = details(&i, None, NOW, &Levers::default());
        assert!(matches!(d.next_steps, Some(NextSteps::BuyCredits { .. })));
        let d = details(&i, Some(0.0), NOW, &Levers::default());
        assert!(matches!(d.next_steps, Some(NextSteps::BuyCredits { .. })));
    }

    #[test]
    fn the_reset_clock_is_the_hour_without_a_leading_zero() {
        for h in 0..24 {
            let t = format_reset_clock(1_800_000_000.0 + f64::from(h) * 3600.0).unwrap();
            assert!(!t.starts_with('0'), "{t}");
            assert!(t.ends_with(" AM") || t.ends_with(" PM"), "{t}");
            assert_eq!(t.matches(':').count(), 1, "{t}");
        }
        // Past JS's date range `new Date` is invalid (the callers skip a
        // missing, zero or `NaN` reset).
        assert_eq!(
            format_reset_clock(f64::NAN).as_deref(),
            Some("Invalid Date")
        );
        assert_eq!(format_reset_clock(1e13).as_deref(), Some("Invalid Date"));
        assert_eq!(reset_clock(Some(f64::NAN), format_reset_clock), None);
        assert_eq!(reset_clock(Some(0.0), format_reset_clock), None);
        assert_eq!(reset_clock(None, format_reset_clock), None);
    }

    #[test]
    fn the_countdown_pads_and_switches_to_days() {
        assert_eq!(format_remaining(309.0), "05m 09s");
        assert_eq!(format_remaining(7509.0), "2h 05m 09s");
        assert_eq!(
            format_remaining(3.0 * 86400.0 + 4.0 * 3600.0 + 300.0),
            "3d 4h 05m"
        );
        // JS's `%` keeps the sign: a negative reset reads backwards.
        assert_eq!(format_remaining(-65.0), "-2m -5s");
        let at = |r: f64, now: f64| reset_countdown(Some(r), now);
        assert_eq!(at(10.0, 9_000.0).countdown.as_deref(), Some("00m 01s"));
        assert_eq!(
            at(10.0, 9_001.0),
            ResetCountdown {
                countdown: Some(AVAILABLE_NOW.into()),
                has_reset: true
            }
        );
        assert_eq!(reset_countdown(None, 0.0), ResetCountdown::default());
        assert_eq!(reset_countdown(Some(0.0), 0.0), ResetCountdown::default());
        assert!(counting_down(Some(10.0), 9_000.0));
        assert!(!counting_down(Some(10.0), 9_001.0));
        assert!(!counting_down(Some(0.0), 0.0));
        assert!(!counting_down(None, 0.0));
    }

    #[test]
    fn a_rejected_pill_drops_its_countdown_at_the_reset_and_a_warning_keeps_it() {
        let mut i = info("rejected");
        assert_eq!(
            pill_countdown(&i, Some(10.0), 9_000.0).as_deref(),
            Some("00m 01s")
        );
        assert_eq!(pill_countdown(&i, Some(10.0), 10_000.0), None);
        i.status = Some("allowed_warning".into());
        assert_eq!(
            pill_countdown(&i, Some(10.0), 10_000.0).as_deref(),
            Some(AVAILABLE_NOW)
        );
        // Both buckets out: the later window.
        let mut both = info("rejected");
        both.overage_status = Some("rejected".into());
        both.resets_at = Some(100.0);
        both.overage_resets_at = Some(200.0);
        assert_eq!(live_reset(&both), Some(200.0));
        both.resets_at = None;
        both.overage_resets_at = None;
        assert_eq!(live_reset(&both), None);
        both.overage_status = Some("allowed".into());
        both.resets_at = Some(100.0);
        both.overage_resets_at = Some(200.0);
        assert_eq!(live_reset(&both), Some(100.0));
    }

    #[test]
    fn every_disabled_reason_has_its_cli_copy() {
        for r in [
            "out_of_credits",
            "org_level_disabled",
            "org_level_disabled_until",
            "seat_tier_level_disabled",
            "member_level_disabled",
            "seat_tier_zero_credit_limit",
            "group_zero_credit_limit",
            "member_zero_credit_limit",
            "org_service_level_disabled",
            "overage_not_provisioned",
            "no_limits_configured",
            "fetch_error",
            "unknown",
        ] {
            assert!(overage_disabled_copy(r).is_some(), "{r}");
        }
        assert_eq!(overage_disabled_copy("nope"), None);
        assert!(offers_get_more_usage(Some("pro")));
        assert!(!offers_get_more_usage(Some("team")));
        assert!(!offers_get_more_usage(None));
    }

    #[test]
    fn seven_day_sonnet_is_weekly_limit_on_pro_and_enterprise() {
        // CC 2.1.334 (`28bc9da5`): Pro and Enterprise call `seven_day_sonnet`
        // "weekly limit" / "Weekly limit"; Max, Team, and unknown keep Sonnet.
        for plan in [Some("pro"), Some("enterprise")] {
            assert_eq!(
                rate_limit_tier_label(Some("seven_day_sonnet"), plan, false),
                Some("weekly limit")
            );
            assert_eq!(
                rate_limit_tier_label(Some("seven_day_sonnet"), plan, true),
                Some("Weekly limit")
            );
            assert_eq!(
                hit_tier_label(Some("seven_day_sonnet"), plan),
                "weekly limit"
            );
        }
        for plan in [Some("max"), Some("team"), None] {
            assert_eq!(
                rate_limit_tier_label(Some("seven_day_sonnet"), plan, false),
                Some("weekly Sonnet limit")
            );
            assert_eq!(
                rate_limit_tier_label(Some("seven_day_sonnet"), plan, true),
                Some("Weekly Sonnet limit")
            );
            assert_eq!(
                hit_tier_label(Some("seven_day_sonnet"), plan),
                "weekly Sonnet limit"
            );
        }
        // Other types are unaffected by plan tier.
        assert_eq!(
            rate_limit_tier_label(Some("seven_day_opus"), Some("pro"), true),
            Some("Weekly Opus limit")
        );
        assert_eq!(
            rate_limit_tier_label(Some("unknown"), Some("pro"), false),
            None
        );
        assert_eq!(hit_tier_label(None, Some("pro")), "usage limit");
    }
}
