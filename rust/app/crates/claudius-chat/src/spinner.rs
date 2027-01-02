//! The line under "Claude is working…" (U27): `SpinnerTip`
//! (`components/chat/SpinnerTip.tsx`) as a model, and the retry copy it
//! shows instead while the SDK retries (`lib/client/api-retry.ts`'s
//! `describeApiRetry`, over `session.apiRetry`).
//!
//! [`SpinnerTip`] is the component's `index` state: a random start
//! (`Math.floor(Math.random() * list.length)`, cosmetic: the caller hands
//! a plain non-crypto roll), the interval's step
//! ([`crate::tips::next_tip_index_with_dismissals`]) and the × button's.
//! The view owns the timer and draws [`line`].

use claudius_client::api_retry::{ApiRetryState, ApiRetryUsageLimit};
use indexmap::IndexSet;
use serde_json::Value;

use crate::rate_limit;
use crate::tips::{Tip, next_tip_index_with_dismissals};

/// `ANTHROPIC_STATUS_URL`: the overload line's link.
pub const ANTHROPIC_STATUS_URL: &str = "https://status.anthropic.com";

/// The link's text.
pub const STATUS_LINK_TEXT: &str = "status.anthropic.com";

/// `intervalMs`' default: the rotation's cadence.
pub const TIP_INTERVAL_MS: u64 = 9000;

/// `SHOW_REASON_AT_ATTEMPT`: the SDK's `attempt` counts retries from 1;
/// the reason is named from the second.
const SHOW_REASON_AT_ATTEMPT: f64 = 2.0;

/// `humanizeApiRetryError` (`REASON_COPY`, else "a temporary error").
pub fn humanize_api_retry_error(error: &str) -> &'static str {
    match error {
        "authentication_failed" => "an authentication error",
        "oauth_org_not_allowed" => "an organization access error",
        "billing_error" => "a billing error",
        "rate_limit" => "a rate limit",
        "overloaded" => "high demand on Anthropic's API",
        "invalid_request" => "an invalid request error",
        "model_not_found" => "a model availability error",
        "server_error" => "a server error",
        "max_output_tokens" => "an output-length limit",
        "cloud_credential_error" => "a cloud provider credential error",
        "verification_required" => "an account verification requirement",
        _ => "a temporary error",
    }
}

/// `ApiRetryDescription`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiRetryDescription {
    pub message: String,
    /// Link to [`ANTHROPIC_STATUS_URL`] after it.
    pub show_status_link: bool,
}

/// `SpinnerVerbs` (`lib/shared/spinner-verbs.ts`, CC 2.1.332): resolved
/// `spinnerVerbs` setting from user/project/local/managed settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpinnerVerbs {
    /// Configured verbs, trimmed, empties dropped. Never empty.
    pub verbs: Vec<String>,
    /// `"append"` keeps the default "Claude is working…" line in the pool;
    /// `"replace"` leaves it out.
    pub include_default: bool,
}

/// `normalizeSpinnerVerbs(setting)` (`lib/shared/spinner-verbs.ts`, CC 2.1.332).
pub fn normalize_spinner_verbs(setting: &Value) -> Option<SpinnerVerbs> {
    let obj = setting.as_object()?;
    let mode = obj.get("mode").and_then(Value::as_str)?;
    if mode != "append" && mode != "replace" {
        return None;
    }
    let arr = obj.get("verbs").and_then(Value::as_array)?;
    let verbs: Vec<String> = arr
        .iter()
        .filter_map(Value::as_str)
        .map(|s| crate::text::js_trim(s).to_owned())
        .filter(|s| !s.is_empty())
        .collect();
    if verbs.is_empty() {
        return None;
    }
    Some(SpinnerVerbs {
        verbs,
        include_default: mode == "append",
    })
}

/// `SpinnerVerbs` as the session's `tips` event carries it: the backend
/// normalized the setting already (`{ verbs, includeDefault }`).
pub fn sent_spinner_verbs(sent: &Value) -> Option<SpinnerVerbs> {
    let verbs: Vec<String> = sent
        .get("verbs")?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    (!verbs.is_empty()).then(|| SpinnerVerbs {
        verbs,
        include_default: sent.get("includeDefault") == Some(&Value::Bool(true)),
    })
}

