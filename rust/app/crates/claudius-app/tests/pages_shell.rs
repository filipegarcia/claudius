//! Every native page inside the full shell (U36), headless: the scenes
//! `examples/pages_shell_shots.rs` draws (`support/page_scenes.rs`), at the
//! default window and the narrowest, each drawn without a panic, its root
//! (the page's, or the dialog's) on screen with a size, no placeholder
//! card, and the page inside the window. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

#[path = "support/page_scenes.rs"]
mod page_scenes;

use std::sync::Arc;

use claudius_app::shell::{Appearance, Shell};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, TestDispatcher,
    VisualTestContext, WindowOptions, point, px, size,
};
use gpui_apple::AppleTextSystem;

use page_scenes::{Act, DEFAULT_SIZE, NARROW_SIZE, Scene};

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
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

fn bounds(cx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    cx.debug_bounds(s)
}

/// Opens the shell over `scene` in a `w` x `h` window and does its act.
fn open(
    app: &mut TestAppContext,
    scene: &Scene,
    (w, h): (f32, f32),
) -> (VisualTestContext, Entity<Shell>) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let fixtures = page_scenes::shell_fixtures(scene);
    let status = fixtures.status;
    let composer = fixtures.composer;
    let (handle, shell): (_, Entity<Shell>) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    Shell::with_transcripts(
                        fixtures.data,
                        fixtures.transcripts,
                        Appearance::Fixed(ThemeName::Dark),
                        window,
                        cx,
                    )
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(w), px(h)));
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            page_scenes::install(s, cx);
            page_scenes::install_chat(s, status, composer, cx);
        })
    });
    settle(&mut cx);
    cx.update(|_, cx| shell.update(cx, |s, cx| page_scenes::open(s, scene, cx)));
    settle(&mut cx);
    let narrow = w < 1024.;
    cx.update(|_, cx| shell.update(cx, |s, cx| page_scenes::act(s, scene, narrow, cx)));
    settle(&mut cx);
    (cx, shell)
}

fn check_all(window: (f32, f32)) {
    let (w, h) = window;
    for scene in page_scenes::scenes() {
        let mut app = app();
        let (mut cx, _shell) = open(&mut app, &scene, window);
        let label = format!("{} at {w} x {h}", scene.name);
        let root = bounds(&mut cx, &scene.root)
            .unwrap_or_else(|| panic!("{label}: `{}` isn't drawn", scene.root));
        assert!(
            root.size.width > px(0.) && root.size.height > px(0.),
            "{label}: `{}` is {:?}",
            scene.root,
            root.size
        );
        assert!(
            bounds(&mut cx, "placeholder").is_none(),
            "{label}: the placeholder card is drawn"
        );
        // The page (or dialog) starts inside the window and doesn't run
        // past its right edge.
        assert!(
            root.origin.x >= px(0.) && root.origin.y >= px(0.),
            "{label}: `{}` starts at {:?}",
            scene.root,
            root.origin
        );
        assert!(
            root.right() <= px(w + 0.5),
            "{label}: `{}` ends at {:?}",
            scene.root,
            root.right()
        );
    }
}

#[test]
fn every_page_draws_in_the_shell_at_the_default_size() {
    check_all(DEFAULT_SIZE);
}

#[test]
fn every_page_draws_in_the_shell_at_the_narrowest_size() {
    check_all(NARROW_SIZE);
}

/// Below `lg` the tile menu opens from the drawer and sits above it and its
/// backdrop (`z-index: 60` over `z-50` / `z-40`): a press on the menu, over
/// the drawer's rail or over the backdrop, lands on the menu, and the
/// drawer stays open, as in the TS.
#[test]
fn the_tile_menu_is_above_the_narrow_drawer() {
    let scene = page_scenes::scenes()
        .into_iter()
        .find(|s| s.act == Act::TileMenu)
        .unwrap();
    for over_rail in [true, false] {
        let mut app = app();
        let (mut cx, shell) = open(&mut app, &scene, NARROW_SIZE);
        assert!(cx.read(|cx| shell.read(cx).drawer_open()));
        let drawer = bounds(&mut cx, "workspace-drawer").expect("the drawer is open");
        let rename = bounds(&mut cx, "ws-menu-rename").expect("the menu is open");
        let at = if over_rail {
            point(rename.left() + px(8.), rename.center().y)
        } else {
            rename.center()
        };
        assert_eq!(drawer.contains(&at), over_rail, "{at:?} vs {drawer:?}");
        cx.simulate_click(at, Modifiers::none());
        settle(&mut cx);
        assert!(
            bounds(&mut cx, "ws-menu-rename-ok").is_some(),
            "the press at {at:?} missed the menu's Rename"
        );
        assert!(cx.read(|cx| shell.read(cx).drawer_open()));
    }
}

