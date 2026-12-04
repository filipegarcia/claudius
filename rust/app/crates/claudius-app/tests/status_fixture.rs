//! The status line in fixture mode (U09e) and its seams' page side
//! (U09c): over the bundled fixture (no engine), the chat route shows the
//! status line above the transcript for the shown tab; its session picker
//! switches the strip's tab (and the line follows), "New session" opens a
//! tab, "View all sessions" and the workspace chip navigate, the focus
//! toggle cycles focus, and the verbosity level is cached in the store.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::nav::FocusLevel;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::status::FixtureShellStatus;
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_gpui_theme::ThemeName;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

fn open(
    app: &mut TestAppContext,
) -> (
    Entity<Shell>,
    Arc<FixtureShellStatus>,
    &mut VisualTestContext,
) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let fixture = FixtureShellData::builtin();
    let status = FixtureShellStatus::new(fixture.snapshot());
    let data: Arc<dyn ShellData> = Arc::new(fixture);
    let transcripts: Arc<dyn TranscriptSource> = FixtureTranscripts::builtin();
    let target = status.clone();
    let (shell, cx) = app.add_window_view(|window, cx| {
        let mut shell = Shell::with_transcripts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            window,
            cx,
        );
        shell.set_status_target(target, cx);
        shell
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    settle(cx);
    (shell, status, cx)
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

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

fn tab(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| shell.read(cx).chat_tab())
}

fn label(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| {
        let v = shell.read(cx).status_view()?;
        let m = v.read(cx).props()?.session_id.clone();
        Some(claudius_status::seams::session_label(m.as_deref()))
    })
}

#[test]
fn the_status_line_shows_in_fixture_mode_for_the_shown_tab() {
    let mut app = app();
    let (shell, status, cx) = open(&mut app);
    let shown = tab(&shell, cx).expect("a tab");
    assert!(
        drawn(cx, "status-line"),
        "fixture mode draws the status line"
    );
    assert!(drawn(cx, "transcript"));
    let top = |cx: &mut VisualTestContext, s: &'static str| cx.debug_bounds(s).unwrap().top();
    assert!(top(cx, "status-line") < top(cx, "transcript"));
    assert_eq!(
        label(&shell, cx),
        Some(claudius_status::seams::session_label(Some(&shown)))
    );
    assert!(drawn(cx, "status-line-workspace"));
    assert!(drawn(cx, "mode-selector-trigger"));
    assert!(drawn(cx, "focus-toggle"));
    assert!(drawn(cx, "verbose-selector"));
    // The demo's own replies: the agents list.
    click(cx, "status-line-agent");
    assert!(drawn(cx, "agent-picker-option-code-reviewer"));
    assert!(
        status
            .chat()
            .fetched()
            .iter()
            .any(|u| u == &format!("/api/sessions/{shown}/agents"))
    );
}

#[test]
fn the_session_picker_switches_the_strips_tab_and_the_line_follows() {
    let mut app = app();
    let (shell, _status, cx) = open(&mut app);
    let first = tab(&shell, cx).expect("a tab");
    click(cx, "session-picker-button");
    assert!(drawn(cx, "session-picker-menu"));
    let rows = cx.read(|cx| {
        shell
            .read(cx)
            .status_view()
            .unwrap()
            .read(cx)
            .session_rows()
    });
    assert!(rows.len() > 1, "the workspace's fixture sessions");
    let other = rows.iter().find(|r| !r.active).expect("another").id.clone();
    click(cx, &format!("session-picker-option-{other}"));
    assert_eq!(
        tab(&shell, cx).as_deref(),
        Some(other.as_str()),
        "the strip"
    );
    assert_ne!(first, other);
    assert_eq!(
        label(&shell, cx),
        Some(claudius_status::seams::session_label(Some(&other))),
        "the status line follows the tab"
    );
}

#[test]
fn new_session_and_view_all_go_through_the_shell() {
    let mut app = app();
    let (shell, _status, cx) = open(&mut app);
    let before = tab(&shell, cx);
    click(cx, "session-picker-button");
    click(cx, "session-picker-new");
    let after = tab(&shell, cx);
    assert!(after.is_some() && after != before, "a new session's tab");

    click(cx, "session-picker-button");
    click(cx, "session-picker-all");
    let route = cx.read(|cx| shell.read(cx).state().route().clone());
    assert!(
        matches!(
            route,
            Route::Workspace {
                page: WorkspacePage::Sessions,
                ..
            }
        ),
        "{route:?}"
    );
}