/// `pickSpinnerVerb(spinnerVerbs, roll)` (`lib/shared/spinner-verbs.ts`,
/// CC 2.1.332): pick a verb for `roll` in `[0, 1)`, or `None` for the default
/// `"Claude is working…"` line.
pub fn pick_spinner_verb(sv: Option<&SpinnerVerbs>, roll: f64) -> Option<&str> {
    let sv = sv?;
    if sv.verbs.is_empty() {
        return None;
    }
    let pool = sv.verbs.len() + usize::from(sv.include_default);
    let idx = ((roll * pool as f64).floor().max(0.0) as usize).min(pool - 1);
    sv.verbs.get(idx).map(String::as_str)
}

fn usage_limit_label(rate_limit_type: Option<&str>) -> &'static str {
    match rate_limit_type {
        Some("five_hour") => "5-hour usage limit",
        Some("seven_day" | "seven_day_overage_included") => "weekly usage limit",
        Some("seven_day_opus") => "weekly Opus usage limit",
        Some("seven_day_sonnet") => "weekly Sonnet usage limit",
        Some("overage") => "extra-usage limit",
        _ => "usage limit",
    }
}

/// `describeUsageLimitWait(usageLimit, now)` (`lib/client/api-retry.ts`,
/// SDK 0.3.348) with an injectable clock and time zone.
pub fn describe_usage_limit_wait_in<Tz: chrono::TimeZone>(
    ul: &ApiRetryUsageLimit,
    now_ms: f64,
    tz: &Tz,
) -> String
where
    Tz::Offset: std::fmt::Display,
{
    let label = usage_limit_label(ul.rate_limit_type.as_deref());
    let reset_ms = ul.resets_at * 1000.0;
    if !reset_ms.is_finite() {
        return format!("Waiting for your {label} to reset…");
    }
    let when = rate_limit::format_reset_clock_in(ul.resets_at, tz)
        .unwrap_or_else(|| "Invalid Date".into());
    let mins = ((reset_ms - now_ms) / 60_000.0).round().max(0.0) as u64;
    let rel = if mins >= 60 {
        format!("{}h {}m", mins / 60, mins % 60)
    } else if mins == 0 {
        "moments".to_owned()
    } else {
        format!("{mins}m")
    };
    format!("Waiting for your {label} to reset (~{rel}, {when}) — Claude will retry automatically.")
}

/// `describeUsageLimitWait(usageLimit, now)` in local time.
pub fn describe_usage_limit_wait(ul: &ApiRetryUsageLimit, now_ms: f64) -> String {
    describe_usage_limit_wait_in(ul, now_ms, &chrono::Local)
}

/// `describeApiRetry` with an injectable clock (`now_ms`, epoch ms).
pub fn describe_api_retry_at(retry: &ApiRetryState, now_ms: f64) -> ApiRetryDescription {
    if let Some(ul) = &retry.usage_limit {
        return ApiRetryDescription {
            message: describe_usage_limit_wait(ul, now_ms),
            show_status_link: false,
        };
    }
    let (message, show_status_link) = if retry.error == "overloaded" {
        (
            "Anthropic's API is overloaded right now — Claude will keep retrying.".to_owned(),
            true,
        )
    } else if retry.no_response.is_some() {
        (
            "Anthropic's API didn't respond in time — retrying…".to_owned(),
            false,
        )
    } else if retry.attempt >= SHOW_REASON_AT_ATTEMPT {
        let n = claudius_agent::js::number_to_string;
        (
            format!(
                "Retrying after {} (attempt {}/{})…",
                humanize_api_retry_error(&retry.error),
                n(retry.attempt),
                n(retry.max_retries)
            ),
            false,
        )
    } else {
        ("Retrying the request…".to_owned(), false)
    };
    ApiRetryDescription {
        message,
        show_status_link,
    }
}

