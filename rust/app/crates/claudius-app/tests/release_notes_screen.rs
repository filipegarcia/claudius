//! The Release notes route (U14e) in the shell, over the fixtures:
//! `/release-notes` draws claudius-release-notes' screen (no placeholder)
//! for the rail's version, its body scrolls under a fixed header, its
//! `/doctor` and Chat links go through the shell's history, and leaving
//! the route unmounts the page (coming back asks again). macOS (the
//! CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::{LocalStore, WHATS_NEW_LAST_SEEN_KEY};
use claudius_gpui_theme::ThemeName;
use claudius_release_notes::ReleaseNotesData;
use claudius_release_notes::fixture::{Answer, DEMO_CURRENT, FixtureReleaseNotesData};
use claudius_release_notes::notes::parse_release_notes;
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

struct Ui {
    shell: Entity<Shell>,
    notes: FixtureReleaseNotesData,
    cx: VisualTestContext,
}

fn open(app: &mut TestAppContext) -> Ui {
    open_with(
        app,
        LocalStore::in_memory(),
        FixtureReleaseNotesData::demo(),
    )
}

fn open_with(app: &mut TestAppContext, store: LocalStore, notes: FixtureReleaseNotesData) -> Ui {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let shell_data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let data: Arc<dyn ReleaseNotesData> = Arc::new(notes.clone());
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
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1440.), px(2400.)));
    cx.update(|_, cx| shell.update(cx, |s, cx| s.set_release_notes_data(data, cx)));
    let mut ui = Ui { shell, notes, cx };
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

    fn route(&mut self) -> Route {
        self.cx
            .read(|cx| self.shell.read(cx).state().route().clone())
    }

    fn mounted(&mut self) -> bool {
        self.cx.read(|cx| {
            self.shell
                .read(cx)
                .release_notes_screen()
                .is_some_and(|s| s.read(cx).page().is_some())
        })
    }
}

#[test]
fn the_release_notes_route_draws_the_page() {
    let mut app = app();
    let mut ui = open(&mut app);
    assert_eq!(ui.notes.calls(), 0, "nothing asked off the route");
    ui.open_url("/release-notes");
    assert_eq!(ui.route(), Route::ReleaseNotes);
    assert!(ui.drawn("release-notes-screen"));
    assert!(ui.drawn("release-notes-history"));
    assert!(!ui.drawn("placeholder"));
    assert_eq!(ui.notes.calls(), 1);
    // The rail's version is the demo's newest release: "this version".
    assert!(ui.drawn(&format!("release-note-current-{DEMO_CURRENT}")));

    // The page fits the content area and scrolls its body under a fixed
    // header.
    ui.cx.simulate_resize(size(px(1440.), px(900.)));
    ui.settle();
    let screen = ui.cx.debug_bounds("release-notes-screen").unwrap();
    assert!(screen.size.height <= px(900.), "{:?}", screen.size);
    let header = ui.cx.debug_bounds("release-notes-back").unwrap();
    let summary = ui.cx.debug_bounds("release-notes-summary").unwrap();
    let rn = ui
        .cx
        .read(|cx| ui.shell.read(cx).release_notes_screen().unwrap());
    ui.cx
        .update(|_, cx| rn.update(cx, |s, _| s.scroll_to(200.)));
    ui.settle();
    assert_eq!(ui.cx.debug_bounds("release-notes-back").unwrap(), header);
    let moved = ui.cx.debug_bounds("release-notes-summary").unwrap();
    assert_eq!(moved.origin.y, summary.origin.y - px(200.));
    // To the bottom: the `/doctor` link opens the Doctor page.
    ui.cx
        .update(|_, cx| rn.update(cx, |s, _| s.scroll_to(100_000.)));
    ui.settle();
    ui.click("release-notes-doctor");
    assert_eq!(ui.route(), Route::Doctor { section: None });
    assert!(!ui.drawn("release-notes-screen"));
    assert!(!ui.mounted(), "leaving the route unmounts the page");

    // Back on the route: a new mount asks again.
    ui.cx.simulate_resize(size(px(1440.), px(2400.)));
    ui.open_url("/release-notes");
    assert!(ui.mounted());
    assert_eq!(ui.notes.calls(), 2);

    // "← Chat" goes to `/` through the shell's history.
    ui.click("release-notes-back");
    assert!(matches!(
        ui.route(),
        Route::Workspace {
            page: WorkspacePage::Chat { .. },
            ..
        }
    ));
    assert!(!ui.drawn("release-notes-history"));
    assert!(!ui.mounted());
}

