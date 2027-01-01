//! U05f: `TranscriptView`'s host seams wired into `claudius-app`:
//! - `set_show_timestamps` from user-scope `showMessageTimestamps` (default on)
//!   and live updates when the Settings page saves it.
//! - `set_levers` from the active session's model, effort, and
//!   `planUsage.subscriptionType` (empty while resting).
//! - `set_auto_continue` from user-scope `autoContinueAtUsageLimit`.
//! - `set_on_pill_action`:
//!   - `OpenUrl` → `link_target::open` (`cx.open_url`)
//!   - `CostSettings` → `/{ws}/cost`
//!   - `Threshold` → `/settings#rate-limit-warning` (`Route::Settings`)
//!   - `SwitchToSonnet` → `set_model(Some("sonnet"))` (inert while resting)
//!   - `StepEffortDown` → `set_effort("medium")` (inert while resting)
//!   - `CancelAutoContinue` → `PUT /api/settings/full` patch clearing
//!     `autoContinueAtUsageLimit` (notice stays until remount).
//!   - `EditAndRetry` → the refused prompt into the chat's composer as a
//!     recalled prompt: no menu over it, Enter sends it as written (U21p1,
//!     cc-parity-2.1.300-recall-no-picker :187-217).
//!
//! macOS (the CoreText text system) for headless GPUI tests.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use claudius_app::pill_host::{
    AUTO_CONTINUE_KEY, EFFORT_STEP_DOWN, SHOW_TIMESTAMPS_KEY, SONNET_TARGET, cost_settings_href,
    levers_from_state, show_timestamps_of,
};
use claudius_chat::rate_limit::Levers;
use claudius_client::state::ChatState;
use serde_json::json;

#[test]
fn show_timestamps_of_defaults_on_and_handles_null() {
    assert_eq!(show_timestamps_of(&json!({})), Some(true));
    assert_eq!(
        show_timestamps_of(&json!({ SHOW_TIMESTAMPS_KEY: true })),
        Some(true)
    );
    assert_eq!(
        show_timestamps_of(&json!({ SHOW_TIMESTAMPS_KEY: false })),
        Some(false)
    );
    assert_eq!(
        show_timestamps_of(&json!({ SHOW_TIMESTAMPS_KEY: "false" })),
        Some(true),
        "strict !== false"
    );
    assert_eq!(show_timestamps_of(&json!(null)), None);
}

#[test]
fn levers_from_state_extracts_model_effort_and_subscription_type() {
    let mut state = ChatState::new("tab-1");
    assert_eq!(
        levers_from_state(&state),
        Levers {
            model: None,
            effort: Some("auto".into()),
            subscription_type: None,
        }
    );

    state.model = json!("claude-opus-4-6");
    state.effort = json!("high");
    state.plan_usage = json!({ "subscriptionType": "pro" });
    assert_eq!(
        levers_from_state(&state),
        Levers {
            model: Some("claude-opus-4-6".into()),
            effort: Some("high".into()),
            subscription_type: Some("pro".into()),
        }
    );

    // Empty strings normalize to None.
    state.model = json!("");
    state.effort = json!("");
    state.plan_usage = json!({ "subscriptionType": "" });
    assert_eq!(levers_from_state(&state), Levers::default());
}

#[test]
fn cost_settings_href_scopes_to_workspace_or_falls_back() {
    assert_eq!(
        cost_settings_href(Some("wks_3f2a9c81d0e4")),
        "/wks_3f2a9c81d0e4/cost"
    );
    assert_eq!(cost_settings_href(None), "/cost");
}

#[cfg(target_os = "macos")]
mod gpui_tests {
    use super::*;

