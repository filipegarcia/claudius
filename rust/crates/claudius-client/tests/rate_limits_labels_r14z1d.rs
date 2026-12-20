//! Tests for R14z1d (rate limits, credits, startup-failure labels, and
//! `api_retry` `usage_limit` in `claudius-client`):
//!
//! 1. CC 2.1.332 (`828fbe2e`): `is_synthetic_api_message` /
//!    `is_rate_limit_hit_message` — ordinary model replies opening with
//!    `"You've hit your…"` raise no `rateLimitHit` on live (fast & slow parse),
//!    replay, or `synthesize_older` pagination; synthetic API-error messages
//!    (`error: "rate_limit"` or `message.model: "<synthetic>"`) still do.
//! 2. CC 2.1.328 (`bdbca4b2`): `is_credits_exhausted_text` /
//!    `RateLimitHit::credits_exhausted` — `"You're out of usage credits…"` sets
//!    `creditsExhausted: true` with no tier/reset/fallback from an earlier
//!    `rate_limit_event`, keeping `canUserPurchaseCredits` and
//!    `subscriptionType`.
//! 3. SDK 0.3.331–0.3.336 (`aec70022`, `782c0bff`, `ee80a1cb`):
//!    `STARTUP_FAILURE_REASON_LABELS` additions (`sideload_flags_disabled`,
//!    `consumer_terms_review_in_terminal`, `consumer_terms_accept_on_web`,
//!    `resume_target_not_found`, `org_signin_ended`).
//! 4. SDK 0.3.348 (`cbd2609c`): `api_retry` `usage_limit` (`ApiRetryUsageLimit`
//!    on `ApiRetryState`).

use claudius_client::api_retry::ApiRetryUsageLimit;
use claudius_client::labels::{
    STARTUP_FAILURE_REASON_LABELS, is_credits_exhausted_text, is_rate_limit_hit_message,
    is_synthetic_api_message, label, matches_usage_limit_prefix, rate_limit_hit_from_blocks,
};
use claudius_client::messages::synthesize_older;
use claudius_client::state::ChatState;
use claudius_client::{DisplayBlock, FixedEnv, RateLimitHit, RateLimitInfo};
use serde_json::{Value, json};

const PROSE: &str = "You've hit your limit on retries, so I stopped and left the branch as is.";
const LIMIT: &str = "You've hit your 5-hour limit \u{00b7} resets 12:40am (Europe/Berlin)";

fn text_blocks(text: &str) -> Vec<DisplayBlock> {
    vec![DisplayBlock::Text {
        text: text.to_owned(),
    }]
}

