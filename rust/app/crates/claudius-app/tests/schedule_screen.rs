//! The Schedule route (U14c) in the shell, over the page's fixture: a move
//! between two workspaces' `/schedule` mounts a new page (U21p6d1), as the
//! TS's switch loads a new document (`select`, useWorkspaces.ts:157-181),
//! and so does Back onto the first; frames of the shown page keep it.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_gpui_theme::ThemeName;
use claudius_schedule::ScheduleData;
use claudius_schedule::fixture::{Call, FixtureScheduleData};
use claudius_schedule::page::SchedulePage;
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;

/// The bundled fixture's claudius and rust-port.
const W1: &str = "wks_3f2a9c81d0e4";
const W2: &str = "wks_7b41e05c92aa";

struct Ui {
    shell: Entity<Shell>,
    schedule: FixtureScheduleData,
    cx: VisualTestContext,
}

fn open(app: &mut TestAppContext) -> Ui {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let shell_data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let schedule = FixtureScheduleData::demo();
    let data: Arc<dyn ScheduleData> = Arc::new(schedule.clone());
    let (handle, shell) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Shell::new(shell_data, Appearance::Fixed(ThemeName::Dark), window, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1440.), px(900.)));
    cx.update(|_, cx| shell.update(cx, |s, cx| s.set_schedule_data(data, cx)));
    let mut ui = Ui {
        shell,
        schedule,
        cx,
    };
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

    fn open_url(&mut self, url: &str) {
        let shell = self.shell.clone();
        self.cx
            .update(|_, cx| shell.update(cx, |s, cx| s.open_url(url, cx)));
        self.settle();
    }

    fn back(&mut self) {
        let shell = self.shell.clone();
        self.cx
            .update(|_, cx| shell.update(cx, |s, cx| s.update_state(cx, |s| s.back())));
        self.settle();
    }

    fn route(&mut self) -> Route {
        self.cx
            .read(|cx| self.shell.read(cx).state().route().clone())
    }

    fn page<T>(&mut self, f: impl FnOnce(&SchedulePage) -> T) -> T {
        let shell = self.shell.clone();
        self.cx.read(|cx| {
            let screen = shell.read(cx).schedule_screen().expect("the screen");
            f(screen.read(cx).page().expect("a mounted page"))
        })
    }

    fn jobs_read(&self) -> usize {
        self.schedule
            .calls()
            .iter()
            .filter(|c| matches!(c, Call::Jobs))
            .count()
    }
}

#[test]
fn another_workspaces_schedule_is_a_new_page() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.open_url(&format!("/{W1}/schedule"));
    assert_eq!(
        ui.route(),
        Route::Workspace {
            id: W1.into(),
            page: WorkspacePage::Schedule
        }
    );
    assert!(ui.drawn("schedule-screen"));
    assert_eq!(ui.jobs_read(), 1);

    // Another job and the form, kept by the shell's frames.
    ui.click("schedule-job-job-deps");
    ui.click("schedule-new");
    ui.settle();
    assert_eq!(
        ui.page(|p| p.active_id.clone()).as_deref(),
        Some("job-deps")
    );
    assert!(ui.page(|p| p.form.is_some()));
    assert!(ui.drawn("schedule-form"));
    assert_eq!(ui.jobs_read(), 1);

    // rust-port's Schedule: a new page, the first job, no form.
    ui.open_url(&format!("/{W2}/schedule"));
    assert_eq!(
        ui.route(),
        Route::Workspace {
            id: W2.into(),
            page: WorkspacePage::Schedule
        }
    );
    assert_eq!(ui.jobs_read(), 2);
    assert_eq!(
        ui.page(|p| p.active_id.clone()).as_deref(),
        Some("job-digest")
    );
    assert!(ui.page(|p| p.form.is_none()));
    assert!(!ui.drawn("schedule-form"));
    assert!(ui.drawn("schedule-detail"));

    // Its own form, then Back onto claudius's: a new page again.
    ui.click("schedule-new");
    assert!(ui.drawn("schedule-form"));
    ui.back();
    assert_eq!(
        ui.route(),
        Route::Workspace {
            id: W1.into(),
            page: WorkspacePage::Schedule
        }
    );
    assert_eq!(ui.jobs_read(), 3);
    assert!(ui.page(|p| p.form.is_none()));
    assert!(!ui.drawn("schedule-form"));
}