    use claudius_app::data::ShellData;
    use claudius_app::fixture::FixtureShellData;
    use claudius_app::route::{Route, WorkspacePage};
    use claudius_app::shell::{Appearance, Shell};
    use claudius_app::store::LocalStore;
    use claudius_chat::TranscriptSource;
    use claudius_chat::fixture::{DEMO_START_MS, EventLine, FixtureTranscripts, ids};
    use claudius_chat::rate_limit::{PURCHASE_CREDITS_URL, UPGRADE_PLAN_URL};
    use claudius_chat::script::{self, Script};
    use claudius_client::ClientEnv;
    use claudius_client::effect::{FetchOutcome, FetchRequest};
    use claudius_composer::SessionCall;
    use claudius_composer::fixture::FixtureComposer;
    use claudius_gpui_theme::ThemeName;
    use claudius_settings::fixture::FixtureSettingsData;
    use claudius_settings::{Scope, SettingsData};
    use claudius_status::target::closed;
    use claudius_status::{Act, StatusTarget};
    use futures::channel::oneshot;
    use futures::stream::BoxStream;
    use gpui::{
        Entity, Focusable as _, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px,
        size,
    };
    use gpui_apple::AppleTextSystem;
    use serde_json::Value;

    /// The demo session's workspace (`fixtures/shell.json`).
    const WS: &str = "wks_3f2a9c81d0e4";

    struct NoopEnv;
    impl ClientEnv for NoopEnv {
        fn now_ms(&mut self) -> f64 {
            DEMO_START_MS
        }
        fn random_uuid(&mut self) -> String {
            "00000000-0000-0000-0000-000000000001".into()
        }
    }

    /// A `StatusTarget` over an in-memory `ChatState` that can toggle
    /// `resting` to mirror `LiveStatus` while a tab rests.
    struct TestStatusTarget {
        state: Mutex<ChatState>,
        resting: AtomicBool,
        settings_response: Mutex<Option<String>>,
        notify: Mutex<Option<futures::channel::mpsc::UnboundedSender<()>>>,
    }

    impl TestStatusTarget {
        fn new(model: Option<&str>, effort: Option<&str>, subscription_type: Option<&str>) -> Self {
            let mut state = ChatState::new("tab-1");
            state.session_id = Some(ids::DEMO.into());
            state.ready = true;
            if let Some(m) = model {
                state.model = json!(m);
            }
            if let Some(e) = effort {
                state.effort = json!(e);
            }
            if let Some(sub) = subscription_type {
                state.plan_usage = json!({ "subscriptionType": sub });
            }
            Self {
                state: Mutex::new(state),
                resting: AtomicBool::new(false),
                settings_response: Mutex::new(None),
                notify: Mutex::new(None),
            }
        }

        fn with_settings(self, cwd: &str, body: Value) -> Self {
            self.set_settings(cwd, body);
            self
        }

        fn set_settings(&self, cwd: &str, body: Value) {
            self.state.lock().unwrap().cwd = json!(cwd);
            *self.settings_response.lock().unwrap() = Some(body.to_string());
            if let Some(tx) = self.notify.lock().unwrap().as_ref() {
                let _ = tx.unbounded_send(());
            }
        }

        fn set_resting(&self, resting: bool) {
            self.resting.store(resting, Ordering::SeqCst);
        }

        fn model(&self) -> Option<String> {
            self.state.lock().unwrap().model.as_str().map(str::to_owned)
        }

        fn effort(&self) -> Option<String> {
            self.state
                .lock()
                .unwrap()
                .effort
                .as_str()
                .map(str::to_owned)
        }
    }

    impl StatusTarget for TestStatusTarget {
        fn read(&self, f: &mut dyn FnMut(&ChatState)) -> bool {
            if self.resting.load(Ordering::SeqCst) {
                return false;
            }
            f(&self.state.lock().unwrap());
            true
        }

        fn act(&self, f: Act) {
            if self.resting.load(Ordering::SeqCst) {
                return;
            }
            let mut state = self.state.lock().unwrap();
            let mut env = NoopEnv;
            let _ = f(&mut state, &mut env);
        }

        fn changes(&self) -> BoxStream<'static, ()> {
            let (tx, rx) = futures::channel::mpsc::unbounded();
            *self.notify.lock().unwrap() = Some(tx);
            Box::pin(rx)
        }

