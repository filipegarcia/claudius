//! U22m live regions in `claudius-app`: QuitWarningToast HUD, chat notices
//! (`SkippedSessionNotice`, `AutoModeOffNoticePanel`,
//! `ModeChangeRefusedNoticePanel`), and sessions error/status banners
//! (`sessions-action-error`, `session-detail-error`, `session-history-partial`).
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::{Live, Role, probe};
use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::menu_bar::Quit;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::sessions::data::{Reply, SessionsData, SessionsRequest};
use claudius_app::sessions::fixture::FixtureSessionsData;
use claudius_app::shell::{Appearance, Shell};
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_chat::source::TranscriptChange;
use claudius_client::boot_guard::SkippedBoot;
use claudius_client::state::ChatState;
use claudius_gpui_theme::ThemeName;
use futures::channel::mpsc;
use gpui::{
    Action, AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

const W1: &str = "wks_3f2a9c81d0e4";
const SSE: &str = "e2a96d07-4b1c-4f3e-8d5a-6c7b8a9f0e1d";

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    cx
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

fn find(cx: &mut VisualTestContext, id: &str) -> probe::Snapshot {
    cx.update(|window, _| probe::find(window, id))
        .unwrap_or_else(|| panic!("no probed node with id {id:?}"))
}

#[test]
fn quit_warning_hud_is_a_polite_status_live_region() {
    probe::enable();
    let mut app = app();
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let (_shell, cx) = app.add_window_view(|window, cx| {
        Shell::new(data, Appearance::Fixed(ThemeName::Dark), window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    settle(cx);

    cx.update(|window, _| window.activate_window());
    cx.cx.update(|cx| cx.dispatch_action(&Quit as &dyn Action));
    settle(cx);

    let hud = find(cx, "quit-warning-toast");
    assert_eq!(hud.role(), Some(Role::Status));
    assert_eq!(hud.live(), Some(Live::Polite));
    assert_eq!(hud.value(), Some("\u{2318}Q Press again to quit Claudius"));
    assert!(!hud.focusable());
}

/// Overlay `TranscriptSource` that injects skipped-session and notice state.
struct NoticeTranscripts {
    inner: Arc<FixtureTranscripts>,
    skipped_id: String,
    auto_mode_off: Value,
    mode_change_refused: Value,
    _guard: Mutex<()>,
}

impl NoticeTranscripts {
    fn new(
        inner: Arc<FixtureTranscripts>,
        skipped_id: &str,
        auto_mode_off: Value,
        mode_change_refused: Value,
    ) -> Arc<Self> {
        Arc::new(Self {
            inner,
            skipped_id: skipped_id.to_owned(),
            auto_mode_off,
            mode_change_refused,
            _guard: Mutex::new(()),
        })
    }
}

impl TranscriptSource for NoticeTranscripts {
    fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        self.inner.read(session_id, &mut |base| {
            let mut merged = base.clone();
            merged.session_id = Some(session_id.to_owned());
            merged.skipped_boot = Some(SkippedBoot {
                id: self.skipped_id.clone(),
                fresh_id: Some(session_id.to_owned()),
            });
            merged.auto_mode_off_notice = self.auto_mode_off.clone();
            merged.mode_change_refused_notice = self.mode_change_refused.clone();
            f(&merged);
        })
    }

    fn subscribe(&self) -> mpsc::UnboundedReceiver<TranscriptChange> {
        self.inner.subscribe()
    }
}

#[test]
fn chat_notices_and_skipped_session_are_polite_status_live_regions() {
    probe::enable();
    let mut app = app();
    let transcripts: Arc<dyn TranscriptSource> = NoticeTranscripts::new(
        FixtureTranscripts::builtin(),
        "abc12345-0000-0000-0000-000000000000",
        json!({"uuid": "n1", "model": "Haiku 4.5"}),
        json!({
            "uuid": "n2",
            "requested": "bypassPermissions",
            "mode": "default",
            "reason": "Managed policy forbids bypassPermissions."
        }),
    );
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_transcripts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    let _ = shell;
    settle(cx);

    let skipped = find(cx, "skipped-session-notice");
    assert_eq!(skipped.role(), Some(Role::Status));
    assert_eq!(skipped.live(), Some(Live::Polite));
    assert!(
        skipped
            .value()
            .unwrap_or_default()
            .contains("Started a new session."),
        "{:?}",
        skipped.value()
    );
    for (id, label) in [
        ("skipped-session-open-anyway", "Open anyway"),
        ("skipped-session-dismiss", "Dismiss notice"),
        ("auto-mode-off-notice-dismiss", "Dismiss"),
        ("mode-change-refused-notice-dismiss", "Dismiss"),
    ] {
        let btn = find(cx, id);
        assert_eq!(btn.role(), Some(Role::Button), "{id}");
        assert_eq!(btn.name(), Some(label), "{id}");
        assert!(btn.focusable() && btn.clickable(), "{id}");
    }

    let auto_off = find(cx, "auto-mode-off-notice");
    assert_eq!(auto_off.role(), Some(Role::Status));
    assert_eq!(auto_off.live(), Some(Live::Polite));
    assert!(
        auto_off.value().unwrap_or_default().contains("Haiku 4.5"),
        "{:?}",
        auto_off.value()
    );

    let refused = find(cx, "mode-change-refused-notice");
    assert_eq!(refused.role(), Some(Role::Status));
    assert_eq!(refused.live(), Some(Live::Polite));
    assert!(
        refused
            .value()
            .unwrap_or_default()
            .contains("Managed policy forbids bypassPermissions."),
        "{:?}",
        refused.value()
    );
}

#[test]
fn sessions_errors_and_partial_history_are_live_regions() {
    probe::enable();
    let app = app();
    let data = Arc::new(FixtureSessionsData::builtin());
    let sessions: Arc<dyn SessionsData> = data.clone();
    let now = data.now();
    let shell_data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let (handle, shell): (_, Entity<Shell>) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    Shell::new(shell_data, Appearance::Fixed(ThemeName::Dark), window, cx)
                        .with_sessions(sessions, window, cx)
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, &app);
    cx.simulate_resize(size(px(1440.), px(900.)));
    cx.update(|window, cx| shell.update(cx, |s, cx| s.make_all_pages(window, cx)));
    let screen = cx.read(|cx| shell.read(cx).sessions_screen().cloned().unwrap());
    cx.update(|_, cx| screen.update(cx, |s, cx| s.set_clock(now, cx)));
    settle(&mut cx);

    // 1. Sessions list action error (`sessions/page.tsx:314`, role="alert").
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.navigate(Route::page(W1, WorkspacePage::Sessions), cx)
        })
    });
    settle(&mut cx);
    data.answer_next(
        |r| matches!(r, SessionsRequest::Delete { .. }),
        Ok(Reply::json(
            500,
            &json!({"error": "EACCES: permission denied"}),
        )),
    );
    let del = cx.debug_bounds("session-delete-0").unwrap().center();
    cx.simulate_click(del, Modifiers::none());
    settle(&mut cx);
    let yes = cx.debug_bounds("sessions-confirm-yes").unwrap().center();
    cx.simulate_click(yes, Modifiers::none());
    settle(&mut cx);

    let action_err = find(&mut cx, "sessions-action-error");
    assert_eq!(action_err.role(), Some(Role::Alert));
    assert_eq!(action_err.live(), Some(Live::Assertive));
    assert_eq!(
        action_err.value(),
        Some("Delete failed (3e9a7c41): EACCES: permission denied")
    );

    // 2. Session detail error (`sessions/[id]/page.tsx:189`, role="alert").
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.navigate(
                Route::parse(&format!("/{W1}/sessions/no-such-session")).unwrap(),
                cx,
            )
        })
    });
    settle(&mut cx);
    let detail_err = find(&mut cx, "session-detail-error");
    assert_eq!(detail_err.role(), Some(Role::Alert));
    assert_eq!(detail_err.live(), Some(Live::Assertive));
    assert_eq!(detail_err.value(), Some("info: 404"));

    // 3. Session detail partial history banner (`sessions/[id]/page.tsx:245`, role="status").
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.navigate(Route::parse(&format!("/{W1}/sessions/{SSE}")).unwrap(), cx)
        })
    });
    settle(&mut cx);
    let partial = find(&mut cx, "session-history-partial");
    assert_eq!(partial.role(), Some(Role::Status));
    assert_eq!(partial.live(), Some(Live::Polite));
    assert_eq!(
        partial.value(),
        Some(
            "Showing only the messages since the last compaction. The earlier ones couldn't be read."
        )
    );
}
