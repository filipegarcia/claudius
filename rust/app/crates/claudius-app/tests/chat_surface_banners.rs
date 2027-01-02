//! Headless GPUI tests for the U26 chat-surface banners and error list:
//! `LoadingBar`, `RecapBanner` (session header: title, inline rename, shortcut
//! chip, "show goal"), `TodosAutoClearedToast`, `TodosBanner`,
//! `FeedbackBanner`, `OpusOverloadNudgePanel`, `LongContextCreditsPanel`,
//! `AuthFailedPanel`, `TokenExpiringPanel`, chat error list (`session-error` +
//! `session-ended-hint`, including CC 2.1.311 and CC 2.1.216 compaction-failed
//! streams), `TabClaimBanner`, and `SessionRecapBanner`.
//!
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

#[path = "support/fits.rs"]
mod fits;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_a11y::{Live, Role, probe};
use claudius_app::chat_surface_banners::{
    ACCOUNTS_URL, FEEDBACK_COOLDOWN_KEY, FeedbackResult, SESSION_ENDED_HINT, SurfaceBannerAct,
    SurfaceBannerSink, TODOS_AUTO_CLEARED_DISMISS_MS, TODOS_EXPANDED_KEY,
};
use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::nav::FocusLevel;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::shortcuts;
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_chat::source::TranscriptChange;
use claudius_client::boot_guard::SkippedBoot;
use claudius_client::effect::Effect;
use claudius_client::event::JsObject;
use claudius_client::state::{ChatState, RecapStatus, SessionRecap};
use claudius_client::{AgentTodo, FixedEnv};
use claudius_gpui_theme::ThemeName;
use claudius_ui_driver::Drive as _;
use claudius_usage::UsageData;
use claudius_usage::fixture::FixtureUsageData;
use futures::channel::mpsc;
use gpui::{Bounds, Entity, Pixels, TestAppContext, VisualTestContext, px, size};
use serde_json::{Value, json};

const W1: &str = "wks_3f2a9c81d0e4";
const SSE: &str = "e2a96d07-4b1c-4f3e-8d5a-6c7b8a9f0e1d";

struct Overlay {
    state: ChatState,
    acts: Vec<(String, SurfaceBannerAct)>,
    effects: Vec<Effect>,
}

struct SurfaceTranscripts {
    inner: Arc<FixtureTranscripts>,
    overlay: Mutex<Overlay>,
}

impl SurfaceTranscripts {
    fn new(inner: Arc<FixtureTranscripts>) -> Arc<Self> {
        let mut state = ChatState::new("tab-self");
        state.ready = true;
        state.replaying = false;
        Arc::new(Self {
            inner,
            overlay: Mutex::new(Overlay {
                state,
                acts: Vec::new(),
                effects: Vec::new(),
            }),
        })
    }

    fn edit(&self, f: impl FnOnce(&mut ChatState)) {
        f(&mut self.overlay.lock().unwrap().state);
    }

    fn state(&self) -> ChatState {
        self.overlay.lock().unwrap().state.clone()
    }

    fn acts(&self) -> Vec<(String, SurfaceBannerAct)> {
        self.overlay.lock().unwrap().acts.clone()
    }

    fn clear_acts(&self) {
        self.overlay.lock().unwrap().acts.clear();
    }

    fn sink(self: &Arc<Self>) -> SurfaceBannerSink {
        let me = self.clone();
        Arc::new(move |sid: &str, act: &SurfaceBannerAct| {
            let mut o = me.overlay.lock().unwrap();
            o.state.session_id = Some(sid.to_owned());
            let mut env = FixedEnv::new(0.0);
            let effects = act.apply(&mut o.state, &mut env);
            o.effects.extend(effects);
            o.acts.push((sid.to_owned(), act.clone()));
        })
    }
}

impl TranscriptSource for SurfaceTranscripts {
    fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        let o = self.overlay.lock().unwrap();
        self.inner.read(session_id, &mut |base| {
            let mut s = base.clone();
            s.session_id = Some(session_id.to_owned());
            s.my_tab_id = o.state.my_tab_id.clone();
            s.ready = o.state.ready;
            s.pending = o.state.pending;
            s.replaying = o.state.replaying;
            s.session_title = o.state.session_title.clone();
            s.goal = o.state.goal.clone();
            s.todos_auto_cleared = o.state.todos_auto_cleared.clone();
            s.latest_todos = o.state.latest_todos.clone();
            s.todos_stale = o.state.todos_stale.clone();
            s.feedback_survey = o.state.feedback_survey.clone();
            s.opus_overload_nudge = o.state.opus_overload_nudge.clone();
            s.long_context_credits_nudge = o.state.long_context_credits_nudge.clone();
            s.auth_failed_nudge = o.state.auth_failed_nudge.clone();
            s.token_expiring_nudge = o.state.token_expiring_nudge.clone();
            s.auto_mode_off_notice = o.state.auto_mode_off_notice.clone();
            s.skipped_boot = o.state.skipped_boot.clone();
            s.errors = o.state.errors.clone();
            s.process_exited = o.state.process_exited;
            s.holder_tab_id = o.state.holder_tab_id.clone();
            s.owned_elsewhere = o.state.owned_elsewhere.clone();
            s.session_recap = o.state.session_recap.clone();
            f(&s);
        })
    }

    fn subscribe(&self) -> mpsc::UnboundedReceiver<TranscriptChange> {
        self.inner.subscribe()
    }
}

fn app() -> TestAppContext {
    let cx = claudius_ui_driver::app();
    cx.update(|cx| {
        claudius_app::init(ThemeName::Dark, cx);
        cx.set_reduce_motion(true);
    });
    cx
}

fn open(
    app: &mut TestAppContext,
) -> (
    Entity<Shell>,
    &mut VisualTestContext,
    Arc<SurfaceTranscripts>,
) {
    probe::enable();
    let transcripts = SurfaceTranscripts::new(FixtureTranscripts::builtin());
    let src: Arc<dyn TranscriptSource> = transcripts.clone();
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let (shell, cx) = claudius_ui_driver::window(app, size(px(1440.), px(900.)), |window, cx| {
        let mut s =
            Shell::with_transcripts(data, src, Appearance::Fixed(ThemeName::Dark), window, cx);
        s.set_surface_banner_sink(transcripts.sink());
        s
    });
    cx.settle();
    shell.update(cx, |s, cx| {
        s.navigate(
            Route::Workspace {
                id: W1.into(),
                page: WorkspacePage::Chat {
                    session: Some(SSE.into()),
                },
            },
            cx,
        );
    });
    cx.settle();
    (shell, cx, transcripts)
}

fn settle(cx: &mut VisualTestContext) {
    cx.settle();
}

fn bounds(cx: &mut VisualTestContext, sel: &str) -> Option<Bounds<Pixels>> {
    cx.try_bounds(sel)
}

fn click(cx: &mut VisualTestContext, sel: &str) {
    cx.click(sel);
    cx.settle();
}

fn find(cx: &mut VisualTestContext, id: &str) -> probe::Snapshot {
    cx.update(|window, _| probe::find(window, id))
        .unwrap_or_else(|| panic!("no probed node with id {id:?}"))
}

fn obj(v: Value) -> JsObject {
    v.as_object().cloned().expect("json object")
}

#[test]
fn loading_bar_reflects_ready_pending_and_replaying_with_busy_role() {
    let mut app = app();
    let (shell, cx, tr) = open(&mut app);

    // Ready & idle -> reserved 3px bar, not busy, no indicator.
    let bar = find(cx, "loading-bar");
    assert_eq!(bar.role(), Some(Role::ProgressIndicator));
    assert!(!bar.busy());
    assert!(bounds(cx, "loading-bar").is_some());
    assert!(bounds(cx, "loading-bar-indicator").is_none());

    // Pending -> active & busy.
    tr.edit(|s| s.pending = true);
    shell.update(cx, |_, cx| cx.notify());
    settle(cx);
    let bar = find(cx, "loading-bar");
    assert!(
        bounds(cx, "loading-bar-indicator").is_some(),
        "indicator missing; bar={bar:?}"
    );
    assert!(bar.busy(), "bar not busy; bar={bar:?}");
    assert_eq!(bar.name(), Some("Claude is working"));

    // Replaying suppresses active indicator even when !ready && pending.
    tr.edit(|s| {
        s.ready = false;
        s.pending = true;
        s.replaying = true;
    });
    shell.update(cx, |_, cx| cx.notify());
    settle(cx);
    assert!(!find(cx, "loading-bar").busy());
    assert!(bounds(cx, "loading-bar-indicator").is_none());
}

#[test]
fn all_banners_mount_in_chat_surface_order() {
    let mut app = app();
    let (shell, cx, tr) = open(&mut app);
    shell.update(cx, |s, _| {
        s.set_surface_banner_clock(1_700_000_000_000.0);
    });
    tr.edit(|s| {
        s.pending = true;
        s.session_title = json!("Ordering check");
        s.todos_auto_cleared = json!({"id": 7, "reason": "completed", "count": 2});
        s.latest_todos = vec![AgentTodo {
            id: "t1".into(),
            content: "Ship U26".into(),
            status: "in_progress".into(),
            active_form: Some("Shipping U26".into()),
        }];
        s.feedback_survey = Some(obj(json!({"id": "fb-1"})));
        s.opus_overload_nudge = Some(obj(json!({"model": "claude-opus-4-6"})));
        s.long_context_credits_nudge = Some(obj(json!({"reason": "billing"})));
        s.auth_failed_nudge = Some(obj(json!({"reason": "invalid"})));
        s.token_expiring_nudge = Some(obj(json!({
            "expiresAt": 1_700_000_000_000.0 + 4.0 * 3_600_000.0,
            "kind": "access_token"
        })));
        s.auto_mode_off_notice = json!({"uuid": "n-auto", "model": "Haiku 4.5"});
        s.skipped_boot = Some(SkippedBoot {
            id: "deadbeef-0000-0000-0000-000000000000".into(),
            fresh_id: Some(SSE.into()),
        });
        s.errors = vec![json!("Something went wrong")];
        s.process_exited = true;
        s.holder_tab_id = Some(json!("other-tab"));
        s.session_recap = SessionRecap {
            status: RecapStatus::Ready,
            text: Some(json!("Wrapping up U26.")),
            ..SessionRecap::idle()
        };
    });
    settle(cx);

    let ordered = [
        "loading-bar",
        "session-header",
        "todos-auto-cleared-toast",
        "todos-banner",
        "feedback-banner",
        "opus-overload-nudge",
        "long-context-credits",
        "auth-failed",
        "token-expiring-panel",
        "auto-mode-off-notice",
        "skipped-session-notice",
        "session-errors",
        "session-ended-hint",
        "tab-claim-banner",
        "session-recap-banner",
    ];
    assert_eq!(find(cx, "session-error").role(), Some(Role::Alert));
    let tops: Vec<(&str, Pixels)> = ordered
        .iter()
        .map(|sel| {
            let b = bounds(cx, sel).unwrap_or_else(|| panic!("{sel} should be drawn"));
            (*sel, b.origin.y)
        })
        .collect();
    for pair in tops.windows(2) {
        assert!(
            pair[0].1 < pair[1].1,
            "expected {} (y={:?}) above {} (y={:?})",
            pair[0].0,
            pair[0].1,
            pair[1].0,
            pair[1].1
        );
    }
}

