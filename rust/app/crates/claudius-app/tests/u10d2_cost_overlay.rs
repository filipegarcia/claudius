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
