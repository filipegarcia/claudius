//! A page's screen is made on its first visit (GP27): the start makes none
//! but the one it shows. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

#[path = "support/page_scenes.rs"]
mod page_scenes;

use std::sync::Arc;

use claudius_app::sessions::fixture::FixtureSessionsData;
use claudius_app::shell::{Appearance, open_main_window};
use claudius_app::store::LocalStore;
use claudius_gpui_theme::ThemeName;
use gpui::{TestAppContext, TestDispatcher};
use gpui_apple::AppleTextSystem;

#[test]
fn the_start_makes_no_page_and_a_visit_makes_its_own() {
    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    let scenes = page_scenes::scenes();
    let fixtures = page_scenes::shell_fixtures(&scenes[0]);
    let shell = app.update(|cx| {
        claudius_app::init(ThemeName::Dark, cx);
        let shell = open_main_window(
            fixtures.data,
            fixtures.transcripts,
            Arc::new(FixtureSessionsData::builtin()),
            Appearance::Fixed(ThemeName::Dark),
            LocalStore::in_memory(),
            cx,
        )
        .unwrap();
        shell.update(cx, page_scenes::install);
        shell
    });
    app.run_until_parked();
    let made = |app: &TestAppContext| app.read(|cx| shell.read(cx).pages_made());
    assert_eq!(made(&app), Vec::<&str>::new());

    let id = page_scenes::W1;
    let mut want = vec![];
    for (path, page) in [
        ("/usage".to_string(), "usage"),
        ("/settings".into(), "settings"),
        ("/plugins".into(), "plugins"),
        ("/release-notes".into(), "release notes"),
        ("/doctor?section=prompt-audit".into(), "doctor"),
        (format!("/{id}/agents"), "agents"),
        (format!("/{id}/assets"), "assets"),
        (format!("/{id}/hooks"), "hooks"),
        (format!("/{id}/keybindings"), "keybindings"),
        (format!("/{id}/memory"), "memory"),
        (format!("/{id}/permissions"), "permissions"),
        (format!("/{id}/schedule"), "schedule"),
        (format!("/{id}/sessions"), "sessions"),
        (format!("/{id}/skills"), "skills"),
        (format!("/{id}/workspace"), "workspace"),
    ] {
        shell.update(&mut app, |s, cx| s.open_url(&path, cx));
        app.run_until_parked();
        want.push(page);
        want.sort();
        assert_eq!(made(&app), want, "after {path}");
    }
}
