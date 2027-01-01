//! The native updater in the shell (U19f), over the fake updater
//! (claudius-updater's `FixtureOps`: no feed, disk, process or quit): the
//! shell runs the mount check once when it gets the updater (the first
//! window's), the Settings page draws the "Self-update" card from that same
//! updater whichever of the two the shell got first, its buttons reach the
//! updater, and "Open updater" goes to `/updater`, which redirects to the
//! card (U30). macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::collections::HashMap;
use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::Route;
use claudius_app::shell::{Appearance, Shell};
use claudius_gpui_theme::ThemeName;
use claudius_self_update::UpdaterStatus;
use claudius_settings::Scope;
use claudius_settings::fixture::FixtureSettingsData;
use claudius_updater::Updater;
use claudius_updater::fixture::{self, Call, DEMO_LABEL, FixtureOps, available};
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

struct Ui {
    shell: Entity<Shell>,
    updater: Entity<Updater>,
    ops: Arc<FixtureOps>,
    cx: VisualTestContext,
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

fn settings() -> Arc<FixtureSettingsData> {
    Arc::new(FixtureSettingsData::new(HashMap::from([
        (Scope::User, json!({ "model": "opus" })),
        (Scope::Project, json!({})),
        (Scope::Local, json!({})),
    ])))
}

/// The shell with settings and the updater, in either order.
fn open(app: &mut TestAppContext, ops: Arc<FixtureOps>, updater_first: bool) -> Ui {
    open_in(app, ops, updater_first, ThemeName::Dark)
}

fn open_in(
    app: &mut TestAppContext,
    ops: Arc<FixtureOps>,
    updater_first: bool,
    theme: ThemeName,
) -> Ui {
    let mut ui = start(app, ops, updater_first, theme);
    ui.settle();
    let shell = ui.shell.clone();
    ui.cx
        .update(|_, cx| shell.update(cx, |s, cx| s.navigate(Route::Settings, cx)));
    ui.settle();
    ui
}

/// The shell given both, before any frame is drawn.
fn start(
    app: &mut TestAppContext,
    ops: Arc<FixtureOps>,
    updater_first: bool,
    theme: ThemeName,
) -> Ui {
    app.update(|cx| claudius_app::init(theme, cx));
    let shell_data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let (handle, shell) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Shell::new(shell_data, Appearance::Fixed(theme), window, cx))
            })
        })
        .unwrap();
    let updater = app.new(|_| Updater::new(ops.clone()));
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1440.), px(4000.)));
    let u = updater.clone();
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            if updater_first {
                s.set_updater(u, cx);
                s.set_settings_data(settings(), "/launch/dir".into(), cx);
            } else {
                s.set_settings_data(settings(), "/launch/dir".into(), cx);
                s.set_updater(u, cx);
            }
        })
    });
    cx.update(|window, cx| shell.update(cx, |s, cx| s.make_all_pages(window, cx)));
    Ui {
        shell,
        updater,
        ops,
        cx,
    }
}

impl Ui {
    fn settle(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        self.cx.run_until_parked();
    }

    fn drawn(&mut self, selector: &'static str) -> bool {
        self.cx.debug_bounds(selector).is_some()
    }

