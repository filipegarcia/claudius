//! The hook's prose detectors and label tables (use-session.ts, above
//! `useSession`): the hard rate-limit wall (`isRateLimitHitText` over
//! `lib/shared/rate-limit-prefixes.ts`, `rateLimitTypeFromText`,
//! `rateLimitHitFromBlocks`), the Opus high-demand banner, the
//! model-unavailable rewrite, and the resume / startup-failure labels.

use std::sync::LazyLock;

use claudius_agent::js;
use claudius_core::js_string;
use regex::Regex;

use crate::text::{AsciiCi, js_pattern};
use crate::{DisplayBlock, RateLimitHit, RateLimitInfo};

/// `USAGE_LIMIT_ERROR_PREFIXES` (lib/shared/rate-limit-prefixes.ts): the
/// CLI's "you've hit a usage limit" templates.
pub const USAGE_LIMIT_ERROR_PREFIXES: &[&str] = &[
    "You've hit your",
    "You've reached your",
    "You're out of usage credits",
    "Your org is out of usage \u{b7} add funds to continue",
    "Your org is out of usage \u{b7} contact your admin",
    "Your seat type doesn't include usage credits",
    "Your seat type doesn't include usage",
    "Your usage allocation has been disabled by your admin",
    "Your group's usage limit is set to $0",
    "Fable 5 requires usage credits",
    "You're out of extra usage",
    "Your seat type doesn't include extra usage",
];

/// `matchesUsageLimitPrefix`: trimmed, curly apostrophes straightened,
/// lowercased, then a prefix match; or the engine's "<Model> requires usage
/// credits." on the trimmed, straightened (not lowercased) text (CC
/// 2.1.321, `MODEL_REQUIRES_CREDITS_RE`, rate-limit-prefixes.ts:64).
pub fn matches_usage_limit_prefix(text: &str) -> bool {
    let trimmed = js::trim(text).replace(['\u{2018}', '\u{2019}'], "'");
    let normalized = js_string::to_lower(&trimmed);
    USAGE_LIMIT_ERROR_PREFIXES
        .iter()
        .any(|p| normalized.starts_with(&js_string::to_lower(p)))
        || model_requires_credits(&trimmed).is_some()
}

/// The families `MODEL_REQUIRES_CREDITS_RE` opens with, in its order.
const CREDITS_FAMILIES: [&str; 5] = ["Fable", "Haiku", "Mythos", "Opus", "Sonnet"];

/// The sentence `MODEL_REQUIRES_CREDITS_RE` ends with.
const CREDITS_TAIL: &str = " requires usage credits.";

/// `MODEL_REQUIRES_CREDITS_RE.exec(text)?.[1]`, by hand:
/// `/^((?:Fable|Haiku|Mythos|Opus|Sonnet)(?: [^·\n]{1,40})?) requires usage credits\./`,
/// case-sensitive. The greedy `{1,40}` (UTF-16 units) takes the longest
/// version the sentence follows; without one, the bare family.
fn model_requires_credits(text: &str) -> Option<&str> {
    let family = CREDITS_FAMILIES.iter().find(|f| text.starts_with(**f))?;
    let rest = &text[family.len()..];
    if let Some(version) = rest.strip_prefix(' ') {
        // The ends of the runs of up to 40 units free of `·` / `\n`.
        // Ending inside a surrogate pair would leave its low half before
        // the sentence's space, so whole characters cover every match.
        let mut ends = Vec::new();
        let mut units = 0;
        for (i, c) in version.char_indices() {
            units += c.len_utf16();
            if c == '\u{b7}' || c == '\n' || units > 40 {
                break;
            }
            ends.push(i + c.len_utf8());
        }
        if let Some(end) = ends
            .iter()
            .rev()
            .find(|&&end| version[end..].starts_with(CREDITS_TAIL))
        {
            return Some(&text[..family.len() + 1 + end]);
        }
    }
    rest.starts_with(CREDITS_TAIL)
        .then_some(&text[..family.len()])
}

/// `modelRequiringCreditsFromText(text)` (CC 2.1.323,
/// rate-limit-prefixes.ts:94): the model the engine's "<Model> requires
/// usage credits." names, or none when the trimmed text isn't that limit.
pub fn model_requiring_credits_from_text(text: &str) -> Option<String> {
    model_requires_credits(js::trim(text)).map(str::to_owned)
}