        fn fetch(&self, req: FetchRequest) -> oneshot::Receiver<FetchOutcome> {
            if req.url.starts_with("/api/settings")
                && let Some(body) = self.settings_response.lock().unwrap().clone()
            {
                let (tx, rx) = oneshot::channel();
                let _ = tx.send(FetchOutcome::Response { status: 200, body });
                return rx;
            }
            closed()
        }
    }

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

    fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
        cx.debug_bounds(selector).is_some()
    }

    fn click(cx: &mut VisualTestContext, selector: &'static str) {
        let b = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"));
        cx.simulate_click(b.center(), Modifiers::default());
        settle(cx);
    }

    fn future_reset_sec() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 7_200
    }

    fn user_settings(user: Value) -> Arc<FixtureSettingsData> {
        Arc::new(FixtureSettingsData::new(HashMap::from([
            (Scope::User, user),
            (Scope::Project, json!({})),
            (Scope::Local, json!({})),
        ])))
    }

    fn open<'a>(
        app: &'a mut TestAppContext,
        lines: &[EventLine],
        status: Option<Arc<dyn StatusTarget>>,
    ) -> (Entity<Shell>, &'a mut VisualTestContext) {
        app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
        let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
        let src = FixtureTranscripts::new();
        src.insert(ids::DEMO, lines);
        let transcripts: Arc<dyn TranscriptSource> = Arc::new(src);
        let store = LocalStore::in_memory();
        let (shell, cx) = app.add_window_view(|window, cx| {
            let mut shell = Shell::with_parts(
                data,
                transcripts,
                Appearance::Fixed(ThemeName::Dark),
                store,
                window,
                cx,
            );
            if let Some(target) = status {
                shell.set_status_target(target, cx);
            }
            shell
        });
        cx.simulate_resize(size(px(1440.), px(900.)));
        settle(cx);
        (shell, cx)
    }

    #[test]
    fn show_message_timestamps_reads_user_settings_and_updates_live_from_settings_screen() {
        let mut app = app();
        let lines = script::code_turn(ids::DEMO, DEMO_START_MS);
        let (shell, cx) = open(&mut app, &lines, None);

        // Default on: both bubble timestamps are visible without hover.
        assert!(cx.read(|cx| shell.read(cx).show_message_timestamps()));
        assert!(drawn(cx, "user-stamp"));
        assert!(drawn(cx, "assistant-stamp"));

        // Wire user settings with showMessageTimestamps: false.
        let settings = user_settings(json!({ SHOW_TIMESTAMPS_KEY: false }));
        shell.update(cx, |s, cx| {
            s.set_pill_settings(settings.clone(), cx);
            s.set_settings_data(settings.clone(), ".".into(), cx);
        });
        settle(cx);
        assert!(!cx.read(|cx| shell.read(cx).show_message_timestamps()));
        assert!(drawn(cx, "user-stamp-hidden"));
        assert!(!drawn(cx, "user-stamp"));
        assert!(drawn(cx, "assistant-stamp-hidden"));

        // Toggling showMessageTimestamps via the Settings screen updates the
        // transcript live.
        cx.update(|window, cx| shell.update(cx, |s, cx| s.make_all_pages(window, cx)));
        settle(cx);
        let screen = cx.read(|cx| {
            shell
                .read(cx)
                .settings_screen()
                .cloned()
                .expect("settings screen")
        });
        screen.update(cx, |p, cx| {
            p.save_setting(Scope::User, SHOW_TIMESTAMPS_KEY, json!(true), cx)
        });
        settle(cx);
        assert!(cx.read(|cx| shell.read(cx).show_message_timestamps()));
        assert!(drawn(cx, "user-stamp"));
        assert!(drawn(cx, "assistant-stamp"));

        // And turning it back off via Settings hides them live again.
        screen.update(cx, |p, cx| {
            p.save_setting(Scope::User, SHOW_TIMESTAMPS_KEY, json!(false), cx)
        });
        settle(cx);
        assert!(!cx.read(|cx| shell.read(cx).show_message_timestamps()));
        assert!(drawn(cx, "user-stamp-hidden"));
        assert!(!drawn(cx, "user-stamp"));
    }

    #[test]
    fn levers_drive_burn_chips_and_actions_set_model_effort_and_navigate_threshold() {
        let mut app = app();
        let mut s = Script::new(ids::DEMO, DEMO_START_MS);
        s.ready().replay_done();
        s.user("Keep going.");
        s.rate_limit(json!({
            "status": "allowed_warning",
            "rateLimitType": "five_hour",
            "utilization": 0.85,
            "resetsAt": future_reset_sec(),
        }));
        s.result();
        let target = Arc::new(TestStatusTarget::new(
            Some("claude-opus-4-6"),
            Some("high"),
            Some("pro"),
        ));
        let (shell, cx) = open(&mut app, &s.lines(), Some(target.clone()));

        assert_eq!(
            cx.read(|cx| shell.read(cx).pill_levers()),
            Levers {
                model: Some("claude-opus-4-6".into()),
                effort: Some("high".into()),
                subscription_type: Some("pro".into()),
            }
        );
        assert!(drawn(cx, "rate-limit-try-sonnet"));
        assert!(drawn(cx, "rate-limit-try-effort"));
        assert!(drawn(cx, "rate-limit-threshold"));

        // SwitchToSonnet -> setModel("sonnet").
        click(cx, "rate-limit-try-sonnet");
        assert_eq!(target.model().as_deref(), Some(SONNET_TARGET));

        // StepEffortDown -> setEffort("medium").
        click(cx, "rate-limit-try-effort");
        assert_eq!(target.effort().as_deref(), Some(EFFORT_STEP_DOWN));

        // Threshold -> /settings#rate-limit-warning (Route::Settings).
        click(cx, "rate-limit-threshold");
        assert_eq!(
            cx.read(|cx| shell.read(cx).state().route().clone()),
            Route::Settings
        );
    }

    #[test]
    fn resting_status_target_hides_burn_chips_and_keeps_model_effort_actions_inert() {
        let mut app = app();
        let mut s = Script::new(ids::DEMO, DEMO_START_MS);
        s.ready().replay_done();
        s.user("Keep going.");
        s.rate_limit(json!({
            "status": "allowed_warning",
            "rateLimitType": "five_hour",
            "utilization": 0.85,
            "resetsAt": future_reset_sec(),
        }));
        s.result();
        let target = Arc::new(TestStatusTarget::new(
            Some("claude-opus-4-6"),
            Some("max"),
            Some("max"),
        ));
        let (shell, cx) = open(&mut app, &s.lines(), Some(target.clone()));

        // While live, both burn-down chips are drawn.
        assert!(drawn(cx, "rate-limit-try-sonnet"));
        assert!(drawn(cx, "rate-limit-try-effort"));

        // Flip to resting without redrawing yet: clicking a chip is inert.
        let sonnet_bounds = cx.debug_bounds("rate-limit-try-sonnet").unwrap();
        let effort_bounds = cx.debug_bounds("rate-limit-try-effort").unwrap();
        target.set_resting(true);
        cx.simulate_click(sonnet_bounds.center(), Modifiers::default());
        cx.simulate_click(effort_bounds.center(), Modifiers::default());
        settle(cx);
        assert_eq!(target.model().as_deref(), Some("claude-opus-4-6"));
        assert_eq!(target.effort().as_deref(), Some("max"));

        // After redraw while resting, levers are cleared so burn chips hide.
        assert_eq!(
            cx.read(|cx| shell.read(cx).pill_levers()),
            Levers::default()
        );
        assert!(!drawn(cx, "rate-limit-try-sonnet"));
        assert!(!drawn(cx, "rate-limit-try-effort"));
        // "change the threshold" is a static settings link and stays available.
        assert!(drawn(cx, "rate-limit-threshold"));
    }

    #[test]
    fn hard_stop_pill_opens_upgrade_urls_and_navigates_to_workspace_cost_settings() {
        let mut app = app();
        let mut s = Script::new(ids::DEMO, DEMO_START_MS);
        s.ready().replay_done();
        s.user("Keep going.");
        s.rate_limit(json!({
            "status": "rejected",
            "rateLimitType": "five_hour",
            "overageStatus": "allowed",
            "isUsingOverage": false,
            "resetsAt": future_reset_sec(),
        }));
        s.result();
        let target = Arc::new(TestStatusTarget::new(
            Some("claude-opus-4-6"),
            Some("high"),
            Some("pro"),
        ));
        let (shell, cx) = open(&mut app, &s.lines(), Some(target));

        // subscriptionType = "pro" enables "Get more usage" -> PURCHASE_CREDITS_URL.
        assert!(drawn(cx, "rate-limit-get-more-usage-link"));
        click(cx, "rate-limit-get-more-usage-link");
        assert_eq!(cx.opened_url().as_deref(), Some(PURCHASE_CREDITS_URL));

        // "Upgrade your plan" -> UPGRADE_PLAN_URL.
        click(cx, "rate-limit-upgrade-plan-rl-0002");
        assert_eq!(cx.opened_url().as_deref(), Some(UPGRADE_PLAN_URL));

        // "cost settings" -> /{ws}/cost.
        click(cx, "rate-limit-cost-rl-0002");
        assert_eq!(
            cx.read(|cx| shell.read(cx).state().route().clone()),
            Route::page(WS, WorkspacePage::Cost)
        );
    }

    #[test]
    fn auto_continue_notice_shows_and_cancel_writes_user_settings_patch() {
        let mut app = app();
        let mut s = Script::new(ids::DEMO, DEMO_START_MS);
        s.ready().replay_done();
        s.user("Keep going.");
        s.rate_limit(json!({
            "status": "rejected",
            "rateLimitType": "five_hour",
            "resetsAt": future_reset_sec(),
        }));
        s.limit_text(
            "msg_hit",
            "You've hit your session limit \u{b7} resets 11:14am (Europe/Lisbon)",
        );
        s.result();
        let (shell, cx) = open(&mut app, &s.lines(), None);

        let settings = user_settings(json!({
            "model": "opus",
            AUTO_CONTINUE_KEY: true,
        }));
        shell.update(cx, |s, cx| s.set_pill_settings(settings.clone(), cx));
        settle(cx);

        assert!(cx.read(|cx| shell.read(cx).auto_continue_at_usage_limit()));
        assert!(drawn(cx, "auto-continue-notice"));
        assert!(drawn(cx, "auto-continue-cancel"));

        // Click Cancel -> PUT /api/settings/full patch sets autoContinueAtUsageLimit: false,
        // preserving other keys; notice stays locally until remount.
        click(cx, "auto-continue-cancel");
        let saved = futures::executor::block_on(settings.settings(Scope::User, ".")).unwrap();
        assert_eq!(saved[AUTO_CONTINUE_KEY], json!(false));
        assert_eq!(saved["model"], json!("opus"));
        assert!(cx.read(|cx| shell.read(cx).auto_continue_at_usage_limit()));
        assert!(drawn(cx, "auto-continue-notice"));
    }

    #[test]
    fn clock_options_from_status_line_flow_into_transcript_view() {
        use claudius_chat::{ClockOptions, HourCycle};

        // 2026-01-15T14:05:09.000Z (09:05:09 AM EST in America/New_York).
        const AT_MS: f64 = 1_768_485_909_000.0;

        let mut app = app();
        let mut s = Script::new(ids::DEMO, AT_MS);
        s.ready().replay_done();
        s.user("Hello");
        s.text("msg_1", "Hi there.");
        s.result();

        let status = Arc::new(TestStatusTarget::new(None, None, None).with_settings(
            "/tmp/ws-ny",
            json!({
                "settings": {
                    "timeFormat": "24-hour",
                    "timeZone": "America/New_York"
                }
            }),
        ));
        let (shell, cx) = open(&mut app, &s.lines(), Some(status.clone()));

        let view = cx
            .read(|cx| {
                let s = shell.read(cx);
                s.chat_tab().and_then(|t| s.chat_view(&t))
            })
            .expect("transcript view mounted");
        view.update(cx, |v, cx| v.set_now(AT_MS, cx));
        settle(cx);

        let expected = ClockOptions {
            hour_cycle: Some(HourCycle::H23),
            time_zone: Some("America/New_York".into()),
        };
        assert_eq!(
            cx.read(|cx| view.read(cx).clock_options().clone()),
            expected
        );
        let stamp = cx
            .read(|cx| view.read(cx).stamp(Some(AT_MS)))
            .expect("stamp present");
        assert_eq!(stamp.text, "09:05");
        assert_eq!(stamp.full, "Jan 15, 2026, 09:05:09");

        // When the status line's settings update (e.g. new cwd / user settings),
        // Shell's status observer pushes the new ClockOptions to TranscriptView.
        status.set_settings(
            "/tmp/ws-utc",
            json!({
                "settings": {
                    "timeFormat": "12-hour",
                    "timeZone": "UTC"
                }
            }),
        );
        settle(cx);
        let updated = cx
            .read(|cx| view.read(cx).stamp(Some(AT_MS)))
            .expect("stamp present");
        assert_eq!(updated.text, "02:05 PM");
        assert_eq!(updated.full, "Jan 15, 2026, 02:05:09 PM");
    }

    /// `MENTION_PROMPT` (cc-parity-2.1.300-recall-no-picker.spec.ts:30).
    const MENTION_PROMPT: &str = "explain what this file exports: @lib/foo.ts";

    /// cc-parity-2.1.300-recall-no-picker :187-217 over the shell (U21p1):
    /// the refusal's "Edit & retry" puts the refused prompt in the chat's
    /// composer, which takes the focus and opens no menu over it, and
    /// Enter sends it as written.
    #[test]
    fn edit_and_retry_restores_the_refused_prompt_in_the_composer_with_no_menu() {
        let mut app = app();
        app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
        // :188-203: the refused prompt, the refusal naming it, the end of
        // the replay.
        let mut s = Script::new(ids::DEMO, DEMO_START_MS);
        s.ready();
        s.event(json!({"type": "sdk", "message": {
            "type": "user", "uuid": "u-refused",
            "message": {"role": "user", "content": [{"type": "text", "text": MENTION_PROMPT}]}}}));
        s.event(json!({"type": "sdk", "message": {
            "type": "system", "subtype": "model_refusal_no_fallback", "uuid": "sys-refusal-300rc",
            "content": "The model declined this request.", "api_refusal_explanation": null,
            "refused_user_message_uuid": "u-refused"}}));
        s.replay_done();
        let lines = s.lines();
        let src = Arc::new(FixtureTranscripts::new());
        src.insert(ids::DEMO, &lines);
        let fx = FixtureComposer::new(src.clone(), None);
        fx.seed(ids::DEMO, lines);
        // The spec's `@` search (:90-103): a file menu that opened would
        // offer these.
        fx.set_files(&[("lib/foo-bar.ts", false), ("lib/foo.ts", false)]);
        let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
        let transcripts: Arc<dyn TranscriptSource> = src;
        let (shell, cx) = app.add_window_view(|window, cx| {
            Shell::with_parts(
                data,
                transcripts,
                Appearance::Fixed(ThemeName::Dark),
                LocalStore::in_memory(),
                window,
                cx,
            )
        });
        cx.simulate_resize(size(px(1440.), px(900.)));
        shell.update(cx, |s, cx| s.set_composer_target(fx.clone(), cx));
        settle(cx);
        let composer = cx
            .read(|cx| shell.read(cx).composer())
            .expect("the composer");
        let value =
            |cx: &mut VisualTestContext| cx.read(|cx| composer.read(cx).model().value().to_owned());
        assert_eq!(value(cx), "");

        // :208-209: the prompt in the box, which has the focus.
        click(cx, "model-refusal-edit-retry");
        assert_eq!(value(cx), MENTION_PROMPT);
        assert!(cx.update(|window, cx| {
            composer
                .read(cx)
                .editor()
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        }));
        // :210-211: a search would have landed by now; no menu opened.
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(400));
        settle(cx);
        assert_eq!(cx.read(|cx| composer.read(cx).model().menu()), None);
        assert!(!drawn(cx, "composer-at-picker"));

        // :213-217: End, Enter: sent as written.
        cx.simulate_keystrokes("end");
        cx.simulate_keystrokes("enter");
        settle(cx);
        let sends: Vec<String> = fx
            .calls()
            .into_iter()
            .filter_map(|(_, c)| match c {
                SessionCall::Send { text, .. } => Some(text),
                _ => None,
            })
            .collect();
        assert_eq!(sends, [MENTION_PROMPT]);
    }
}