fn assistant_record(text: &str, model: &str, extra: Value) -> Value {
    let mut rec = json!({
        "type": "assistant",
        "uuid": format!("u-{model}"),
        "parent_tool_use_id": null,
        "message": {
            "id": format!("msg-{model}"),
            "model": model,
            "role": "assistant",
            "content": [{ "type": "text", "text": text }],
        }
    });
    if let (Some(dst), Some(src)) = (rec.as_object_mut(), extra.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    rec
}

fn send_event(state: &mut ChatState, env: &mut FixedEnv, event: Value) {
    let _ = state.on_message(&event.to_string(), env);
}

fn send_sdk(state: &mut ChatState, env: &mut FixedEnv, message: Value) {
    send_event(state, env, json!({ "type": "sdk", "message": message }));
}

// ── 1. CC 2.1.332: isSyntheticApiMessage / isRateLimitHitMessage ─────────────

#[test]
fn synthetic_api_message_checks_error_or_synthetic_model() {
    assert!(is_synthetic_api_message(&json!({ "error": "rate_limit" })));
    assert!(is_synthetic_api_message(
        &json!({ "message": { "model": "<synthetic>" } })
    ));

    assert!(!is_synthetic_api_message(
        &json!({ "message": { "model": "claude-opus-5-5" } })
    ));
    assert!(!is_synthetic_api_message(&json!({ "error": "" })));
    assert!(!is_synthetic_api_message(&json!(null)));
    assert!(!is_synthetic_api_message(&json!("x")));
}

#[test]
fn rate_limit_hit_message_gates_prose_on_synthetic_shape() {
    assert!(!is_rate_limit_hit_message(
        &assistant_record(PROSE, "claude-opus-5-5", json!({})),
        &text_blocks(PROSE),
    ));
    assert!(is_rate_limit_hit_message(
        &assistant_record(LIMIT, "<synthetic>", json!({})),
        &text_blocks(LIMIT),
    ));
    assert!(is_rate_limit_hit_message(
        &json!({ "error": "rate_limit", "message": {} }),
        &text_blocks("anything"),
    ));
}

#[test]
fn ordinary_reply_raises_no_rate_limit_hit_on_live_fast_and_slow_paths() {
    let mut env = FixedEnv::new(1000.0);

    // Fast-parse path (`type` first, standard fields).
    let mut fast = ChatState::new("tab-fast");
    send_sdk(
        &mut fast,
        &mut env,
        assistant_record(PROSE, "claude-opus-5-5", json!({})),
    );
    assert_eq!(fast.messages.len(), 1);
    assert_eq!(fast.messages[0].rate_limit_hit, None);

    // Synthetic `<synthetic>` model on fast-parse path DOES set rateLimitHit.
    send_sdk(
        &mut fast,
        &mut env,
        assistant_record(LIMIT, "<synthetic>", json!({})),
    );
    assert_eq!(fast.messages.len(), 2);
    assert_eq!(
        fast.messages[1]
            .rate_limit_hit
            .as_ref()
            .and_then(|h| h.rate_limit_type.as_deref()),
        Some("five_hour")
    );

    // Live `error: "rate_limit"` on fast-parse path is the fast path.
    send_sdk(
        &mut fast,
        &mut env,
        json!({
            "type": "assistant",
            "uuid": "u-rl-err",
            "parent_tool_use_id": null,
            "error": "rate_limit",
            "message": {
                "id": "msg-rl-err",
                "model": "claude-opus-5-5",
                "role": "assistant",
                "content": [{ "type": "text", "text": "Custom limit message" }],
            }
        }),
    );
    assert_eq!(fast.messages.len(), 3);
    assert!(fast.messages[2].rate_limit_hit.is_some());

    // Slow-parse path (outer key before `"type"` forces fallback to Value parse).
    let mut slow = ChatState::new("tab-slow");
    let raw_prose = format!(
        r#"{{"extra":1,"type":"sdk","message":{}}}"#,
        assistant_record(PROSE, "claude-opus-5-5", json!({}))
    );
    let _ = slow.on_message(&raw_prose, &mut env);
    assert_eq!(slow.messages.len(), 1);
    assert_eq!(slow.messages[0].rate_limit_hit, None);

    let raw_synth = format!(
        r#"{{"extra":1,"type":"sdk","message":{}}}"#,
        assistant_record(LIMIT, "<synthetic>", json!({}))
    );
    let _ = slow.on_message(&raw_synth, &mut env);
    assert_eq!(slow.messages.len(), 2);
    assert!(slow.messages[1].rate_limit_hit.is_some());
}

#[test]
fn synthesize_older_tags_only_the_synthetic_limit_message() {
    let mut env = FixedEnv::new(1000.0);
    let raw = vec![
        assistant_record(PROSE, "claude-opus-5-5", json!({})),
        assistant_record(LIMIT, "<synthetic>", json!({})),
    ];
    let messages = synthesize_older(&raw, &mut env).unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0].rate_limit_hit, None);
    assert_eq!(
        messages[1]
            .rate_limit_hit
            .as_ref()
            .and_then(|h| h.rate_limit_type.as_deref()),
        Some("five_hour")
    );
}

// ── 2. CC 2.1.328: isCreditsExhaustedText / creditsExhausted ─────────────────

#[test]
fn credits_exhausted_text_matches_exact_prefix_with_either_apostrophe() {
    assert!(is_credits_exhausted_text("You're out of usage credits"));
    assert!(is_credits_exhausted_text(
        "  You\u{2019}re out of usage credits \u{00b7} resets 4pm \u{00b7} progress saved"
    ));
    assert!(is_credits_exhausted_text(
        "You\u{2018}re out of usage credits"
    ));
    assert!(matches_usage_limit_prefix(
        "You're out of usage credits \u{00b7} resets 4pm"
    ));

    // Plan window with a credits note, org-level text, or wrong case do not match.
    assert!(!is_credits_exhausted_text(
        "You've hit your 5-hour limit \u{00b7} resets 4pm \u{00b7} out of usage credits"
    ));
    assert!(!is_credits_exhausted_text(
        "Your org is out of usage \u{00b7} add funds to continue"
    ));
    assert!(!is_credits_exhausted_text("you're out of usage credits"));
}

