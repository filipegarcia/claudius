//! Assets and Community inside the real shell, for the keyboard (U22k5):
//! the bundled shell fixture with the composer, under gpui-kit's `Root`
//! (its Tab, as the app's window), each page over its crate's demo data.
//!
//! - The first Tab into the page, from the shell's own controls: after the
//!   workspace rail and the side nav it lands on the page's first control
//!   in the DOM's order (Assets: the Chat link, page.tsx:40; Community: the
//!   first room, RoomList.tsx), goes on through the page and leaves it
//!   after its last one; Shift-Tab from the first goes back to the side
//!   nav. The page's stops are exactly the controls it draws.
//! - A mouse press on a page control leaves the focus where it was: on the
//!   shell after a click in the side nav (the rails give it the focus,
//!   U22d), or in the page's text field. The page's crates test the same
//!   over a stand-in for the shell; here it is the shell itself.
//! - Community arrives with the focus in its message box (U22k5b,
//!   Composer.tsx:54-57), and the box takes it back when a room's stream
//!   opens; Assets arrives with the shell's.
//!
//! The AccessKit nodes are read through `claudius-a11y`'s probe. macOS (the
//! CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::probe;
use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::nav;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::status::FixtureShellStatus;
use claudius_app::store::LocalStore;
use claudius_assets::fixture::FixtureAssetsData;
use claudius_assets::types::{IaScope, TypeFilter};
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_community::fixture::FixtureCommunityData;
use claudius_community::page::{LS_CONSENT, LS_NICK};
use claudius_composer::fixture::FixtureComposer;
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Entity, FocusHandle, Focusable as _, KeyDownEvent, KeyUpEvent, Keystroke,
    Modifiers, TestAppContext, TestDispatcher, VisualTestContext, WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

const W1: &str = "wks_3f2a9c81d0e4";
/// The Community demo's clock (as claudius-community's own tests).
const NOW: f64 = 1_796_572_800_000.;

struct Ui {
    shell: Entity<Shell>,
    cx: VisualTestContext,
    /// Holds the shell's `localStorage` file.
    _tmp: tempfile::TempDir,
}

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    probe::enable();
    cx
}

/// The fixture shell with its composer, the Assets page over its demo and
/// the Community page over its demo for linus, who has opted in.
fn open(app: &mut TestAppContext) -> Ui {
    let tmp = tempfile::tempdir().unwrap();
    let store_path = tmp.path().join("local-storage.json");
    std::fs::write(
        &store_path,
        json!({ LS_CONSENT: "yes", LS_NICK: "linus" }).to_string(),
    )
    .unwrap();
    let fixture = FixtureShellData::builtin();
    let status = FixtureShellStatus::new(fixture.snapshot());
    let data: Arc<dyn ShellData> = Arc::new(fixture);
    let src = FixtureTranscripts::builtin();
    let fx = FixtureComposer::builtin(src.clone(), None);
    let transcripts: Arc<dyn TranscriptSource> = src;
    let (handle, shell): (_, Entity<Shell>) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    let mut shell = Shell::with_parts(
                        data,
                        transcripts,
                        Appearance::Fixed(ThemeName::Dark),
                        LocalStore::open(&store_path),
                        window,
                        cx,
                    );
                    shell.set_status_target(status, cx);
                    shell.set_assets_data(Arc::new(FixtureAssetsData::demo()), cx);
                    shell.set_community_data(Arc::new(FixtureCommunityData::demo_at(NOW)), cx);
                    shell
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1800.), px(1000.)));
    cx.update(|_, cx| shell.update(cx, |s, cx| s.set_composer_target(fx, cx)));
    let mut ui = Ui {
        shell,
        cx,
        _tmp: tmp,
    };
    ui.settle();
    ui
}

