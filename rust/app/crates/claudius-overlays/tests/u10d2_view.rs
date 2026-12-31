//! Headless GPUI view tests for `CostOverlayView` (`CostOverlay.tsx`, U10d2,
//! macOS / CoreText).

#![cfg(target_os = "macos")]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use claudius_overlays::cost::{
    AccountRef, CostAccount, CostFacts, ExtraUsage, ModelScopedWindow, PlanRateLimits,
    PlanUsageWindow, SessionUsage, SpendLimit, UsagePeriod,
};
use claudius_overlays::data::{OverlayData, OverlayRequest, Reply};
use claudius_overlays::fixture::FixtureOverlayData;
use claudius_overlays::{CostEvent, CostOverlayView};
use gpui::{Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::json;

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

fn init(app: &mut TestAppContext) {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
        claudius_overlays::bind(cx);
    });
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

fn sel(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

fn shown(cx: &mut VisualTestContext, s: &str) -> bool {
    cx.debug_bounds(sel(s)).is_some()
}

fn click(cx: &mut VisualTestContext, s: &str) {
    let b = cx
        .debug_bounds(sel(s))
        .unwrap_or_else(|| panic!("{s} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

fn full_facts() -> CostFacts {
    CostFacts {
        usage: Some(SessionUsage {
            total_cost_usd: 1.425,
            num_turns: 9.0,
            duration_ms: 125_000.0,
            duration_api_ms: 18_400.0,
            input_tokens: 14_200.0,
            output_tokens: 5_100.0,
            cache_read_input_tokens: 120_000.0,
            cache_creation_input_tokens: 8_000.0,
        }),
        model: Some("claude-opus-4-6".into()),
        plan_usage: Some(PlanRateLimits {
            subscription_type: Some("max".into()),
            rate_limits_available: true,
            rate_limits: vec![
                (
                    "fiveHour".into(),
                    PlanUsageWindow {
                        utilization: Some(42.0),
                        utilization_precise: None,
                        resets_at: Some("2026-12-18T18:00:00Z".into()),
                    },
                ),
                (
                    "sevenDay".into(),
                    PlanUsageWindow {
                        utilization: Some(78.0),
                        utilization_precise: None,
                        resets_at: Some("2026-12-24T00:00:00Z".into()),
                    },
                ),
            ],
            model_scoped: vec![ModelScopedWindow {
                display_name: "Fable".into(),
                utilization: Some(95.0),
                utilization_precise: None,
                resets_at: None,
            }],
            spend_limit: Some(SpendLimit {
                limit_usd: Some(250.0),
                used_usd: Some(62.5),
                utilization: Some(25.0),
                currency: Some("USD".into()),
            }),
            extra_usage: Some(ExtraUsage {
                is_enabled: true,
                monthly_limit: Some(5000.0),
                used_credits: Some(1225.0),
                utilization: Some(24.5),
                currency: Some("USD".into()),
            }),
            fetched_at: Some(1_797_604_200_000.0),
            stale: true,
        }),
        account: Some(CostAccount {
            id: "acct_work".into(),
            label: "Work".into(),
            drift_from_active: Some(AccountRef {
                id: "acct_personal".into(),
                label: "Personal".into(),
            }),
        }),
        accounts_configured: 2,
        session_id: Some("sess-1".into()),
    }
}

#[test]
fn cost_overlay_renders_all_sections_toggles_behaviors_navigates_and_closes() {
    let mut app = app();
    init(&mut app);
    let fx = Arc::new(FixtureOverlayData::demo());
    fx.set_usage_behaviors(Ok(Reply::json_ok(&json!({
        "behaviors": {
            "day": {
                "requestCount": 14,
                "sessionCount": 2,
                "behaviors": [
                    { "key": "cache_miss", "pct": 32.0, "count": 4 },
                    { "key": "long_context", "pct": 5.0, "count": 1 }
                ],
                "recommendations": [
                    {
                        "key": "mcp_server",
                        "pct": 18.0,
                        "title": "Trim unused MCP servers",
                        "detail": "linear (12 tools)"
                    }
                ]
            },
            "week": {
                "requestCount": 40,
                "sessionCount": 5,
                "behaviors": [],
                "recommendations": []
            }
        }
    }))));

    let data: Arc<dyn OverlayData> = fx.clone();
    let facts = full_facts();
    let (view, cx) = app.add_window_view(move |window, cx| {
        CostOverlayView::new(facts, Some(data), ThemeName::Dark, window, cx)
    });
    cx.simulate_resize(size(px(1200.), px(1600.)));
    let events = Rc::new(RefCell::new(Vec::<CostEvent>::new()));
    let ev = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, e: &CostEvent, _| {
            ev.borrow_mut().push(e.clone());
        })
        .detach();
    });
    settle(cx);

    assert!(shown(cx, "cost-overlay"));
    assert!(shown(cx, "cost-stat-grid"));
    for i in 0..8 {
        assert!(shown(cx, &format!("cost-stat-{i}")), "stat {i}");
    }
    assert!(shown(cx, "prompt-cache-section"));
    assert!(shown(cx, "prompt-cache-hit-ratio"));
    assert!(shown(cx, "prompt-cache-misses"));

    assert!(shown(cx, "plan-usage-section"));
    assert!(shown(cx, "subscription-type-badge"));
    assert!(shown(cx, "plan-usage-stale-note"));
    assert!(shown(cx, "plan-usage-windows"));
    assert!(shown(cx, "plan-usage-window-fiveHour"));
    assert!(shown(cx, "plan-usage-window-sevenDay"));
    assert!(shown(cx, "model-scoped-window-0"));
    assert!(shown(cx, "spend-limit-bar"));
    assert!(shown(cx, "extra-usage-bar"));

    assert!(shown(cx, "usage-behaviors-section"));
    assert!(shown(cx, "usage-behavior-flag-0"));
    assert!(!shown(cx, "usage-behavior-flag-1"), "5% below threshold");
    assert!(shown(cx, "usage-recommendations"));
    assert!(shown(cx, "usage-recommendation-0"));
    assert!(!shown(cx, "usage-behaviors-empty"));

    // Toggle to Week (which has no flags/recs -> shows empty note).
    click(cx, "usage-behaviors-period-week");
    assert_eq!(cx.read(|cx| view.read(cx).period()), UsagePeriod::Week);
    assert!(shown(cx, "usage-behaviors-empty"));
    assert!(!shown(cx, "usage-behavior-flag-0"));
    assert!(!shown(cx, "usage-recommendations"));

    // Toggle back to Day.
    click(cx, "usage-behaviors-period-day");
    assert_eq!(cx.read(|cx| view.read(cx).period()), UsagePeriod::Day);
    assert!(shown(cx, "usage-behavior-flag-0"));

    assert!(shown(cx, "cost-overlay-account"));
    assert!(shown(cx, "cost-overlay-account-drift"));
    assert!(shown(cx, "cost-overlay-footer"));
    assert!(shown(cx, "cost-overlay-view-all"));

    // Clicking "View all cost →" emits Navigate("/cost").
    click(cx, "cost-overlay-view-all");
    assert_eq!(*events.borrow(), vec![CostEvent::Navigate("/cost".into())]);

    // Escape closes.
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(
        *events.borrow(),
        vec![CostEvent::Navigate("/cost".into()), CostEvent::Close]
    );
}

#[test]
fn empty_and_unavailable_states_hide_optional_sections() {
    let mut app = app();
    init(&mut app);
    let fx = Arc::new(FixtureOverlayData::demo());
    // Server returns 500 -> behaviors stays hidden.
    fx.set_usage_behaviors(Ok(Reply {
        status: 500,
        body: "error".into(),
    }));
    let data: Arc<dyn OverlayData> = fx.clone();
    let facts = CostFacts {
        usage: None,
        model: None,
        plan_usage: Some(PlanRateLimits {
            subscription_type: None,
            rate_limits_available: false,
            ..Default::default()
        }),
        account: Some(CostAccount {
            id: "a1".into(),
            label: "Solo".into(),
            drift_from_active: None,
        }),
        accounts_configured: 1,
        session_id: Some("sess-empty".into()),
    };
    let (_view, cx) = app.add_window_view(move |window, cx| {
        CostOverlayView::new(facts, Some(data), ThemeName::Light, window, cx)
    });
    cx.simulate_resize(size(px(1200.), px(900.)));
    settle(cx);

    assert!(shown(cx, "cost-overlay"));
    assert!(shown(cx, "cost-stat-grid"));
    assert!(!shown(cx, "prompt-cache-section"));
    assert!(shown(cx, "plan-usage-section"));
    assert!(shown(cx, "rate-limits-unavailable"));
    assert!(!shown(cx, "plan-usage-windows"));
    assert!(!shown(cx, "spend-limit-bar"));
    assert!(!shown(cx, "extra-usage-bar"));
    assert!(!shown(cx, "usage-behaviors-section"));
    assert!(!shown(cx, "cost-overlay-account"));
    assert!(shown(cx, "cost-overlay-footer"));
}

#[test]
fn switching_session_resets_period_and_refetches_usage_behaviors() {
    let mut app = app();
    init(&mut app);
    let fx = Arc::new(FixtureOverlayData::demo());
    fx.set_usage_behaviors(Ok(Reply::json_ok(&json!({
        "behaviors": {
            "day": {
                "requestCount": 5,
                "sessionCount": 1,
                "behaviors": [{ "key": "max_effort", "pct": 50.0, "count": 2 }],
                "recommendations": []
            },
            "week": {
                "requestCount": 10,
                "sessionCount": 2,
                "behaviors": [],
                "recommendations": []
            }
        }
    }))));
    let data: Arc<dyn OverlayData> = fx.clone();
    let (view, cx) = app.add_window_view(move |window, cx| {
        CostOverlayView::new(
            CostFacts {
                session_id: Some("s1".into()),
                ..Default::default()
            },
            Some(data),
            ThemeName::Dark,
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1200.), px(900.)));
    settle(cx);

    click(cx, "usage-behaviors-period-week");
    assert_eq!(cx.read(|cx| view.read(cx).period()), UsagePeriod::Week);

    // Switch session -> resets to Day and fetches s2.
    view.update(cx, |v, cx| {
        v.set_facts(
            CostFacts {
                session_id: Some("s2".into()),
                ..Default::default()
            },
            cx,
        );
    });
    settle(cx);
    assert_eq!(cx.read(|cx| view.read(cx).period()), UsagePeriod::Day);
    assert_eq!(
        fx.requests(),
        vec![
            OverlayRequest::UsageBehaviors {
                session_id: "s1".into()
            },
            OverlayRequest::UsageBehaviors {
                session_id: "s2".into()
            },
        ]
    );
}
