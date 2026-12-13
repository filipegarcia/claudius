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

// ---- text fields (U22k4a) and the Tab ring (U22i1) ---------------------------

/// A stop of the Tab ring: its focus, and its text field's role and name
/// when it is one.
type Stop = (FocusHandle, Option<(Role, String)>);

impl Ui {
    /// The text fields drawn, top to bottom then left to right: the role
    /// and the accessible name of the editor gpui-component draws for each
    /// (U22k4a, through U22h5's probe). A field without a label is named
    /// by its placeholder, and "" is a field with neither.
    fn fields(&mut self) -> Vec<(Role, String)> {
        self.cx.update(|window, _| {
            probe::fields(window)
                .iter()
                .map(|f| {
                    (
                        f.role().expect("a field's role"),
                        f.name().unwrap_or_default().to_owned(),
                    )
                })
                .collect()
        })
    }

    /// The text field that holds the focus: its role and name.
    fn focused_field(&mut self) -> Option<(Role, String)> {
        use gpui_kit::test::TestQueryExt as _;
        self.cx.update(|window, _| {
            window
                .elements()
                .into_iter()
                .filter(|e| {
                    e.path()
                        .last()
                        .is_some_and(|id| id.to_string() == "input-state")
                })
                .find(|e| e.focused() == Some(true))
                .map(|e| {
                    (
                        e.role().expect("a field's role"),
                        e.label().unwrap_or_default().to_owned(),
                    )
                })
        })
    }

    /// The multi-line fields that keep Tab or Shift-Tab for themselves: a
    /// click in each drawn one, then the key. Each is checked on its own,
    /// wherever it sits in the ring.
    fn fields_that_keep_tab(&mut self) -> Vec<(String, &'static str)> {
        let areas: Vec<_> = self.cx.update(|window, _| {
            probe::fields(window)
                .into_iter()
                .filter(|f| f.role() == Some(Role::MultilineTextInput))
                .collect()
        });
        let mut kept = Vec::new();
        for area in areas {
            for key in ["tab", "shift-tab"] {
                self.cx
                    .simulate_click(area.bounds.center(), gpui::Modifiers::none());
                self.settle();
                let before = self.cx.update(|window, cx| window.focused(cx));
                assert!(before.is_some(), "a click focuses {:?}", area.name());
                self.cx.simulate_keystrokes(key);
                self.settle();
                if self.cx.update(|window, cx| window.focused(cx)) == before {
                    kept.push((area.name().unwrap_or_default().to_owned(), key));
                }
            }
        }
        kept
    }

    /// One lap of the Tab ring with `key` ("tab" or "shift-tab"), from the
    /// focused stop back to it: the stop each press lands on. A press that
    /// leaves the focus where it was is a field that keeps the key: the
    /// trap this looks for (a walk that only counts forward to a stop
    /// before the field never sees it, U22kx).
    #[track_caller]
    fn lap(&mut self, key: &str) -> Vec<Stop> {
        let focused = |ui: &mut Self| {
            ui.cx
                .update(|window, cx| window.focused(cx))
                .expect("a focused stop")
        };
        let start = focused(self);
        let mut stops: Vec<Stop> = Vec::new();
        loop {
            let before = focused(self);
            self.cx.simulate_keystrokes(key);
            self.settle();
            let now = focused(self);
            assert!(
                now != before,
                "{key} stays in {:?}, after {} stops",
                self.focused_field(),
                stops.len()
            );
            let field = self.focused_field();
            let done = now == start;
            stops.push((now, field));
            if done {
                return stops;
            }
            assert!(stops.len() < 400, "{key}: the ring does not close");
        }
    }
}

/// The text fields among a lap's stops, in the lap's order.
fn fields_of(lap: &[Stop]) -> Vec<(Role, &str)> {
    lap.iter()
        .filter_map(|(_, f)| f.as_ref().map(|(role, name)| (*role, name.as_str())))
        .collect()
}

/// A Shift-Tab lap visits the Tab lap's stops in the opposite order (both
/// end on the stop they began on).
#[track_caller]
fn assert_mirrored(forth: &[Stop], back: &[Stop]) {
    let handles = |lap: &[Stop]| lap.iter().map(|(h, _)| h.clone()).collect::<Vec<_>>();
    let (mut f, b) = (handles(forth), handles(back));
    assert_eq!(f.len(), b.len(), "the two laps have as many stops");
    assert!(f.len() > 1, "more than one stop");
    let last = f.len() - 1;
    f[..last].reverse();
    assert!(f == b, "Shift-Tab is Tab backwards");
    for (i, stop) in f.iter().enumerate() {
        assert!(!f[..i].contains(stop), "stop {i} comes twice in one lap");
    }
}

const LINE: Role = Role::TextInput;
const AREA: Role = Role::MultilineTextInput;

fn named(fields: &[(Role, &str)]) -> Vec<(Role, String)> {
    fields.iter().map(|(r, n)| (*r, (*n).to_owned())).collect()
}

/// A binding row's five fields have no label: their placeholders name
/// them (page.tsx:172-226). The raw JSON textarea has neither a label nor
/// a placeholder (page.tsx:149-158): no name, as in the TS.
#[test]
fn a_row_s_fields_are_named_by_their_placeholders_and_the_raw_json_has_no_name() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureKeybindingsData::demo());
    let rows = ui.page(|p| p.bindings.len());
    assert!(rows > 0);
    let row = [
        (LINE, "chord (optional)"),
        (LINE, "key (e.g. ctrl+s)"),
        (LINE, "command (e.g. submit, interrupt, /clear)"),
        (LINE, "when (optional, e.g. \"input.focused\")"),
        (LINE, "args JSON (optional)"),
    ];
    assert_eq!(ui.fields(), named(&row.repeat(rows)));
    ui.click("keybindings-toggle-raw");
    assert_eq!(ui.fields(), named(&[(AREA, "")]));
}

/// Tab and Shift-Tab leave the raw JSON textarea, as a browser's
/// `<textarea>` (page.tsx:149): the whole ring is lapped both ways through
/// it.
#[test]
fn tab_laps_the_ring_both_ways_through_the_raw_json() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureKeybindingsData::demo());
    ui.click("keybindings-toggle-raw");
    let before = ui.cx.read(|cx| ui.screen.read(cx).raw_text(cx));
    assert_eq!(ui.fields_that_keep_tab(), []);
    let forth = ui.lap("tab");
    assert_eq!(fields_of(&forth), [(AREA, "")]);
    let back = ui.lap("shift-tab");
    assert_mirrored(&forth, &back);
    // Neither key indented the text.
    assert_eq!(ui.cx.read(|cx| ui.screen.read(cx).raw_text(cx)), before);
    assert!(!ui.page(|p| p.dirty));
}