fn sel(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

impl Ui {
    /// Runs the tasks, then draws.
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
        self.cx.debug_bounds(sel(selector)).is_some()
    }

    fn click(&mut self, selector: &str) {
        let b = self
            .cx
            .debug_bounds(sel(selector))
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.settle();
    }

    /// A key's press and release (GPUI clicks a focused control on the
    /// release).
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

    fn type_text(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.settle();
    }

    fn focused(&mut self) -> Option<FocusHandle> {
        self.cx.update(|window, cx| window.focused(cx))
    }

    fn route(&mut self) -> Route {
        let shell = self.shell.clone();
        self.cx.read(|cx| shell.read(cx).state().route().clone())
    }

    /// Where the keyboard focus is: the innermost landmark's key context
    /// around the focused element (as `a11y_shell.rs`).
    fn region(&mut self) -> &'static str {
        let shell = self.shell.clone();
        self.cx.update(|window, cx| {
            let editor = shell
                .read(cx)
                .composer()
                .map(|c| c.read(cx).editor().read(cx).focus_handle(cx));
            if editor.is_some_and(|e| e.is_focused(window)) {
                return "composer";
            }
            let stack = window.context_stack();
            let has = |n: &str| stack.iter().any(|c| c.contains(n));
            if has(claudius_composer::view::KEY_CONTEXT) {
                "composer"
            } else if has(nav::SESSION_TABS_CONTEXT) {
                "tabs"
            } else if has(nav::WORKSPACE_RAIL_CONTEXT) {
                "workspace-rail"
            } else if has(nav::SIDE_NAV_CONTEXT) {
                "side-nav"
            } else if has(nav::MAIN_CONTEXT) {
                "page"
            } else if window.focused(cx).is_some() {
                "other"
            } else {
                "none"
            }
        })
    }

    /// Tab until the focus is in the page, at most `max` times: the
    /// regions passed on the way, each once, the page last.
    fn tab_into_the_page(&mut self, max: usize) -> Vec<&'static str> {
        let mut seen: Vec<&'static str> = Vec::new();
        for _ in 0..max {
            self.keys("tab");
            let r = self.region();
            if seen.last() != Some(&r) {
                seen.push(r);
            }
            if r == "page" {
                return seen;
            }
        }
        panic!("Tab never reached the page: {seen:?}");
    }

    /// How many Tabs the page keeps the focus for, from its first stop
    /// (which has the focus) until the focus leaves it; and the region
    /// that takes it then.
    fn page_stops(&mut self) -> (usize, &'static str) {
        let mut n = 1;
        loop {
            self.keys("tab");
            let r = self.region();
            if r != "page" {
                return (n, r);
            }
            n += 1;
            assert!(n < 200, "Tab never left the page");
        }
    }

    /// The enabled keyboard controls the probe sees under the Main
    /// landmark (a gpui-component text field isn't one of them; a disabled
    /// control is no Tab stop).
    fn main_controls(&mut self) -> usize {
        self.cx.update(|window, _| {
            probe::all(window)
                .into_iter()
                .filter(|s| s.focusable() && !s.disabled())
                .filter(|s| s.path.iter().any(|p| p == "main"))
                .count()
        })
    }

    fn assets<T>(&mut self, f: impl FnOnce(&claudius_assets::page::AssetsPage) -> T) -> T {
        let shell = self.shell.clone();
        self.cx.read(|cx| {
            let screen = shell.read(cx).assets_screen().expect("the Assets screen");
            f(screen.read(cx).page().expect("the mounted Assets page"))
        })
    }

    fn room(&mut self) -> String {
        let shell = self.shell.clone();
        self.cx.read(|cx| {
            let screen = shell.read(cx).community_screen().expect("the screen");
            let page = screen.read(cx).page().expect("the mounted page");
            page.chat.as_ref().expect("the chat").current_room.clone()
        })
    }

    fn message_box(&mut self) -> Option<String> {
        let shell = self.shell.clone();
        self.cx.read(|cx| {
            let screen = shell.read(cx).community_screen().expect("the screen");
            screen.read(cx).composer_text(cx)
        })
    }

    /// The side nav's Assets link, clicked: the page, and the focus the
    /// click left (the shell's: a press on a rail gives it the focus).
    fn go_assets(&mut self) -> FocusHandle {
        self.click("nav-nav.assets");
        assert_eq!(self.route(), Route::page(W1, WorkspacePage::Assets));
        assert!(self.drawn("assets-screen"));
        self.focused().expect("the shell's focus")
    }

    /// The workspace rail's Community tile, clicked: the page, and the
    /// focus it arrives with (its message box's, Composer.tsx:54-57).
    fn go_community(&mut self) -> FocusHandle {
        self.click("sys-Community");
        assert_eq!(self.route(), Route::Community);
        assert!(self.drawn("community-room-general"), "linus's chat");
        self.focused().expect("the message box's focus")
    }
}