#[test]
fn recap_banner_inline_rename_shortcut_and_show_goal() {
    let mut app = app();
    let (shell, cx, tr) = open(&mut app);

    // Untitled session shows placeholder & shortcut chip.
    assert!(bounds(cx, "session-header").is_some());
    assert!(bounds(cx, "recap-banner").is_some());
    assert!(bounds(cx, "recap-banner-title").is_some());
    assert!(bounds(cx, "recap-rename-shortcut").is_some());

    // Clicking title button opens inline editor.
    click(cx, "recap-banner-button");
    assert!(shell.read_with(cx, |s, _| s.recap_editing()));
    assert!(bounds(cx, "recap-title-input").is_some());

    // Set draft and commit -> RenameTitle action updates session_title.
    shell.update_in(cx, |s, window, cx| {
        s.set_recap_draft("Refactor auth flow", window, cx);
        s.commit_recap_edit(true, cx);
    });
    settle(cx);
    // The editor waits for the reply; a blur meanwhile changes nothing.
    shell.update(cx, |s, cx| s.commit_recap_edit(false, cx));
    assert!(shell.read_with(cx, |s, _| s.recap_editing()));
    shell.update(cx, |s, cx| s.resolve_recap_rename(&json!({"ok": true}), cx));
    settle(cx);
    assert!(!shell.read_with(cx, |s, _| s.recap_editing()));
    assert_eq!(
        tr.acts(),
        vec![(
            SSE.into(),
            SurfaceBannerAct::RenameTitle("Refactor auth flow".into())
        )]
    );
    assert_eq!(tr.state().session_title, json!("Refactor auth flow"));

    // Escape cancels inline edit without emitting RenameTitle.
    tr.clear_acts();
    click(cx, "recap-rename-button");
    assert!(shell.read_with(cx, |s, _| s.recap_editing()));
    shell.update(cx, |s, cx| s.cancel_recap_edit(cx));
    settle(cx);
    assert!(!shell.read_with(cx, |s, _| s.recap_editing()));
    assert!(tr.acts().is_empty());

    // "Show goal" button appears only when goal is hidden and no goal is set.
    assert!(bounds(cx, "recap-show-goal").is_none());
    shell.update(cx, |s, cx| {
        s.set_goal_banner_hidden(true, cx);
    });
    settle(cx);
    assert!(bounds(cx, "recap-show-goal").is_some());
    click(cx, "recap-show-goal");
    // `setGoalBannerHidden(false)`: `removeItem` (useGoalBannerHidden.ts:47).
    assert_eq!(
        shell.read_with(cx, |s, _| s
            .store()
            .get(claudius_panels::goal::GOAL_HIDDEN_KEY)
            .map(str::to_owned)),
        None
    );
    assert!(bounds(cx, "recap-show-goal").is_none());

    // Zen mode hides the session header.
    shell.update(cx, |s, cx| {
        s.update_state(cx, |st| {
            st.set_focus(FocusLevel::Zen);
            Vec::new()
        });
    });
    settle(cx);
    assert!(bounds(cx, "session-header").is_none());
}

#[test]
fn todos_banner_and_auto_cleared_toast_interactions_and_auto_dismiss() {
    let mut app = app();
    let (shell, cx, tr) = open(&mut app);

    tr.edit(|s| {
        s.todos_auto_cleared = json!({"id": 11, "reason": "stale", "count": 1});
        s.todos_stale = json!(true);
        s.latest_todos = vec![
            AgentTodo {
                id: "a".into(),
                content: "Write parser".into(),
                status: "completed".into(),
                active_form: None,
            },
            AgentTodo {
                id: "b".into(),
                content: "Add tests".into(),
                status: "pending".into(),
                active_form: None,
            },
        ];
    });
    settle(cx);

    // TodosAutoClearedToast a11y + copy.
    let toast = find(cx, "todos-auto-cleared-toast");
    assert_eq!(toast.role(), Some(Role::Status));
    assert_eq!(toast.live(), Some(Live::Polite));
    assert_eq!(toast.value(), Some("Cleared 1 stale to-do (24h idle)"));

    // TodosBanner expanded by default, shows stale badge and items.
    assert!(bounds(cx, "todos-banner").is_some());
    assert!(bounds(cx, "todos-banner-stale").is_some());
    assert!(bounds(cx, "todos-banner-list").is_some());

    // Collapse & persist in store.
    click(cx, "todos-banner-toggle");
    assert!(bounds(cx, "todos-banner-list").is_none());
    assert_eq!(
        shell.read_with(cx, |s, _| s
            .store()
            .get(TODOS_EXPANDED_KEY)
            .map(str::to_owned)),
        Some("0".into())
    );
    // Re-expand.
    click(cx, "todos-banner-chevron");
    assert!(bounds(cx, "todos-banner-list").is_some());

    // Per-item toggle & delete.
    click(cx, "todos-banner-toggle-b");
    click(cx, "todos-banner-toggle-a");
    click(cx, "todos-banner-delete-b");
    click(cx, "todos-banner-clear");
    assert_eq!(
        tr.acts(),
        vec![
            (
                SSE.into(),
                SurfaceBannerAct::UpdateTodoItem {
                    item_id: "b".into(),
                    action: "complete".into(),
                }
            ),
            (
                SSE.into(),
                SurfaceBannerAct::UpdateTodoItem {
                    item_id: "a".into(),
                    action: "reopen".into(),
                }
            ),
            (
                SSE.into(),
                SurfaceBannerAct::UpdateTodoItem {
                    item_id: "b".into(),
                    action: "delete".into(),
                }
            ),
            (SSE.into(), SurfaceBannerAct::ClearTodos),
        ]
    );

    // Auto-dismiss timer clears TodosAutoClearedToast after 6s.
    cx.executor()
        .advance_clock(Duration::from_millis(TODOS_AUTO_CLEARED_DISMISS_MS + 50));
    settle(cx);
    assert!(tr.state().todos_auto_cleared.is_null());
    assert!(bounds(cx, "todos-auto-cleared-toast").is_none());
}

#[test]
fn feedback_banner_prompt_submit_ok_fail_and_cooldown() {
    let mut app = app();
    let (shell, cx, tr) = open(&mut app);
    let t0 = 1_700_000_000_000.0;
    shell.update(cx, |s, _| s.set_surface_banner_clock(t0));
    tr.edit(|s| s.feedback_survey = Some(obj(json!({"id": "s1"}))));
    settle(cx);

    let fb = find(cx, "feedback-banner");
    assert_eq!(fb.role(), Some(Role::Status));
    assert_eq!(fb.live(), Some(Live::Polite));

    // Toggle thumbs up + attach transcript + Send.
    click(cx, "feedback-thumbs-up");
    click(cx, "feedback-attach-transcript");
    click(cx, "feedback-send");
    assert_eq!(
        tr.acts(),
        vec![(
            SSE.into(),
            SurfaceBannerAct::SubmitFeedback {
                rating: Some("up".into()),
                comment: String::new(),
                attach_transcript: true,
            }
        )]
    );

    // Graceful fail with refusal reason (CC 2.1.309).
    shell.update(cx, |s, cx| {
        s.resolve_feedback_result(
            FeedbackResult {
                ok: false,
                stored: true,
                forwarded: false,
                reason: Some("Your organization does not accept feedback.".into()),
            },
            cx,
        );
    });
    settle(cx);
    let fail = find(cx, "feedback-banner-fail");
    assert_eq!(fail.role(), Some(Role::Status));
    assert_eq!(fail.live(), Some(Live::Polite));
    assert!(bounds(cx, "feedback-refusal-reason").is_some());
    assert_eq!(find(cx, "feedback-open-issue").role(), Some(Role::Link));

    // Dismiss records 7-day cooldown and suppresses another survey immediately.
    click(cx, "feedback-dismiss");
    assert!(bounds(cx, "feedback-banner-fail").is_none());
    assert!(shell.read_with(cx, |s, _| s.store().get(FEEDBACK_COOLDOWN_KEY).is_some()));
    tr.edit(|s| s.feedback_survey = Some(obj(json!({"id": "s2"}))));
    settle(cx);
    assert!(bounds(cx, "feedback-banner").is_none());
}

/// GF397: the "Couldn't send" strip goes with the chat page, and leaves no
/// cooldown behind.
#[test]
fn a_failed_feedback_strip_goes_with_the_page() {
    let mut app = app();
    let (shell, cx, tr) = open(&mut app);
    tr.edit(|s| s.feedback_survey = Some(obj(json!({"id": "s1"}))));
    settle(cx);
    click(cx, "feedback-thumbs-up");
    click(cx, "feedback-send");
    shell.update(cx, |s, cx| {
        let failed = FeedbackResult {
            ok: false,
            stored: true,
            forwarded: false,
            reason: None,
        };
        s.resolve_feedback_result(failed, cx);
    });
    tr.edit(|s| s.feedback_survey = None);
    settle(cx);
    assert!(bounds(cx, "feedback-banner-fail").is_some());
    for to in [Route::page(W1, WorkspacePage::Memory), Route::chat(W1)] {
        shell.update(cx, |s, cx| s.navigate(to, cx));
        settle(cx);
    }
    assert!(bounds(cx, "feedback-banner-fail").is_none());
    assert!(shell.read_with(cx, |s, _| s.store().get(FEEDBACK_COOLDOWN_KEY).is_none()));
}

#[test]
fn nudges_switch_dismiss_and_navigate() {
    let mut app = app();
    let (shell, cx, tr) = open(&mut app);
    let now = 1_700_000_000_000.0;
    shell.update(cx, |s, _| s.set_surface_banner_clock(now));

    tr.edit(|s| {
        s.opus_overload_nudge = Some(obj(json!({"model": "claude-opus-4-6"})));
        s.long_context_credits_nudge = Some(obj(json!({"reason": "billing"})));
        s.auth_failed_nudge = Some(obj(json!({"reason": "oauth_revoked"})));
        s.token_expiring_nudge = Some(obj(json!({
            "expiresAt": now + 72.0 * 3_600_000.0,
            "kind": "sign_in"
        })));
    });
    settle(cx);

    // Live region roles & copy checks.
    assert_eq!(find(cx, "opus-overload-nudge").role(), Some(Role::Status));
    assert_eq!(find(cx, "opus-overload-nudge").live(), Some(Live::Polite));
    assert_eq!(find(cx, "long-context-credits").role(), Some(Role::Status));
    assert_eq!(
        find(cx, "long-context-usage-credits-link").role(),
        Some(Role::Link)
    );
    assert!(bounds(cx, "long-context-restart").is_some());
    assert_eq!(find(cx, "auth-failed").role(), Some(Role::Alert));
    assert_eq!(find(cx, "auth-failed").live(), Some(Live::Polite));
    assert!(bounds(cx, "auth-failed-oauth-revoked").is_some());
    let tok = find(cx, "token-expiring-panel");
    assert_eq!(tok.role(), Some(Role::Status));
    assert_eq!(tok.live(), Some(Live::Polite));
    assert!(
        tok.value()
            .unwrap_or_default()
            .contains("claude.ai sign-in ends in about 3 days")
    );

    // OpusOverload: Switch to Sonnet dismisses and sets model to "sonnet".
    click(cx, "opus-overload-switch-sonnet");
    assert!(tr.state().opus_overload_nudge.is_none());
    assert!(bounds(cx, "opus-overload-nudge").is_none());
    assert!(
        tr.acts()
            .contains(&(SSE.into(), SurfaceBannerAct::SwitchToSonnet))
    );

    // LongContextCredits: Switch model dismisses nudge.
    click(cx, "long-context-switch-model");
    assert!(tr.state().long_context_credits_nudge.is_none());
    assert!(bounds(cx, "long-context-credits").is_none());

    // TokenExpiring: Dismiss clears it.
    click(cx, "token-expiring-dismiss");
    assert!(tr.state().token_expiring_nudge.is_none());
    assert!(bounds(cx, "token-expiring-panel").is_none());

    // AuthFailed: Open accounts dismisses and navigates to Route::Usage.
    click(cx, "auth-failed-open-accounts");
    assert!(tr.state().auth_failed_nudge.is_none());
    assert_eq!(
        shell.read_with(cx, |s, _| s.state().route().clone()),
        Route::Usage
    );
}

