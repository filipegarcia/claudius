//! The banner and the update modal in a headless window (`TestAppContext`,
//! CoreText) over the fake updater (U30): the strip appears for an
//! `available` status, its buttons and the modal's call the updater
//! (check, download, apply, the App Management link), Download hands the
//! flow back to the strip, the close buttons hide what they say (the
//! version reported to the host), Escape closes only while nothing runs,
//! and the "What's new" list loads once per version, a failure again on
//! the next open. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::{Role, probe};
use claudius_gpui_theme::ThemeName;
use claudius_self_update::{CheckResult, ReleaseFile, UpdaterStatus};
use claudius_updater::changelog::{ChangelogState, FixtureChangelogData, demo};
use claudius_updater::fixture::{self, Call, DEMO_LABEL, FixtureOps, available, staged};
use claudius_updater::{BannerEvent, Updater, UpdaterBanner};
use gpui::{
    AppContext as _, Context, Entity, IntoElement, Modifiers, ParentElement as _, Render,
    Styled as _, TestAppContext, TestDispatcher, VisualTestContext, Window, WindowOptions, div, px,
    size,
};
use gpui_apple::AppleTextSystem;

/// The running build in these tests.
const CURRENT: &str = "0.3.327.0";

/// What app/layout.tsx stacks: the strip, then (in the `z-50` layer) the
/// modal while it is drawn.
struct Host {
    banner: Entity<UpdaterBanner>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let modal = self.banner.read(cx).modal(cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.banner.clone())
            .child(div().flex_1())
            .children(modal)
    }
}

struct Ui {
    banner: Entity<UpdaterBanner>,
    updater: Entity<Updater>,
    ops: Arc<FixtureOps>,
    data: Arc<FixtureChangelogData>,
    events: Arc<Mutex<Vec<BannerEvent>>>,
    cx: VisualTestContext,
}

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
        claudius_overlays::bind(cx);
    });
    cx
}

fn open(app: &mut TestAppContext, ops: Arc<FixtureOps>, dismissed: Option<&str>) -> Ui {
    probe::enable();
    let updater = app.new(|_| Updater::new(ops.clone()));
    let data = Arc::new(FixtureChangelogData::demo());
    let u = updater.clone();
    let d = data.clone();
    let dismissed = dismissed.map(str::to_owned);
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                let banner = cx.new(|cx| {
                    let mut b = UpdaterBanner::new(u, CURRENT, dismissed, ThemeName::Dark, cx);
                    b.set_changelog_data(d, cx);
                    b
                });
                cx.new(|_| Host { banner })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1200.), px(900.)));
    let banner = cx.update(|_, cx| host.read(cx).banner.clone());
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&banner, move |_, ev: &BannerEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
    });
    let mut ui = Ui {
        banner,
        updater,
        ops,
        data,
        events,
        cx,
    };
    ui.settle();
    ui
}

