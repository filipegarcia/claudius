//! The update banner and modal in the shell (U30), over the fake updater
//! (claudius-updater's `FixtureOps`: no feed, disk, process or quit): the
//! banner is the shell's one updater's (no second `Updater`), drawn under
//! the title bar for an `available` status; its close button's version is
//! kept in the `LocalStore` and hides only that version on the next
//! launch; the modal over the shell calls check / download / apply; and
//! `/updater` lands on Settings' "Self-update" card, scrolled into view.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::Route;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_gpui_theme::ThemeName;
use claudius_self_update::UpdaterStatus;
use claudius_settings::Scope;
use claudius_settings::fixture::FixtureSettingsData;
use claudius_updater::changelog::FixtureChangelogData;
use claudius_updater::fixture::{self, Call, DEMO_LABEL, FixtureOps, available, staged};
use claudius_updater::{UPDATE_DISMISS_KEY, Updater};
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

/// The shell over `store`, with settings, the changelog and the updater,
/// in a window of `height` px.
fn open(app: &mut TestAppContext, ops: Arc<FixtureOps>, store: LocalStore, height: f32) -> Ui {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let shell_data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let (handle, shell) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    Shell::with_store(
                        shell_data,
                        Appearance::Fixed(ThemeName::Dark),
                        store,
                        window,
                        cx,
                    )
                })
            })
        })
        .unwrap();
    let updater = app.new(|_| Updater::new(ops.clone()));
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1440.), px(height)));
    let u = updater.clone();
    cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.set_settings_data(settings(), "/launch/dir".into(), cx);
            s.set_updater_changelog(Arc::new(FixtureChangelogData::demo()), cx);
            s.set_updater(u, cx);
        })
    });
    let mut ui = Ui {
        shell,
        updater,
        ops,
        cx,
    };
    ui.settle();
    ui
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

    fn bounds(&mut self, selector: &'static str) -> Option<gpui::Bounds<gpui::Pixels>> {
        self.cx.debug_bounds(selector)
    }

    fn drawn(&mut self, selector: &'static str) -> bool {
        self.bounds(selector).is_some()
    }

    fn click(&mut self, selector: &'static str) {
        let b = self
            .bounds(selector)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn status(&mut self) -> UpdaterStatus {
        let u = self.updater.clone();
        self.cx.update(|_, cx| u.read(cx).status().clone())
    }

    fn store_get(&mut self, key: &str) -> Option<String> {
        let shell = self.shell.clone();
        self.cx
            .update(|_, cx| shell.read(cx).store().get(key).map(str::to_owned))
    }

    fn open_url(&mut self, url: &str) {
        let shell = self.shell.clone();
        self.cx
            .update(|_, cx| shell.update(cx, |s, cx| s.open_url(url, cx)));
        self.settle();
    }
}

fn store_at(path: &Path) -> LocalStore {
    LocalStore::open(path.join("local-storage.json"))
}

#[test]
fn the_banner_is_the_shells_updaters_and_shows_an_available_update() {
    let app = &mut app();
    let ops = FixtureOps::armed();
    ops.push_check(available(DEMO_LABEL));
    let mut ui = open(app, ops, LocalStore::in_memory(), 900.);
    // The mount check found it: one check, one banner over that updater.
    assert_eq!(ui.ops.calls(), [Call::LaunchCheck, Call::Check]);
    assert_eq!(ui.status().kind(), "available");
    let (shell, u) = (ui.shell.clone(), ui.updater.clone());
    let same = ui.cx.update(|_, cx| {
        let banner = shell.read(cx).updater_banner().cloned().unwrap();
        banner.read(cx).updater().entity_id() == u.entity_id()
    });
    assert!(same);
    // Under the 32 px title bar, across the window.
    let b = ui.bounds("updater-banner-electron").expect("the banner");
    assert_eq!(b.top(), px(32.));
    assert_eq!(b.size.width, px(1440.));
    assert!(ui.drawn("updater-open-modal"));
    // Up to date: nothing.
    ui.ops.push_check(fixture::answer(UpdaterStatus::UpToDate {
        version: "0.3.327.0".into(),
    }));
    let u = ui.updater.clone();
    ui.cx.update(|_, cx| u.update(cx, |u, cx| u.check(cx)));
    ui.settle();
    assert!(!ui.drawn("updater-banner-electron"));
}

