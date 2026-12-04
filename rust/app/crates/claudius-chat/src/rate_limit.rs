//! The rate-limit pill's lines under its headline (`RateLimitPill`,
//! `components/chat/SystemPill.tsx:537-801`), as data: the overage / extra
//! usage line, the soft warning's "Slow your burn:" chips and the hard
//! stop's next steps. Pure; the view calls [`details`] with its clock as
//! it draws (a rejection whose reset has passed is an old message, so the
//! answer moves with time).
//!
//! The live countdown line (`useResetCountdown`'s `countdown`) is U06e's.

use claudius_client::RateLimitInfo;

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

/// `OVERAGE_DISABLED_COPY[reason]` (`SystemPill.tsx:505-519`).
pub fn overage_disabled_copy(reason: &str) -> Option<&'static str> {
    Some(match reason {
        "out_of_credits" => "Out of credits — add funds to keep going.",
        "org_level_disabled" => "Your org has disabled extra usage.",
        "org_level_disabled_until" => "Your org has disabled extra usage for this window.",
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

/// `ExtraUsageState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtraUsage {
    On,
    Off,
}

impl ExtraUsage {
    /// The `data-state` the TS puts on the line.
    pub fn as_str(self) -> &'static str {
        match self {
            ExtraUsage::On => "on",
            ExtraUsage::Off => "off",
        }
    }
}

/// `extraUsageState(info)` (`lib/shared/rate-limit-extra-usage.ts`): whether
/// the account goes on in extra usage past this limit; `None` when the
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
        return Some(ExtraUsage::Off);
    }
    let overage = info.overage_status.as_deref();
    if overage == Some("rejected") || info.overage_enabled == Some(false) {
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
    });
    let overage = (can_switch || blocked.is_some() || extra_copy.is_some()).then(|| OverageLine {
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
    let next_steps = if rejected_and_reset {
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
/// in en-US, local time ("6:30 PM").
pub fn format_reset_clock(resets_at_sec: f64) -> Option<String> {
    use chrono::{Local, TimeZone as _};
    let ms = resets_at_sec * 1000.0;
    if !ms.is_finite() {
        return None;
    }
    let at = Local.timestamp_millis_opt(ms as i64).single()?;
    Some(at.format("%-I:%M %p").to_string())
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
        assert_eq!(extra_usage_state(&i), Some(ExtraUsage::Off));
        i.rate_limit_type = Some("overage".into());
        assert_eq!(extra_usage_state(&i), None);
        let mut j = info("allowed_warning");
        j.overage_status = Some("rejected".into());
        j.overage_enabled = Some(true);
        assert_eq!(extra_usage_state(&j), Some(ExtraUsage::Off));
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
                switch_to_payg: true,
                blocked: None,
                extra_usage: None
            })
        );
        i.is_using_overage = Some(true);
        assert_eq!(
            details(&i, Some(LATER), NOW, &Levers::default()).overage,
            None
        );
        // A blocked reason shows next to it on a rejection.
        let mut b = info("rejected");
        b.overage_status = Some("allowed".into());
        b.overage_disabled_reason = Some("out_of_credits".into());
        assert_eq!(
            details(&b, Some(LATER), NOW, &Levers::default()).overage,
            Some(OverageLine {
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
        assert_eq!(format_reset_clock(f64::NAN), None);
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
}