// ---- Assets ---------------------------------------------------------------------

#[test]
fn the_first_tab_into_assets_is_its_chat_link() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.go_assets();
    assert_ne!(ui.region(), "page", "the click left the focus on the shell");
    // The shell's own controls come first; the route has no tab strip.
    assert_eq!(
        ui.tab_into_the_page(60),
        ["workspace-rail", "side-nav", "page"]
    );
    // page.tsx:40: the first stop is the Chat link. Space presses it.
    ui.press("space");
    assert_eq!(
        ui.route(),
        Route::page(W1, WorkspacePage::Chat { session: None })
    );
}

#[test]
fn tab_walks_assets_in_the_dom_order_inside_the_shell() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.go_assets();
    ui.tab_into_the_page(60);
    let first = ui.focused().expect("the Chat link");
    // ScopeToggle.tsx:43, :57: Workspace, then Account.
    ui.keys("tab");
    ui.keys("tab");
    assert_eq!(ui.assets(|p| p.ia_scope()), IaScope::Workspace);
    ui.press("space");
    assert_eq!(ui.assets(|p| p.ia_scope()), IaScope::Account);
    // Back to the first stop, and out of the page the way Tab came in.
    ui.keys("shift-tab");
    ui.keys("shift-tab");
    assert_eq!(ui.focused(), Some(first.clone()));
    ui.keys("shift-tab");
    assert_eq!(ui.region(), "side-nav");
    ui.keys("tab");
    assert_eq!(ui.focused(), Some(first));
    // The page's stops are the controls it draws and its search field,
    // and no more; after the last one the focus leaves the page.
    let controls = ui.main_controls();
    assert!(controls >= 8, "{controls} controls");
    let (stops, next) = ui.page_stops();
    assert_eq!(stops, controls + 1, "every control, and the search field");
    assert_ne!(next, "page");
}

/// A press on a page control leaves the focus where it was (U22k): on the
/// shell, which the click in the side nav gave it to, or in the search
/// field. (Chromium focuses a clicked button; the shell, the composer and
/// these pages don't: see the report of U22kx.)
#[test]
fn a_press_on_an_assets_control_leaves_the_focus_where_it_was() {
    let mut app = app();
    let mut ui = open(&mut app);
    let shell = ui.go_assets();
    for id in [
        "assets-type-image",
        "assets-scope-account",
        "assets-reindex",
    ] {
        ui.click(id);
        assert_eq!(ui.focused(), Some(shell.clone()), "after a press on {id}");
    }
    assert_eq!(ui.assets(|p| p.type_filter), TypeFilter::Image);
    assert_eq!(ui.assets(|p| p.ia_scope()), IaScope::Account);
    // So Tab still starts from the shell's first control.
    ui.keys("tab");
    assert_eq!(ui.region(), "workspace-rail");

    // With the search field focused, it keeps the keys.
    ui.click("assets-search");
    let field = ui.focused().expect("the search field");
    assert_ne!(field, shell);
    assert_eq!(ui.region(), "page");
    for id in [
        "assets-type-all",
        "assets-scope-workspace",
        "assets-reindex",
    ] {
        ui.click(id);
        assert_eq!(ui.focused(), Some(field.clone()), "after a press on {id}");
    }
    assert_eq!(ui.assets(|p| p.type_filter), TypeFilter::All);
    ui.type_text("ab");
    assert_eq!(ui.assets(|p| p.query.clone()), "ab");

    // A control Tab focused keeps the focus through a press on another.
    ui.keys("shift-tab");
    let stop = ui.focused().expect("the filter before the field");
    assert_ne!(stop, field);
    ui.click("assets-scope-account");
    assert_eq!(ui.assets(|p| p.ia_scope()), IaScope::Account);
    assert_eq!(ui.focused(), Some(stop));
    // Space presses the control that has the focus: the "file" filter.
    ui.press("space");
    assert_eq!(ui.assets(|p| p.type_filter), TypeFilter::File);
}

// ---- Community --------------------------------------------------------------------