/// The first `text` block's text, if every block is text and there is one.
fn only_text_first(blocks: &[DisplayBlock]) -> Option<&str> {
    if blocks.is_empty() || !blocks.iter().all(|b| b.as_text().is_some()) {
        return None;
    }
    blocks.iter().find_map(DisplayBlock::as_text)
}

/// `isRateLimitHitText`: a text-only message that opens with a usage-limit
/// template.
pub fn is_rate_limit_hit_text(blocks: &[DisplayBlock]) -> bool {
    only_text_first(blocks).is_some_and(matches_usage_limit_prefix)
}

static OPUS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?-u:\b)opus(?-u:\b)").unwrap());
static SONNET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?-u:\b)sonnet(?-u:\b)").unwrap());
static WEEK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&js_pattern(
        r"(?-u:\b)(weekly|week|7[{WS}\-]?day|seven[{WS}\-]?day)(?-u:\b)",
    ))
    .unwrap()
});
static SESSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&js_pattern(
        r"(?-u:\b)(session|5[{WS}\-]?hour|five[{WS}\-]?hour)(?-u:\b)",
    ))
    .unwrap()
});

/// `rateLimitTypeFromText`: the SDK `rateLimitType` the CLI's prose label
/// names, if any.
pub fn rate_limit_type_from_text(text: &str) -> Option<&'static str> {
    let t = js_string::to_lower(text);
    if OPUS.is_match(&t) {
        Some("seven_day_opus")
    } else if SONNET.is_match(&t) {
        Some("seven_day_sonnet")
    } else if WEEK.is_match(&t) {
        Some("seven_day")
    } else if SESSION.is_match(&t) {
        Some("five_hour")
    } else {
        None
    }
}

/// `rateLimitHitFromBlocks`: the `rateLimitHit` payload of a hit message,
/// from the last rate-limit warning (live) or the prose (replay).
pub fn rate_limit_hit_from_blocks(
    blocks: &[DisplayBlock],
    last: Option<&RateLimitInfo>,
    fallback_model: Option<&str>,
    subscription_type: Option<&str>,
) -> RateLimitHit {
    let text = blocks.iter().find_map(DisplayBlock::as_text).unwrap_or("");
    let nonempty = |s: Option<&str>| s.filter(|s| !s.is_empty()).map(str::to_owned);
    // CC 2.1.323: "<Model> requires usage credits." is no plan window, so
    // only the purchase / plan signals (use-session.ts:429).
    if let Some(model) = model_requiring_credits_from_text(text) {
        return RateLimitHit {
            model_needs_credits: Some(model),
            can_user_purchase_credits: last.and_then(|l| l.can_user_purchase_credits),
            subscription_type: nonempty(subscription_type),
            ..RateLimitHit::default()
        };
    }
    let rate_limit_type = match last.and_then(|l| l.rate_limit_type.as_deref()) {
        Some(t) => Some(t.to_owned()),
        None => rate_limit_type_from_text(text).map(str::to_owned),
    };
    let per_model = matches!(
        rate_limit_type.as_deref(),
        Some("seven_day_opus" | "seven_day_sonnet")
    );
    RateLimitHit {
        rate_limit_type: nonempty(rate_limit_type.as_deref()),
        resets_at: last.and_then(|l| l.resets_at),
        fallback_model: nonempty(fallback_model).filter(|_| per_model),
        error_code: nonempty(last.and_then(|l| l.error_code.as_deref())),
        can_user_purchase_credits: last.and_then(|l| l.can_user_purchase_credits),
        has_chargeable_saved_payment_method: last
            .and_then(|l| l.has_chargeable_saved_payment_method),
        limit_scope: nonempty(last.and_then(|l| l.limit_scope.as_deref())),
        subscription_type: nonempty(subscription_type),
        model_needs_credits: None,
    }
}

/// `RESUME_REASON_LABELS`: the `resume_reason` values the SDK sends, in
/// the TS object's key order.
pub const RESUME_REASON_LABELS: &[(&str, &str)] = &[
    ("interrupted_turn", "the session process restarted mid-turn"),
    ("host_draining", "the host was draining for maintenance"),
    (
        "checkpoint_restore",
        "the session was restored from a checkpoint",
    ),
    ("container_recreated", "the session container was recreated"),
];