#[test]
fn rate_limit_hit_from_blocks_marks_credits_exhausted_without_plan_window() {
    let last = RateLimitInfo {
        rate_limit_type: Some("five_hour".into()),
        resets_at: Some(1_900_000_000.0),
        can_user_purchase_credits: Some(true),
        error_code: Some("rate_limit".into()),
        limit_scope: Some("account".into()),
        ..RateLimitInfo::default()
    };

    let hit = rate_limit_hit_from_blocks(
        &text_blocks("You're out of usage credits \u{00b7} resets 4pm"),
        Some(&last),
        Some("claude-sonnet-5-5"),
        Some("max"),
    );
    assert_eq!(
        hit,
        RateLimitHit {
            credits_exhausted: Some(true),
            can_user_purchase_credits: Some(true),
            subscription_type: Some("max".into()),
            ..RateLimitHit::default()
        }
    );
    assert_eq!(
        serde_json::to_value(&hit).unwrap(),
        json!({
            "creditsExhausted": true,
            "canUserPurchaseCredits": true,
            "subscriptionType": "max",
        })
    );

    // Replay / pagination (no earlier event).
    let replay_hit = rate_limit_hit_from_blocks(
        &text_blocks("You're out of usage credits"),
        None,
        None,
        None,
    );
    assert_eq!(
        serde_json::to_value(&replay_hit).unwrap(),
        json!({ "creditsExhausted": true })
    );

    // Plan window with a credits note keeps its tier and reset.
    let window_hit = rate_limit_hit_from_blocks(
        &text_blocks(
            "You've hit your 5-hour limit \u{00b7} resets 4pm \u{00b7} out of usage credits",
        ),
        Some(&last),
        None,
        Some("max"),
    );
    assert_eq!(window_hit.credits_exhausted, None);
    assert_eq!(window_hit.rate_limit_type.as_deref(), Some("five_hour"));
    assert_eq!(window_hit.resets_at, Some(1_900_000_000.0));
}

#[test]
fn credits_exhausted_live_stream_drops_prior_rate_limit_tier() {
    let mut env = FixedEnv::new(1000.0);
    let mut s = ChatState::new("tab-credits");
    send_event(
        &mut s,
        &mut env,
        json!({ "type": "plan_usage", "subscriptionType": "team" }),
    );
    send_sdk(
        &mut s,
        &mut env,
        json!({
            "type": "rate_limit_event",
            "uuid": "rl-1",
            "rate_limit_info": {
                "status": "allowed_warning",
                "rateLimitType": "five_hour",
                "resetsAt": 1_900_000_000,
                "canUserPurchaseCredits": false,
            }
        }),
    );
    send_sdk(
        &mut s,
        &mut env,
        assistant_record(
            "You're out of usage credits \u{00b7} progress saved",
            "<synthetic>",
            json!({ "error": "rate_limit" }),
        ),
    );
    assert_eq!(
        s.snapshot()["messages"][0]["rateLimitHit"],
        json!({
            "creditsExhausted": true,
            "canUserPurchaseCredits": false,
            "subscriptionType": "team",
        })
    );
}

// ── 3. SDK 0.3.331–0.3.336: STARTUP_FAILURE_REASON_LABELS ────────────────────

#[test]
fn startup_failure_reason_labels_cover_the_full_sdk_catalog() {
    const REASONS: &[&str] = &[
        "org_pin_api_key_conflict",
        "provider_not_allowed",
        "org_verify_failed",
        "org_pin_mismatch",
        "managed_settings_invalid",
        "remote_settings_required_unavailable",
        "gateway_signin_required",
        "gateway_access_denied",
        "proxy_invalid",
        "temp_dir_unusable",
        "cwd_unavailable",
        "shell_tool_missing",
        "session_held_by_background",
        "worktree_resume_refused",
        "worktree_unverified",
        "cli_version_too_old",
        "bypass_root",
        "org_config_required_unavailable",
        "org_config_refused",
        "sandbox_required_unavailable",
        "initialize_not_first",
        "config_file_invalid",
        "managed_settings_not_delivered",
        "initialize_fields_not_delivered",
        "sideload_flags_disabled",
        "consumer_terms_review_in_terminal",
        "consumer_terms_accept_on_web",
        "resume_target_not_found",
        "org_signin_ended",
    ];
    assert_eq!(STARTUP_FAILURE_REASON_LABELS.len(), REASONS.len());
    for reason in REASONS {
        let text = label(STARTUP_FAILURE_REASON_LABELS, reason)
            .unwrap_or_else(|| panic!("missing startup failure label for {reason}"));
        assert!(!text.is_empty(), "empty label for {reason}");
        let first = text.chars().next().unwrap();
        assert_eq!(
            first.to_lowercase().to_string(),
            first.to_string(),
            "label for {reason} must start lowercase: {text:?}"
        );
    }

    assert_eq!(
        label(STARTUP_FAILURE_REASON_LABELS, "sideload_flags_disabled"),
        Some(
            "your organization's managed settings (disableSideloadFlags) don't allow this session \
             to load its own plugins, agents or MCP servers \u{2014} remove them or ask your administrator"
        )
    );
    assert_eq!(
        label(
            STARTUP_FAILURE_REASON_LABELS,
            "consumer_terms_review_in_terminal"
        ),
        Some(
            "the updated Consumer Terms need to be reviewed in a terminal \u{2014} run Claude Code \
             there once to review them, then restart the session"
        )
    );
    assert_eq!(
        label(
            STARTUP_FAILURE_REASON_LABELS,
            "consumer_terms_accept_on_web"
        ),
        Some(
            "the updated Consumer Terms need to be accepted on the web \u{2014} accept them at \
             claude.ai, then restart the session"
        )
    );
    assert_eq!(
        label(STARTUP_FAILURE_REASON_LABELS, "resume_target_not_found"),
        Some(
            "the conversation to resume could not be found \u{2014} it may have been deleted or \
             belong to another project"
        )
    );
    assert_eq!(
        label(STARTUP_FAILURE_REASON_LABELS, "org_signin_ended"),
        Some(
            "your organization sign-in has ended \u{2014} sign in again, then restart the session"
        )
    );
}