/// `describeApiRetry`: the usage-limit wait (SDK 0.3.348), the overload (any
/// attempt, with the status link), then a retry for no response headers, then
/// the reason from the second attempt, else a plain "Retrying the request…".
pub fn describe_api_retry(retry: &ApiRetryState) -> ApiRetryDescription {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0);
    describe_api_retry_at(retry, now_ms)
}

/// `SpinnerTip`'s `index` state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpinnerTip {
    index: usize,
}

impl SpinnerTip {
    /// The lazy initializer: a random tip of `len`
    /// (`Math.floor(Math.random() * list.length)`), 0 for none.
    pub fn new(len: usize, roll: f64) -> SpinnerTip {
        let index = if len > 0 {
            ((roll * len as f64).floor() as usize).min(len - 1)
        } else {
            0
        };
        SpinnerTip { index }
    }

    /// A state at `index` (tests).
    pub fn at(index: usize) -> SpinnerTip {
        SpinnerTip { index }
    }

    pub fn index(&self) -> usize {
        self.index
    }

    /// `list[index % list.length]`: the tip on screen.
    pub fn shown<'a>(&self, list: &'a [Tip]) -> Option<&'a Tip> {
        (!list.is_empty()).then(|| &list[self.index % list.len()])
    }

    /// Whether the interval runs (`if (list.length <= 1) return`).
    pub fn rotates(list: &[Tip]) -> bool {
        list.len() > 1
    }

    /// One interval tick.
    pub fn rotate(
        &mut self,
        list: &[Tip],
        dismissed: &IndexSet<String>,
        rng: &mut dyn FnMut() -> f64,
    ) {
        self.index = next_tip_index_with_dismissals(self.index as f64, list, dismissed, rng);
    }

    /// `handleDismiss`: steps against the dismissals with the shown tip
    /// added (so it moves on at once), and gives the id to store.
    pub fn dismiss(
        &mut self,
        list: &[Tip],
        dismissed: &IndexSet<String>,
        rng: &mut dyn FnMut() -> f64,
    ) -> Option<String> {
        let id = self.shown(list)?.id.clone();
        let mut next = dismissed.clone();
        next.insert(id.clone());
        self.rotate(list, &next, rng);
        Some(id)
    }
}

/// What the line shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    /// A retry in flight: the amber line, the status link with it.
    Retry(ApiRetryDescription),
    /// The rotating tip: `{label ?? "Tip"}: {text}`, its command (with
    /// the slash) and ×.
    Tip {
        id: String,
        prefix: String,
        text: String,
        command: Option<String>,
    },
}

/// `SpinnerTip`'s render at `now_ms`: the retry preempts the tip; no tips, no line.
pub fn line_at(
    retry: Option<&ApiRetryState>,
    list: &[Tip],
    spinner: &SpinnerTip,
    now_ms: f64,
) -> Option<Line> {
    if let Some(r) = retry {
        return Some(Line::Retry(describe_api_retry_at(r, now_ms)));
    }
    let tip = spinner.shown(list)?;
    Some(Line::Tip {
        id: tip.id.clone(),
        prefix: tip.prefix().to_owned(),
        text: tip.text.clone(),
        command: tip.run_command(),
    })
}