#[test]
fn a_dismissed_version_stays_hidden_on_the_next_launch_and_a_newer_one_shows() {
    let tmp = tempfile::tempdir().unwrap();
    {
        let app = &mut app();
        let ops = FixtureOps::armed();
        ops.push_check(fixture::answer(fixture::manual_download(DEMO_LABEL)));
        let mut ui = open(app, ops, store_at(tmp.path()), 900.);
        assert_eq!(ui.status().kind(), "manual-download");
        assert!(ui.drawn("updater-banner-electron-manual"));
        ui.click("updater-banner-dismiss");
        assert!(!ui.drawn("updater-banner-electron-manual"));
        assert_eq!(
            ui.store_get(UPDATE_DISMISS_KEY).as_deref(),
            Some(DEMO_LABEL)
        );
    }
    // The next launch reads it back.
    let stored = store_at(tmp.path());
    assert_eq!(stored.get(UPDATE_DISMISS_KEY), Some(DEMO_LABEL));
    let app = &mut app();
    let ops = FixtureOps::armed();
    ops.push_check(fixture::answer(fixture::manual_download(DEMO_LABEL)));
    let mut ui = open(app, ops, stored, 900.);
    assert_eq!(ui.status().kind(), "manual-download");
    assert!(!ui.drawn("updater-banner-electron-manual"));
    // A newer release has another key.
    ui.ops
        .push_check(fixture::answer(fixture::manual_download("0.3.331.0")));
    let u = ui.updater.clone();
    ui.cx.update(|_, cx| u.update(cx, |u, cx| u.check(cx)));
    ui.settle();
    assert!(ui.drawn("updater-banner-electron-manual"));
}

#[test]
fn the_modal_over_the_shell_calls_check_download_and_apply() {
    let app = &mut app();
    let ops = FixtureOps::armed();
    ops.push_check(fixture::answer(UpdaterStatus::Error {
        message: "spawn /bin/bash EACCES".into(),
    }));
    let mut ui = open(app, ops, LocalStore::in_memory(), 900.);
    assert_eq!(ui.status().kind(), "error");
    // The error strip's Retry checks.
    ui.ops.push_check(available(DEMO_LABEL));
    ui.click("updater-banner-retry");
    assert_eq!(ui.ops.calls().last(), Some(&Call::Check));
    assert_eq!(ui.status().kind(), "available");
    // The modal opens over the shell, with the "What's new" list.
    ui.click("updater-open-modal");
    assert!(ui.drawn("updater-update-modal"));
    assert!(ui.drawn("updater-whats-new"));
    assert!(ui.drawn("updater-changelog"));
    // Download hands back to the strip.
    ui.click("updater-start-download");
    assert_eq!(ui.ops.calls().last(), Some(&Call::Stage(DEMO_LABEL.into())));
    assert!(!ui.drawn("updater-update-modal"));
    assert_eq!(ui.status().kind(), "downloaded");
    // "Details", then "Restart now" in the modal applies.
    ui.click("updater-open-modal");
    ui.click("updater-restart-now");
    assert_eq!(
        ui.ops.calls().last(),
        Some(&Call::Apply(staged(DEMO_LABEL).app))
    );
}

#[test]
fn updater_lands_on_the_self_update_card_scrolled_into_view() {
    let app = &mut app();
    // A short window: the card is under the fold at the page's top.
    let mut ui = open(app, FixtureOps::armed(), LocalStore::in_memory(), 520.);
    ui.open_url("/settings");
    let scroll = ui.bounds("settings-scroll").expect("the page");
    let before = ui.bounds("updater-card").expect("the card");
    assert!(
        before.top() > scroll.bottom(),
        "the card starts off screen: {before:?} {scroll:?}"
    );
    ui.open_url("/updater");
    let shell = ui.shell.clone();
    let (route, hash) = ui.cx.update(|_, cx| {
        let s = shell.read(cx).state();
        (s.route().clone(), s.hash().map(str::to_owned))
    });
    assert_eq!(route, Route::Settings);
    assert_eq!(hash.as_deref(), Some("self-update"));
    let scroll = ui.bounds("settings-scroll").unwrap();
    let after = ui.bounds("updater-card").unwrap();
    assert!(
        (after.top() - scroll.top()).abs() < px(1.),
        "the card is at the page's top: {after:?} {scroll:?}"
    );
}
