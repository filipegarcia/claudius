//! The Keybindings page's accessibility (U22j) through claudius-a11y's
//! probe and the keyboard: the roles, names and states the React page
//! gives its controls (app/[workspaceId]/keybindings/page.tsx), the Tab
//! order against the DOM order, and Enter / Space on a tabbed-to control
//! doing what a click does. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::{Role, probe};
use claudius_gpui_theme::ThemeName;
use claudius_keybindings::KeybindingsData;
use claudius_keybindings::fixture::{Call, FixtureKeybindingsData, Gate};
use claudius_keybindings::page::KeybindingsPage;
use claudius_keybindings::view::{KeybindingsEvent, KeybindingsScreen};
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, ParentElement as _, Render, Styled as _,
    TestAppContext, TestDispatcher, VisualTestContext, Window, WindowOptions, div, px, size,
};
use gpui_apple::AppleTextSystem;

const WS: &str = "ws-1";

/// The page under a focused host, as the shell focuses a page on arrival:
/// gpui-kit's `Root` binds Tab / Shift-Tab, and its binding needs a
/// focused element under it (the host is not a tab stop itself).
struct Host {
    focus: FocusHandle,
    screen: Entity<KeybindingsScreen>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus)
            .size_full()
            .child(self.screen.clone())
    }
}

struct Ui {
    screen: Entity<KeybindingsScreen>,
    data: FixtureKeybindingsData,
    events: Arc<Mutex<Vec<KeybindingsEvent>>>,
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
    });
    cx
}

fn open(app: &mut TestAppContext, data: FixtureKeybindingsData) -> Ui {
    probe::enable();
    let d: Arc<dyn KeybindingsData> = Arc::new(data.clone());
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                let screen = cx.new(|cx| KeybindingsScreen::new(d, cx));
                cx.new(|cx| Host {
                    focus: cx.focus_handle(),
                    screen,
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1280.), px(1400.)));
    let (screen, focus) = cx.read(|cx| {
        let host = host.read(cx);
        (host.screen.clone(), host.focus.clone())
    });
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&screen, move |_, ev: &KeybindingsEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| s.sync(Some(WS.into()), ThemeName::Dark, cx));
    });
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&focus, cx);
    });
    let mut ui = Ui {
        screen,
        data,
        events,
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

    fn click(&mut self, selector: &str) {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let b = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    /// Tab, `n` times.
    fn tab(&mut self, n: usize) {
        for _ in 0..n {
            self.cx.simulate_keystrokes("tab");
            self.settle();
        }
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

    fn page<T>(&mut self, f: impl FnOnce(&KeybindingsPage) -> T) -> T {
        let screen = self.screen.clone();
        self.cx
            .read(|cx| f(screen.read(cx).page().expect("a mounted page")))
    }

    fn writes(&self) -> usize {
        self.data
            .calls()
            .iter()
            .filter(|c| matches!(c, Call::Write { .. }))
            .count()
    }

    fn events(&self) -> Vec<KeybindingsEvent> {
        self.events.lock().unwrap().clone()
    }
}

#[test]
fn the_header_s_controls_have_the_ts_s_roles_and_names() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureKeybindingsData::demo());
    // page.tsx:111-113.
    let chat = ui.find("keybindings-chat-link");
    assert_eq!((chat.role(), chat.name()), (Some(Role::Link), Some("Chat")));
    assert!(chat.focusable() && chat.clickable());
    // page.tsx:121-126: named by its text; no pressed state in the TS.
    let raw = ui.find("keybindings-toggle-raw");
    assert_eq!(
        (raw.role(), raw.name()),
        (Some(Role::Button), Some("Raw JSON"))
    );
    assert_eq!(raw.toggled(), None);
    assert!(raw.focusable() && raw.clickable());
    // page.tsx:127-133.
    let add = ui.find("keybindings-add");
    assert_eq!((add.role(), add.name()), (Some(Role::Button), Some("Add")));
    assert!(!add.disabled());
    assert!(add.focusable() && add.clickable());
    // page.tsx:134-140: `disabled` until the form is dirty.
    let save = ui.find("keybindings-save");
    assert_eq!(
        (save.role(), save.name()),
        (Some(Role::Button), Some("Save"))
    );
    assert!(save.disabled());
    assert!(!save.focusable() && !save.clickable());
    ui.click("keybindings-add");
    let save = ui.find("keybindings-save");
    assert_eq!(
        (save.role(), save.name()),
        (Some(Role::Button), Some("Save"))
    );
    assert!(!save.disabled());
    assert!(save.focusable() && save.clickable());
    // The raw view: the toggle reads "Form", and Add is `disabled`.
    ui.click("keybindings-toggle-raw");
    let raw = ui.find("keybindings-toggle-raw");
    assert_eq!((raw.role(), raw.name()), (Some(Role::Button), Some("Form")));
    let add = ui.find("keybindings-add");
    assert_eq!((add.role(), add.name()), (Some(Role::Button), Some("Add")));
    assert!(add.disabled());
    assert!(!add.focusable() && !add.clickable());
}