    fn click(&mut self, selector: &'static str) {
        let b = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn status(&mut self) -> UpdaterStatus {
        let u = self.updater.clone();
        self.cx.update(|_, cx| u.read(cx).status().clone())
    }

    fn route(&mut self) -> Route {
        let shell = self.shell.clone();
        self.cx
            .update(|_, cx| shell.read(cx).state().route().clone())
    }

    /// Whether the Settings page's card shows the shell's updater.
    fn card_shows_the_updater(&mut self) -> bool {
        let shell = self.shell.clone();
        let u = self.updater.clone();
        self.cx.update(|_, cx| {
            let screen = shell.read(cx).settings_screen().cloned().unwrap();
            let card = screen.read(cx).updater_card().clone();
            card.read(cx)
                .updater()
                .is_some_and(|x| x.entity_id() == u.entity_id())
        })
    }
}

#[test]
fn the_shell_checks_once_and_settings_shows_its_updater() {
    for updater_first in [false, true] {
        let app = &mut app();
        let mut ui = open(app, FixtureOps::armed(), updater_first);
        // The mount check: the first window's, once.
        assert_eq!(ui.ops.calls(), [Call::LaunchCheck, Call::Check]);
        let mounted = ui.cx.update(|_, cx| ui.updater.read(cx).mounted());
        assert!(mounted);
        assert!(
            ui.card_shows_the_updater(),
            "updater first: {updater_first}"
        );
        assert!(ui.drawn("updater-card"));
        assert!(ui.drawn("updater-icon-CheckCircle2"));
        assert!(ui.drawn("electron-update-check"));
        // Giving the shell the same updater again doesn't check again.
        let (shell, u) = (ui.shell.clone(), ui.updater.clone());
        ui.cx
            .update(|_, cx| shell.update(cx, |s, cx| s.set_updater(u, cx)));
        ui.settle();
        assert_eq!(ui.ops.calls(), [Call::LaunchCheck, Call::Check]);
    }
}

#[test]
fn settings_has_the_updater_as_soon_as_the_shell_does() {
    // `set_updater` hands it over itself: no frame is drawn in between.
    let app = &mut app();
    let mut ui = start(app, FixtureOps::armed(), false, ThemeName::Dark);
    assert!(ui.card_shows_the_updater());
}

#[test]
fn the_settings_card_drives_the_updater() {
    let app = &mut app();
    let ops = FixtureOps::armed();
    ops.push_check(available(DEMO_LABEL));
    let mut ui = open(app, ops, false);
    assert!(ui.drawn("electron-update-start-download"));
    ui.click("electron-update-start-download");
    assert_eq!(ui.ops.calls().last(), Some(&Call::Stage(DEMO_LABEL.into())));
    assert!(ui.drawn("electron-update-install"));
    ui.click("electron-update-install");
    assert_eq!(
        ui.ops.calls().last(),
        Some(&Call::Apply(fixture::staged(DEMO_LABEL).app))
    );
    let quitting = ui.cx.update(|_, cx| ui.updater.read(cx).quitting());
    assert!(quitting);
    ui.ops.push_check(fixture::answer(UpdaterStatus::Offline {
        message: "x".into(),
    }));
    ui.click("electron-update-check");
    assert_eq!(ui.ops.calls().last(), Some(&Call::Check));
    assert!(matches!(ui.status(), UpdaterStatus::Offline { .. }));
    assert!(ui.drawn("updater-icon-WifiOff"));
}

#[test]
fn open_updater_lands_on_the_self_update_card() {
    // `/updater` redirects to `/settings#self-update` (U30): the card's
    // own link stays on the page, its fragment the card's.
    let app = &mut app();
    let mut ui = open(app, FixtureOps::armed(), false);
    assert_eq!(ui.route(), Route::Settings);
    ui.click("updater-open");
    assert_eq!(ui.route(), Route::Settings);
    let shell = ui.shell.clone();
    let hash = ui
        .cx
        .update(|_, cx| shell.read(cx).state().hash().map(str::to_owned));
    assert_eq!(hash.as_deref(), Some("self-update"));
}

#[test]
fn unarmed_the_card_reads_not_checked_yet() {
    let app = &mut app();
    let mut ui = open_in(app, FixtureOps::unarmed(), false, ThemeName::Light);
    // The card follows the shell's palette, as the page does.
    let shell = ui.shell.clone();
    let theme = ui.cx.update(|_, cx| {
        let screen = shell.read(cx).settings_screen().cloned().unwrap();
        let card = screen.read(cx).updater_card().clone();
        card.read(cx).theme()
    });
    assert_eq!(theme, ThemeName::Light);
    assert!(ui.ops.calls().is_empty());
    assert_eq!(ui.status(), UpdaterStatus::Idle);
    assert!(ui.drawn("updater-icon-RefreshCw"));
    ui.click("electron-update-check");
    assert!(ui.ops.calls().is_empty());
    assert_eq!(ui.status(), UpdaterStatus::Idle);
}