#[test]
fn the_workspace_chip_opens_the_other_workspaces_page() {
    let mut app = app();
    let (shell, _status, cx) = open(&mut app);
    let (here, other) = cx.read(|cx| {
        let s = shell.read(cx).state();
        let here = s.route().workspace().unwrap().to_owned();
        let other = s
            .workspaces()
            .iter()
            .find(|w| w.id != here)
            .unwrap()
            .id
            .clone();
        (here, other)
    });
    click(cx, "status-line-workspace");
    assert!(drawn(cx, "status-line-workspace-menu"));
    click(cx, &format!("status-line-workspace-option-{here}"));
    assert_eq!(
        cx.read(|cx| shell
            .read(cx)
            .state()
            .route()
            .workspace()
            .map(str::to_owned)),
        Some(here.clone()),
        "the active one stays"
    );
    click(cx, "status-line-workspace");
    click(cx, &format!("status-line-workspace-option-{other}"));
    let route = cx.read(|cx| shell.read(cx).state().route().clone());
    assert_eq!(
        route,
        Route::Workspace {
            id: other,
            page: WorkspacePage::Workspace
        }
    );
}

#[test]
fn the_focus_toggle_cycles_focus_and_the_verbosity_is_cached() {
    let mut app = app();
    let (shell, _status, cx) = open(&mut app);
    click(cx, "focus-toggle");
    assert_eq!(
        cx.read(|cx| shell.read(cx).state().focus()),
        FocusLevel::Focus
    );
    click(cx, "focus-toggle");
    assert_eq!(
        cx.read(|cx| shell.read(cx).state().focus()),
        FocusLevel::Zen
    );
    assert!(drawn(cx, "focus-toggle-zen"));
    assert!(!drawn(cx, "verbose-selector"), "zen hides it");
    click(cx, "focus-toggle");
    assert_eq!(
        cx.read(|cx| shell.read(cx).state().focus()),
        FocusLevel::Off
    );

    let ws = cx.read(|cx| {
        shell
            .read(cx)
            .state()
            .route()
            .workspace()
            .unwrap()
            .to_owned()
    });
    click(cx, "verbose-selector");
    click(cx, "verbose-option-compact");
    assert_eq!(
        cx.read(|cx| {
            shell
                .read(cx)
                .store()
                .get(&format!("claudius.verbose.{ws}"))
                .map(str::to_owned)
        }),
        Some("compact".into())
    );
}

#[test]
fn the_workspace_notifications_toggle_keeps_the_workspaces_other_defaults() {
    // `onToggleNotifications` PATCHes `{ defaults: { ...ws.defaults,
    // notifications: { ...ws.defaults.notifications, enabled } } }`
    // (ChatSurface.tsx), from the workspace list's own defaults.
    let mut app = app();
    let (shell, status, cx) = open(&mut app);
    let ws = cx.read(|cx| {
        shell
            .read(cx)
            .state()
            .route()
            .workspace()
            .unwrap()
            .to_owned()
    });
    let defaults = cx.read(|cx| {
        let s = shell.read(cx).state();
        s.workspaces()
            .iter()
            .find(|w| w.id == ws)
            .unwrap()
            .extra
            .get("defaults")
            .cloned()
    });
    let mut want = defaults.expect("the fixture's workspace has defaults");
    want["notifications"] = serde_json::json!({ "enabled": false });
    click(cx, "session-notify-trigger");
    click(cx, "session-notify-workspace");
    let url = format!("/api/workspaces/{ws}");
    let patches: Vec<serde_json::Value> = status
        .chat()
        .requests()
        .into_iter()
        .filter(|(m, u, _)| m == "PATCH" && *u == url)
        .map(|(_, _, b)| serde_json::from_str(&b.unwrap()).unwrap())
        .collect();
    assert_eq!(patches, vec![serde_json::json!({ "defaults": want })]);
}
