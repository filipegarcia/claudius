//! End-to-end headless `Shell` tests for `/cost` (`CostOverlay.tsx`, U10d2):
//! - `/cost` opens `OverlayKind::Cost` with live usage, prompt cache, plan
//!   windows, usage behaviors, and account attribution from `ChatState`
//! - empty / zero-cost session opens cleanly with dashes
//! - `"View all cost →"` closes the overlay and navigates to `WorkspacePage::Cost`
//! - Escape closes the overlay and restores focus to the composer.
//!
//! macOS (CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::overlays::OverlayKind;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_chat::source::TranscriptChange;
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::state::ChatState;
use claudius_composer::fixture::FixtureComposer;
use claudius_composer::{ComposerTarget, SessionCall};
use claudius_git::fixture::FixtureGitData;
use claudius_gpui_theme::ThemeName;
use claudius_overlays::cost::{
    USAGE_FLAG_THRESHOLD_PCT, UsageBehaviorKey, UsagePeriod, compute_prompt_cache_stats,
    filter_usage_flags, fmt_cache_ratio, fmt_spend_pair, fmt_utilization, usage_flag_copy,
};
use claudius_overlays::data::Reply;
use claudius_overlays::{FixtureOverlayData, OverlaySources};
use futures::channel::mpsc::UnboundedReceiver;
use futures::channel::oneshot;
use gpui::{
    Entity, Focusable as _, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..4 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

#[derive(Default)]
struct CostPatch {
    usage: Option<Value>,
    plan_usage: Option<Value>,
    model: Option<Value>,
    account: Option<Value>,
    accounts_configured: Option<f64>,
}

struct TestCostTarget {
    inner: Arc<FixtureComposer>,
    patch: Mutex<CostPatch>,
}

impl TestCostTarget {
    fn new(inner: Arc<FixtureComposer>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            patch: Mutex::new(CostPatch::default()),
        })
    }

    fn set_patch(&self, p: CostPatch) {
        *self.patch.lock().unwrap() = p;
    }
}

impl ComposerTarget for TestCostTarget {
    fn read(&self, id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        let p = self.patch.lock().unwrap();
        let usage = p.usage.clone();
        let plan_usage = p.plan_usage.clone();
        let model = p.model.clone();
        let account = p.account.clone();
        let accounts_configured = p.accounts_configured;
        drop(p);
        self.inner.read(id, &mut |s| {
            let mut patched = s.clone();
            if patched.session_id.is_none() {
                patched.session_id = Some(id.to_owned());
            }
            if let Some(u) = &usage {
                patched.usage = u.clone();
            }
            if let Some(pu) = &plan_usage {
                patched.plan_usage = pu.clone();
            }
            if let Some(m) = &model {
                patched.model = m.clone();
            }
            if let Some(a) = &account {
                patched.account = Some(a.clone());
            }
            if let Some(n) = accounts_configured {
                patched.accounts_configured = n;
            }
            f(&patched);
        })
    }

    fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
        self.inner.subscribe()
    }

    fn call(&self, id: &str, call: SessionCall) -> oneshot::Receiver<Value> {
        self.inner.call(id, call)
    }

    fn fetch(&self, req: FetchRequest) -> oneshot::Receiver<FetchOutcome> {
        self.inner.fetch(req)
    }
}

fn open(
    app: &mut TestAppContext,
) -> (
    Entity<Shell>,
    Arc<TestCostTarget>,
    Arc<FixtureOverlayData>,
    &mut VisualTestContext,
) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let src = FixtureTranscripts::builtin();
    let inner = FixtureComposer::builtin(src.clone(), None);
    let target = TestCostTarget::new(inner);
    let transcripts: Arc<dyn TranscriptSource> = src;
    let overlay_fx = Arc::new(FixtureOverlayData::demo());
    let sources = OverlaySources {
        data: overlay_fx.clone(),
        git: Arc::new(FixtureGitData::demo()),
    };
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_transcripts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1440.), px(960.)));
    shell.update(cx, |s, cx| {
        s.set_composer_target(target.clone(), cx);
        s.set_overlay_data(sources, cx);
    });
    settle(cx);
    (shell, target, overlay_fx, cx)
}

