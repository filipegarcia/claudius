//! The Doctor route (U14d) in the shell, over the fixtures: `/doctor` draws
//! claudius-doctor's screen (no placeholder) and runs the checks once, a
//! check's link and the Chat link go through the shell's history, leaving
//! the route unmounts the page (coming back runs again), and
//! `/doctor?section=prompt-audit` (the `/doctor prompt-audit` deep link)
//! reaches the page's section. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_doctor::DoctorData;
use claudius_doctor::fixture::{Call, FixtureDoctorData};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;

const W1: &str = "wks_3f2a9c81d0e4";

struct Ui {
    shell: Entity<Shell>,
    doctor: FixtureDoctorData,
    cx: VisualTestContext,
}

fn open(app: &mut TestAppContext, with_data: bool) -> Ui {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let shell_data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let doctor = FixtureDoctorData::demo();
    let data: Arc<dyn DoctorData> = Arc::new(doctor.clone());
    let (handle, shell) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Shell::new(shell_data, Appearance::Fixed(ThemeName::Dark), window, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1440.), px(900.)));
    if with_data {
        cx.update(|_, cx| shell.update(cx, |s, cx| s.set_doctor_data(data, cx)));
    }
    let mut ui = Ui { shell, doctor, cx };
    ui.settle();
    ui
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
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

    fn open_url(&mut self, url: &str) {
        let shell = self.shell.clone();
        self.cx
            .update(|_, cx| shell.update(cx, |s, cx| s.open_url(url, cx)));
        self.settle();
    }

    fn route(&mut self) -> Route {
        self.cx
            .read(|cx| self.shell.read(cx).state().route().clone())
    }

    /// The mounted page's `?section=`, or `None` when unmounted.
    fn section(&mut self) -> Option<Option<String>> {
        self.cx.read(|cx| {
            let screen = self.shell.read(cx).doctor_screen()?;
            screen.read(cx).page().map(|p| p.section.clone())
        })
    }

    fn runs(&self) -> usize {
        self.doctor.count(|c| *c == Call::Report)
    }
}

#[test]
fn the_doctor_route_draws_the_doctor_page() {
    let mut app = app();
    let mut ui = open(&mut app, true);
    assert_eq!(ui.runs(), 0, "nothing asked off the route");
    ui.open_url("/doctor");
    assert_eq!(ui.route(), Route::Doctor { section: None });
    assert!(ui.drawn("doctor-screen"));
    assert!(ui.drawn("doctor-checks-section"));
    assert!(ui.drawn("doctor-prompt-audit-section"));
    assert!(!ui.drawn("placeholder"));
    assert_eq!(ui.runs(), 1);
    assert_eq!(ui.section(), Some(None));

    // The page fits the content area and scrolls its body under a fixed
    // header (`<main className="… overflow-hidden">`), not the shell's.
    let screen = ui.cx.debug_bounds("doctor-screen").unwrap();
    assert!(screen.size.height <= px(900.), "{:?}", screen.size);
    assert!(ui.drawn("doctor-rerun"));

    // A check's link opens its workspace's Memory page; leaving unmounts.
    ui.click(&format!("doctor-link-claude-md-size:{W1}"));
    assert_eq!(
        ui.route(),
        Route::Workspace {
            id: W1.into(),
            page: WorkspacePage::Memory
        }
    );
    assert_eq!(ui.section(), None);
    assert!(!ui.drawn("doctor-screen"));

    // The deep link: a new mount, which reads the section.
    ui.open_url("/doctor?section=prompt-audit");
    assert_eq!(
        ui.route(),
        Route::Doctor {
            section: Some("prompt-audit".into())
        }
    );
    assert_eq!(ui.runs(), 2);
    assert_eq!(ui.section(), Some(Some("prompt-audit".into())));
    // The section changes under the mounted page: no new run.
    ui.open_url("/doctor");
    assert_eq!(ui.section(), Some(None));
    assert_eq!(ui.runs(), 2);

    // The Settings link, then back, then Chat.
    ui.click(&format!("doctor-link-telemetry-env:{W1}"));
    assert_eq!(ui.route(), Route::Settings);
    ui.open_url("/doctor");
    assert_eq!(ui.runs(), 3);
    ui.click("doctor-back");
    assert!(
        matches!(
            ui.route(),
            Route::Workspace {
                page: WorkspacePage::Chat { .. },
                ..
            }
        ),
        "{:?}",
        ui.route()
    );
    assert_eq!(ui.section(), None);
}

#[test]
fn without_data_the_route_is_a_placeholder() {
    let mut app = app();
    let mut ui = open(&mut app, false);
    ui.open_url("/doctor");
    assert_eq!(ui.route(), Route::Doctor { section: None });
    assert!(ui.drawn("placeholder"));
    assert!(!ui.drawn("doctor-screen"));
}