/// The Schedule scene reads the fixture's clock (U36d): mounted at
/// `DEMO_NOW` whatever the hour, all three session loops listed under the
/// header's "3 · 3 live", the same twenty minutes of the page's clocks
/// later (when a moving clock would have made both wake-ups stale).
#[test]
fn the_schedule_scene_reads_the_same_at_any_hour() {
    use claudius_schedule::fixture::DEMO_NOW;
    let scene = page_scenes::scenes()
        .into_iter()
        .find(|s| s.name == "schedule")
        .unwrap();
    let mut app = app();
    let (mut cx, shell) = open(&mut app, &scene, DEFAULT_SIZE);
    let loops = [
        "5f0c2a7e-91b4-4d0e-8a3c-2e6f1d9b7c40:c7f2",
        "a41d9c02-77e3-4b8f-9d10-3c5e8f2a6b11:toolu_2",
        "a41d9c02-77e3-4b8f-9d10-3c5e8f2a6b11:toolu_3",
    ];
    for minutes in [0, 20] {
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(minutes * 60));
        settle(&mut cx);
        let screen = cx.read(|cx| shell.read(cx).schedule_screen()).unwrap();
        let (now, header, listed) = cx.read(|cx| {
            let p = screen.read(cx).page().expect("the page is mounted");
            (
                (p.due_now, p.loops_now),
                claudius_schedule::types::header_count(p.jobs.len(), &p.loops),
                p.visible_loops().len(),
            )
        });
        assert_eq!(now, (DEMO_NOW, DEMO_NOW), "{minutes} min on");
        assert_eq!(header, "(3 \u{b7} 3 live)", "{minutes} min on");
        assert_eq!(listed, 3, "{minutes} min on");
        for k in loops {
            assert!(
                bounds(&mut cx, &format!("schedule-loop-{k}")).is_some(),
                "{minutes} min on: {k} isn't drawn"
            );
        }
    }
}

/// The chat scene draws both the status line and the composer inside the
/// full shell (U36e), at the default and narrowest window sizes.
#[test]
fn the_chat_scene_draws_status_line_and_composer() {
    let scene = page_scenes::scenes()
        .into_iter()
        .find(|s| s.name == "chat")
        .unwrap();
    for window in [DEFAULT_SIZE, NARROW_SIZE] {
        let (w, h) = window;
        let mut app = app();
        let (mut cx, shell) = open(&mut app, &scene, window);
        let label = format!("chat at {w} x {h}");
        assert!(
            cx.read(|cx| shell.read(cx).status_view().is_some()),
            "{label}: status_view not mounted"
        );
        assert!(
            cx.read(|cx| shell.read(cx).composer().is_some()),
            "{label}: composer not mounted"
        );
        let status = bounds(&mut cx, "status-line")
            .unwrap_or_else(|| panic!("{label}: `status-line` isn't drawn"));
        let composer = bounds(&mut cx, "composer")
            .unwrap_or_else(|| panic!("{label}: `composer` isn't drawn"));
        assert!(
            status.size.width > px(0.) && status.size.height > px(0.),
            "{label}: `status-line` is {:?}",
            status.size
        );
        assert!(
            composer.size.width > px(0.) && composer.size.height > px(0.),
            "{label}: `composer` is {:?}",
            composer.size
        );
        assert!(
            status.bottom() < composer.top(),
            "{label}: status line ({status:?}) should sit above composer ({composer:?})"
        );
        assert!(
            composer.bottom() <= px(h + 0.5),
            "{label}: composer ({composer:?}) runs past window bottom {h}"
        );
    }
}