#[test]
fn tab_claim_banner_and_session_recap_banner() {
    let mut app = app();
    let (_shell, cx, tr) = open(&mut app);

    // Unclaimed (U23 resting/none) and self-held -> no TabClaimBanner.
    assert!(bounds(cx, "tab-claim-banner").is_none());
    tr.edit(|s| s.holder_tab_id = Some(json!("tab-self")));
    settle(cx);
    assert!(bounds(cx, "tab-claim-banner").is_none());

    // Held by another tab -> TabClaimBanner shows.
    tr.edit(|s| s.holder_tab_id = Some(json!("tab-other")));
    settle(cx);
    let claim = find(cx, "tab-claim-banner");
    assert_eq!(claim.role(), Some(Role::Status));
    assert_eq!(claim.live(), Some(Live::Polite));
    assert_eq!(
        claim.value(),
        Some("Active in another tab \u{2014} this view is read-only.")
    );
    click(cx, "tab-claim-take-over");
    click(cx, "tab-claim-open-new");
    assert_eq!(
        tr.acts(),
        vec![
            (SSE.into(), SurfaceBannerAct::TakeOver),
            (SSE.into(), SurfaceBannerAct::CreateNewSession),
        ]
    );

    // SessionRecapBanner: Idle hidden, Loading / Ready / Error visible, dismiss clears.
    assert!(bounds(cx, "session-recap-banner").is_none());
    tr.edit(|s| s.session_recap.status = RecapStatus::Loading);
    settle(cx);
    assert!(bounds(cx, "session-recap-spin").is_some());
    tr.edit(|s| {
        s.session_recap = SessionRecap {
            status: RecapStatus::Ready,
            text: Some(json!("Finished banner layout.")),
            ..SessionRecap::idle()
        };
    });
    settle(cx);
    let recap = find(cx, "session-recap-banner");
    assert_eq!(recap.role(), Some(Role::Status));
    assert_eq!(recap.live(), Some(Live::Polite));
    assert_eq!(recap.value(), Some("recap: Finished banner layout."));
    assert!(bounds(cx, "session-recap-text").is_some());
    assert!(bounds(cx, "session-recap-spin").is_none());

    click(cx, "session-recap-dismiss");
    assert_eq!(tr.state().session_recap.status, RecapStatus::Idle);
    assert!(bounds(cx, "session-recap-banner").is_none());
}

/// U23a: a session another Claudius process owns shows the banner with the
/// process copy (`tabClaimCopy(owner)`), and "Take over" goes to the same
/// act (the client resumes it with `takeover: true`).
#[test]
fn tab_claim_banner_names_another_claudius_process() {
    let mut app = app();
    let (_shell, cx, tr) = open(&mut app);
    let owner = json!({ "pid": 4242, "host": "other-mac", "takenAt": 1 });
    tr.edit(|s| s.owned_elsewhere = Some(owner.clone()));
    settle(cx);
    let claim = find(cx, "tab-claim-banner");
    assert_eq!(
        claim.value(),
        Some("Open in another Claudius window \u{2014} this view is read-only.")
    );
    click(cx, "tab-claim-take-over");
    assert_eq!(tr.acts(), vec![(SSE.into(), SurfaceBannerAct::TakeOver)]);
    tr.edit(|s| s.owned_elsewhere = Some(Value::Null));
    settle(cx);
    assert!(bounds(cx, "tab-claim-banner").is_none());

    let copy = claudius_app::chat_surface_banners::tab_claim_copy(Some(&owner));
    assert_eq!(
        copy.detail.as_deref(),
        Some("Claudius process 4242 on other-mac")
    );
    assert_eq!(
        copy.take_over_title,
        "Close the session in the other window and resume it here"
    );
    let tab = claudius_app::chat_surface_banners::tab_claim_copy(Some(&Value::Null));
    assert_eq!(tab.detail, None);
    assert_eq!(
        tab.take_over_title,
        "Disable input in the other tab and resume here"
    );
}

/// Replays a compact-turn SSE stream through `ChatState` (matching
/// `claudius-chat/tests/spec_rows.rs::a_compact_turn_that_ends_without_a_boundary_leaves_compaction_failed`).
fn replay_compact_turn(result_msg: Value) -> ChatState {
    let mut state = ChatState::new("tab-self");
    let mut env = FixedEnv::new(0.0);
    let events = [
        json!({"type": "ready", "sessionId": SSE, "cwd": "/tmp", "model": "claude-opus-4-6", "permissionMode": "default"}),
        json!({"type": "replay_done", "hasMoreAbove": false}),
        json!({"type": "sdk", "message": {
            "type": "system", "subtype": "slash_invoked", "uuid": "sys-2", "command": "/compact", "args": ""
        }}),
        json!({"type": "sdk", "message": result_msg}),
    ];
    for ev in events {
        let _ = state.on_message(&ev.to_string(), &mut env);
    }
    state
}

#[test]
fn error_list_session_ended_hint_and_2_1_216_compaction_failed_streams() {
    let mut app = app();
    let (_shell, cx, tr) = open(&mut app);

    // No errors -> neither session-error nor session-ended-hint drawn.
    assert!(bounds(cx, "session-error").is_none());
    assert!(bounds(cx, "session-ended-hint").is_none());

    // CC 2.1.216 test 3: /compact ending with error_during_execution ->
    // renders `session-error` with "Compaction failed: compaction summarization failed".
    let s1 = replay_compact_turn(json!({
        "type": "result",
        "uuid": "result-1",
        "subtype": "error_during_execution",
        "errors": ["compaction summarization failed"],
        "num_turns": 1,
        "duration_ms": 500,
        "duration_api_ms": 500
    }));
    tr.edit(|s| {
        s.errors = s1.errors.clone();
        s.process_exited = false;
    });
    settle(cx);
    let err_node = find(cx, "session-error");
    assert_eq!(err_node.role(), Some(Role::Alert));
    assert_eq!(err_node.live(), Some(Live::Polite));
    assert_eq!(
        err_node.value(),
        Some("Compaction failed: compaction summarization failed")
    );
    assert!(bounds(cx, "session-ended-hint").is_none());

    // CC 2.1.216 test 4: /compact ending with error_max_budget_usd ->
    // renders only the budget error, NOT a second "Compaction failed" error.
    let s2 = replay_compact_turn(json!({
        "type": "result",
        "uuid": "result-2",
        "subtype": "error_max_budget_usd",
        "total_cost_usd": 5,
        "num_turns": 1,
        "duration_ms": 500,
        "duration_api_ms": 500
    }));
    tr.edit(|s| {
        s.errors = s2.errors.clone();
        s.process_exited = false;
    });
    settle(cx);
    let err_node = find(cx, "session-error");
    let err_text = err_node.value().unwrap_or_default();
    assert!(
        err_text.starts_with("Session stopped: max budget reached"),
        "unexpected error text: {err_text}"
    );
    assert!(!err_text.contains("Compaction failed"));
    assert!(
        cx.update(|window, _| probe::find(window, "session-error-1"))
            .is_none()
    );

    // CC 2.1.311: processExited renders `session-ended-hint` with exact copy.
    tr.edit(|s| {
        s.errors = vec![json!("Process exited with code 1")];
        s.process_exited = true;
    });
    settle(cx);
    let hint = find(cx, "session-ended-hint");
    assert_eq!(hint.role(), Some(Role::Status));
    assert_eq!(hint.live(), Some(Live::Polite));
    assert_eq!(hint.value(), Some(SESSION_ENDED_HINT));
    assert!(bounds(cx, "session-ended-hint").is_some());
}

// ---- U21p: the chat banners' specs, on the drawn panels ----------------------
//
// The copy is read from each panel's accessibility node: a live region's
// `aria-value` is the text the panel draws (the same string, handed to
// the view's `.child`), and a link or button is named by its text. The
// links' targets are what a click opens (`cx.opened_url()` for an
// outbound link, the route for an in-app one).

impl SurfaceTranscripts {
    /// Feeds the spec's SSE events to the session's state, as the stream
    /// does (`ChatState::on_message`), in session [`SSE`] (the id the
    /// chat's mount holds once its session exists, `use-session.ts`'s
    /// `sessionId`).
    fn stream(&self, events: &[Value]) {
        self.edit(|s| {
            s.session_id = Some(SSE.into());
            let mut env = FixedEnv::new(0.0);
            for ev in events {
                let _ = s.on_message(&ev.to_string(), &mut env);
            }
        });
    }

    fn take_effects(&self) -> Vec<Effect> {
        std::mem::take(&mut self.overlay.lock().unwrap().effects)
    }
}

/// `cc-parity-2.1.311-session-exit-hint.spec.ts`'s `BASE` (:30-60): the
/// session's ready, its init, the replay's end, one prompt and its reply.
fn exit_hint_base() -> Vec<Value> {
    vec![
        json!({"type": "ready", "sessionId": SSE}),
        json!({"type": "sdk", "message": {"type": "system", "subtype": "init", "uuid": "sys-init-311ex", "model": "claude-sonnet-4-6"}}),
        json!({"type": "replay_done", "hasMoreAbove": false}),
        json!({"type": "sdk", "at": 1_774_000_000_000_i64, "message": {
            "type": "user", "uuid": "user-ex-1", "parent_tool_use_id": null, "isSynthetic": false,
            "message": {"role": "user", "content": [{"type": "text", "text": "Add retries to the upload client."}]}}}),
        json!({"type": "sdk", "at": 1_774_000_001_000_i64, "message": {
            "type": "assistant", "uuid": "assistant-ex-1", "parent_tool_use_id": null,
            "message": {"id": "msg_ex_1", "model": "claude-sonnet-4-6",
                "content": [{"type": "text", "text": "Added exponential backoff with three retries to the upload client."}],
                "usage": {"input_tokens": 40, "output_tokens": 20}}}}),
    ]
}