/// `STARTUP_FAILURE_REASON_LABELS`: the `startup_failure_reason` values, in
/// the TS object's key order.
pub const STARTUP_FAILURE_REASON_LABELS: &[(&str, &str)] = &[
    (
        "org_pin_api_key_conflict",
        "your organization requires signing in, but an API key or auth token is configured instead",
    ),
    (
        "provider_not_allowed",
        "your organization's managed settings don't allow the API provider this session is set up for",
    ),
    (
        "org_verify_failed",
        "your sign-in's organization could not be verified \u{2014} check network connectivity or sign in again",
    ),
    (
        "org_pin_mismatch",
        "your sign-in belongs to an organization this workspace doesn't allow",
    ),
    (
        "managed_settings_invalid",
        "managed policy settings could not be read, or the pin names no organization",
    ),
    (
        "remote_settings_required_unavailable",
        "settings your organization requires could not be loaded",
    ),
    (
        "gateway_signin_required",
        "the Cloud gateway ended this sign-in \u{2014} sign in again",
    ),
    (
        "gateway_access_denied",
        "the Cloud gateway refused managed settings for this account",
    ),
    (
        "proxy_invalid",
        "a configured proxy setting is not a complete URL",
    ),
    (
        "temp_dir_unusable",
        "the per-user temp directory is unsafe or could not be created",
    ),
    (
        "cwd_unavailable",
        "the working directory was deleted, moved, or cannot be read",
    ),
    (
        "shell_tool_missing",
        "no usable shell tool was found (Git Bash or PowerShell)",
    ),
    (
        "session_held_by_background",
        "this session is already running as a background task",
    ),
    (
        "worktree_resume_refused",
        "the resume was refused because the session's worktree failed its safety checks",
    ),
    (
        "worktree_unverified",
        "the session's worktree could not be verified right now \u{2014} retrying may succeed",
    ),
    (
        "cli_version_too_old",
        "this Claude Code version is below the minimum Anthropic requires",
    ),
    (
        "bypass_root",
        "bypass-permissions mode was requested while running as root",
    ),
    (
        "org_config_required_unavailable",
        "your organization requires its policy limits and managed settings, and they could not be loaded \u{2014} retrying may succeed",
    ),
    (
        "org_config_refused",
        "your organization requires its policy limits and managed settings, and Anthropic refused them for this sign-in \u{2014} sign in again",
    ),
    // SDK 0.3.314 / .317 / .318 / .323 / .327 (use-session.ts:309-323).
    (
        "sandbox_required_unavailable",
        "a sandbox is required for this session but cannot run on this machine \u{2014} install or enable the sandbox, or ask your administrator",
    ),
    (
        "initialize_not_first",
        "the session process was launched in await-initialize mode but its first input was not the initialize request \u{2014} restart the session",
    ),
    (
        "config_file_invalid",
        "a configuration file read at startup is not valid JSON \u{2014} fix or remove the file and restart the session",
    ),
    (
        "managed_settings_not_delivered",
        "your organization's managed settings could not be delivered to the session process \u{2014} restart the session",
    ),
    (
        "initialize_fields_not_delivered",
        "the settings or disallowed-tools fields the session process was told to read from its initialize request could not be delivered \u{2014} restart the session",
    ),
];

/// `CONVERSATION_RESET_TRIGGER_LABEL` (SDK 0.3.281): the
/// `conversation_reset` divider's `detail` for each `trigger`, in the TS
/// object's key order. The reducer reads it as
/// `[r.trigger ?? ""] ?? "reason unspecified"`
/// ([`conversation_reset_detail`]).
pub const CONVERSATION_RESET_TRIGGER_LABEL: &[(&str, &str)] = &[
    ("clear", "via /clear"),
    ("plan_mode_exit", "left plan mode with context cleared"),
    (
        "fresh_session",
        "fresh session started to implement the approved plan",
    ),
    ("onboarding", "onboarding re-run"),
];

/// `CONVERSATION_RESET_TRIGGER_LABEL[trigger ?? ""] ?? "reason
/// unspecified"`. One difference: the TS reads the table with `[]`, so a
/// trigger named after an `Object.prototype` member (`constructor`,
/// `toString`, `__proto__`) gives that function or object; here it is
/// unspecified like any other unknown trigger.
pub fn conversation_reset_detail(trigger: Option<&str>) -> &'static str {
    label(
        CONVERSATION_RESET_TRIGGER_LABEL,
        trigger.unwrap_or_default(),
    )
    .unwrap_or("reason unspecified")
}