#[test]
fn save_is_disabled_and_renamed_while_it_saves() {
    let mut app = app();
    let data = FixtureKeybindingsData::demo();
    data.hold(Gate::Write);
    let mut ui = open(&mut app, data);
    ui.click("keybindings-add");
    ui.click("keybindings-save");
    assert_eq!(ui.writes(), 1);
    let save = ui.find("keybindings-save");
    assert_eq!(
        (save.role(), save.name()),
        (Some(Role::Button), Some("Saving\u{2026}"))
    );
    assert!(save.disabled());
    assert!(!save.focusable() && !save.clickable());
    ui.data.release(Gate::Write);
    ui.settle();
    let save = ui.find("keybindings-save");
    assert_eq!(save.name(), Some("Save"));
    assert!(save.disabled(), "saved: not dirty");
}

#[test]
fn each_row_s_remove_is_named_by_its_title() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureKeybindingsData::demo());
    let rows = ui.page(|p| p.total());
    assert_eq!(rows, 5);
    // page.tsx:187-193: an icon button, named by its `title`.
    for i in 0..rows {
        let b = ui.find(&format!("keybinding-remove-{i}"));
        assert_eq!(
            (b.role(), b.name()),
            (Some(Role::Button), Some("Remove")),
            "{i}"
        );
        assert!(b.focusable() && b.clickable());
    }
}

#[test]
fn tab_walks_the_header_in_the_dom_s_order_and_enter_presses() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureKeybindingsData::demo());
    // 1: the Chat link (page.tsx:111).
    ui.tab(1);
    ui.press("enter");
    assert_eq!(ui.events(), [KeybindingsEvent::Navigate("/".into())]);
    // 3: Add (page.tsx:127), after the Raw JSON toggle.
    ui.tab(2);
    ui.press("space");
    assert_eq!(ui.page(|p| p.total()), 6);
    assert!(!ui.page(|p| p.show_raw));
    // 4: Save (page.tsx:134), enabled now that the form is dirty.
    ui.tab(1);
    ui.press("enter");
    assert_eq!(ui.writes(), 1);
    assert_eq!(ui.events().len(), 1, "no second navigation");
}

#[test]
fn tab_reaches_the_raw_toggle_and_skips_a_disabled_save() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureKeybindingsData::demo());
    // Chat, Raw JSON, Add; Save is `disabled` (not dirty), so the fourth
    // to seventh stops are the first row's chord, key, command and Remove
    // (page.tsx:169-193).
    ui.tab(7);
    ui.press("enter");
    assert_eq!(ui.page(|p| p.total()), 4);
    assert_eq!(ui.writes(), 0, "Save was not a stop");
}

#[test]
fn enter_on_the_raw_toggle_switches_the_view() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureKeybindingsData::demo());
    // 2: the Raw JSON toggle (page.tsx:121).
    ui.tab(2);
    ui.press("enter");
    assert!(ui.page(|p| p.show_raw));
    assert_eq!(ui.find("keybindings-toggle-raw").name(), Some("Form"));
    // Still focused (same element): Space switches back.
    ui.press("space");
    assert!(!ui.page(|p| p.show_raw));
}