/// cc-parity-2.1.311-session-exit-hint, "a process exit says how to
/// resume, and sending clears it" (:113-138).
#[test]
fn cc_2_1_311_a_process_exit_says_how_to_resume_and_sending_clears_it() {
    let mut app = app();
    let (_shell, cx, tr) = open(&mut app);
    let mut events = exit_hint_base();
    events.push(json!({"type": "error", "message": "Claude Code process exited with code 1", "sessionEnded": true}));
    tr.stream(&events);
    settle(cx);
    // :119-120: the error, with the stream's text.
    let error = find(cx, "session-error");
    assert_eq!(error.role(), Some(Role::Alert));
    assert_eq!(
        error.value(),
        Some("Claude Code process exited with code 1")
    );
    // :121-126: the hint's copy, which promises no automatic restart.
    let hint = find(cx, "session-ended-hint");
    assert_eq!(
        hint.value(),
        Some(
            "The session's process exited. Send a message to restart it \u{2014} the conversation so far is kept."
        )
    );
    assert!(!hint.value().unwrap_or_default().contains("will restart"));
    assert!(bounds(cx, "session-ended-hint").is_some());
    // :131-137: the composer's Enter is `send`: the text goes to the
    // session's input, and the error and the hint are gone.
    let mut sent = Vec::new();
    tr.edit(|s| {
        let mut env = FixedEnv::new(0.0);
        sent = s.send(
            "Also add a timeout.",
            None,
            &claudius_client::queue::SendOpts::default(),
            &mut env,
        );
    });
    let inputs: Vec<Value> = sent
        .iter()
        .filter_map(|e| match e {
            Effect::Fetch(r) if r.url == format!("/api/sessions/{SSE}/input") => r
                .body
                .as_deref()
                .and_then(|b| serde_json::from_str::<Value>(b).ok()),
            _ => None,
        })
        .collect();
    assert_eq!(inputs.len(), 1, "{sent:?}");
    assert_eq!(inputs[0]["text"], "Also add a timeout.");
    settle(cx);
    assert!(bounds(cx, "session-ended-hint").is_none());
    assert!(bounds(cx, "session-error").is_none());
    assert!(bounds(cx, "session-errors").is_none());
    // The send cleared the exit itself, not only the list that draws it
    // (use-session.ts's send resets `processExited`): a later ordinary
    // error draws no hint.
    tr.stream(&[json!({"type": "error", "message": "Failed to load session history: EACCES"})]);
    settle(cx);
    assert!(bounds(cx, "session-error").is_some());
    assert!(bounds(cx, "session-ended-hint").is_none());
}

/// cc-parity-2.1.311-session-exit-hint, "an ordinary error shows no
/// restart hint" (:140-147).
#[test]
fn cc_2_1_311_an_ordinary_error_shows_no_restart_hint() {
    let mut app = app();
    let (_shell, cx, tr) = open(&mut app);
    let mut events = exit_hint_base();
    events.push(json!({"type": "error", "message": "Failed to load session history: EACCES"}));
    tr.stream(&events);
    settle(cx);
    assert_eq!(
        find(cx, "session-error").value(),
        Some("Failed to load session history: EACCES")
    );
    assert!(bounds(cx, "session-ended-hint").is_none());
    assert!(
        cx.update(|window, _| probe::find(window, "session-ended-hint"))
            .is_none()
    );
}

/// The token panel's "Open accounts": a link named by its text, whose
/// click dismisses the panel and opens `/usage#accounts`: the Usage page,
/// its body scrolled to the Accounts section (U21p4; `scrollIntoView()`
/// under the section's `scroll-mt-12`: the section is the body's first,
/// so the body's top). The Account page was left scrolled down first, so
/// the landing is the hash scroll's: a plain `/usage` comes back at the
/// top as a new page (U21p6), an arrival with `#accounts` is placed by the
/// hash scroll alone.
fn open_accounts_from_the_token_panel(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    tr: &SurfaceTranscripts,
) {
    let link = find(cx, "token-expiring-open-accounts");
    assert_eq!(link.role(), Some(Role::Link));
    assert_eq!(link.name(), Some("Open accounts"));
    assert_eq!(ACCOUNTS_URL, "/usage#accounts");
    let usage: Arc<dyn UsageData> = Arc::new(FixtureUsageData::demo());
    shell.update(cx, |s, cx| {
        s.set_usage_data(usage, cx);
        s.navigate(Route::Usage, cx);
    });
    settle(cx);
    let at_top = bounds(cx, "accounts-section").unwrap().origin.y;
    let screen = shell.read_with(cx, |s, _| s.usage_screen().unwrap());
    let leave_scrolled = |cx: &mut VisualTestContext| {
        screen.update(cx, |s, _| s.scroll_to(300.));
        settle(cx);
        assert_eq!(
            bounds(cx, "accounts-section").unwrap().origin.y,
            at_top - px(300.)
        );
        shell.update(cx, |s, cx| s.update_state(cx, |st| st.back()));
        settle(cx);
    };
    leave_scrolled(cx);
    // U21p6: a plain `/usage` again is a new page, at the top.
    shell.update(cx, |s, cx| s.navigate(Route::Usage, cx));
    settle(cx);
    assert_eq!(bounds(cx, "accounts-section").unwrap().origin.y, at_top);
    leave_scrolled(cx);
    click(cx, "token-expiring-open-accounts");
    assert_eq!(
        shell.read_with(cx, |s, _| (
            s.state().route().clone(),
            s.state().hash().map(str::to_owned)
        )),
        (Route::Usage, Some("accounts".to_owned()))
    );
    assert!(tr.state().token_expiring_nudge.is_none());
    assert_eq!(bounds(cx, "accounts-section").unwrap().origin.y, at_top);
}

/// cc-parity-2.1.204-token-expiring-notice, "token_expiring_required SSE
/// event produces the amber banner with a working CTA" (:153-162): the
/// spec's stream, a `ready` and the nudge two hours out.
#[test]
fn cc_2_1_204_the_login_expiry_panel_names_the_time_and_opens_accounts() {
    let mut app = app();
    let (shell, cx, tr) = open(&mut app);
    let now = 1_700_000_000_000.0;
    shell.update(cx, |s, _| s.set_surface_banner_clock(now));
    tr.stream(&[
        json!({"type": "ready"}),
        json!({"type": "token_expiring_required", "expiresAt": now + 2.0 * 3_600_000.0}),
    ]);
    settle(cx);
    let panel = find(cx, "token-expiring-panel");
    assert_eq!(panel.role(), Some(Role::Status));
    let text = panel.value().unwrap_or_default().to_owned();
    // :158-159 (case-insensitive in the spec).
    assert!(text.contains("Your login expires in about 2h"), "{text}");
    assert!(text.contains("re-authenticate now"), "{text}");
    assert!(!text.contains("sign in again"), "{text}");
    // :160-161.
    open_accounts_from_the_token_panel(&shell, cx, &tr);
}

/// cc-parity-2.1.319-sign-in-ends, "a claude.ai sign-in ending within 10
/// days shows the sign-in banner" (:58-71): the nudge with
/// `kind: "sign_in"`, six days and a minute out.
#[test]
fn cc_2_1_319_a_sign_in_ending_soon_says_sign_in_again() {
    let mut app = app();
    let (shell, cx, tr) = open(&mut app);
    let now = 1_700_000_000_000.0;
    let day = 24.0 * 3_600_000.0;
    shell.update(cx, |s, _| s.set_surface_banner_clock(now));
    tr.stream(&[
        json!({"type": "ready", "sessionId": SSE}),
        json!({"type": "token_expiring_required", "expiresAt": now + 6.0 * day + 60_000.0, "kind": "sign_in"}),
    ]);
    settle(cx);
    // :67: `data-kind="sign_in"` picks the sign-in copy; natively the kind
    // is what the panel's text is chosen by (there is no attribute).
    let text = find(cx, "token-expiring-panel")
        .value()
        .unwrap_or_default()
        .to_owned();
    // :69-70.
    assert!(
        text.contains("Your claude.ai sign-in ends in about 6 days"),
        "{text}"
    );
    assert!(text.contains("sign in again"), "{text}");
    assert!(!text.contains("Your login expires"), "{text}");
    // :71.
    open_accounts_from_the_token_panel(&shell, cx, &tr);
}

/// The focus a middle-button press on `sel` leaves: GPUI focuses a
/// focusable element on any button's press and only a left press clicks,
/// so this names a pressable's own focus handle without running it.
fn press_focus(cx: &mut VisualTestContext, sel: &str) -> Option<gpui::FocusHandle> {
    let at = bounds(cx, sel)
        .unwrap_or_else(|| panic!("{sel} is drawn"))
        .center();
    let none = gpui::Modifiers::none();
    cx.simulate_mouse_down(at, gpui::MouseButton::Middle, none);
    cx.simulate_mouse_up(at, gpui::MouseButton::Middle, none);
    settle(cx);
    cx.update(|window, cx| window.focused(cx))
}

/// Tab (what gpui-kit's `Root` binds it to) from `from`.
fn tab_from(cx: &mut VisualTestContext, from: &gpui::FocusHandle) -> Option<gpui::FocusHandle> {
    cx.update(|window, cx| {
        window.focus(from, cx);
        window.focus_next(cx);
    });
    settle(cx);
    cx.update(|window, cx| window.focused(cx))
}

/// FeedbackBanner.tsx:231-305: while the feedback is on its way every
/// button is `<button disabled>` (`phase === "submitting"`; Send's
/// `!canSend`), so no Tab stop (T07b2d6), and dimmed (`disabled:opacity-50`).
#[test]
fn submitting_feedback_takes_the_banners_buttons_out_of_the_tab_order() {
    let mut app = app();
    let (shell, cx, tr) = open(&mut app);
    shell.update(cx, |s, _| s.set_surface_banner_clock(1_700_000_000_000.0));
    tr.edit(|s| s.feedback_survey = Some(obj(json!({"id": "s1"}))));
    settle(cx);
    click(cx, "feedback-thumbs-up");
    let names = [
        "feedback-thumbs-up",
        "feedback-thumbs-down",
        "feedback-attach-transcript",
        "feedback-send",
        "feedback-dismiss",
    ];
    let buttons: Vec<gpui::FocusHandle> = names
        .iter()
        .map(|b| press_focus(cx, b).unwrap_or_else(|| panic!("{b} is focusable")))
        .collect();
    assert_eq!(tab_from(cx, &buttons[0]), Some(buttons[1].clone()));
    assert_eq!(tab_from(cx, &buttons[2]), Some(buttons[3].clone()));
    assert_eq!(tab_from(cx, &buttons[3]), Some(buttons[4].clone()));

    click(cx, "feedback-send");
    assert!(bounds(cx, "feedback-send-spin").is_some());
    for name in names {
        let n = find(cx, name);
        assert_eq!(n.role(), Some(Role::Button), "{name}");
        assert!(n.disabled() && !n.focusable() && !n.clickable(), "{name}");
    }
    // From the thumbs (a focus a press gives a disabled button stays in its
    // place, as Chromium's starting point) Tab passes every button by.
    assert_eq!(
        press_focus(cx, "feedback-thumbs-up"),
        Some(buttons[0].clone())
    );
    let mut at = buttons[0].clone();
    for _ in 0..3 {
        let next = tab_from(cx, &at).expect("a stop");
        assert!(!buttons.contains(&next), "Tab skips the disabled buttons");
        at = next;
    }
    // A press sends nothing more.
    click(cx, "feedback-send");
    click(cx, "feedback-dismiss");
    assert_eq!(tr.acts().len(), 1);
    assert!(bounds(cx, "feedback-banner").is_some());
}