/// `SpinnerTip`'s render: the retry preempts the tip; no tips, no line.
pub fn line(retry: Option<&ApiRetryState>, list: &[Tip], spinner: &SpinnerTip) -> Option<Line> {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0);
    line_at(retry, list, spinner, now_ms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use claudius_client::api_retry::ApiRetryNoResponse;
    use serde_json::json;

    /// GF86: the verbs as the `tips` event has them.
    #[test]
    fn the_sent_verbs_are_read_as_sent() {
        let sent = |v: Value| sent_spinner_verbs(&v);
        let only = sent(json!({"verbs": ["Crafting"], "includeDefault": false})).unwrap();
        assert_eq!(pick_spinner_verb(Some(&only), 0.99), Some("Crafting"));
        let both = sent(json!({"verbs": ["Crafting"], "includeDefault": true})).unwrap();
        assert_eq!(pick_spinner_verb(Some(&both), 0.), Some("Crafting"));
        assert_eq!(
            pick_spinner_verb(Some(&both), 0.99),
            None,
            "the default line"
        );
        assert!(sent(json!(null)).is_none() && sent(json!({"verbs": []})).is_none());
    }

    fn retry(attempt: f64, max: f64, error: &str) -> ApiRetryState {
        ApiRetryState {
            attempt,
            max_retries: max,
            retry_delay_ms: 1000.0,
            error_status: None,
            error: error.into(),
            no_response: None,
            usage_limit: None,
        }
    }

    fn no_response(mut r: ApiRetryState) -> ApiRetryState {
        r.no_response = Some(ApiRetryNoResponse {
            waited_ms: 30_000.0,
            retry_wait_ms: 5_000.0,
        });
        r
    }

    // ── tests/unit/api-retry.test.ts ──

    #[test]
    fn known_codes_have_phrases_and_others_a_generic_one() {
        assert_eq!(
            humanize_api_retry_error("overloaded"),
            "high demand on Anthropic's API"
        );
        assert_eq!(humanize_api_retry_error("rate_limit"), "a rate limit");
        assert_eq!(humanize_api_retry_error("server_error"), "a server error");
        assert_eq!(
            humanize_api_retry_error("some_future_code"),
            "a temporary error"
        );
        assert_eq!(humanize_api_retry_error(""), "a temporary error");
        assert_eq!(
            humanize_api_retry_error("cloud_credential_error"),
            "a cloud provider credential error"
        );
        assert_eq!(
            humanize_api_retry_error("verification_required"),
            "an account verification requirement"
        );
        for (code, phrase) in [
            ("authentication_failed", "an authentication error"),
            ("oauth_org_not_allowed", "an organization access error"),
            ("billing_error", "a billing error"),
            ("invalid_request", "an invalid request error"),
            ("model_not_found", "a model availability error"),
            ("max_output_tokens", "an output-length limit"),
            ("unknown", "a temporary error"),
        ] {
            assert_eq!(humanize_api_retry_error(code), phrase, "{code}");
        }
    }

    #[test]
    fn the_first_attempt_is_a_generic_line() {
        let d = describe_api_retry(&retry(1.0, 5.0, "server_error"));
        assert_eq!(d.message, "Retrying the request…");
        assert!(!d.show_status_link);
    }

    #[test]
    fn from_the_second_attempt_it_names_the_reason_and_the_count() {
        let d = describe_api_retry(&retry(2.0, 5.0, "rate_limit"));
        assert_eq!(d.message, "Retrying after a rate limit (attempt 2/5)…");
        assert!(!d.show_status_link);
        assert_eq!(
            describe_api_retry(&retry(4.0, 8.0, "server_error")).message,
            "Retrying after a server error (attempt 4/8)…"
        );
        assert_eq!(
            describe_api_retry(&retry(1.5, 10.0, "x")).message,
            "Retrying the request…",
            "attempt < 2"
        );
    }

    #[test]
    fn an_overload_links_the_status_page_at_any_attempt() {
        for attempt in [1.0, 3.0] {
            let d = describe_api_retry(&retry(attempt, 5.0, "overloaded"));
            assert_eq!(
                d.message,
                "Anthropic's API is overloaded right now — Claude will keep retrying."
            );
            assert!(d.show_status_link);
        }
    }

    #[test]
    fn no_response_has_its_own_copy_and_the_overload_still_wins() {
        let d = describe_api_retry(&no_response(retry(1.0, 5.0, "unknown")));
        assert_eq!(
            d.message,
            "Anthropic's API didn't respond in time — retrying…"
        );
        assert!(!d.show_status_link);
        let d = describe_api_retry(&no_response(retry(3.0, 1.0, "server_error")));
        assert_eq!(
            d.message,
            "Anthropic's API didn't respond in time — retrying…"
        );
        let d = describe_api_retry(&no_response(retry(1.0, 5.0, "overloaded")));
        assert!(d.message.contains("overloaded") && d.show_status_link);
    }

    #[test]
    fn the_status_url_is_the_public_page() {
        assert_eq!(ANTHROPIC_STATUS_URL, "https://status.anthropic.com");
    }

    // ── SpinnerTip ──

    fn tips(n: usize) -> Vec<Tip> {
        (0..n)
            .map(|i| Tip::new(&format!("t{i}"), &format!("text {i}")))
            .collect()
    }

    #[test]
    fn the_start_is_a_random_tip() {
        assert_eq!(SpinnerTip::new(4, 0.0).index(), 0);
        assert_eq!(SpinnerTip::new(4, 0.49).index(), 1);
        assert_eq!(SpinnerTip::new(4, 0.75).index(), 3);
        assert_eq!(SpinnerTip::new(4, 0.999_999).index(), 3);
        assert_eq!(SpinnerTip::new(0, 0.7).index(), 0);
        assert_eq!(
            SpinnerTip::new(4, 1.0).index(),
            3,
            "a roll of 1 stays in range"
        );
    }

    #[test]
    fn the_shown_tip_wraps_its_index_over_the_list() {
        let list = tips(3);
        assert_eq!(SpinnerTip::at(1).shown(&list).unwrap().id, "t1");
        assert_eq!(SpinnerTip::at(4).shown(&list).unwrap().id, "t1");
        assert_eq!(SpinnerTip::at(0).shown(&[]), None);
        assert!(!SpinnerTip::rotates(&tips(1)));
        assert!(SpinnerTip::rotates(&tips(2)));
    }

    #[test]
    fn a_tick_steps_past_dismissed_tips() {
        let list = tips(3);
        let mut s = SpinnerTip::at(0);
        let mut skip = || 0.5;
        s.rotate(&list, &IndexSet::new(), &mut skip);
        assert_eq!(s.index(), 1);
        let dismissed: IndexSet<String> = ["t2".to_owned()].into_iter().collect();
        s.rotate(&list, &dismissed, &mut skip);
        assert_eq!(s.index(), 0);
    }

    #[test]
    fn dismissing_moves_on_at_once_and_names_the_tip() {
        let list = tips(3);
        let mut s = SpinnerTip::at(1);
        let mut skip = || 0.5;
        // t1 dismissed (and t2 already): the step skips both.
        let earlier: IndexSet<String> = ["t2".to_owned()].into_iter().collect();
        assert_eq!(s.dismiss(&list, &earlier, &mut skip).as_deref(), Some("t1"));
        assert_eq!(s.index(), 0);
        // The shown tip counts as dismissed for the step: with the other
        // one dismissed already, the lap doesn't come back to it.
        let two = tips(2);
        let other: IndexSet<String> = ["t1".to_owned()].into_iter().collect();
        let mut d = SpinnerTip::at(0);
        assert_eq!(d.dismiss(&two, &other, &mut skip).as_deref(), Some("t0"));
        assert_eq!(d.index(), 1, "every tip dismissed: where the lap ended");
        let mut e = SpinnerTip::at(0);
        assert_eq!(e.dismiss(&[], &earlier, &mut skip), None);
    }

    #[test]
    fn the_line_is_the_retry_else_the_tip() {
        let mut list = tips(2);
        list[1].label = Some("Team".into());
        list[1].command = Some("mcp".into());
        let s = SpinnerTip::at(1);
        assert_eq!(
            line(None, &list, &s),
            Some(Line::Tip {
                id: "t1".into(),
                prefix: "Team".into(),
                text: "text 1".into(),
                command: Some("/mcp".into()),
            })
        );
        let r = retry(2.0, 5.0, "rate_limit");
        assert_eq!(
            line(Some(&r), &list, &s),
            Some(Line::Retry(describe_api_retry(&r)))
        );
        assert_eq!(line(None, &[], &s), None);
        assert!(matches!(line(Some(&r), &[], &s), Some(Line::Retry(_))));
    }
}
