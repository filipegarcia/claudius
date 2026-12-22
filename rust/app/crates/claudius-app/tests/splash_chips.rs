//! The new-session splash's chips over the fixture shell (T07b2d): a fresh
//! tab shows `SplashScreen`'s four chips, and a click on one sends it as
//! the composer's own send would (`onPickExample` is `ChatSurface`'s
//! `handleSend`). macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::status::FixtureShellStatus;
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_chat::splash::FALLBACK_EXAMPLES;
use claudius_composer::SessionCall;
use claudius_composer::fixture::FixtureComposer;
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

/// The fixture shell on its chat route with a composer, on a new tab.
fn open(app: &mut TestAppContext) -> (Entity<Shell>, Arc<FixtureComposer>, &mut VisualTestContext) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let fixture = FixtureShellData::builtin();
    let status = FixtureShellStatus::new(fixture.clone());
    let data: Arc<dyn ShellData> = Arc::new(fixture);
    let src = FixtureTranscripts::builtin();
    let fx = FixtureComposer::builtin(src.clone(), None);
    let transcripts: Arc<dyn TranscriptSource> = src;
    let (shell, cx) = app.add_window_view(|window, cx| {
        let mut shell = Shell::with_transcripts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            window,
            cx,
        );
        shell.set_status_target(status, cx);
        shell
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    shell.update(cx, |s, cx| s.set_composer_target(fx.clone(), cx));
    settle(cx);
    shell.update(cx, |s, cx| s.update_state(cx, |st| st.new_tab()));
    settle(cx);
    (shell, fx, cx)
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

fn sends(fx: &FixtureComposer) -> Vec<String> {
    fx.calls()
        .into_iter()
        .filter_map(|(_, c)| match c {
            SessionCall::Send { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

#[test]
fn a_fresh_tabs_chip_is_sent_as_a_prompt() {
    let mut app = app();
    let (_shell, fx, cx) = open(&mut app);
    assert!(cx.debug_bounds("splash").is_some());
    for i in 0..4 {
        let sel: &'static str = format!("splash-example-{i}").leak();
        assert!(cx.debug_bounds(sel).is_some(), "{sel}");
    }
    assert!(sends(&fx).is_empty());
    let at = cx.debug_bounds("splash-example-3").unwrap();
    cx.simulate_click(at.center(), Modifiers::default());
    settle(cx);
    assert_eq!(sends(&fx), [FALLBACK_EXAMPLES[3]]);
}