/// T07b2d6b: the result row replaces the prompt row under the focus.
/// React keeps the prompt row's 4th child, the thumbs-down `<button>`, as
/// the thanks and fail rows' Dismiss, and drops Send and the comment; so a
/// focus on Send (disabled while it sends) or in the comment (Enter) leaves
/// Chromium's starting point after Dismiss: Tab goes past the banner,
/// Shift-Tab to Dismiss (`rust/scripts/removed-focus.test.mjs`, the real
/// FeedbackBanner). Natively Dismiss takes the thumbs-down's handle, and
/// the window keeps the place of the control that went through the shell's
/// focus-lost fallback (its root takes the focus).
#[test]
fn a_result_row_leaves_the_focus_after_its_dismiss() {
    let ok = FeedbackResult {
        ok: true,
        stored: true,
        forwarded: true,
        reason: None,
    };
    let fail = FeedbackResult {
        ok: false,
        stored: true,
        forwarded: false,
        reason: None,
    };
    for (comment, result) in [(false, &ok), (true, &ok), (false, &fail)] {
        for back in [false, true] {
            let mut app = app();
            let (shell, cx, tr) = open(&mut app);
            shell.update(cx, |s, _| s.set_surface_banner_clock(1_700_000_000_000.0));
            tr.edit(|s| s.feedback_survey = Some(obj(json!({"id": "s1"}))));
            settle(cx);
            let down = press_focus(cx, "feedback-thumbs-down").expect("focusable");
            click(cx, "feedback-thumbs-up");
            if comment {
                cx.type_in("feedback-comment-input", "x");
                cx.press("enter");
            } else {
                click(cx, "feedback-send");
            }
            settle(cx);
            assert_eq!(tr.acts().len(), 1, "sent");
            shell.update(cx, |s, cx| s.resolve_feedback_result(result.clone(), cx));
            settle(cx);
            let row = if result.ok {
                "feedback-banner"
            } else {
                "feedback-banner-fail"
            };
            assert!(bounds(cx, row).is_some() && bounds(cx, "feedback-send").is_none());
            cx.update(|window, cx| {
                if back {
                    window.focus_prev(cx);
                } else {
                    window.focus_next(cx);
                }
            });
            settle(cx);
            let got = cx.update(|window, cx| window.focused(cx));
            let what = format!("comment {comment}, ok {}, back {back}", result.ok);
            let dismiss = press_focus(cx, "feedback-dismiss");
            assert_eq!(dismiss, Some(down.clone()), "Dismiss is the thumbs-down's");
            let want = if back { dismiss } else { tab_from(cx, &down) };
            assert_eq!(got, want, "{what}");
        }
    }
}

/// FeedbackBanner.tsx:266: the comment is `<input disabled={phase ===
/// "submitting"}>` (T07b2d6c), so while the feedback is on its way the
/// comment, focused when Enter sent it, takes no more text.
#[test]
fn submitting_feedback_disables_the_comment() {
    let mut app = app();
    let (shell, cx, tr) = open(&mut app);
    shell.update(cx, |s, _| s.set_surface_banner_clock(1_700_000_000_000.0));
    tr.edit(|s| s.feedback_survey = Some(obj(json!({"id": "s1"}))));
    settle(cx);
    cx.type_in("feedback-comment-input", "Good");
    assert_eq!(
        cx.field_value("feedback-comment-input").as_deref(),
        Some("Good")
    );
    // Enter sends (`if (e.key === "Enter" && canSend) void submit()`).
    cx.press("enter");
    settle(cx);
    assert_eq!(tr.acts().len(), 1);
    cx.simulate_input(" job");
    settle(cx);
    assert_eq!(
        cx.field_value("feedback-comment-input").as_deref(),
        Some("Good"),
        "the disabled comment takes no text"
    );
    assert_eq!(tr.acts().len(), 1);
}

/// GF761: what the field shows is what is sent, 1,000 UTF-16 units at most.
#[test]
fn a_long_comment_is_cut_in_the_field() {
    let mut app = app();
    let (shell, cx, tr) = open(&mut app);
    shell.update(cx, |s, _| s.set_surface_banner_clock(1_700_000_000_000.0));
    tr.edit(|s| s.feedback_survey = Some(obj(json!({"id": "s1"}))));
    settle(cx);
    // The emoji is over the limit by half: it goes whole.
    let kept = "x".repeat(999);
    cx.fill("feedback-comment-input", &format!("{kept}\u{1f600}more"));
    assert_eq!(
        cx.field_value("feedback-comment-input").as_deref(),
        Some(kept.as_str())
    );
    cx.press("enter");
    settle(cx);
    assert!(format!("{:?}", tr.acts()).contains(&format!("\"{kept}\"")));
}

/// Shift-Tab (what gpui-kit's `Root` binds it to) from `from`.
fn back_tab_from(
    cx: &mut VisualTestContext,
    from: &gpui::FocusHandle,
) -> Option<gpui::FocusHandle> {
    cx.update(|window, cx| {
        window.focus(from, cx);
        window.focus_prev(cx);
    });
    settle(cx);
    cx.update(|window, cx| window.focused(cx))
}

/// The disabled comment (FeedbackBanner.tsx:266, `<input disabled>`) is out
/// of the Tab order too (T07b2d6f): once Enter sends the feedback, Tab from
/// the comment (where the focus stays) passes the banner's disabled
/// buttons by, and Shift-Tab back passes the comment and the thumbs by.
#[test]
fn submitting_feedback_takes_the_comment_out_of_the_tab_order() {
    let mut app = app();
    let (shell, cx, tr) = open(&mut app);
    shell.update(cx, |s, _| s.set_surface_banner_clock(1_700_000_000_000.0));
    tr.edit(|s| s.feedback_survey = Some(obj(json!({"id": "s1"}))));
    settle(cx);
    let down = press_focus(cx, "feedback-thumbs-down").expect("the thumb is focusable");
    let attach = press_focus(cx, "feedback-attach-transcript").expect("the checkbox is focusable");
    cx.type_in("feedback-comment-input", "Good");
    let comment = cx
        .update(|window, cx| window.focused(cx))
        .expect("the comment has the focus");
    // The thumbs, the comment, the transcript toggle (FeedbackBanner.tsx:231-275).
    assert_eq!(tab_from(cx, &down), Some(comment.clone()));
    assert_eq!(tab_from(cx, &comment), Some(attach.clone()));
    assert_eq!(back_tab_from(cx, &attach), Some(comment.clone()));

    cx.update(|window, cx| window.focus(&comment, cx));
    cx.press("enter");
    settle(cx);
    assert_eq!(tr.acts().len(), 1);
    let after = tab_from(cx, &comment).expect("a stop past the banner");
    assert_ne!(after, attach, "Tab passes the disabled toggle by");
    let before = back_tab_from(cx, &after).expect("a stop before the banner");
    assert!(
        before != comment && before != down,
        "Shift-Tab passes the comment and the thumbs by"
    );
    assert_eq!(back_tab_from(cx, &comment), Some(before.clone()));
    assert_eq!(tab_from(cx, &before), Some(after));
}

/// cc-parity-2.1.309-feedback-refusal's `submitThumbsUp` (:98-103) over
/// the session's survey, then `/api/feedback` answering `status` and
/// `body`: the client's reading of the answer (`ChatState::fetch_settled`,
/// `submitFeedback`'s `res.json()` and its defaults) is what the banner
/// gets (`on_action_resolved`'s fields).
fn refused_feedback(status: u16, body: Value, check: impl FnOnce(&mut VisualTestContext)) {
    let mut app = app();
    {
        let (shell, cx, tr) = open(&mut app);
        shell.update(cx, |s, _| s.set_surface_banner_clock(1_700_000_000_000.0));
        tr.edit(|s| {
            s.feedback_survey = Some(obj(json!({"type": "feedback_survey", "sessionId": SSE})))
        });
        settle(cx);
        let up = find(cx, "feedback-thumbs-up");
        assert_eq!(up.name(), Some("Thumbs up"));
        click(cx, "feedback-thumbs-up");
        click(cx, "feedback-send");
        let fetch = tr
            .take_effects()
            .into_iter()
            .find_map(|e| match e {
                Effect::Fetch(r) if r.url == "/api/feedback" => Some(r),
                _ => None,
            })
            .expect("the feedback POST");
        assert_eq!(fetch.method, "POST");
        let mut resolved = Vec::new();
        tr.edit(|s| {
            let mut env = FixedEnv::new(0.0);
            resolved = s.fetch_settled(
                fetch.id,
                claudius_client::effect::FetchOutcome::Response {
                    status,
                    body: body.to_string(),
                },
                &mut env,
            );
        });
        let value = resolved
            .into_iter()
            .find_map(|e| match e {
                Effect::ActionResolved { outcome, .. } => Some(outcome),
                _ => None,
            })
            .expect("submitFeedback's promise");
        let flag = |k: &str| value.get(k).and_then(Value::as_bool).unwrap_or(false);
        let res = FeedbackResult {
            ok: flag("ok"),
            stored: flag("stored"),
            forwarded: flag("forwarded"),
            reason: value
                .get("reason")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
        };
        shell.update(cx, |s, cx| s.resolve_feedback_result(res, cx));
        settle(cx);
        check(cx);
    }
}

const REFUSAL: &str = "Your organization does not accept feedback.";

/// cc-parity-2.1.309-feedback-refusal, "a refused feedback forward shows
/// the server's reason and where to report a bug" (:110-133).
#[test]
fn cc_2_1_309_a_refused_forward_shows_the_reason_and_where_to_report_a_bug() {
    refused_feedback(
        200,
        json!({"ok": true, "stored": true, "forwarded": false, "reason": REFUSAL}),
        |cx| {
            let fail = find(cx, "feedback-banner-fail");
            // :120-124: the reason, after "Saved locally — not sent:".
            assert_eq!(
                fail.value(),
                Some(
                    "Saved locally \u{2014} not sent: Your organization does not accept feedback."
                )
            );
            assert!(bounds(cx, "feedback-refusal-reason").is_some());
            // :126: no connectivity framing.
            assert!(
                !fail
                    .value()
                    .unwrap_or_default()
                    .contains("couldn't reach Anthropic")
            );
            // :128-129: "Open an issue", a link to the issue tracker.
            let issue = find(cx, "feedback-open-issue");
            assert_eq!(issue.role(), Some(Role::Link));
            assert_eq!(issue.name(), Some("Open an issue"));
            assert_eq!(cx.opened_url(), None);
            click(cx, "feedback-open-issue");
            assert_eq!(
                cx.opened_url().as_deref(),
                Some("https://github.com/anthropics/claude-code/issues")
            );
        },
    );
}

/// cc-parity-2.1.309-feedback-refusal, "a failure without a reason keeps
/// the connectivity copy" (:136-148).
#[test]
fn cc_2_1_309_a_failure_without_a_reason_keeps_the_connectivity_copy() {
    refused_feedback(
        200,
        json!({"ok": true, "stored": true, "forwarded": false}),
        |cx| {
            assert_eq!(
                find(cx, "feedback-banner-fail").value(),
                Some("Saved \u{2014} but couldn't reach Anthropic")
            );
            assert!(bounds(cx, "feedback-refusal-reason").is_none());
        },
    );
}

