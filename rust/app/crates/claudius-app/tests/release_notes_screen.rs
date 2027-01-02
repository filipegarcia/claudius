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
        Some("0.3.358.0".into())
    );

    // Clicking "Got it" closes the window and keeps the current version recorded.
    ui.click("whats-new-dismiss");
    assert!(ui.cx.read(|cx| ui.shell.read(cx).whats_new().is_none()));
    assert!(!ui.drawn("whats-new-window"));
    assert_eq!(
        ui.cx
            .read(|cx| ui.shell.read(cx).store().whats_new_last_seen()),
        Some("0.3.358.0".into())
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
        Some("0.3.358.0".into())
    );

    // Already seen this version: suppressed, no fetch.
    let mut app2 = app();
    let mut seen = LocalStore::in_memory();
    seen.set(WHATS_NEW_LAST_SEEN_KEY, "0.3.358.0");
    let ui2 = open_with(&mut app2, seen, FixtureReleaseNotesData::demo());
    assert_eq!(ui2.notes.calls(), 0);
    assert!(ui2.cx.read(|cx| ui2.shell.read(cx).whats_new().is_none()));

    // Running an older build than last seen: suppressed, last seen stays higher.
    let mut app3 = app();
    let mut newer = LocalStore::in_memory();
    newer.set(WHATS_NEW_LAST_SEEN_KEY, "0.3.360.0");
    let ui3 = open_with(&mut app3, newer, FixtureReleaseNotesData::demo());
    assert_eq!(ui3.notes.calls(), 0);
    assert!(ui3.cx.read(|cx| ui3.shell.read(cx).whats_new().is_none()));
    assert_eq!(
        ui3.cx
            .read(|cx| ui3.shell.read(cx).store().whats_new_last_seen()),
        Some("0.3.360.0".into())
    );

    // Maintenance-only update: fetches, records version, does not open.
    let mut app4 = app();
    let mut older = LocalStore::in_memory();
    older.set(WHATS_NEW_LAST_SEEN_KEY, "0.3.357.0");
    let maint_only = parse_release_notes(&json!({
        "version": 1,
        "head": null,
        "releases": [{
            "tag": "v0.3.358.0",
            "previous": "v0.3.357.0",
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
        Some("0.3.358.0".into())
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

/// whats-new.spec.ts, "version label opens the window; history page lists
/// every release" (:49-83), over the spec's fixture (:15-42): the rail's
/// version label opens the window on the user-facing releases, newest
/// first, without the maintenance-only one; the first lists its feature
/// and counts the release-machinery and docs commits; "All release notes"
/// opens `/release-notes` and closes the window, whose history lists two
/// releases, then three with the maintenance box. An entry's text is read
/// from the window's model, its element is the drawn one (no text query
/// reads a plain `div`).
#[test]
fn whats_new_spec_version_label_window_and_history() {
    let fixture = json!({"version": 1, "head": null, "releases": [
        {"tag": "v0.0.1.3", "previous": "v0.0.1.2", "date": "2026-11-10T07:43:41Z", "commits": [
            {"sha": "c3000001", "subject": "feat(chat): show the rename shortcut on hover"},
            {"sha": "c3000002", "subject": "fix(release): pin Linux jobs"},
            {"sha": "c3000003", "subject": "docs: internal note"}]},
        {"tag": "v0.0.1.2", "previous": "v0.0.1.1", "date": "2026-11-09T07:43:41Z", "commits": [
            {"sha": "c2000001", "subject": "chore: refresh analytics [skip ci]"}]},
        {"tag": "v0.0.1.1", "previous": "v0.0.1.0", "date": "2026-11-08T07:43:41Z", "commits": [
            {"sha": "c1000001", "subject": "fix(files): stop the tree flickering"}]}
    ]});
    let notes = FixtureReleaseNotesData::with(Answer::Ready(Ok(parse_release_notes(&fixture))));
    let mut app = app();
    let mut ui = open_with(&mut app, LocalStore::in_memory(), notes);
    let top = |ui: &mut Ui, s: &str| {
        let s: &'static str = Box::leak(s.to_owned().into_boxed_str());
        ui.cx.debug_bounds(s).map(|b| b.origin.y)
    };

    // :60-62.
    ui.click("claudius-version");
    assert!(ui.drawn("whats-new-window"));
    // :64-68: two releases, v0.0.1.3 then v0.0.1.1; the maintenance-only
    // v0.0.1.2 isn't one.
    let releases = ui.cx.read(|cx| {
        let view = ui.shell.read(cx).whats_new().expect("the window");
        view.read(cx).state().releases.clone()
    });
    let tags: Vec<&str> = releases.iter().map(|n| n.tag.as_str()).collect();
    assert_eq!(tags, ["v0.0.1.3", "v0.0.1.1"]);
    let window = ui.cx.debug_bounds("whats-new-releases").unwrap();
    for tag in ["v0.0.1.3", "v0.0.1.1"] {
        let s: &'static str = Box::leak(format!("whats-new-release-note-{tag}").into_boxed_str());
        let b = ui.cx.debug_bounds(s).unwrap_or_else(|| panic!("{tag}"));
        assert!(window.contains(&b.origin), "{tag} in the list");
    }
    assert!(!ui.drawn("whats-new-release-note-v0.0.1.2"));
    assert!(
        top(&mut ui, "whats-new-release-note-v0.0.1.3")
            < top(&mut ui, "whats-new-release-note-v0.0.1.1")
    );
    // :69: the feature, in the first release.
    let first = &releases[0];
    let entries: Vec<&str> = first
        .groups
        .iter()
        .flat_map(|g| g.entries.iter().map(|e| e.text.as_str()))
        .collect();
    assert_eq!(entries, ["Show the rename shortcut on hover"]);
    let release = ui
        .cx
        .debug_bounds("whats-new-release-note-v0.0.1.3")
        .unwrap();
    let entry = ui.cx.debug_bounds("changelog-entry-c3000001").unwrap();
    assert!(release.contains(&entry.origin));
    // :71-72: the release-machinery and docs commits are counted, not
    // listed.
    assert!(!ui.drawn("changelog-entry-c3000002"));
    assert!(!ui.drawn("changelog-entry-c3000003"));
    assert_eq!(
        claudius_release_notes::page::hidden_label(first).as_deref(),
        Some("+2 internal changes")
    );
    let hidden = ui
        .cx
        .debug_bounds("whats-new-release-note-hidden-v0.0.1.3")
        .unwrap();
    assert!(release.contains(&hidden.origin));
    assert!(!ui.drawn("whats-new-release-note-hidden-v0.0.1.1"));

    // :74-76.
    ui.click("whats-new-all");
    assert_eq!(ui.route(), Route::ReleaseNotes);
    assert!(ui.cx.read(|cx| ui.shell.read(cx).whats_new().is_none()));
    assert!(!ui.drawn("whats-new-window"));

    // :78-82: the history, then the maintenance release second.
    let history = ui.cx.debug_bounds("release-notes-history").unwrap();
    let listed = |ui: &mut Ui| -> Vec<&'static str> {
        ["v0.0.1.3", "v0.0.1.2", "v0.0.1.1"]
            .into_iter()
            .filter(|t| ui.drawn(&format!("release-note-{t}")))
            .collect()
    };
    assert_eq!(listed(&mut ui), ["v0.0.1.3", "v0.0.1.1"]);
    let b = ui.cx.debug_bounds("release-note-v0.0.1.3").unwrap();
    assert!(history.contains(&b.origin));
    ui.click("release-notes-show-maintenance");
    assert_eq!(listed(&mut ui), ["v0.0.1.3", "v0.0.1.2", "v0.0.1.1"]);
    let y = |ui: &mut Ui, t: &str| top(ui, &format!("release-note-{t}")).unwrap();
    assert!(y(&mut ui, "v0.0.1.3") < y(&mut ui, "v0.0.1.2"));
    assert!(y(&mut ui, "v0.0.1.2") < y(&mut ui, "v0.0.1.1"));
    let second = ui.cx.debug_bounds("release-note-v0.0.1.2").unwrap();
    let maintenance = ui
        .cx
        .debug_bounds("release-note-maintenance-v0.0.1.2")
        .unwrap();
    assert!(second.contains(&maintenance.origin));
}

/// GF639: the window that opens by itself after an update leaves the caret
/// where it is; an Escape still closes it, from there.
#[test]
fn whats_new_by_itself_does_not_take_the_focus() {
    let mut app = app();
    let mut store = LocalStore::in_memory();
    store.set(WHATS_NEW_LAST_SEEN_KEY, "0.3.324.0");
    let mut ui = open_with(&mut app, store, FixtureReleaseNotesData::demo());
    let view = ui
        .cx
        .read(|cx| ui.shell.read(cx).whats_new())
        .expect("it opened");
    let has_focus = |ui: &mut Ui, view: &gpui::Entity<claudius_release_notes::WhatsNewView>| {
        ui.cx
            .update(|window, cx| view.read(cx).focus().contains_focused(window, cx))
    };
    assert!(!has_focus(&mut ui, &view));
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    assert!(ui.cx.read(|cx| ui.shell.read(cx).whats_new().is_none()));
    // Asked for, it takes the keys.
    let shell = ui.shell.clone();
    ui.cx
        .update(|window, cx| shell.update(cx, |s, cx| s.open_whats_new(window, cx)));
    ui.settle();
    let view = ui.cx.read(|cx| ui.shell.read(cx).whats_new()).unwrap();
    assert!(has_focus(&mut ui, &view));
    ui.cx.simulate_keystrokes("escape");
    ui.settle();
    assert!(ui.cx.read(|cx| ui.shell.read(cx).whats_new().is_none()));
}

fn last_seen(ui: &mut Ui) -> Option<String> {
    ui.cx
        .read(|cx| ui.shell.read(cx).store().whats_new_last_seen())
}

/// GF24: only the window that opens by itself marks the version as seen.
#[test]
fn closing_a_window_opened_by_hand_keeps_what_was_seen() {
    let mut app = app();
    app.update(|cx| cx.set_global(claudius_app::WhatsNewByItself(false)));
    let mut store = LocalStore::in_memory();
    store.set(WHATS_NEW_LAST_SEEN_KEY, "0.3.324.0");
    let mut ui = open_with(&mut app, store, FixtureReleaseNotesData::demo());
    ui.click("claudius-version");
    assert!(ui.drawn("whats-new-window"));
    ui.click("whats-new-dismiss");
    assert!(!ui.drawn("whats-new-window"));
    assert_eq!(last_seen(&mut ui).as_deref(), Some("0.3.324.0"));
}

/// A development build's version moves with each fetched tag: it opens no
/// window, and leaves what was seen as it is.
#[test]
fn a_development_build_opens_no_window_by_itself() {
    let mut app = app();
    app.update(|cx| cx.set_global(claudius_app::WhatsNewByItself(false)));
    let mut store = LocalStore::in_memory();
    store.set(WHATS_NEW_LAST_SEEN_KEY, "0.3.324.0");
    let mut ui = open_with(&mut app, store, FixtureReleaseNotesData::demo());
    assert!(!ui.drawn("whats-new-window"));
    assert_eq!(last_seen(&mut ui).as_deref(), Some("0.3.324.0"));
}
