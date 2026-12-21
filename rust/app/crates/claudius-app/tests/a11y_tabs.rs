//! ARIA Tabs keyboard navigation on the session tab list (U22d4):
//! `ArrowRight` / `ArrowLeft` move focus between visible tabs (wrapping at
//! the ends), `Home` / `End` jump to the first / last visible tab, and
//! `Enter` / `Space` activate the focused tab. macOS (the CoreText text
//! system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::probe;
use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::nav;
use claudius_app::shell::{Appearance, Shell};
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Entity, KeyDownEvent, KeyUpEvent, Keystroke, TestAppContext, TestDispatcher,
    VisualTestContext, WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;

const PINNED: &str = "8c1f0b2e-5d4a-4f7e-9a61-2b3c4d5e6f70";
const RUNNING: &str = "3e9a7c41-0b2d-4e8f-8c6a-1d2e3f405162";
const NEEDS: &str = "b7d24f19-6c3e-4a5b-9d8e-7f6a5b4c3d2e";
const UNTITLED: &str = "51c0e8a3-9f7b-4d2c-a1e6-0b9c8d7e6f5a";
const LEAK: &str = "e2a96d07-4b1c-4f3e-8d5a-6c7b8a9f0e1d";
const NO_ROW: &str = "0f4b8c2a-7e6d-4c5b-9a3f-2e1d0c9b8a7f";

const ALL_TABS: [&str; 6] = [PINNED, RUNNING, NEEDS, UNTITLED, LEAK, NO_ROW];

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    probe::enable();
    cx
}

fn open(app: &mut TestAppContext, width: f32) -> (Entity<Shell>, VisualTestContext) {
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let transcripts: Arc<dyn TranscriptSource> = FixtureTranscripts::builtin();
    let (handle, shell): (_, Entity<Shell>) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    Shell::with_transcripts(
                        data,
                        transcripts,
                        Appearance::Fixed(ThemeName::Dark),
                        window,
                        cx,
                    )
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(width), px(900.)));
    settle(&mut cx);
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

fn keys(cx: &mut VisualTestContext, keys: &str) {
    cx.simulate_keystrokes(keys);
    settle(cx);
}

fn press(cx: &mut VisualTestContext, key: &'static str) {
    let keystroke = Keystroke::parse(key).unwrap();
    cx.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(KeyUpEvent { keystroke });
    settle(cx);
}

fn active_tab(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| {
        let s = shell.read(cx).state();
        let ws = s.active_workspace()?.id.clone();
        s.strip(&ws)?.active().map(str::to_owned)
    })
}

fn focused_tab(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|window, cx| shell.read(cx).focused_tab(window))
}

fn in_tabs(cx: &mut VisualTestContext) -> bool {
    cx.update(|window, _| {
        window
            .context_stack()
            .iter()
            .any(|c| c.contains(nav::SESSION_TABS_CONTEXT))
    })
}

fn tab_into_tabs(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    for _ in 0..60 {
        if focused_tab(shell, cx).is_some() {
            return;
        }
        keys(cx, "tab");
    }
    panic!("Tab never reached a session tab");
}

#[test]
fn arrow_keys_and_home_end_move_focus_across_tabs_and_wrap() {
    let mut app = app();
    let (shell, mut cx) = open(&mut app, 1440.);
    let cx = &mut cx;

    assert_eq!(active_tab(&shell, cx).as_deref(), Some(RUNNING));
    assert_eq!(focused_tab(&shell, cx), None);

    // Tab reaches the first visible tab (PINNED).
    tab_into_tabs(&shell, cx);
    assert_eq!(focused_tab(&shell, cx).as_deref(), Some(PINNED));
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(RUNNING));

    // ArrowRight walks every tab in order and wraps from the last back to the first.
    for expected in [RUNNING, NEEDS, UNTITLED, LEAK, NO_ROW, PINNED] {
        keys(cx, "right");
        assert_eq!(focused_tab(&shell, cx).as_deref(), Some(expected));
        assert_eq!(
            active_tab(&shell, cx).as_deref(),
            Some(RUNNING),
            "arrow navigation moves focus without changing the active tab"
        );
    }

    // ArrowLeft wraps from the first tab to the last, then steps backward.
    keys(cx, "left");
    assert_eq!(focused_tab(&shell, cx).as_deref(), Some(NO_ROW));
    keys(cx, "left");
    assert_eq!(focused_tab(&shell, cx).as_deref(), Some(LEAK));

    // Home jumps to the first tab; End jumps to the last tab.
    keys(cx, "home");
    assert_eq!(focused_tab(&shell, cx).as_deref(), Some(PINNED));
    keys(cx, "end");
    assert_eq!(focused_tab(&shell, cx).as_deref(), Some(NO_ROW));

    // Enter activates the focused tab.
    press(cx, "enter");
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(NO_ROW));
    assert_eq!(focused_tab(&shell, cx).as_deref(), Some(NO_ROW));

    // ArrowLeft + Space activates the previous tab.
    keys(cx, "left");
    assert_eq!(focused_tab(&shell, cx).as_deref(), Some(LEAK));
    press(cx, "space");
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(LEAK));
    assert_eq!(focused_tab(&shell, cx).as_deref(), Some(LEAK));
}