/// cc-parity-2.1.309-feedback-refusal, "an error response's machine code
/// is never shown as a refusal" (:150-165): a 409 whose body has a
/// `reason`.
#[test]
fn cc_2_1_309_an_error_response_s_machine_code_is_never_shown() {
    refused_feedback(
        409,
        json!({"ok": false, "stored": false, "forwarded": false, "reason": "session-unavailable"}),
        |cx| {
            let fail = find(cx, "feedback-banner-fail");
            assert_eq!(fail.value(), Some("Couldn't submit your feedback"));
            assert!(
                !fail
                    .value()
                    .unwrap_or_default()
                    .contains("session-unavailable")
            );
            assert!(bounds(cx, "feedback-refusal-reason").is_none());
        },
    );
}

/// The rename chord the session header shows: the effective
/// `session.focusTitle` binding, formatted for macOS (`formatBinding`).
fn rename_chord(cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, cx| {
        shortcuts::active(cx)
            .resolve("session.focusTitle")
            .map(|b| shortcuts::format_binding(b, true))
    })
}

/// session-rename-shortcut: the chip is drawn while `session.focusTitle`
/// has a binding, with the binding's chord (⌘⌥T, then a rebound ⌘⇧E), and
/// is gone when the binding is disabled (:51-52, :65-102). The overrides
/// are the spec's `localStorage` values, applied as the shell applies the
/// stored ones at start (`shell.rs`'s `Overrides::parse(store.get(...))`).
#[test]
fn session_rename_shortcut_the_chip_follows_a_rebound_or_disabled_binding() {
    let mut app = app();
    let (shell, cx, _tr) = open(&mut app);
    assert_eq!(rename_chord(cx).as_deref(), Some("\u{2318}\u{2325}T"));
    assert!(bounds(cx, "recap-rename-shortcut").is_some());
    let apply = |cx: &mut VisualTestContext, raw: &str| {
        cx.update(|_, cx| {
            shortcuts::apply(shortcuts::Overrides::parse(Some(raw)), cx);
        });
        shell.update(cx, |_, cx| cx.notify());
        settle(cx);
    };
    // :73-88: rebound to ⌘⇧E.
    apply(
        cx,
        r#"{"session.focusTitle":{"mod":true,"shift":true,"code":"KeyE"}}"#,
    );
    assert_eq!(rename_chord(cx).as_deref(), Some("\u{2318}\u{21e7}E"));
    assert!(bounds(cx, "recap-rename-shortcut").is_some());
    // :90-99: disabled: no chip; the banner and its buttons stay.
    apply(cx, r#"{"session.focusTitle":null}"#);
    assert_eq!(rename_chord(cx), None);
    assert!(bounds(cx, "recap-banner").is_some());
    assert!(bounds(cx, "recap-rename-shortcut").is_none());
    assert!(bounds(cx, "recap-rename-button").is_some());
}

// ---- U21p2 / U21p3: the RecapBanner row's reveal and its text as drawn ------

/// The chord chip's drawn opacity: the alpha of the box GPUI paints at the
/// chip's bounds (its `bg-[var(--panel-2)]`) over the palette's own. 0
/// when no box is painted there (at opacity 0 GPUI paints no fill).
fn recap_chip_opacity(cx: &mut VisualTestContext) -> f32 {
    let chip = cx.bounds("recap-rename-shortcut");
    let panel_2 =
        claudius_gpui_theme::hsla(claudius_theme::Theme::of(ThemeName::Dark).palette.panel_2);
    cx.update(|window, _| {
        let want = chip.scale(window.scale_factor());
        let near =
            |a: gpui::ScaledPixels, b: gpui::ScaledPixels| (a.as_f32() - b.as_f32()).abs() <= 1.;
        window
            .painted_quads()
            .into_iter()
            .filter(|q| {
                near(q.bounds.origin.x, want.origin.x)
                    && near(q.bounds.origin.y, want.origin.y)
                    && near(q.bounds.size.width, want.size.width)
                    && near(q.bounds.size.height, want.size.height)
            })
            .filter_map(|q| q.background.as_solid())
            .map(|c| c.a / panel_2.a)
            .fold(0., f32::max)
    })
}

/// Whether the button named `name` is drawn above opacity 0: gpui-base's
/// test observation reads it from the style the button paints with (its
/// hover, group-hover and focus styles applied).
fn recap_button_shown(cx: &mut VisualTestContext, name: &str) -> bool {
    use claudius_ui_driver::kit::TestQueryExt as _;
    cx.update(|window, _| window.find_by_label(name).visible())
}

/// Moves the keyboard on (`Window::focus_next`, what Tab is) until it is
/// in the RecapBanner row.
fn tab_into_recap_row(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    for _ in 0..200 {
        if cx.update(|window, cx| shell.read(cx).recap_focus_within(window)) {
            return;
        }
        cx.update(|window, cx| window.focus_next(cx));
        settle(cx);
    }
    panic!("Tab never reached the RecapBanner row");
}

fn focus_next(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.focus_next(cx));
    settle(cx);
}

/// session-rename-shortcut :50-55 (U21p2): the chip is hidden until the
/// row is hovered (`opacity-0 group-hover:opacity-100`), and shows while
/// the keyboard is in the row (`group-focus-within:opacity-100`); the
/// pencil shows on the hovered row or its own focus, and stays at 70 %
/// while the session has no title (RecapBanner.tsx:256-261, :272-278;
/// the 70 % as drawn is in `recap_banner_pixels.rs`); "Set a session
/// goal" shows as the pencil (:287). Opacities as drawn: the chip's
/// painted box, the buttons' painted style.
#[test]
fn session_rename_shortcut_the_row_reveals_the_chip_and_pencil_on_hover_or_focus() {
    let mut app = app();
    let (shell, cx, tr) = open(&mut app);
    let away = gpui::point(px(1400.), px(880.));

    // :50-55: an untitled session (the spec's fresh one).
    cx.hover(away);
    assert_eq!(recap_chip_opacity(cx), 0., "the chip at rest");
    assert!(recap_button_shown(cx, "Name this session"), "70 % at rest");
    cx.hover("recap-banner-title");
    assert_eq!(recap_chip_opacity(cx), 1., "the chip on the row's hover");
    assert!(recap_button_shown(cx, "Name this session"));
    cx.hover(away);
    assert_eq!(recap_chip_opacity(cx), 0.);

    // A title: the pencil hides with the chip.
    tr.edit(|s| s.session_title = json!("Refactor auth flow"));
    shell.update(cx, |_, cx| cx.notify());
    settle(cx);
    assert_eq!(recap_chip_opacity(cx), 0.);
    assert!(!recap_button_shown(cx, "Rename session"), "hidden at rest");
    cx.hover("recap-banner-title");
    assert_eq!(recap_chip_opacity(cx), 1.);
    assert!(recap_button_shown(cx, "Rename session"));
    // Anywhere on the row: the icon.
    cx.hover(away);
    assert!(!recap_button_shown(cx, "Rename session"));
    cx.hover("recap-banner-icon");
    assert_eq!(recap_chip_opacity(cx), 1.);
    assert!(recap_button_shown(cx, "Rename session"));
    cx.hover(away);

    // The keyboard in the row, the pointer away: the title button first
    // (the chip shows, the pencil doesn't: it has no `group-focus-within`),
    // then the pencil (`focus:opacity-100`), then out of the row.
    tab_into_recap_row(&shell, cx);
    assert_eq!(recap_chip_opacity(cx), 1., "focus within the row");
    assert!(!recap_button_shown(cx, "Rename session"));
    focus_next(cx);
    assert!(cx.update(|window, cx| shell.read(cx).recap_focus_within(window)));
    assert_eq!(recap_chip_opacity(cx), 1.);
    assert!(
        recap_button_shown(cx, "Rename session"),
        "the focused pencil"
    );
    focus_next(cx);
    assert!(!cx.update(|window, cx| shell.read(cx).recap_focus_within(window)));
    assert_eq!(recap_chip_opacity(cx), 0., "the keyboard left the row");
    assert!(!recap_button_shown(cx, "Rename session"));

    // "Set a session goal" (the goal banner hidden): as the pencil.
    shell.update(cx, |s, cx| s.set_goal_banner_hidden(true, cx));
    settle(cx);
    cx.hover(away);
    assert!(!recap_button_shown(cx, "Set a session goal"));
    cx.hover("recap-banner-title");
    assert!(recap_button_shown(cx, "Set a session goal"));
    cx.hover(away);
    assert!(!recap_button_shown(cx, "Set a session goal"));
    tab_into_recap_row(&shell, cx);
    focus_next(cx);
    focus_next(cx);
    assert!(cx.update(|window, cx| shell.read(cx).recap_focus_within(window)));
    assert!(recap_button_shown(cx, "Set a session goal"), "focused");
    assert!(!recap_button_shown(cx, "Rename session"));
    assert_eq!(recap_chip_opacity(cx), 1.);
}

/// The tooltip a hover on `selector` opens (after GPUI's 500 ms delay):
/// its text as drawn, under the tooltip's `tooltip: <text>` selector.
fn recap_tooltip(cx: &mut VisualTestContext, selector: &str, want: &str) -> String {
    cx.hover(gpui::point(px(1400.), px(880.)));
    cx.advance(Duration::from_millis(600));
    cx.hover(selector);
    cx.advance(Duration::from_millis(600));
    cx.drawn_text(&format!("tooltip: {want}"))
}

