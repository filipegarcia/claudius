//! The overlays' Tab trap over the real shell (U22h), under gpui-kit's
//! `Root` as the app's window has it: with the palette or the cheatsheet
//! open, Tab and Shift-Tab cycle through the overlay's own controls (its
//! field and the header's X) and never reach the composer behind it (before
//! U22h, Tab from the palette's field did); Escape closes it and gives the
//! focus back to the composer. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::overlays::OverlayKind;
use claudius_app::shell::{Appearance, Shell};
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_composer::fixture::FixtureComposer;
use claudius_gpui_theme::ThemeName;
use claudius_overlays::view::frame::CONTEXT;
use gpui::{
    AppContext as _, Entity, Focusable as _, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

/// The fixture shell on its chat route, with a composer, in a window whose
/// root is gpui-kit's `Root` (its Tab and Shift-Tab, and the focus trap).
fn open(app: &mut TestAppContext) -> (Entity<Shell>, VisualTestContext) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let src = FixtureTranscripts::builtin();
    let fx = FixtureComposer::builtin(src.clone(), None);
    let transcripts: Arc<dyn TranscriptSource> = src;
    let (handle, shell) = app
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
    cx.simulate_resize(size(px(1440.), px(900.)));
    shell.update(&mut cx, |s, cx| s.set_composer_target(fx, cx));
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

fn kind(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<OverlayKind> {
    cx.read(|cx| shell.read(cx).overlay_kind())
}

fn focus_composer(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        let c = shell.read(cx).composer().expect("the composer");
        let f = c.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    settle(cx);
}

fn composer_focused(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| {
        let c = shell.read(cx).composer().expect("the composer");
        c.read(cx).focus_handle(cx).is_focused(window)
    })
}

/// Whether the focus is inside the overlay's layer.
fn in_overlay(cx: &mut VisualTestContext) -> bool {
    cx.update(|window, _| window.context_stack().iter().any(|c| c.contains(CONTEXT)))
}

/// Whether the open overlay's own field (the palette's search, the
/// cheatsheet's filter) has the focus.
fn field_focused(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| {
        let s = shell.read(cx);
        let focus = match (s.command_palette(), s.help_overlay()) {
            (Some(p), _) => p.read(cx).focus(cx),
            (None, Some(h)) => h.read(cx).focus(cx),
            (None, None) => return false,
        };
        focus.is_focused(window)
    })
}

/// Tab and Shift-Tab, a few times each: the focus stays in the overlay,
/// cycling between its field and the header's X.
fn assert_trapped(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    assert!(field_focused(shell, cx), "the field has the focus on open");
    for (n, key) in ["tab", "tab", "tab", "shift-tab", "shift-tab", "shift-tab"]
        .iter()
        .enumerate()
    {
        keys(cx, key);
        assert!(in_overlay(cx), "{key} #{n}: still in the overlay");
        assert!(!composer_focused(shell, cx), "{key} #{n}: not the composer");
    }
    // Three Tabs then three Shift-Tabs over two stops: back on the field.
    assert!(field_focused(shell, cx));
    keys(cx, "tab");
    assert!(!field_focused(shell, cx), "Tab: the X");
    keys(cx, "tab");
    assert!(field_focused(shell, cx), "Tab wraps to the field");
}

#[test]
fn tab_stays_in_the_palette_and_escape_gives_the_composer_back() {
    let mut app = app();
    let (shell, mut cx) = open(&mut app);
    focus_composer(&shell, &mut cx);
    keys(&mut cx, "cmd-k");
    assert_eq!(kind(&shell, &mut cx), Some(OverlayKind::Palette));
    assert_trapped(&shell, &mut cx);
    keys(&mut cx, "escape");
    assert_eq!(kind(&shell, &mut cx), None);
    assert!(composer_focused(&shell, &mut cx), "after Escape");
}

#[test]
fn tab_stays_in_the_cheatsheet_and_escape_gives_the_composer_back() {
    let mut app = app();
    let (shell, mut cx) = open(&mut app);
    focus_composer(&shell, &mut cx);
    keys(&mut cx, "cmd-/");
    assert_eq!(kind(&shell, &mut cx), Some(OverlayKind::Cheatsheet));
    assert_trapped(&shell, &mut cx);
    // Escape from the X too.
    keys(&mut cx, "tab");
    assert!(!field_focused(&shell, &mut cx));
    keys(&mut cx, "escape");
    assert_eq!(kind(&shell, &mut cx), None);
    assert!(composer_focused(&shell, &mut cx), "after Escape");
}
