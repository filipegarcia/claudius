//! The Release notes page's accessibility (U22i) through claudius-a11y's
//! probe and the keyboard, over the fixture: the roles and names
//! app/release-notes/page.tsx and ReleaseNoteSection.tsx give their
//! controls (the `<Link>`s and `<a>`s, the two `<button>`s, the labelled
//! checkbox, the `<h1>` and the `<h2>`s), the Tab order against the DOM's,
//! and Enter / Space pressing the focused control. macOS (the CoreText text
//! system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::{Role, Toggled, probe};
use claudius_gpui_theme::ThemeName;
use claudius_release_notes::data::ReleaseNotesData;
use claudius_release_notes::fixture::{DEMO_CURRENT, FixtureReleaseNotesData, demo_notes};
use claudius_release_notes::notes::GITHUB_RELEASES_URL;
use claudius_release_notes::page::{ReleasesPage, format_release_date_at};
use claudius_release_notes::view::{
    CLAUDE_CODE_CHANGELOG_URL, ReleaseNotesEvent, ReleaseNotesScreen,
};
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, KeyUpEvent, Keystroke, ParentElement as _, Render, Styled as _, TestAppContext,
    TestDispatcher, VisualTestContext, Window, WindowOptions, div, px, size,
};
use gpui_apple::AppleTextSystem;

/// The page under a focused root, as the shell draws it: gpui-kit's Tab
/// binding needs a focused element above the controls.
struct Host {
    focus: FocusHandle,
    screen: Entity<ReleaseNotesScreen>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .child(self.screen.clone())
    }
}

struct Ui {
    screen: Entity<ReleaseNotesScreen>,
    events: Arc<Mutex<Vec<ReleaseNotesEvent>>>,
    cx: VisualTestContext,
}

fn utc(iso: &str) -> String {
    format_release_date_at(iso, 0)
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
    });
    cx
}

fn open(app: &mut TestAppContext, data: FixtureReleaseNotesData) -> Ui {
    probe::enable();
    let notes: Arc<dyn ReleaseNotesData> = Arc::new(data);
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| Host {
                    focus: cx.focus_handle(),
                    screen: cx.new(|cx| {
                        let mut s = ReleaseNotesScreen::new(notes, DEMO_CURRENT, cx);
                        s.set_date_format(utc);
                        s
                    }),
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    // Tall enough for the whole first page of releases.
    cx.simulate_resize(size(px(1280.), px(20000.)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let screen = cx.update(|window, cx| {
        let (focus, screen) = {
            let h = host.read(cx);
            (h.focus.clone(), h.screen.clone())
        };
        window.focus(&focus, cx);
        cx.subscribe(&screen, move |_, ev: &ReleaseNotesEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| s.sync(true, ThemeName::Dark, cx));
        screen
    });
    let mut ui = Ui { screen, events, cx };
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

    fn tab(&mut self, times: usize) {
        for _ in 0..times {
            self.cx.simulate_keystrokes("tab");
        }
        self.settle();
    }

    /// A key's press and release (GPUI clicks on the release).
    fn press(&mut self, key: &'static str) {
        let keystroke = Keystroke::parse(key).unwrap();
        self.cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        self.cx.simulate_event(KeyUpEvent { keystroke });
        self.settle();
    }

    fn find(&mut self, id: &str) -> probe::Snapshot {
        self.cx
            .update(|window, _| probe::find(window, id))
            .unwrap_or_else(|| panic!("{id} wasn't drawn"))
    }

    fn page(&mut self) -> ReleasesPage {
        self.cx
            .update(|_, cx| self.screen.read(cx).page().cloned())
            .expect("mounted")
    }

    fn events(&self) -> Vec<ReleaseNotesEvent> {
        self.events.lock().unwrap().clone()
    }
}

/// A control the keyboard reaches: its role and name, a tab stop, clickable.
#[track_caller]
fn control(n: &probe::Snapshot, role: Role, name: &str) {
    assert_eq!((n.role(), n.name()), (Some(role), Some(name)));
    assert!(n.in_tree() && n.focusable() && n.clickable(), "{name}");
    assert!(!n.disabled(), "{name}");
}

#[track_caller]
fn heading(n: &probe::Snapshot, level: usize, name: &str) {
    assert_eq!((n.role(), n.name()), (Some(Role::Heading), Some(name)));
    assert_eq!(n.node().level(), Some(level), "{name}");
    assert!(n.in_tree() && !n.focusable() && !n.clickable(), "{name}");
}

#[test]
fn the_page_s_headings_and_links() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureReleaseNotesData::demo());
    heading(&ui.find("release-notes-title"), 1, "Claudius");
    heading(
        &ui.find("release-notes-releases-heading"),
        2,
        "Claudius releases",
    );
    heading(
        &ui.find("release-notes-cc-heading"),
        2,
        "Claude Code release notes",
    );
    heading(
        &ui.find("release-notes-diagnostics-heading"),
        2,
        "Diagnostics",
    );
    for (id, name) in [
        ("release-notes-back", "Chat"),
        ("release-notes-cc-changelog", "Claude Code changelog"),
        ("release-notes-doctor", "/doctor"),
    ] {
        let link = ui.find(id);
        control(&link, Role::Link, name);
        assert_eq!(link.description(), None, "{name}");
    }
}

#[test]
fn the_releases_controls_are_named_and_the_checkbox_says_its_state() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureReleaseNotesData::demo());
    let check = ui.find("release-notes-show-maintenance");
    control(&check, Role::CheckBox, "Show 11 maintenance releases");
    assert_eq!(check.toggled(), Some(Toggled::False));
    control(
        &ui.find("release-notes-whats-new"),
        Role::Button,
        "Open What's new",
    );
    control(
        &ui.find("release-notes-more"),
        Role::Button,
        "Show older releases (4 more)",
    );
    let diff = ui.find(&format!("release-note-diff-{DEMO_CURRENT}"));
    control(&diff, Role::Link, "Diff");
    assert_eq!(
        diff.description(),
        Some(format!("Every commit in {DEMO_CURRENT} on GitHub").as_str())
    );
    // Chat, search box, then the checkbox: Space checks it.
    ui.tab(3);
    ui.press("space");
    assert!(ui.page().show_maintenance);
    let check = ui.find("release-notes-show-maintenance");
    assert_eq!(check.toggled(), Some(Toggled::True));
    control(&check, Role::CheckBox, "Show 11 maintenance releases");
    // Still focused: Enter unchecks it.
    ui.press("enter");
    assert_eq!(
        ui.find("release-notes-show-maintenance").toggled(),
        Some(Toggled::False)
    );
}