/// session-rename-shortcut (U21p3): the chip's text and the titles naming
/// the chord, as drawn: the button's and the pencil's end in the chord
/// (:37-40, :45-48), the icon's is "Rename session (<chord>)" (:41-44), the
/// chip reads the chord (:52); rebound to ⌘⇧E, the chip and the icon's
/// title follow (:83-89); disabled, no chip and the icon's title is bare
/// "Rename session" (:101-102).
#[test]
fn session_rename_shortcut_the_titles_and_chip_name_the_chord_as_drawn() {
    let mut app = app();
    let (shell, cx, _tr) = open(&mut app);
    let label = "\u{2318}\u{2325}T";
    let suffix = format!(" ({label})");
    let title = recap_tooltip(
        cx,
        "recap-banner-button",
        &format!("Click to name this session{suffix}"),
    );
    assert!(title.ends_with(&suffix), "{title}");
    assert_eq!(
        recap_tooltip(cx, "recap-banner-icon", &format!("Rename session{suffix}")),
        format!("Rename session ({label})")
    );
    let pencil = recap_tooltip(
        cx,
        "recap-rename-button",
        &format!("Name this session{suffix}"),
    );
    assert!(pencil.ends_with(&suffix), "{pencil}");
    assert_eq!(cx.drawn_text("recap-rename-shortcut"), label);

    let apply = |cx: &mut VisualTestContext, raw: &str| {
        cx.update(|_, cx| {
            shortcuts::apply(shortcuts::Overrides::parse(Some(raw)), cx);
        });
        shell.update(cx, |_, cx| cx.notify());
        settle(cx);
    };
    apply(
        cx,
        r#"{"session.focusTitle":{"mod":true,"shift":true,"code":"KeyE"}}"#,
    );
    let rebound = "\u{2318}\u{21e7}E";
    assert_eq!(cx.drawn_text("recap-rename-shortcut"), rebound);
    assert_eq!(
        recap_tooltip(
            cx,
            "recap-banner-icon",
            &format!("Rename session ({rebound})")
        ),
        format!("Rename session ({rebound})")
    );

    apply(cx, r#"{"session.focusTitle":null}"#);
    assert!(cx.hidden("recap-rename-shortcut"));
    assert_eq!(
        recap_tooltip(cx, "recap-banner-icon", "Rename session"),
        "Rename session"
    );
}

/// cc-parity-2.1.309-feedback-refusal (U21p3): the fail banner's copy as
/// drawn, not only its live region's value: the refusal's prefix and
/// reason (:120-124), no connectivity copy (:126); the connectivity copy
/// without a reason (:143-144); a 409's code never drawn (:162-164).
#[test]
fn cc_2_1_309_the_fail_banner_s_copy_as_drawn() {
    refused_feedback(
        200,
        json!({"ok": true, "stored": true, "forwarded": false, "reason": REFUSAL}),
        |cx| {
            let drawn = cx.drawn_texts("feedback-banner-fail");
            assert_eq!(
                drawn[..2],
                ["Saved locally \u{2014} not sent:", REFUSAL],
                "{drawn:?}"
            );
            assert_eq!(cx.drawn_text("feedback-refusal-reason"), REFUSAL);
            assert!(cx.contains_text("feedback-banner-fail", "To report a bug:"));
            assert!(!cx.contains_text("feedback-banner-fail", "couldn't reach Anthropic"));
        },
    );
    refused_feedback(
        200,
        json!({"ok": true, "stored": true, "forwarded": false}),
        |cx| {
            let drawn = cx.drawn_texts("feedback-banner-fail");
            assert_eq!(
                drawn,
                [
                    "Saved \u{2014} but couldn't reach Anthropic",
                    "kept a local copy. You can also share it directly:"
                ]
            );
            assert!(cx.hidden("feedback-refusal-reason"));
        },
    );
    refused_feedback(
        409,
        json!({"ok": false, "stored": false, "forwarded": false, "reason": "session-unavailable"}),
        |cx| {
            let drawn = cx.drawn_texts("feedback-banner-fail");
            assert_eq!(
                drawn,
                [
                    "Couldn't submit your feedback",
                    "you can still share it directly:"
                ]
            );
            assert!(!cx.contains_text("feedback-banner-fail", "session-unavailable"));
        },
    );
}

/// U21p3a: the refusal reason's hover tooltip (`title={refusal}`,
/// FeedbackBanner.tsx:186) shows the full refusal reason string, and the
/// `hidden sm:inline` (640 px) breakpoint hides "To report a bug:" and the
/// fail banner's second line below 640 px and shows them at >= 640 px.
#[test]
fn feedback_banner_refusal_tooltip_and_sm_breakpoint() {
    refused_feedback(
        200,
        json!({"ok": true, "stored": true, "forwarded": false, "reason": REFUSAL}),
        |cx| {
            // Hovering the refusal reason opens the tooltip with the full reason.
            assert_eq!(
                recap_tooltip(cx, "feedback-refusal-reason", REFUSAL),
                REFUSAL
            );
            // At >= 640 px, "To report a bug:" is shown.
            assert!(cx.contains_text("feedback-banner-fail", "To report a bug:"));
            // Below 640 px (sm breakpoint), "To report a bug:" is hidden while
            // the prefix and refusal reason remain.
            cx.simulate_resize(size(px(639.), px(900.)));
            settle(cx);
            assert!(!cx.contains_text("feedback-banner-fail", "To report a bug:"));
            assert_eq!(
                cx.drawn_texts("feedback-banner-fail"),
                ["Saved locally \u{2014} not sent:", REFUSAL]
            );
            // Back at 640 px (>= sm), "To report a bug:" is shown again.
            cx.simulate_resize(size(px(640.), px(900.)));
            settle(cx);
            assert!(cx.contains_text("feedback-banner-fail", "To report a bug:"));
        },
    );

    // Without a refusal reason: the second line ("kept a local copy. You can
    // also share it directly:") follows the same 640 px `hidden sm:inline`
    // breakpoint.
    refused_feedback(
        200,
        json!({"ok": true, "stored": true, "forwarded": false}),
        |cx| {
            let second = "kept a local copy. You can also share it directly:";
            assert!(cx.contains_text("feedback-banner-fail", second));
            cx.simulate_resize(size(px(639.), px(900.)));
            settle(cx);
            assert!(!cx.contains_text("feedback-banner-fail", second));
            assert_eq!(
                cx.drawn_texts("feedback-banner-fail"),
                ["Saved \u{2014} but couldn't reach Anthropic"]
            );
            cx.simulate_resize(size(px(640.), px(900.)));
            settle(cx);
            assert!(cx.contains_text("feedback-banner-fail", second));
        },
    );

    // Unstored failure without a refusal reason: "you can still share it directly:"
    // also follows the 640 px `hidden sm:inline` breakpoint.
    refused_feedback(
        409,
        json!({"ok": false, "stored": false, "forwarded": false}),
        |cx| {
            let second = "you can still share it directly:";
            assert!(cx.contains_text("feedback-banner-fail", second));
            cx.simulate_resize(size(px(639.), px(900.)));
            settle(cx);
            assert!(!cx.contains_text("feedback-banner-fail", second));
            assert_eq!(
                cx.drawn_texts("feedback-banner-fail"),
                ["Couldn't submit your feedback"]
            );
            cx.simulate_resize(size(px(640.), px(900.)));
            settle(cx);
            assert!(cx.contains_text("feedback-banner-fail", second));
        },
    );
}

/// session-rename-shortcut :57-62 (U21p2): the chord opens the inline
/// editor with the keys going to it (`toBeFocused`: what is typed is what
/// Enter saves), and Escape closes it without saving.
#[test]
fn session_rename_shortcut_the_chord_opens_the_editor_and_escape_closes_it() {
    let mut app = app();
    let (shell, cx, tr) = open(&mut app);
    assert!(bounds(cx, "recap-title-input").is_none());

    cx.press("cmd-alt-t");
    assert!(shell.read_with(cx, |s, _| s.recap_editing()));
    assert!(bounds(cx, "recap-title-input").is_some());
    cx.simulate_input("Not saved");
    settle(cx);
    cx.press("escape");
    assert!(!shell.read_with(cx, |s, _| s.recap_editing()));
    assert!(bounds(cx, "recap-title-input").is_none());
    assert!(tr.acts().is_empty(), "Escape saves nothing");

    cx.press("cmd-alt-t");
    assert!(bounds(cx, "recap-title-input").is_some());
    cx.simulate_input("Typed title");
    settle(cx);
    cx.press("enter");
    shell.update(cx, |s, cx| s.resolve_recap_rename(&json!({"ok": true}), cx));
    assert!(!shell.read_with(cx, |s, _| s.recap_editing()));
    assert_eq!(
        tr.acts(),
        vec![(
            SSE.into(),
            SurfaceBannerAct::RenameTitle("Typed title".into())
        )]
    );
}

/// U21p2a: hovering the RecapBanner row fades the pencil, shortcut chip, and
/// "show goal" button over 150 ms (`transition`, `cubic-bezier(0.4, 0, 0.2, 1)`),
/// fades them back out on unhover, snaps instantaneously under reduced motion,
/// and applies `hover:text-[var(--foreground)]` (pencil) and
/// `hover:text-[var(--accent)]` (show goal) on icon hover (`RecapBanner.tsx:257, :287`).
#[test]
fn recap_banner_reveal_fades_over_150ms_and_applies_icon_hover_colours() {
    let mut app = app();
    let (shell, cx, tr) = open(&mut app);
    let away = gpui::point(px(1400.), px(880.));

    // Start with a titled session and hidden goal banner settled at rest, then
    // enable normal motion so the 150 ms TransitionState fade runs.
    tr.edit(|s| s.session_title = json!("Fade test"));
    shell.update(cx, |s, cx| {
        s.set_goal_banner_hidden(true, cx);
        cx.notify();
    });
    settle(cx);
    cx.update(|_, cx| cx.set_reduce_motion(false));

    let snap = |cx: &mut VisualTestContext| {
        shell
            .read_with(cx, |s, _| s.recap_reveal())
            .expect("recap reveal snapshot")
    };

    // At rest: all three controls hidden.
    cx.hover(away);
    let s = snap(cx);
    assert!(!s.row_hovered);
    assert_eq!(s.pencil_opacity, 0.);
    assert_eq!(s.chip_opacity, 0.);
    assert_eq!(s.goal_opacity, 0.);
    assert_eq!(recap_chip_opacity(cx), 0.);

    // Hover the row: starts transitioning at t = 0 ms.
    cx.hover("recap-banner-title");
    let s = snap(cx);
    assert!(s.row_hovered);
    assert_eq!(s.pencil_opacity, 0., "starts at 0 before clock advances");
    assert_eq!(s.chip_opacity, 0.);
    assert_eq!(s.goal_opacity, 0.);

    // Halfway (75 ms < 150 ms): intermediate opacity strictly between 0 and 1.
    cx.advance(Duration::from_millis(75));
    let mid = snap(cx);
    let mid_chip_drawn = recap_chip_opacity(cx);
    assert!(
        mid.pencil_opacity > 0. && mid.pencil_opacity < 1.,
        "expected intermediate pencil opacity, got {}",
        mid.pencil_opacity
    );
    assert!(
        mid.chip_opacity > 0. && mid.chip_opacity < 1.,
        "expected intermediate chip opacity, got {}",
        mid.chip_opacity
    );
    assert!(
        mid.goal_opacity > 0. && mid.goal_opacity < 1.,
        "expected intermediate goal opacity, got {}",
        mid.goal_opacity
    );
    assert!(
        mid_chip_drawn > 0. && mid_chip_drawn < 1.,
        "expected intermediate drawn chip opacity, got {mid_chip_drawn}"
    );

    // At >= 150 ms: settled at full opacity.
    cx.advance(Duration::from_millis(75));
    let full = snap(cx);
    assert_eq!(full.pencil_opacity, 1.);
    assert_eq!(full.chip_opacity, 1.);
    assert_eq!(full.goal_opacity, 1.);
    assert_eq!(recap_chip_opacity(cx), 1.);

    // Unhover: fades back through an intermediate opacity to 0 over 150 ms.
    cx.hover(away);
    assert!(!snap(cx).row_hovered);
    cx.advance(Duration::from_millis(75));
    let back = snap(cx);
    let back_chip_drawn = recap_chip_opacity(cx);
    assert!(
        back.pencil_opacity > 0. && back.pencil_opacity < 1.,
        "expected intermediate fade-out pencil opacity, got {}",
        back.pencil_opacity
    );
    assert!(
        back.chip_opacity > 0. && back.chip_opacity < 1.,
        "expected intermediate fade-out chip opacity, got {}",
        back.chip_opacity
    );
    assert!(
        back.goal_opacity > 0. && back.goal_opacity < 1.,
        "expected intermediate fade-out goal opacity, got {}",
        back.goal_opacity
    );
    assert!(
        back_chip_drawn > 0. && back_chip_drawn < 1.,
        "expected intermediate drawn fade-out chip opacity, got {back_chip_drawn}"
    );

    cx.advance(Duration::from_millis(75));
    let gone = snap(cx);
    assert_eq!(gone.pencil_opacity, 0.);
    assert_eq!(gone.chip_opacity, 0.);
    assert_eq!(gone.goal_opacity, 0.);
    assert_eq!(recap_chip_opacity(cx), 0.);

    // Reduced motion: reveal and hide snap instantaneously with no clock advance.
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.hover("recap-banner-title");
    let instant_in = snap(cx);
    assert_eq!(instant_in.pencil_opacity, 1.);
    assert_eq!(instant_in.chip_opacity, 1.);
    assert_eq!(instant_in.goal_opacity, 1.);
    assert_eq!(recap_chip_opacity(cx), 1.);

    cx.hover(away);
    let instant_out = snap(cx);
    assert_eq!(instant_out.pencil_opacity, 0.);
    assert_eq!(instant_out.chip_opacity, 0.);
    assert_eq!(instant_out.goal_opacity, 0.);
    assert_eq!(recap_chip_opacity(cx), 0.);

    // Icon hover colours: pencil -> --foreground, show goal -> --accent, rest -> --muted.
    let palette = claudius_theme::Theme::of(ThemeName::Dark).palette;
    let muted = claudius_gpui_theme::hsla(palette.muted);
    let foreground = claudius_gpui_theme::hsla(palette.foreground);
    let accent = claudius_gpui_theme::hsla(palette.accent);

    cx.hover("recap-banner-title");
    let on_title = snap(cx);
    assert_eq!(on_title.pencil_color, muted);
    assert_eq!(on_title.goal_color, muted);

    cx.hover("recap-rename-button");
    let on_pencil = snap(cx);
    assert!(on_pencil.row_hovered);
    assert!(on_pencil.pencil_hovered);
    assert!(!on_pencil.goal_hovered);
    assert_eq!(on_pencil.pencil_color, foreground);
    assert_eq!(on_pencil.goal_color, muted);

    cx.hover("recap-show-goal");
    let on_goal = snap(cx);
    assert!(on_goal.row_hovered);
    assert!(!on_goal.pencil_hovered);
    assert!(on_goal.goal_hovered);
    assert_eq!(on_goal.pencil_color, muted);
    assert_eq!(on_goal.goal_color, accent);

    cx.hover(away);
    let rested = snap(cx);
    assert!(!rested.pencil_hovered);
    assert!(!rested.goal_hovered);
    assert_eq!(rested.pencil_color, muted);
    assert_eq!(rested.goal_color, muted);
}

#[test]
fn long_context_restart_dismisses_nudge_and_remounts_composer() {
    let mut app = app();
    let (shell, cx, tr) = open(&mut app);
    shell.update(cx, |s, cx| {
        s.set_composer_target(
            claudius_composer::fixture::FixtureComposer::builtin(
                claudius_chat::fixture::FixtureTranscripts::builtin(),
                None,
            ),
            cx,
        );
    });
    settle(cx);
    let route_before = shell.read_with(cx, |s, _| s.state().route().clone());

    tr.edit(|s| {
        s.long_context_credits_nudge = Some(obj(json!({"reason": "billing"})));
    });
    settle(cx);
    assert!(bounds(cx, "long-context-restart").is_some());

    // Show a composer toast before clicking Restart so we can observe the
    // composer remount (U07o / U21p6b5) while the route stays the same.
    let composer = shell.read_with(cx, |s, _| s.composer().expect("the composer"));
    composer.update(cx, |v, cx| v.show_toast("before restart", cx));
    settle(cx);
    assert_eq!(
        composer.read_with(cx, |v, _| v.toast().map(str::to_owned)),
        Some("before restart".to_owned())
    );

    click(cx, "long-context-restart");
    assert!(tr.state().long_context_credits_nudge.is_none());
    assert!(bounds(cx, "long-context-credits").is_none());
    assert_eq!(
        shell.read_with(cx, |s, _| s.state().route().clone()),
        route_before,
        "Restart keeps the chat route"
    );
    assert_eq!(
        composer.read_with(cx, |v, _| v.toast().map(str::to_owned)),
        None,
        "Restart remounts the composer even on the same route"
    );
}

/// GF760: a title longer than the field takes is kept when it is left as it
/// was, and what is typed or pasted is cut to 120 UTF-16 units.
#[test]
fn a_long_title_is_kept_and_typing_stops_at_the_limit() {
    let mut app = app();
    let (shell, cx, tr) = open(&mut app);
    let draft = |cx: &mut VisualTestContext| shell.read_with(cx, |s, cx| s.recap_draft(cx));
    let long = "a long title ".repeat(12);
    for title in [long.trim(), "two\nlines", " spaced "] {
        tr.edit(|s| s.session_title = json!(title));
        for focus_composer in [true, false] {
            click(cx, "recap-banner-button");
            shell.update(cx, |s, cx| s.commit_recap_edit(focus_composer, cx));
            settle(cx);
            assert!(!shell.read_with(cx, |s, _| s.recap_editing()));
        }
        assert_eq!(tr.acts(), vec![], "{title:?}");
    }
    // A long one can be shortened, not made longer.
    tr.edit(|s| s.session_title = json!(long.trim()));
    click(cx, "recap-banner-button");
    cx.simulate_keystrokes("cmd-right");
    cx.simulate_input("x");
    settle(cx);
    assert_eq!(draft(cx), long.trim());
    cx.simulate_keystrokes("backspace");
    settle(cx);
    assert_eq!(draft(cx).len(), long.trim().len() - 1);
    // Pasted over all of it: the emoji across the limit goes whole.
    let paste = format!("{}\u{1f600}tail", "b".repeat(119));
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(paste));
    cx.simulate_keystrokes("cmd-a cmd-v");
    settle(cx);
    assert_eq!(draft(cx), "b".repeat(119));
    cx.simulate_keystrokes("cmd-left");
    cx.simulate_input("cde");
    settle(cx);
    assert_eq!(draft(cx), format!("c{}", "b".repeat(119)));
}