#[test]
fn arrow_keys_only_cycle_visible_tabs_when_overflow_hides_some() {
    let mut app = app();
    // U39 keeps all six tabs in the scroll strip, so 760 px no longer
    // hides any; 480 px leaves at least two outside the visible portion
    // (as `a11y_shell`'s overflow tests do).
    let (shell, mut cx) = open(&mut app, 480.);
    let cx = &mut cx;

    let hidden = cx.read(|cx| shell.read(cx).hidden_tabs().to_vec());
    assert!(!hidden.is_empty(), "narrow window has hidden tabs");
    let visible: Vec<&str> = ALL_TABS
        .iter()
        .copied()
        .filter(|id| !hidden.iter().any(|h| h == id))
        .collect();
    assert!(visible.len() >= 2, "expected at least 2 visible tabs");

    tab_into_tabs(&shell, cx);
    assert_eq!(focused_tab(&shell, cx).as_deref(), Some(visible[0]));

    // ArrowRight cycles through visible tabs only and wraps back to visible[0].
    for expected in visible.iter().skip(1).chain(std::iter::once(&visible[0])) {
        keys(cx, "right");
        assert_eq!(focused_tab(&shell, cx).as_deref(), Some(*expected));
    }

    // ArrowLeft wraps from the first visible tab to the last visible tab.
    let last = *visible.last().unwrap();
    keys(cx, "left");
    assert_eq!(focused_tab(&shell, cx).as_deref(), Some(last));

    // Home / End land on the first / last visible tab.
    keys(cx, "home");
    assert_eq!(focused_tab(&shell, cx).as_deref(), Some(visible[0]));
    keys(cx, "end");
    assert_eq!(focused_tab(&shell, cx).as_deref(), Some(last));
}

#[test]
fn arrow_keys_ignore_modified_chords_and_non_tab_controls() {
    let mut app = app();
    let (shell, mut cx) = open(&mut app, 1440.);
    let cx = &mut cx;

    tab_into_tabs(&shell, cx);
    assert_eq!(focused_tab(&shell, cx).as_deref(), Some(PINNED));

    // Modified arrow / home / end chords are ignored by the tab list.
    for chord in ["shift-right", "alt-right", "ctrl-right", "shift-end"] {
        keys(cx, chord);
        assert_eq!(
            focused_tab(&shell, cx).as_deref(),
            Some(PINNED),
            "{chord} should not move tab focus"
        );
    }

    // Move to RUNNING (non-compact, has pin & close buttons), then Tab onto its pin button.
    keys(cx, "right");
    assert_eq!(focused_tab(&shell, cx).as_deref(), Some(RUNNING));
    keys(cx, "tab");
    assert!(in_tabs(cx), "focus is still inside the session tabs strip");
    assert_eq!(
        focused_tab(&shell, cx),
        None,
        "focus moved from the tab to its pin button"
    );

    // Arrow keys on a non-tab button inside the strip do not hijack focus back to a tab.
    for key in ["right", "left", "home", "end"] {
        keys(cx, key);
        assert_eq!(focused_tab(&shell, cx), None, "{key} on non-tab button");
    }
}