impl Drop for Ui {
    fn drop(&mut self) {
        self.cx.update(|window, _| window.remove_window());
        self.cx.run_until_parked();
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

    fn drawn(&mut self, selector: &str) -> bool {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx.debug_bounds(s).is_some()
    }

    fn click(&mut self, selector: &str) {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let b = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn act(&mut self, f: impl FnOnce(&mut Updater, &mut gpui::Context<Updater>)) {
        let u = self.updater.clone();
        self.cx.update(|_, cx| u.update(cx, f));
        self.settle();
    }

    fn status(&mut self) -> UpdaterStatus {
        let u = self.updater.clone();
        self.cx.update(|_, cx| u.read(cx).status().clone())
    }

    fn modal_drawn(&mut self) -> bool {
        self.drawn("updater-update-modal")
    }

    fn changelog(&mut self) -> Option<ChangelogState> {
        let b = self.banner.clone();
        self.cx.update(|_, cx| b.read(cx).changelog())
    }

    fn events(&self) -> Vec<BannerEvent> {
        self.events.lock().unwrap().clone()
    }

    /// A check that finds [`DEMO_LABEL`] (its zip `size` bytes).
    fn find_update(&mut self, size: Option<u64>) {
        let mut found: CheckResult = available(DEMO_LABEL);
        if let Some(t) = found.update.as_mut() {
            let zip = ReleaseFile {
                size,
                ..t.zip.clone().unwrap()
            };
            t.files = vec![zip.clone()];
            t.zip = Some(zip);
        }
        self.ops.push_check(found);
        self.act(|u, cx| u.mount(cx));
        assert_eq!(self.status().kind(), "available");
    }

    fn node(&mut self, id: &str) -> Option<(Option<Role>, Option<String>)> {
        self.cx.update(|window, _| {
            probe::find(window, id).map(|s| (s.role(), s.name().map(str::to_owned)))
        })
    }
}

#[test]
fn nothing_shows_until_an_update_is_found() {
    let app = &mut app();
    let mut ui = open(app, FixtureOps::armed(), None);
    assert!(!ui.drawn("updater-banner-electron"));
    ui.act(|u, cx| u.mount(cx));
    assert_eq!(ui.status().kind(), "up-to-date");
    assert!(!ui.drawn("updater-banner-electron"));
}

#[test]
fn the_banner_appears_for_an_available_update() {
    let app = &mut app();
    let mut ui = open(app, FixtureOps::armed(), None);
    ui.find_update(None);
    assert!(ui.drawn("updater-banner-electron"));
    assert!(ui.drawn("updater-banner-state-available"));
    assert!(ui.drawn("updater-open-modal"));
    assert!(!ui.drawn("updater-banner-progress"));
    assert_eq!(
        ui.node("updater-open-modal"),
        Some((Some(Role::Button), Some("View update".into())))
    );
    assert!(!ui.modal_drawn());
}

#[test]
fn the_modal_downloads_and_hands_back_to_the_strip_then_restarts() {
    let app = &mut app();
    let mut ui = open(app, FixtureOps::armed(), None);
    ui.find_update(Some(370 << 20));
    ui.click("updater-open-modal");
    assert!(ui.modal_drawn());
    assert!(ui.drawn("updater-start-download"));
    assert!(ui.drawn("updater-modal-close"));
    assert!(ui.drawn("updater-step-download-pending"));
    // "Download in background": the stage starts and the modal closes.
    ui.ops.hold();
    ui.click("updater-start-download");
    assert_eq!(ui.ops.calls().last(), Some(&Call::Stage(DEMO_LABEL.into())));
    assert!(!ui.modal_drawn());
    // The strip fills (the fixture's stage sends 0% then 42%, then
    // installing, before the held end).
    assert_eq!(ui.status().kind(), "installing");
    assert!(ui.drawn("updater-banner-state-installing"));
    assert!(ui.drawn("updater-banner-progress"));
    // "View progress" shows the steps; only the background button.
    ui.click("updater-open-modal");
    assert!(ui.modal_drawn());
    assert!(ui.drawn("updater-step-download-done"));
    assert!(ui.drawn("updater-step-install-active"));
    assert!(!ui.drawn("updater-start-download"));
    // Busy: Escape doesn't close.
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    assert!(ui.modal_drawn());
    ui.ops.release();
    ui.settle();
    assert_eq!(ui.status().kind(), "downloaded");
    assert!(ui.drawn("updater-restart-now"));
    assert!(ui.drawn("updater-step-restart-done"));
    ui.click("updater-restart-now");
    assert_eq!(
        ui.ops.calls().last(),
        Some(&Call::Apply(staged(DEMO_LABEL).app))
    );
    let quitting = ui.cx.update(|_, cx| ui.updater.read(cx).quitting());
    assert!(quitting);
}

#[test]
fn the_strip_restarts_and_closes_the_modal_on_its_own() {
    let app = &mut app();
    let mut ui = open(app, FixtureOps::armed(), None);
    ui.find_update(None);
    ui.act(|u, cx| u.download(cx));
    assert_eq!(ui.status().kind(), "downloaded");
    assert!(ui.drawn("updater-banner-state-downloaded"));
    // "Details", then "Later" closes.
    ui.click("updater-open-modal");
    assert!(ui.modal_drawn());
    ui.click("updater-modal-close");
    assert!(!ui.modal_drawn());
    // Escape closes too, now that nothing runs.
    ui.click("updater-open-modal");
    assert!(ui.modal_drawn());
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    assert!(!ui.modal_drawn());
    ui.click("updater-banner-restart");
    assert_eq!(
        ui.ops.calls().last(),
        Some(&Call::Apply(staged(DEMO_LABEL).app))
    );
}

#[test]
fn the_error_banners_retry_and_open_app_management() {
    let app = &mut app();
    let mut ui = open(app, FixtureOps::armed(), None);
    ui.ops.set_launch(Some(UpdaterStatus::BlockedAppManagement {
        message: "the swap didn't take".into(),
    }));
    ui.act(|u, cx| u.mount(cx));
    assert!(ui.drawn("updater-banner-electron-blocked"));
    ui.click("updater-banner-app-management");
    assert_eq!(
        ui.ops.calls().last(),
        Some(&Call::OpenAppManagementSettings)
    );
    ui.ops.push_check(fixture::answer(UpdaterStatus::Error {
        message: "spawn /bin/bash EACCES".into(),
    }));
    ui.click("updater-banner-retry");
    assert_eq!(ui.ops.calls().last(), Some(&Call::Check));
    assert_eq!(ui.status().kind(), "error");
    assert!(ui.drawn("updater-banner-electron"));
    assert!(ui.drawn("updater-banner-detail"));
    // `hidden sm:inline` (GF586).
    ui.cx.simulate_resize(size(px(617.), px(900.)));
    ui.settle();
    assert!(!ui.drawn("updater-banner-detail"));
    ui.cx.simulate_resize(size(px(1200.), px(900.)));
    ui.settle();
    // Its close hides this message for the launch, nothing stored.
    ui.click("updater-banner-dismiss");
    assert!(!ui.drawn("updater-banner-electron"));
    assert!(ui.events().is_empty());
}

#[test]
fn closing_manual_download_reports_the_version() {
    let app = &mut app();
    let mut ui = open(app, FixtureOps::armed(), None);
    ui.find_update(None);
    ui.ops
        .set_stage(vec![UpdaterStatus::Downloading { percent: 0 }], false);
    ui.act(|u, cx| u.download(cx));
    assert_eq!(ui.status().kind(), "manual-download");
    assert!(ui.drawn("updater-banner-electron-manual"));
    assert_eq!(
        ui.node("updater-banner-dismiss"),
        Some((
            Some(Role::Button),
            Some("Dismiss until a newer version is available".into())
        ))
    );
    ui.click("updater-banner-dismiss");
    assert!(!ui.drawn("updater-banner-electron-manual"));
    assert_eq!(
        ui.events(),
        [BannerEvent::DismissVersion(DEMO_LABEL.into())]
    );
}

#[test]
fn a_stored_dismissal_hides_only_that_version() {
    let app = &mut app();
    let mut ui = open(app, FixtureOps::armed(), Some(DEMO_LABEL));
    ui.ops
        .push_check(fixture::answer(fixture::manual_download(DEMO_LABEL)));
    ui.act(|u, cx| u.mount(cx));
    assert_eq!(ui.status().kind(), "manual-download");
    assert!(!ui.drawn("updater-banner-electron-manual"));
    ui.ops
        .push_check(fixture::answer(fixture::manual_download("0.3.331.0")));
    ui.act(|u, cx| u.check(cx));
    assert!(ui.drawn("updater-banner-electron-manual"));
}

#[test]
fn whats_new_loads_once_per_version_and_retries_a_failure() {
    let app = &mut app();
    let mut ui = open(app, FixtureOps::armed(), None);
    ui.find_update(None);
    // Nothing is fetched until the modal opens.
    assert!(ui.data.calls().is_empty());
    let tx = ui.data.defer();
    ui.click("updater-open-modal");
    assert_eq!(ui.changelog(), Some(ChangelogState::Loading));
    assert!(ui.drawn("updater-changelog-loading"));
    assert_eq!(
        ui.data.calls(),
        [(CURRENT.to_owned(), DEMO_LABEL.to_owned())]
    );
    tx.send(Err("502".into())).unwrap();
    ui.settle();
    assert_eq!(ui.changelog(), Some(ChangelogState::Unavailable));
    assert!(ui.drawn("updater-changelog-unavailable"));
    ui.click("updater-changelog-releases");
    assert_eq!(
        ui.events(),
        [BannerEvent::External(
            "https://github.com/filipegarcia/claudius/releases".into()
        )]
    );
    // Reopening asks again; the answer is kept from then on.
    ui.click("updater-modal-close");
    ui.click("updater-open-modal");
    assert_eq!(ui.data.calls().len(), 2);
    let ready = Some(ChangelogState::Ready(demo("0.3.352.0", "0.3.360.0")));
    assert_eq!(ui.changelog(), ready);
    assert!(ui.drawn("updater-changelog"));
    assert!(ui.drawn("changelog-entry-1a2b3c4d"));
    assert!(ui.drawn("updater-changelog-hidden"));
    ui.click("updater-changelog-diff");
    assert_eq!(
        ui.events().last(),
        Some(&BannerEvent::External(
            "https://github.com/filipegarcia/claudius/compare/v0.3.352.0...v0.3.360.0".into()
        ))
    );
    ui.click("updater-modal-close");
    ui.click("updater-open-modal");
    assert_eq!(ui.data.calls().len(), 2);
}

#[test]
fn no_list_for_the_running_version() {
    let app = &mut app();
    let mut ui = open(app, FixtureOps::armed(), None);
    ui.ops.push_check(available(CURRENT));
    ui.act(|u, cx| u.mount(cx));
    ui.click("updater-open-modal");
    assert!(ui.modal_drawn());
    assert_eq!(ui.changelog(), None);
    assert!(!ui.drawn("updater-whats-new"));
    assert!(ui.data.calls().is_empty());
}