#[test]
fn a_failed_header_rename_keeps_the_typed_name_and_its_error() {
    let mut app = app();
    let (shell, cx, tr) = open(&mut app);
    click(cx, "recap-banner-button");
    let commit = |cx: &mut VisualTestContext| {
        shell.update_in(cx, |s, window, cx| {
            s.set_recap_draft("Refactor auth flow", window, cx);
            s.commit_recap_edit(true, cx);
        });
    };
    commit(cx);
    shell.update(cx, |s, cx| {
        s.resolve_recap_rename(&json!({"ok": false, "error": "disk full"}), cx)
    });
    // The client puts the old title back.
    tr.edit(|s| s.session_title = Value::Null);
    settle(cx);
    assert!(shell.read_with(cx, |s, _| s.recap_editing()));
    assert!(bounds(cx, "recap-title-error").is_some());
    // The same name can be sent again.
    commit(cx);
    assert_eq!(tr.acts().len(), 2);
    // Another tab isn't left with this one's editor.
    let other = shell.read_with(cx, |s, _| {
        let ws = s.state().active_workspace().unwrap().id.clone();
        let tabs = s.state().strip(&ws).unwrap().tabs().to_vec();
        tabs.into_iter().find(|t| t != SSE).unwrap()
    });
    shell.update(cx, |s, cx| {
        s.navigate(
            Route::Workspace {
                id: W1.into(),
                page: WorkspacePage::Chat {
                    session: Some(other),
                },
            },
            cx,
        );
    });
    settle(cx);
    assert!(!shell.read_with(cx, |s, _| s.recap_editing()));
}

/// GF384: a title being edited is its own chat's. Enter, or the field losing
/// the focus, after a switch renames neither chat, before the next frame
/// or after it.
#[test]
fn a_title_being_edited_never_names_the_chat_switched_to() {
    let mut app = app();
    let (shell, cx, tr) = open(&mut app);
    let other = shell.read_with(cx, |s, _| {
        let ws = s.state().active_workspace().unwrap().id.clone();
        let tabs = s.state().strip(&ws).unwrap().tabs().to_vec();
        tabs.into_iter().find(|t| t != SSE).unwrap()
    });
    for (drawn, focus_composer) in [(false, true), (false, false), (true, true)] {
        shell.update(cx, |s, cx| s.update_state(cx, |s| s.select_tab(SSE)));
        settle(cx);
        click(cx, "recap-banner-button");
        cx.simulate_input("for the first chat");
        assert!(shell.read_with(cx, |s, _| s.recap_editing()));
        shell.update(cx, |s, cx| s.update_state(cx, |s| s.select_tab(&other)));
        if drawn {
            settle(cx);
            cx.simulate_keystrokes("enter");
        } else {
            shell.update(cx, |s, cx| s.commit_recap_edit(focus_composer, cx));
        }
        settle(cx);
        assert!(!shell.read_with(cx, |s, _| s.recap_editing()));
        assert_eq!(tr.acts(), vec![], "drawn: {drawn}");
    }
}

/// GF602: the long context banner's text wraps beside its buttons.
#[test]
fn the_long_context_text_wraps_beside_its_buttons() {
    let mut app = app();
    let (_shell, cx, tr) = open(&mut app);
    tr.edit(|s| {
        s.long_context_credits_nudge = Some(obj(json!({"reason": "billing"})));
    });
    settle(cx);
    fits::check(
        cx,
        "long-context-text",
        &["long-context-restart", "long-context-switch-model"],
    );
}

/// GF278: the title opens selected, so the first letter typed replaces it;
/// each time, not only the first.
#[test]
fn the_recap_title_opens_selected() {
    let mut app = app();
    let (shell, cx, tr) = open(&mut app);
    tr.edit(|s| s.session_title = json!("Old title"));
    settle(cx);
    for _ in 0..2 {
        click(cx, "recap-rename-button");
        cx.simulate_input("N");
        settle(cx);
        assert_eq!(cx.read(|cx| shell.read(cx).recap_draft(cx)), "N");
        shell.update(cx, |s, cx| s.cancel_recap_edit(cx));
        settle(cx);
    }
}

/// GF281, GF282: the active to-do turns in the strip and in the list, and the
/// stale badge explains itself (not the button around it).
#[test]
fn the_todos_strip_spins_its_active_item_and_explains_stale() {
    let mut app = app();
    let (_, cx, tr) = open(&mut app);
    tr.edit(|s| {
        s.todos_stale = json!(true);
        s.latest_todos = [("a", "in_progress"), ("b", "pending")]
            .map(|(id, status)| AgentTodo {
                id: id.into(),
                content: "Add tests".into(),
                status: status.into(),
                active_form: None,
            })
            .into();
    });
    settle(cx);
    assert!(bounds(cx, "todos-banner-spin").is_some());
    assert!(bounds(cx, "todos-banner-spin-a").is_some());
    assert!(bounds(cx, "todos-banner-spin-b").is_none());
    let title = "The agent hasn't updated this list in a while \u{2014} these counts may be out of date. It will be cleared automatically if it stays untouched.";
    recap_tooltip(cx, "todos-banner-stale", title);
}
