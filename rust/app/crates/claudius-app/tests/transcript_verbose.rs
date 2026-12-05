//! The transcript follows the page's verbosity (U09k): `MessageList`'s
//! `verbose={effectiveVerbose}` (ChatSurface.tsx:2739), where
//! `effectiveVerbose = isFocus ? "ultra-compact" : verbose.verbose`
//! (:420). Over the fixture shell: a level picked in the status line's
//! selector reaches the shown transcript, focus and zen force
//! ultra-compact without touching the stored level, and leaving focus
//! restores it; without a status line the transcript reads the route
//! workspace's cached level. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::nav::FocusLevel;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::status::{FixtureShellStatus, effective_verbose};
use claudius_app::store::LocalStore;
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_chat::verbose::Verbose;
use claudius_gpui_theme::ThemeName;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;

#[test]
fn focus_and_zen_force_ultra_compact_over_the_level() {
    // `isFocus` is true for "focus" and "zen" (useFocusMode.ts).
    for level in Verbose::ALL {
        assert_eq!(effective_verbose(FocusLevel::Off, level), level);
        assert_eq!(
            effective_verbose(FocusLevel::Focus, level),
            Verbose::UltraCompact
        );
        assert_eq!(
            effective_verbose(FocusLevel::Zen, level),
            Verbose::UltraCompact
        );
    }
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

/// The fixture shell on its chat route over `store`, with the fixture's
/// status line when `status` (else none).
fn open(
    app: &mut TestAppContext,
    store: LocalStore,
    status: bool,
) -> (Entity<Shell>, &mut VisualTestContext) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let fixture = FixtureShellData::builtin();
    let target = FixtureShellStatus::new(fixture.snapshot());
    let data: Arc<dyn ShellData> = Arc::new(fixture);
    let transcripts: Arc<dyn TranscriptSource> = FixtureTranscripts::builtin();
    let (shell, cx) = app.add_window_view(|window, cx| {
        let mut shell = Shell::with_parts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            store,
            window,
            cx,
        );
        if status {
            shell.set_status_target(target, cx);
        }
        shell
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    settle(cx);
    (shell, cx)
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

fn click(cx: &mut VisualTestContext, selector: &str) {
    let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    let b = cx
        .debug_bounds(s)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

/// The shown transcript's level.
fn transcript(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Verbose {
    cx.read(|cx| {
        let s = shell.read(cx);
        let tab = s.chat_tab().expect("a shown tab");
        s.chat_view(&tab)
            .expect("its transcript")
            .read(cx)
            .verbose()
    })
}

/// The status line's (the stored) level.
fn stored(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Verbose {
    cx.read(|cx| {
        shell
            .read(cx)
            .status_view()
            .unwrap()
            .read(cx)
            .verbose_level()
    })
}

fn focus(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> FocusLevel {
    cx.read(|cx| shell.read(cx).state().focus())
}

fn workspace(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> String {
    cx.read(|cx| {
        shell
            .read(cx)
            .state()
            .route()
            .workspace()
            .expect("a workspace route")
            .to_owned()
    })
}

#[test]
fn the_transcript_follows_the_selector_and_focus() {
    let mut app = app();
    let (shell, cx) = open(&mut app, LocalStore::in_memory(), true);
    assert_eq!(transcript(&shell, cx), stored(&shell, cx));
    // A pick reaches the transcript at once.
    for level in [Verbose::Verbose, Verbose::Compact, Verbose::UltraVerbose] {
        click(cx, "verbose-selector");
        click(cx, &format!("verbose-option-{}", level.id()));
        assert_eq!(stored(&shell, cx), level);
        assert_eq!(transcript(&shell, cx), level);
    }
    // Focus: ultra-compact, the stored level untouched.
    click(cx, "focus-toggle");
    assert_eq!(focus(&shell, cx), FocusLevel::Focus);
    assert_eq!(transcript(&shell, cx), Verbose::UltraCompact);
    assert_eq!(stored(&shell, cx), Verbose::UltraVerbose);
    // A pick under focus is stored, the transcript stays ultra-compact.
    click(cx, "verbose-selector");
    click(cx, "verbose-option-verbose");
    assert_eq!(stored(&shell, cx), Verbose::Verbose);
    assert_eq!(transcript(&shell, cx), Verbose::UltraCompact);
    // Zen too.
    click(cx, "focus-toggle");
    assert_eq!(focus(&shell, cx), FocusLevel::Zen);
    assert_eq!(transcript(&shell, cx), Verbose::UltraCompact);
    // Off restores the stored level.
    click(cx, "focus-toggle");
    assert_eq!(focus(&shell, cx), FocusLevel::Off);
    assert_eq!(transcript(&shell, cx), Verbose::Verbose);
}

#[test]
fn a_tab_shown_later_draws_at_the_level() {
    let mut app = app();
    let (shell, cx) = open(&mut app, LocalStore::in_memory(), true);
    click(cx, "verbose-selector");
    click(cx, "verbose-option-compact");
    click(cx, "focus-toggle");
    // Another session from the picker: its new view starts at the
    // effective level.
    let first = cx.read(|cx| shell.read(cx).chat_tab()).unwrap();
    click(cx, "session-picker-button");
    let other = cx.read(|cx| {
        shell
            .read(cx)
            .status_view()
            .unwrap()
            .read(cx)
            .session_rows()
            .into_iter()
            .map(|r| r.id)
            .find(|id| *id != first)
            .expect("another session")
    });
    click(cx, &format!("session-picker-option-{other}"));
    assert_eq!(cx.read(|cx| shell.read(cx).chat_tab()), Some(other));
    assert_eq!(transcript(&shell, cx), Verbose::UltraCompact);
    click(cx, "focus-toggle");
    click(cx, "focus-toggle");
    assert_eq!(transcript(&shell, cx), Verbose::Compact);
}

#[test]
fn without_a_status_line_the_transcript_reads_the_cached_level() {
    // `useVerbose`'s first read (`readCache(workspaceId) ??
    // DEFAULT_VERBOSE`).
    let mut app = app();
    let (shell, cx) = open(&mut app, LocalStore::in_memory(), false);
    assert!(cx.read(|cx| shell.read(cx).status_view()).is_none());
    assert_eq!(transcript(&shell, cx), Verbose::Normal);
    let ws = workspace(&shell, cx);
    let mut store = LocalStore::in_memory();
    store.set(&format!("claudius.verbose.{ws}"), "ultra-verbose");
    let mut app2 = self::app();
    let (shell2, cx2) = open(&mut app2, store, false);
    assert_eq!(transcript(&shell2, cx2), Verbose::UltraVerbose);
    // Focus from the store: ultra-compact.
    let mut store = LocalStore::in_memory();
    store.set(&format!("claudius.verbose.{ws}"), "ultra-verbose");
    store.set_focus(FocusLevel::Focus);
    let mut app3 = self::app();
    let (shell3, cx3) = open(&mut app3, store, false);
    assert_eq!(focus(&shell3, cx3), FocusLevel::Focus);
    assert_eq!(transcript(&shell3, cx3), Verbose::UltraCompact);
}