#[test]
fn a_build_without_notes_links_to_github() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureReleaseNotesData::unavailable());
    control(
        &ui.find("release-notes-github"),
        Role::Link,
        "See releases on GitHub",
    );
    // Chat, the GitHub link, the changelog, /doctor.
    ui.tab(2);
    ui.press("enter");
    ui.tab(2);
    ui.press("space");
    assert_eq!(
        ui.events(),
        [
            ReleaseNotesEvent::External(GITHUB_RELEASES_URL.into()),
            ReleaseNotesEvent::Navigate("/doctor".into()),
        ]
    );
}

/// What the `n`th Tab stop does when `key` presses it, over the demo's
/// history: the host's events, whether the maintenance releases show, and
/// the page's limit.
fn nth_stop(n: usize, key: &'static str) -> (Vec<ReleaseNotesEvent>, bool, usize) {
    let mut app = app();
    let mut ui = open(&mut app, FixtureReleaseNotesData::demo());
    ui.tab(n);
    ui.press(key);
    let p = ui.page();
    (ui.events(), p.show_maintenance, p.limit)
}

#[test]
fn tab_visits_the_controls_in_the_dom_s_order_and_enter_or_space_presses() {
    let listed: Vec<String> = demo_notes()
        .iter()
        .filter(|n| n.shown > 0)
        .map(|n| n.compare_url.clone())
        .collect();
    let ev = |e: ReleaseNotesEvent| (vec![e], false, 25);
    let nav = |href: &str| ev(ReleaseNotesEvent::Navigate(href.into()));
    let ext = |url: &str| ev(ReleaseNotesEvent::External(url.into()));
    {
        let key = "enter";
        // No stop yet: the key presses nothing.
        assert_eq!(nth_stop(0, key), (vec![], false, 25), "{key}");
        // page.tsx:166 Chat; :84 search input; :110 the checkbox; :119 Open What's new.
        assert_eq!(nth_stop(1, key), nav("/"), "{key}");
        assert_eq!(nth_stop(2, key), (vec![], false, 25), "{key}");
        assert_eq!(nth_stop(3, key), (vec![], true, 25), "{key}");
        assert_eq!(
            nth_stop(4, key),
            ev(ReleaseNotesEvent::OpenWhatsNew),
            "{key}"
        );
        // Each of the 25 cards' Diff, newest first.
        assert_eq!(nth_stop(5, key), ext(&listed[0]), "{key}");
        assert_eq!(nth_stop(6, key), ext(&listed[1]), "{key}");
        assert_eq!(nth_stop(29, key), ext(&listed[24]), "{key}");
        // :148 Show older releases; :203 the changelog; :218 /doctor.
        assert_eq!(nth_stop(30, key), (vec![], false, 50), "{key}");
        assert_eq!(nth_stop(31, key), ext(CLAUDE_CODE_CHANGELOG_URL), "{key}");
        assert_eq!(nth_stop(32, key), nav("/doctor"), "{key}");
        // Past the last one, Tab is back on Chat.
        assert_eq!(nth_stop(33, key), nav("/"), "{key}");
    }
    // Space presses as Enter does: a link, the checkbox, a button.
    assert_eq!(nth_stop(1, "space"), nav("/"));
    assert_eq!(nth_stop(3, "space"), (vec![], true, 25));
    assert_eq!(nth_stop(30, "space"), (vec![], false, 50));
}

// ---- U22k2a: the page's scroll area follows Tab's focus ---------------------

/// page.tsx's `overflow-auto` body: the `/doctor` link, the last stop and
/// far below the fold, comes into view by its end when Tab reaches it (the
/// 32nd Tab), and not before.
#[test]
fn tab_scrolls_the_focused_control_into_the_page() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureReleaseNotesData::demo());
    ui.cx.simulate_resize(size(px(1280.), px(400.)));
    ui.settle();
    let area = ui.find("release-notes-scroll").bounds.unwrap();
    let link = |ui: &mut Ui| ui.find("release-notes-doctor").bounds.unwrap();
    assert!(link(&mut ui).top() > area.bottom(), "below the fold");
    let mut steps = 0;
    while link(&mut ui).bottom() != area.bottom() {
        assert!(link(&mut ui).bottom() > area.bottom(), "step {steps}");
        assert!(steps < 32, "the link never came into view");
        ui.press("tab");
        steps += 1;
    }
    assert_eq!(steps, 32, "shown when Tab reached it");
    ui.press("enter");
    assert_eq!(
        ui.events(),
        vec![ReleaseNotesEvent::Navigate("/doctor".into())]
    );
}