#[test]
fn result_startup_failure_reason_uses_the_new_labels() {
    let mut env = FixedEnv::new(1000.0);
    for reason in [
        "sideload_flags_disabled",
        "consumer_terms_review_in_terminal",
        "consumer_terms_accept_on_web",
        "resume_target_not_found",
        "org_signin_ended",
    ] {
        let mut s = ChatState::new("tab-startup");
        send_sdk(
            &mut s,
            &mut env,
            json!({
                "type": "result",
                "subtype": "error_during_execution",
                "uuid": format!("r-{reason}"),
                "startup_failure_reason": reason,
            }),
        );
        let expected = format!(
            "Session failed to start: {}.",
            label(STARTUP_FAILURE_REASON_LABELS, reason).unwrap()
        );
        let errors = s.snapshot()["errors"].as_array().unwrap().clone();
        assert_eq!(errors, vec![json!(expected)]);
    }
}

// ── 4. SDK 0.3.348: api_retry usage_limit ────────────────────────────────────

#[test]
fn api_retry_parses_usage_limit_with_and_without_rate_limit_type() {
    let mut env = FixedEnv::new(1000.0);
    let mut s = ChatState::new("tab-retry");

    // Full usage_limit payload.
    send_sdk(
        &mut s,
        &mut env,
        json!({
            "type": "system",
            "subtype": "api_retry",
            "uuid": "ar-1",
            "attempt": 1,
            "max_retries": 10,
            "retry_delay_ms": 3_600_000,
            "error_status": 429,
            "error": "rate_limit",
            "usage_limit": {
                "rate_limit_type": "five_hour",
                "resets_at": 1_900_000_000,
            }
        }),
    );
    assert_eq!(
        s.api_retry.as_ref().and_then(|r| r.usage_limit.clone()),
        Some(ApiRetryUsageLimit {
            rate_limit_type: Some("five_hour".into()),
            resets_at: 1_900_000_000.0,
        })
    );
    assert_eq!(
        s.snapshot()["apiRetry"]["usageLimit"],
        json!({
            "rateLimitType": "five_hour",
            "resetsAt": 1_900_000_000,
        })
    );

    // `rate_limit_type` omitted: `usageLimit` still present with only `resetsAt`.
    send_sdk(
        &mut s,
        &mut env,
        json!({
            "type": "system",
            "subtype": "api_retry",
            "uuid": "ar-2",
            "attempt": 2,
            "max_retries": 10,
            "retry_delay_ms": 1_800_000,
            "error_status": 429,
            "error": "rate_limit",
            "usage_limit": {
                "resets_at": 1_900_003_600,
            }
        }),
    );
    assert_eq!(
        s.snapshot()["apiRetry"]["usageLimit"],
        json!({ "resetsAt": 1_900_003_600 })
    );

    // Non-number `resets_at` or null `usage_limit` drops `usageLimit`.
    send_sdk(
        &mut s,
        &mut env,
        json!({
            "type": "system",
            "subtype": "api_retry",
            "uuid": "ar-3",
            "attempt": 1,
            "max_retries": 3,
            "retry_delay_ms": 500,
            "error_status": 500,
            "error": "server_error",
            "usage_limit": {
                "rate_limit_type": "five_hour",
                "resets_at": "soon",
            }
        }),
    );
    assert_eq!(s.api_retry.as_ref().unwrap().usage_limit, None);
    assert!(s.snapshot()["apiRetry"].get("usageLimit").is_none());

    // An assistant reply clears `api_retry` (including any `usage_limit`).
    send_sdk(
        &mut s,
        &mut env,
        assistant_record("Back online", "claude-opus-5-5", json!({})),
    );
    assert_eq!(s.api_retry, None);
}