#[test]
fn whats_new_auto_opens_on_newer_version_and_dismiss_records_last_seen() {
    let mut app = app();
    let mut store = LocalStore::in_memory();
    store.set(WHATS_NEW_LAST_SEEN_KEY, "0.3.324.0");
    let mut ui = open_with(&mut app, store, FixtureReleaseNotesData::demo());

    assert_eq!(ui.notes.calls(), 1);
    assert!(ui.cx.read(|cx| ui.shell.read(cx).whats_new().is_some()));
    assert!(ui.drawn("whats-new-window"));
    assert!(ui.drawn("whats-new-since"));
    assert!(ui.drawn(&format!("whats-new-release-note-{DEMO_CURRENT}")));
    assert_eq!(
        ui.cx
            .read(|cx| ui.shell.read(cx).store().whats_new_last_seen()),
        Some("0.3.327.0".into())
    );

    // Clicking "Got it" closes the window and keeps the current version recorded.
    ui.click("whats-new-dismiss");
    assert!(ui.cx.read(|cx| ui.shell.read(cx).whats_new().is_none()));
    assert!(!ui.drawn("whats-new-window"));
    assert_eq!(
        ui.cx
            .read(|cx| ui.shell.read(cx).store().whats_new_last_seen()),
        Some("0.3.327.0".into())
    );
}

#[test]
fn whats_new_suppressed_on_first_run_already_seen_and_maintenance_only() {
    // First run (empty store): records current version, does not fetch or open.
    let mut app1 = app();
    let ui1 = open_with(
        &mut app1,
        LocalStore::in_memory(),
        FixtureReleaseNotesData::demo(),
    );
    assert_eq!(ui1.notes.calls(), 0);
    assert!(ui1.cx.read(|cx| ui1.shell.read(cx).whats_new().is_none()));
    assert_eq!(
        ui1.cx
            .read(|cx| ui1.shell.read(cx).store().whats_new_last_seen()),
        Some("0.3.327.0".into())
    );

    // Already seen this version: suppressed, no fetch.
    let mut app2 = app();
    let mut seen = LocalStore::in_memory();
    seen.set(WHATS_NEW_LAST_SEEN_KEY, "0.3.327.0");
    let ui2 = open_with(&mut app2, seen, FixtureReleaseNotesData::demo());
    assert_eq!(ui2.notes.calls(), 0);
    assert!(ui2.cx.read(|cx| ui2.shell.read(cx).whats_new().is_none()));

    // Running an older build than last seen: suppressed, last seen stays higher.
    let mut app3 = app();
    let mut newer = LocalStore::in_memory();
    newer.set(WHATS_NEW_LAST_SEEN_KEY, "0.3.330.0");
    let ui3 = open_with(&mut app3, newer, FixtureReleaseNotesData::demo());
    assert_eq!(ui3.notes.calls(), 0);
    assert!(ui3.cx.read(|cx| ui3.shell.read(cx).whats_new().is_none()));
    assert_eq!(
        ui3.cx
            .read(|cx| ui3.shell.read(cx).store().whats_new_last_seen()),
        Some("0.3.330.0".into())
    );

    // Maintenance-only update: fetches, records version, does not open.
    let mut app4 = app();
    let mut older = LocalStore::in_memory();
    older.set(WHATS_NEW_LAST_SEEN_KEY, "0.3.326.0");
    let maint_only = parse_release_notes(&json!({
        "version": 1,
        "head": null,
        "releases": [{
            "tag": "v0.3.327.0",
            "previous": "v0.3.326.0",
            "date": "2026-11-12T07:43:41Z",
            "commits": [{ "sha": "m1000001", "subject": "chore: internal maintenance" }]
        }]
    }));
    let ui4 = open_with(
        &mut app4,
        older,
        FixtureReleaseNotesData::with(Answer::Ready(Ok(maint_only))),
    );
    assert_eq!(ui4.notes.calls(), 1);
    assert!(ui4.cx.read(|cx| ui4.shell.read(cx).whats_new().is_none()));
    assert_eq!(
        ui4.cx
            .read(|cx| ui4.shell.read(cx).store().whats_new_last_seen()),
        Some("0.3.327.0".into())
    );
}

#[test]
fn open_whats_new_from_release_notes_page_and_rail() {
    let mut app = app();
    let mut ui = open(&mut app);

    // Clicking "Open What's new" on /release-notes opens the window with current release notes.
    ui.open_url("/release-notes");
    assert!(ui.drawn("release-notes-whats-new"));
    ui.click("release-notes-whats-new");
    assert!(ui.cx.read(|cx| ui.shell.read(cx).whats_new().is_some()));
    assert!(ui.drawn("whats-new-window"));
    assert!(ui.drawn(&format!("whats-new-release-note-{DEMO_CURRENT}")));
    assert!(ui.drawn(&format!("whats-new-release-note-current-{DEMO_CURRENT}")));

    // Dismissing via "Got it" closes it.
    ui.click("whats-new-dismiss");
    assert!(ui.cx.read(|cx| ui.shell.read(cx).whats_new().is_none()));

    // Navigate away, then click the rail's version label to open What's new.
    ui.click("release-notes-back");
    assert_ne!(ui.route(), Route::ReleaseNotes);
    ui.click("claudius-version");
    assert!(ui.cx.read(|cx| ui.shell.read(cx).whats_new().is_some()));
    assert!(ui.drawn("whats-new-window"));

    // Clicking "All release notes" navigates to /release-notes and closes the window.
    ui.click("whats-new-all");
    assert_eq!(ui.route(), Route::ReleaseNotes);
    assert!(ui.cx.read(|cx| ui.shell.read(cx).whats_new().is_none()));
}