fn send(shell: &Entity<Shell>, cx: &mut VisualTestContext, text: &str) {
    cx.update(|window, cx| {
        let c = shell.read(cx).composer().expect("the composer");
        let f = c.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    settle(cx);
    cx.simulate_input(text);
    settle(cx);
    let c = cx.read(|cx| shell.read(cx).composer().expect("the composer"));
    c.update_in(cx, |v, window, cx| v.submit(window, cx));
    settle(cx);
}

#[test]
fn slash_cost_opens_overlay_with_live_data_and_escape_restores_composer_focus() {
    let mut app = app();
    let (shell, target, overlay_fx, cx) = open(&mut app);
    target.set_patch(CostPatch {
        usage: Some(json!({
            "totalCostUsd": 0.425,
            "numTurns": 6,
            "durationMs": 72000,
            "durationApiMs": 12400,
            "inputTokens": 12000,
            "outputTokens": 4500,
            "cacheReadInputTokens": 84000,
            "cacheCreationInputTokens": 4000
        })),
        plan_usage: Some(json!({
            "subscriptionType": "max",
            "rateLimitsAvailable": true,
            "rateLimits": {
                "fiveHour": { "utilization": 38.0, "resetsAt": "2026-12-18T18:00:00Z" }
            },
            "fetchedAt": 1797604200000.0,
            "stale": false
        })),
        model: Some(json!("claude-opus-4-6")),
        account: Some(json!({
            "id": "acct_1",
            "label": "Work",
            "driftFromActive": { "id": "acct_2", "label": "Personal" }
        })),
        accounts_configured: Some(2.0),
    });
    overlay_fx.set_usage_behaviors(Ok(Reply::json_ok(&json!({
        "behaviors": {
            "day": {
                "requestCount": 8,
                "sessionCount": 1,
                "behaviors": [{ "key": "cache_miss", "pct": 22.0, "count": 2 }],
                "recommendations": []
            },
            "week": {
                "requestCount": 20,
                "sessionCount": 3,
                "behaviors": [],
                "recommendations": []
            }
        }
    }))));

    send(&shell, cx, "/cost");
    assert_eq!(
        cx.read(|cx| shell.read(cx).overlay_kind()),
        Some(OverlayKind::Cost)
    );
    assert!(cx.debug_bounds("cost-overlay").is_some());
    assert!(cx.debug_bounds("prompt-cache-section").is_some());
    assert!(cx.debug_bounds("plan-usage-section").is_some());
    assert!(cx.debug_bounds("plan-usage-window-fiveHour").is_some());
    assert!(cx.debug_bounds("usage-behaviors-section").is_some());
    assert!(cx.debug_bounds("cost-overlay-account").is_some());
    assert!(cx.debug_bounds("cost-overlay-account-drift").is_some());

    // Escape closes and restores focus to the composer.
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(cx.read(|cx| shell.read(cx).overlay_kind()), None);
    let composer_focused = cx.update(|window, cx| {
        let c = shell.read(cx).composer().expect("composer");
        c.read(cx).focus_handle(cx).is_focused(window)
    });
    assert!(composer_focused, "focus restored to composer after Escape");
}

#[test]
fn slash_cost_view_all_link_closes_overlay_and_navigates_to_cost_page() {
    let mut app = app();
    let (shell, _target, _overlay_fx, cx) = open(&mut app);

    send(&shell, cx, "/cost");
    assert_eq!(
        cx.read(|cx| shell.read(cx).overlay_kind()),
        Some(OverlayKind::Cost)
    );
    let bounds = cx
        .debug_bounds("cost-overlay-view-all")
        .expect("View all cost link");
    cx.simulate_click(bounds.center(), Modifiers::none());
    settle(cx);

    assert_eq!(cx.read(|cx| shell.read(cx).overlay_kind()), None);
    let route = cx.read(|cx| shell.read(cx).state().route().clone());
    assert!(
        matches!(
            route,
            Route::Workspace {
                page: WorkspacePage::Cost,
                ..
            }
        ),
        "expected Cost page, got {route:?}"
    );
}

#[test]
fn slash_cost_empty_zero_state_opens_cleanly() {
    let mut app = app();
    let (shell, target, _overlay_fx, cx) = open(&mut app);
    target.set_patch(CostPatch {
        usage: Some(Value::Null),
        plan_usage: Some(Value::Null),
        model: Some(Value::Null),
        account: None,
        accounts_configured: Some(0.0),
    });

    send(&shell, cx, "/cost");
    assert_eq!(
        cx.read(|cx| shell.read(cx).overlay_kind()),
        Some(OverlayKind::Cost)
    );
    assert!(cx.debug_bounds("cost-overlay").is_some());
    assert!(cx.debug_bounds("cost-stat-grid").is_some());
    assert!(cx.debug_bounds("prompt-cache-section").is_none());
    assert!(cx.debug_bounds("plan-usage-section").is_none());
    assert!(cx.debug_bounds("cost-overlay-account").is_none());
    assert!(cx.read(|cx| shell.read(cx).slash_seams().is_empty()));
}

#[test]
fn status_line_cost_chip_opens_cost_overlay() {
    let mut app = app();
    let (shell, target, _overlay_fx, cx) = open(&mut app);
    let status = claudius_status::FixtureStatus::new("s1");
    status.update(|s| {
        s.usage = json!({ "totalCostUsd": 0.425, "outputTokens": 4500 });
    });
    target.set_patch(CostPatch {
        usage: Some(json!({
            "totalCostUsd": 0.425,
            "numTurns": 3,
            "durationMs": 12000,
            "inputTokens": 4000,
            "outputTokens": 4500
        })),
        ..CostPatch::default()
    });
    shell.update(cx, |s, cx| s.set_status_target(status, cx));
    settle(cx);

    assert_eq!(cx.read(|cx| shell.read(cx).overlay_kind()), None);
    let bounds = cx
        .debug_bounds("status-line-cost")
        .expect("status-line-cost chip drawn");
    cx.simulate_click(bounds.center(), Modifiers::none());
    settle(cx);

    assert_eq!(
        cx.read(|cx| shell.read(cx).overlay_kind()),
        Some(OverlayKind::Cost)
    );
    assert!(cx.read(|cx| shell.read(cx).cost_overlay().is_some()));
    assert!(cx.debug_bounds("cost-overlay").is_some());

    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(cx.read(|cx| shell.read(cx).overlay_kind()), None);
}

/// `cc-parity-2.1.208-usage-staleness`: fresh `plan_usage` shows no staleness
/// note; stale `plan_usage` (`plan_usage_unavailable` after `plan_usage`) shows
/// `plan-usage-stale-note` while keeping the last-known utilization bars (62%, 88%).
#[test]
fn cc_parity_2_1_208_usage_staleness_fresh_vs_stale() {
    let mut app = app();
    let (shell, target, _overlay_fx, cx) = open(&mut app);

    // 1. Fresh plan_usage: no staleness note.
    target.set_patch(CostPatch {
        usage: Some(
            json!({ "totalCostUsd": 0.42, "numTurns": 1, "inputTokens": 100, "outputTokens": 20 }),
        ),
        plan_usage: Some(json!({
            "subscriptionType": "max",
            "rateLimitsAvailable": true,
            "rateLimits": {
                "fiveHour": { "utilization": 20.0, "resetsAt": "2026-07-14T20:00:00Z" }
            },
            "fetchedAt": 1784049600000.0,
            "stale": false
        })),
        ..CostPatch::default()
    });
    send(&shell, cx, "/cost");
    assert!(cx.debug_bounds("plan-usage-section").is_some());
    assert!(cx.debug_bounds("plan-usage-stale-note").is_none());
    cx.simulate_keystrokes("escape");
    settle(cx);

    // 2. Stale plan_usage (after plan_usage_unavailable): stale note shown over
    // last-known 62% and 88% bars.
    target.set_patch(CostPatch {
        usage: Some(
            json!({ "totalCostUsd": 0.42, "numTurns": 1, "inputTokens": 100, "outputTokens": 20 }),
        ),
        plan_usage: Some(json!({
            "subscriptionType": "max",
            "rateLimitsAvailable": true,
            "rateLimits": {
                "fiveHour": { "utilization": 62.0, "resetsAt": "2026-07-14T20:00:00Z" },
                "sevenDay": { "utilization": 88.0, "resetsAt": "2026-07-18T00:00:00Z" }
            },
            "fetchedAt": 1784049600000.0,
            "stale": true
        })),
        ..CostPatch::default()
    });
    send(&shell, cx, "/cost");
    assert!(cx.debug_bounds("plan-usage-section").is_some());
    assert!(cx.debug_bounds("plan-usage-stale-note").is_some());
    assert!(cx.debug_bounds("plan-usage-window-fiveHour").is_some());
    assert!(cx.debug_bounds("plan-usage-window-sevenDay").is_some());
    let pu = cx.read(|cx| {
        shell
            .read(cx)
            .cost_overlay()
            .unwrap()
            .read(cx)
            .facts()
            .plan_usage
            .clone()
            .unwrap()
    });
    assert!(pu.stale);
    assert!(pu.fetched_at.is_some());
    let five = pu
        .rate_limits
        .iter()
        .find(|(k, _)| k == "fiveHour")
        .unwrap();
    let seven = pu
        .rate_limits
        .iter()
        .find(|(k, _)| k == "sevenDay")
        .unwrap();
    assert_eq!(fmt_utilization(five.1.utilization), "62%");
    assert_eq!(fmt_utilization(seven.1.utilization), "88%");
}

/// `cc-parity-2.1.251-cost-overlay-cache-spend`: prompt-cache hit/miss ratio
/// (90% / 10%) and gateway spend limit bar ($42.500 / $100.000), and both
/// hidden when no usage/gateway data exists.
#[test]
fn cc_parity_2_1_251_prompt_cache_and_gateway_spend_limit() {
    let mut app = app();
    let (shell, target, _overlay_fx, cx) = open(&mut app);
    target.set_patch(CostPatch {
        usage: Some(json!({
            "totalCostUsd": 0.42,
            "numTurns": 1,
            "durationMs": 1234,
            "durationApiMs": 900,
            "inputTokens": 50,
            "outputTokens": 20,
            "cacheReadInputTokens": 900,
            "cacheCreationInputTokens": 50
        })),
        plan_usage: Some(json!({
            "subscriptionType": "enterprise",
            "rateLimitsAvailable": true,
            "rateLimits": {
                "fiveHour": { "utilization": 30.0, "resetsAt": "2026-08-28T20:00:00Z" }
            },
            "spendLimit": {
                "limitUsd": 100.0,
                "usedUsd": 42.5,
                "utilization": 42.5,
                "currency": "USD"
            }
        })),
        ..CostPatch::default()
    });

    send(&shell, cx, "/cost");
    assert!(cx.debug_bounds("prompt-cache-section").is_some());
    assert!(cx.debug_bounds("prompt-cache-hit-ratio").is_some());
    assert!(cx.debug_bounds("prompt-cache-misses").is_some());
    assert!(cx.debug_bounds("spend-limit-bar").is_some());

    let facts = cx.read(|cx| {
        shell
            .read(cx)
            .cost_overlay()
            .unwrap()
            .read(cx)
            .facts()
            .clone()
    });
    let cache = compute_prompt_cache_stats(facts.usage.as_ref().unwrap());
    assert_eq!(fmt_cache_ratio(cache.hit_ratio_pct), "90%");
    assert_eq!(fmt_cache_ratio(cache.miss_ratio_pct), "10%");
    let spend = facts
        .plan_usage
        .as_ref()
        .unwrap()
        .spend_limit
        .as_ref()
        .unwrap();
    assert_eq!(
        fmt_spend_pair(spend.used_usd, spend.limit_usd, spend.currency.as_deref()),
        "$42.500 / $100.000"
    );

    // Empty session hides both sections.
    cx.simulate_keystrokes("escape");
    settle(cx);
    target.set_patch(CostPatch {
        usage: Some(Value::Null),
        plan_usage: Some(Value::Null),
        ..CostPatch::default()
    });
    send(&shell, cx, "/cost");
    assert!(cx.debug_bounds("cost-overlay").is_some());
    assert!(cx.debug_bounds("prompt-cache-section").is_none());
    assert!(cx.debug_bounds("spend-limit-bar").is_none());
}

/// `cc-parity-2.1.299-usage-behaviors`: 112% clamps to 100%, Day shows
/// `max_effort` (41%) and `workflow` (22%) filtering out 7% and unrounded 9.6%,
/// Week swaps to `always_on_context` (18%) and `large_tool_results` (12%), and
/// `{ behaviors: null }` hides the section.
#[test]
fn cc_parity_2_1_299_usage_behaviors_clamp_toggle_and_null_hides() {
    let mut app = app();
    let (shell, target, overlay_fx, cx) = open(&mut app);
    target.set_patch(CostPatch {
        usage: Some(json!({ "totalCostUsd": 1.87, "numTurns": 1, "inputTokens": 1200, "outputTokens": 340 })),
        plan_usage: Some(json!({
            "subscriptionType": "max",
            "rateLimitsAvailable": true,
            "rateLimits": {
                "fiveHour": { "utilization": 112.0, "resetsAt": "2026-10-14T20:00:00Z" },
                "sevenDay": { "utilization": 64.0, "resetsAt": "2026-10-18T00:00:00Z" }
            }
        })),
        ..CostPatch::default()
    });
    overlay_fx.set_usage_behaviors(Ok(Reply::json_ok(&json!({
        "behaviors": {
            "day": {
                "requestCount": 412,
                "sessionCount": 6,
                "behaviors": [
                    { "key": "workflow", "pct": 22.0, "count": 90 },
                    { "key": "max_effort", "pct": 41.2, "count": 170 },
                    { "key": "cache_miss", "pct": 7.0, "count": 12 },
                    { "key": "long_context", "pct": 9.6, "count": 30 }
                ]
            },
            "week": {
                "requestCount": 2310,
                "sessionCount": 31,
                "behaviors": [
                    { "key": "always_on_context", "pct": 18.0, "count": 410 },
                    { "key": "large_tool_results", "pct": 12.4, "count": 280 },
                    { "key": "max_effort", "pct": 4.0, "count": 60 }
                ]
            }
        }
    }))));

    send(&shell, cx, "/cost");
    assert!(cx.debug_bounds("plan-usage-section").is_some());
    let (pu, behaviors) = cx.read(|cx| {
        let v = shell.read(cx).cost_overlay().unwrap().read(cx);
        (
            v.facts().plan_usage.clone().unwrap(),
            v.behaviors().cloned().unwrap(),
        )
    });
    let five = pu
        .rate_limits
        .iter()
        .find(|(k, _)| k == "fiveHour")
        .unwrap();
    let seven = pu
        .rate_limits
        .iter()
        .find(|(k, _)| k == "sevenDay")
        .unwrap();
    assert_eq!(fmt_utilization(five.1.utilization), "100%");
    assert_eq!(fmt_utilization(seven.1.utilization), "64%");

    // Day flags: 2 over threshold, descending (max_effort, workflow).
    assert!(cx.debug_bounds("usage-behaviors-section").is_some());
    assert!(cx.debug_bounds("usage-behavior-flag-0").is_some());
    assert!(cx.debug_bounds("usage-behavior-flag-1").is_some());
    assert!(cx.debug_bounds("usage-behavior-flag-2").is_none());
    let day_flags = filter_usage_flags(&behaviors.day.behaviors, USAGE_FLAG_THRESHOLD_PCT);
    assert_eq!(day_flags.len(), 2);
    assert_eq!(day_flags[0].key, UsageBehaviorKey::MaxEffort);
    assert_eq!(
        usage_flag_copy(&day_flags[0]).headline,
        "41% of your usage was at max effort"
    );
    assert_eq!(day_flags[1].key, UsageBehaviorKey::Workflow);
    assert_eq!(
        usage_flag_copy(&day_flags[1]).headline,
        "22% of your usage came from workflows"
    );

    // Toggle to Week: always_on_context (18%) and large_tool_results (12%).
    let week_btn = cx
        .debug_bounds("usage-behaviors-period-week")
        .expect("week toggle");
    cx.simulate_click(week_btn.center(), Modifiers::none());
    settle(cx);
    assert_eq!(
        cx.read(|cx| shell.read(cx).cost_overlay().unwrap().read(cx).period()),
        UsagePeriod::Week
    );
    assert!(cx.debug_bounds("usage-behavior-flag-0").is_some());
    assert!(cx.debug_bounds("usage-behavior-flag-1").is_some());
    assert!(cx.debug_bounds("usage-behavior-flag-2").is_none());
    let week_flags = filter_usage_flags(&behaviors.week.behaviors, USAGE_FLAG_THRESHOLD_PCT);
    assert_eq!(week_flags.len(), 2);
    assert_eq!(
        usage_flag_copy(&week_flags[0]).headline,
        "18% of your usage went to always-on context over 40k tokens"
    );
    assert_eq!(
        usage_flag_copy(&week_flags[1]).headline,
        "12% of your usage went to tool results over 10k tokens"
    );

    // Non-subscriber (`behaviors: null`) hides the section.
    cx.simulate_keystrokes("escape");
    settle(cx);
    overlay_fx.set_usage_behaviors(Ok(Reply::json_ok(&json!({ "behaviors": null }))));
    send(&shell, cx, "/cost");
    assert!(cx.debug_bounds("plan-usage-section").is_some());
    assert!(cx.debug_bounds("usage-behaviors-section").is_none());
}

/// `cc-parity-2.1.323-usage-hours-wording`: `cron` flag reads
/// `"27% of your usage came from sessions with requests in 8 or more separate hours"`
/// (never `"active for 8+ hours"`), followed by `subagent_heavy` at 14%.
#[test]
fn cc_parity_2_1_323_usage_hours_wording_cron_and_subagent() {
    let mut app = app();
    let (shell, target, overlay_fx, cx) = open(&mut app);
    target.set_patch(CostPatch {
        usage: Some(json!({ "totalCostUsd": 1.87, "numTurns": 1 })),
        ..CostPatch::default()
    });
    overlay_fx.set_usage_behaviors(Ok(Reply::json_ok(&json!({
        "behaviors": {
            "day": {
                "requestCount": 412,
                "sessionCount": 6,
                "behaviors": [
                    { "key": "cron", "pct": 27.0, "count": 110 },
                    { "key": "subagent_heavy", "pct": 14.0, "count": 58 }
                ]
            },
            "week": { "requestCount": 0, "sessionCount": 0, "behaviors": [] }
        }
    }))));

    send(&shell, cx, "/cost");
    assert!(cx.debug_bounds("usage-behaviors-section").is_some());
    assert!(cx.debug_bounds("usage-behavior-flag-0").is_some());
    assert!(cx.debug_bounds("usage-behavior-flag-1").is_some());

    let behaviors = cx.read(|cx| {
        shell
            .read(cx)
            .cost_overlay()
            .unwrap()
            .read(cx)
            .behaviors()
            .cloned()
            .unwrap()
    });
    let flags = filter_usage_flags(&behaviors.day.behaviors, USAGE_FLAG_THRESHOLD_PCT);
    assert_eq!(flags.len(), 2);
    assert_eq!(flags[0].key, UsageBehaviorKey::Cron);
    let cron_copy = usage_flag_copy(&flags[0]);
    assert_eq!(
        cron_copy.headline,
        "27% of your usage came from sessions with requests in 8 or more separate hours"
    );
    assert!(!cron_copy.headline.contains("active for 8+ hours"));
    assert_eq!(
        usage_flag_copy(&flags[1]).headline,
        "14% of your usage came from subagent-heavy sessions"
    );
}

/// `sdk-update-0.3.169-plan-usage`: API-key sessions show `"API key"` badge and
/// `rate-limits-unavailable`; Pro subscribers show `"pro"` badge and utilization
/// bars (`fiveHour`, `sevenDay`, `sevenDayOpus`) without the unavailable message.
#[test]
fn sdk_update_0_3_169_plan_usage_api_key_and_pro_subscriber() {
    let mut app = app();
    let (shell, target, _overlay_fx, cx) = open(&mut app);

    // 1. API-key session.
    target.set_patch(CostPatch {
        usage: Some(json!({ "totalCostUsd": 0.42, "numTurns": 1 })),
        plan_usage: Some(json!({
            "subscriptionType": null,
            "rateLimitsAvailable": false,
            "rateLimits": null
        })),
        ..CostPatch::default()
    });
    send(&shell, cx, "/cost");
    assert!(cx.debug_bounds("plan-usage-section").is_some());
    assert!(cx.debug_bounds("subscription-type-badge").is_some());
    assert!(cx.debug_bounds("rate-limits-unavailable").is_some());
    assert!(cx.debug_bounds("plan-usage-windows").is_none());
    cx.simulate_keystrokes("escape");
    settle(cx);

    // 2. Pro subscriber.
    target.set_patch(CostPatch {
        usage: Some(json!({ "totalCostUsd": 0.42, "numTurns": 1 })),
        plan_usage: Some(json!({
            "subscriptionType": "pro",
            "rateLimitsAvailable": true,
            "rateLimits": {
                "fiveHour": { "utilization": 45.0, "resetsAt": "2026-06-09T16:00:00Z" },
                "sevenDay": { "utilization": 78.0, "resetsAt": "2026-06-13T00:00:00Z" },
                "sevenDayOpus": { "utilization": 12.0, "resetsAt": "2026-06-13T00:00:00Z" }
            }
        })),
        ..CostPatch::default()
    });
    send(&shell, cx, "/cost");
    assert!(cx.debug_bounds("plan-usage-section").is_some());
    assert!(cx.debug_bounds("subscription-type-badge").is_some());
    assert!(cx.debug_bounds("rate-limits-unavailable").is_none());
    assert!(cx.debug_bounds("plan-usage-window-fiveHour").is_some());
    assert!(cx.debug_bounds("plan-usage-window-sevenDay").is_some());
    assert!(cx.debug_bounds("plan-usage-window-sevenDayOpus").is_some());
    let pu = cx.read(|cx| {
        shell
            .read(cx)
            .cost_overlay()
            .unwrap()
            .read(cx)
            .facts()
            .plan_usage
            .clone()
            .unwrap()
    });
    assert_eq!(pu.subscription_type.as_deref(), Some("pro"));
}

/// `sdk-update-0.3.190`: `modelScoped` entries render alongside named windows
/// in `CostOverlay` (e.g. `"7-day (Fable)"` at 55% next to `sevenDay` at 30%).
#[test]
fn sdk_update_0_3_190_model_scoped_windows_in_cost_overlay() {
    let mut app = app();
    let (shell, target, _overlay_fx, cx) = open(&mut app);
    target.set_patch(CostPatch {
        usage: Some(json!({ "totalCostUsd": 0.42, "numTurns": 1 })),
        plan_usage: Some(json!({
            "subscriptionType": "max",
            "rateLimitsAvailable": true,
            "rateLimits": {
                "sevenDay": { "utilization": 30.0, "resetsAt": "2026-07-01T00:00:00Z" }
            },
            "modelScoped": [
                {
                    "displayName": "Fable",
                    "utilization": 55.0,
                    "resetsAt": "2026-07-01T00:00:00Z"
                }
            ]
        })),
        ..CostPatch::default()
    });

    send(&shell, cx, "/cost");
    assert!(cx.debug_bounds("plan-usage-section").is_some());
    assert!(cx.debug_bounds("plan-usage-window-sevenDay").is_some());
    assert!(cx.debug_bounds("model-scoped-window-0").is_some());
    let pu = cx.read(|cx| {
        shell
            .read(cx)
            .cost_overlay()
            .unwrap()
            .read(cx)
            .facts()
            .plan_usage
            .clone()
            .unwrap()
    });
    assert_eq!(pu.model_scoped.len(), 1);
    assert_eq!(pu.model_scoped[0].display_name, "Fable");
    assert_eq!(fmt_utilization(pu.model_scoped[0].utilization), "55%");
}

/// `sdk-update-0.3.305-usage-recommendations`: lists recommended changes per
/// window following Day/Week toggle, and still renders the section when a
/// window has recommendations but zero flags over the 10% threshold.
#[test]
fn sdk_update_0_3_305_usage_recommendations_and_recs_only_window() {
    let mut app = app();
    let (shell, target, overlay_fx, cx) = open(&mut app);
    target.set_patch(CostPatch {
        usage: Some(json!({ "totalCostUsd": 1.87, "numTurns": 1 })),
        ..CostPatch::default()
    });
    overlay_fx.set_usage_behaviors(Ok(Reply::json_ok(&json!({
        "behaviors": {
            "day": {
                "requestCount": 412,
                "sessionCount": 6,
                "behaviors": [{ "key": "max_effort", "pct": 41.2, "count": 170 }],
                "recommendations": [
                    { "key": "max_effort", "pct": 41.2, "title": "Use a lower effort level for everyday work", "detail": "/effort high" },
                    { "key": "mcp_server", "pct": 12.4, "title": "Disable the linear MCP server", "detail": "unused in 9 of 10 sessions" }
                ]
            },
            "week": {
                "requestCount": 2310,
                "sessionCount": 31,
                "behaviors": [{ "key": "always_on_context", "pct": 18.0, "count": 410 }],
                "recommendations": [
                    { "key": "skill", "pct": 15.0, "title": "Trim the dataviz skill description" }
                ]
            }
        }
    }))));

    send(&shell, cx, "/cost");
    assert!(cx.debug_bounds("usage-behaviors-section").is_some());
    assert!(cx.debug_bounds("usage-recommendations").is_some());
    assert!(cx.debug_bounds("usage-recommendation-0").is_some());
    assert!(cx.debug_bounds("usage-recommendation-1").is_some());

    // Toggle to Week: 1 recommendation.
    let week_btn = cx
        .debug_bounds("usage-behaviors-period-week")
        .expect("week toggle");
    cx.simulate_click(week_btn.center(), Modifiers::none());
    settle(cx);
    assert!(cx.debug_bounds("usage-recommendation-0").is_some());
    assert!(cx.debug_bounds("usage-recommendation-1").is_none());

    // Recs-only window (no behavior flags over threshold): section still renders
    // with 0 flags, 1 recommendation, and no empty-state note.
    cx.simulate_keystrokes("escape");
    settle(cx);
    overlay_fx.set_usage_behaviors(Ok(Reply::json_ok(&json!({
        "behaviors": {
            "day": {
                "requestCount": 10,
                "sessionCount": 1,
                "behaviors": [],
                "recommendations": [
                    { "key": "cron", "pct": 6.0, "title": "Review the long-running loop" }
                ]
            },
            "week": { "requestCount": 10, "sessionCount": 1, "behaviors": [], "recommendations": [] }
        }
    }))));
    send(&shell, cx, "/cost");
    assert!(cx.debug_bounds("usage-behaviors-section").is_some());
    assert!(cx.debug_bounds("usage-behavior-flag-0").is_none());
    assert!(cx.debug_bounds("usage-recommendation-0").is_some());
    assert!(cx.debug_bounds("usage-behaviors-empty").is_none());
}