/// Composer.tsx:54-57 (U22k5b): landing on Community drops the cursor in
/// its message box, the page's last stop.
#[test]
fn community_arrives_with_the_focus_in_its_message_box() {
    let mut app = app();
    let mut ui = open(&mut app);
    let field = ui.go_community();
    assert_eq!(ui.region(), "page");
    // The empty box is the page's last stop (its Send is disabled): Tab
    // leaves the page, Shift-Tab comes back to it.
    ui.keys("tab");
    assert_ne!(ui.region(), "page");
    ui.keys("shift-tab");
    assert_eq!(ui.focused(), Some(field));
    ui.type_text("hi");
    assert_eq!(ui.message_box().as_deref(), Some("hi"));
    ui.keys("shift-tab");
    assert_eq!(ui.region(), "page");
    // Left and shown again, the page arrives the same way.
    ui.go_assets();
    assert_ne!(
        ui.region(),
        "page",
        "the side nav's click: the shell's focus"
    );
    let again = ui.go_community();
    assert_eq!(ui.region(), "page");
    assert_eq!(ui.focused(), Some(again));
    ui.type_text("!");
    assert!(ui.message_box().is_some_and(|t| t.ends_with('!')));
}

#[test]
fn the_first_tab_into_community_is_its_first_room() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.go_community();
    // The page arrives with the focus in its message box, its last stop
    // (U22k5b): Tab goes on through the shell's controls and comes into
    // the page at its start.
    assert_eq!(ui.region(), "page");
    let field = ui.focused().expect("the message box");
    // ("other": the shell's stops after the page, outside its landmarks.)
    assert_eq!(
        ui.tab_into_the_page(60),
        ["other", "workspace-rail", "side-nav", "page"]
    );
    let first = ui.focused().expect("the first room");
    // RoomList.tsx: the rooms come first; the second is "help".
    assert_eq!(ui.room(), "general");
    ui.keys("tab");
    ui.press("enter");
    assert_eq!(ui.room(), "help");
    // The room's stream opens and the box takes the focus back, as in the
    // TS (`disabled` flips, Composer.tsx:54-57).
    assert_eq!(ui.focused(), Some(field.clone()));
    // Around to the first room again: Enter picks it (and the box has the
    // focus again); Shift-Tab from the first room leaves the page.
    ui.tab_into_the_page(60);
    assert_eq!(ui.focused(), Some(first.clone()));
    ui.press("enter");
    assert_eq!(ui.room(), "general");
    assert_eq!(ui.focused(), Some(field));
    ui.tab_into_the_page(60);
    assert_eq!(ui.focused(), Some(first.clone()));
    ui.keys("shift-tab");
    assert_eq!(ui.region(), "side-nav");
    ui.keys("tab");
    assert_eq!(ui.focused(), Some(first));
    // The page's stops: its controls and the message box.
    let controls = ui.main_controls();
    assert!(controls >= 10, "{controls} controls");
    let (stops, next) = ui.page_stops();
    assert_eq!(stops, controls + 1, "every control, and the message box");
    assert_ne!(next, "page");
}

/// A press on a page control leaves the focus where it was: in the
/// message box, which has it on arrival (U22k5b) and so keeps the keys
/// after a click on a room or on the bell, or on the control Tab focused.
#[test]
fn a_press_on_a_community_control_leaves_the_focus_where_it_was() {
    let mut app = app();
    let mut ui = open(&mut app);
    let field = ui.go_community();
    assert_eq!(ui.region(), "page");
    ui.click("community-room-help");
    assert_eq!(ui.room(), "help");
    assert_eq!(ui.focused(), Some(field.clone()));
    ui.click("community-composer");
    assert_eq!(ui.focused(), Some(field.clone()));
    ui.click("community-room-general");
    assert_eq!(ui.room(), "general");
    assert_eq!(ui.focused(), Some(field.clone()));
    ui.click("community-notifications-toggle");
    assert_eq!(ui.focused(), Some(field.clone()));
    ui.type_text("hi");
    assert_eq!(ui.message_box().as_deref(), Some("hi"));

    // A control Tab focused keeps the focus through a press on another.
    ui.keys("shift-tab");
    let stop = ui.focused().expect("the control before the box");
    assert_ne!(stop, field);
    ui.click("community-notifications-toggle");
    assert_eq!(ui.focused(), Some(stop.clone()));
    // A press on another room: its stream opens, and the box takes the
    // focus back (`disabled` flips, Composer.tsx:54-57), from a control
    // that left the page with its room.
    ui.click("community-room-help");
    assert_eq!(ui.room(), "help");
    assert_eq!(ui.focused(), Some(field));
    assert_eq!(ui.region(), "page");
}
