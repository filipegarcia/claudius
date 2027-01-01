//! A page's screen is made on its first visit (GP27): the start makes none
//! but the one it shows. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

#[path = "support/page_scenes.rs"]
mod page_scenes;

use std::sync::Arc;

use claudius_app::route::Route;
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

    for (route, page) in [(Route::Usage, "usage"), (Route::Settings, "settings")] {
        shell.update(&mut app, |s, cx| s.navigate(route, cx));
        app.run_until_parked();
        assert!(made(&app).contains(&page), "{page}");
    }
    assert_eq!(made(&app), ["settings", "usage"]);

    // What the start made before: all of them.
    let window = app.update(|cx| cx.windows()[0]);
    let start = std::time::Instant::now();
    app.update(|cx| {
        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |s, cx| s.make_all_pages(window, cx));
            })
            .unwrap();
    });
    eprintln!("{} pages: {:?}", made(&app).len(), start.elapsed());
    assert!(made(&app).len() > 10, "{:?}", made(&app));
}