/// The table's label for `key` (an own key; the call sites that read
/// these with `[]` belong to the reducer slices).
pub fn label(table: &[(&str, &'static str)], key: &str) -> Option<&'static str> {
    table.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

static OPUS_HIGH_DEMAND: LazyLock<AsciiCi> =
    LazyLock::new(|| AsciiCi::new(r"(?-u:\b)high demand for opus 4(?-u:\b)"));

/// `isOpusHighDemandText`: a text-only message whose first block carries
/// the "high demand for Opus 4" banner.
pub fn is_opus_high_demand_text(blocks: &[DisplayBlock]) -> bool {
    only_text_first(blocks).is_some_and(|t| OPUS_HIGH_DEMAND.is_match(t))
}

/// `MODEL_UNAVAILABLE_MESSAGE`: shown in place of the SDK's
/// `model_not_found` prose for the Fable model; it names the default Fable,
/// Fable 5.2 since CC 2.1.321 (use-session.ts:351).
pub const MODEL_UNAVAILABLE_MESSAGE: &str = "Claude Fable 5.2 is currently unavailable. Please use Opus 5.5 or another available model. Learn more: https://www.anthropic.com/news/fable-mythos-access";

/// `/claude-fable-\d+/i`, the head of `modelUnavailableMessage`'s
/// `/claude-fable-\d+(?:-\d)?(?!\d)/i`; the tail is applied by hand.
static FABLE_ID: LazyLock<AsciiCi> = LazyLock::new(|| AsciiCi::new(r"claude-fable-[0-9]+"));

/// `modelUnavailableMessage(prose)` (CC 2.1.321, use-session.ts:360): the
/// notice names the Fable the prose names (`claude-fable-5-1` is "Claude
/// Fable 5.1"); with no Fable id, [`MODEL_UNAVAILABLE_MESSAGE`].
pub fn model_unavailable_message(prose: &str) -> String {
    let Some(caps) = FABLE_ID.captures(prose) else {
        return MODEL_UNAVAILABLE_MESSAGE.to_owned();
    };
    let Some((start, mut end)) = caps[0] else {
        return MODEL_UNAVAILABLE_MESSAGE.to_owned();
    };
    // The greedy `\d+` takes every digit, so `(?!\d)` holds after it, and
    // `(?:-\d)` joins only when no digit follows it.
    if let [b'-', d, tail @ ..] = &prose.as_bytes()[end..]
        && d.is_ascii_digit()
        && !tail.first().is_some_and(u8::is_ascii_digit)
    {
        end += 2;
    }
    let id = prose[start..end].to_ascii_lowercase();
    let name = crate::shared::pretty_model_name(Some(&id));
    MODEL_UNAVAILABLE_MESSAGE.replacen("Claude Fable 5.2", &format!("Claude {name}"), 1)
}

static MODEL_NOT_FOUND: LazyLock<AsciiCi> = LazyLock::new(|| {
    AsciiCi::new(&js_pattern(
        "there['\u{2019}]s an issue with the selected model|may not exist or you may not have access|is not available on your {DOT}*deployment",
    ))
});

/// `isModelNotFoundText`: a text-only message with the CLI's "selected
/// model can't be used" prose.
pub fn is_model_not_found_text(blocks: &[DisplayBlock]) -> bool {
    only_text_first(blocks).is_some_and(|t| MODEL_NOT_FOUND.is_match(t))
}

static FABLE: LazyLock<AsciiCi> = LazyLock::new(|| AsciiCi::new(r"(?-u:\b)fable(?-u:\b)"));

/// `rewriteModelUnavailableBlocks`: the model-unavailable notice for the
/// Fable model becomes [`MODEL_UNAVAILABLE_MESSAGE`]; anything else comes
/// back as it was (`None`).
pub fn rewrite_model_unavailable_blocks(
    blocks: &[DisplayBlock],
    assistant_error: Option<&str>,
) -> Option<Vec<DisplayBlock>> {
    if assistant_error != Some("model_not_found") && !is_model_not_found_text(blocks) {
        return None;
    }
    let first = blocks.iter().find_map(DisplayBlock::as_text)?;
    FABLE
        .is_match(first)
        .then(|| vec![DisplayBlock::text(model_unavailable_message(first))])
}
