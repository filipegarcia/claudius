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
use claudius_keybindings::types::Field;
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

    /// An edit Save takes.
    fn edit(&mut self) {
        let screen = self.screen.clone();
        self.cx.update(|window, cx| {
            screen.update(cx, |s, cx| s.type_into(0, Field::Key, "ctrl+y", window, cx))
        });
        self.settle();
    }

    /// The action of the row Add made, without which Save refuses.
    fn fill_added(&mut self) {
        let screen = self.screen.clone();
        self.cx.update(|window, cx| {
            screen.update(cx, |s, cx| {
                s.type_into(5, Field::Command, "chat:newline", window, cx)
            })
        });
        self.settle();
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
    ui.click("keybinding-remove-5");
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
    ui.edit();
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
    ui.fill_added();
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
    // to seventh stops are the first row's context, key, command and Remove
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

/// A binding row's three fields have no label: their placeholders name
/// them (page.tsx:172-226). The raw JSON textarea has neither a label nor
/// a placeholder (page.tsx:149-158): no name, as in the TS.
#[test]
fn a_row_s_fields_are_named_by_their_placeholders_and_the_raw_json_has_no_name() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureKeybindingsData::demo());
    let rows = ui.page(|p| p.total());
    assert!(rows > 0);
    let row = [
        (LINE, "context (e.g. Chat)"),
        (LINE, "key (e.g. ctrl+s, ctrl+k ctrl+s)"),
        (
            LINE,
            "action (e.g. chat:submit, command:clear), null to unbind",
        ),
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

// ---- U22k2d1: the page's body follows Tab's focus -----------------------------

impl Ui {
    fn bounds(&mut self, selector: &str) -> gpui::Bounds<gpui::Pixels> {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"))
    }

    /// A window that ends just above what `selector` draws (measured in
    /// the one it has): it starts below the body's fold.
    fn cut_above(&mut self, selector: &str) {
        let top = self.bounds(selector).top();
        self.cx.simulate_resize(size(px(1280.), top - px(8.)));
        self.settle();
        let area = self.bounds("keybindings-body");
        assert!(
            self.bounds(selector).top() > area.bottom(),
            "below the fold"
        );
    }
}

/// page.tsx:146's `overflow-y-auto` body: the last binding's Remove,
/// below the fold, is in view by its end when Tab reaches it, and is the
/// control Enter then presses. Chat, Raw JSON and Add, then four stops a
/// row (context, key, command, Remove): row `r`'s Remove is the `7 + 4r`th. (The row's fields before it, on its
/// line, are shown with it: without them it is shown by itself.)
#[test]
fn tab_scrolls_the_focused_remove_into_the_body() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureKeybindingsData::demo());
    let last = ui.page(|p| p.total()) - 1;
    let id = format!("keybinding-remove-{last}");
    ui.cut_above(&id);
    let stop = 7 + 4 * last;
    for _ in 1..stop {
        ui.press("tab");
    }
    ui.press("tab");
    let area = ui.bounds("keybindings-body");
    assert_eq!(ui.bounds(&id).bottom(), area.bottom());
    ui.press("enter");
    assert_eq!(ui.page(|p| p.total()), last, "the Remove Tab focused");
}

/// The last binding's context field (the `4 + 4r`th stop), below the fold
/// until Tab reaches it: then in view by its end, and it takes what is
/// typed.
#[test]
fn tab_scrolls_the_focused_field_into_the_body() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureKeybindingsData::demo());
    let last = ui.page(|p| p.total()) - 1;
    let id = format!("keybinding-context-{last}");
    ui.cut_above(&id);
    for _ in 1..4 + 4 * last {
        ui.press("tab");
    }
    let area = ui.bounds("keybindings-body");
    assert!(ui.bounds(&id).top() > area.bottom(), "still below");
    ui.press("tab");
    assert_eq!(ui.bounds(&id).bottom(), area.bottom());
    ui.cx.simulate_input("x");
    ui.settle();
    let screen = ui.screen.clone();
    let text = |f| ui.cx.read(|cx| screen.read(cx).input_text(last, f, cx));
    // Tab selected its text, as in the browser (GF630).
    assert_eq!(text(Field::Context).as_deref(), Some("x"));
    assert_eq!(
        text(Field::Command).as_deref(),
        Some("app:toggleTranscript")
    );
}

/// The raw JSON's textarea (page.tsx:149, `rows={28}`), taller than the
/// body and scrolled past its start: Tab's focus brings its start back
/// to the body's start, and it takes what is typed.
#[test]
fn tab_scrolls_the_focused_raw_json_into_the_body() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureKeybindingsData::demo());
    ui.click("keybindings-toggle-raw");
    assert!(ui.page(|p| p.show_raw));
    ui.cx.simulate_resize(size(px(1280.), px(320.)));
    ui.settle();
    let area = ui.bounds("keybindings-body");
    // Over the body beside the column (the textarea scrolls itself).
    ui.cx.simulate_event(gpui::ScrollEvent {
        position: gpui::point(area.left() + px(4.), area.center().y),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-2000.))),
        modifiers: Modifiers::default(),
        touch_phase: gpui::TouchPhase::Moved,
        source: gpui::ScrollSource::Pointer,
    });
    ui.settle();
    let raw = ui.bounds("keybindings-raw");
    assert!(raw.top() < area.top(), "scrolled past its start");
    assert!(raw.bottom() <= area.bottom(), "its end shows");
    let screen = ui.screen.clone();
    let before = ui
        .cx
        .read(|cx| screen.read(cx).raw_text(cx))
        .expect("the raw view");
    // The toggle, clicked, holds the focus: Tab goes on to the textarea
    // (Add and Save are `disabled`).
    ui.press("tab");
    assert_eq!(ui.bounds("keybindings-raw").top(), area.top());
    ui.cx.simulate_input("x");
    ui.settle();
    let after = ui
        .cx
        .read(|cx| screen.read(cx).raw_text(cx))
        .expect("the raw view");
    assert_eq!(after.len(), before.len() + 1, "the field Tab focused");
}

// ---- T07b2d6a: a disabled control leaves the Tab order ------------------------

impl Ui {
    fn focused(&mut self) -> Option<FocusHandle> {
        self.cx.update(|window, cx| window.focused(cx))
    }

    /// Shift-Tab (what gpui-kit's `Root` binds it to) from `from`.
    fn back_tab_from(&mut self, from: &FocusHandle) -> Option<FocusHandle> {
        self.cx.update(|window, cx| {
            window.focus(from, cx);
            window.focus_prev(cx);
        });
        self.settle();
        self.focused()
    }

    /// Tab (`focus_next`) from `from`.
    fn tab_from(&mut self, from: &FocusHandle) -> Option<FocusHandle> {
        self.cx.update(|window, cx| {
            window.focus(from, cx);
            window.focus_next(cx);
        });
        self.settle();
        self.focused()
    }
}

/// Save is `<button disabled={!dirty || saving}>` (page.tsx:134-140): no
/// Tab stop while it saves, a stop again once the form is dirty (T07b2d6a).
/// A keyboard Enter that starts the save leaves the focus on it, in its
/// place: the Tab key goes on to the first row's context, as from Chromium's
/// starting point, where a focus with no place left the key stranded.
#[test]
fn a_disabled_save_leaves_the_tab_order_and_keeps_its_place() {
    let mut app = app();
    let data = FixtureKeybindingsData::demo();
    data.hold(Gate::Write);
    let mut ui = open(&mut app, data);
    ui.click("keybindings-add");
    ui.fill_added();
    // Add holds the focus: Tab goes on to Save, then to the first row.
    ui.press("tab");
    let save = ui.focused().expect("Save is a stop once dirty");
    ui.press("tab");
    let after = ui.focused().expect("the stop after Save");
    assert_ne!(after, save);
    assert_eq!(ui.back_tab_from(&after), Some(save.clone()));

    // Enter on Save: it saves, `disabled`, and keeps the focus's place.
    ui.cx.update(|window, cx| window.focus(&save, cx));
    ui.settle();
    ui.press("enter");
    assert_eq!(ui.writes(), 1);
    let n = ui.find("keybindings-save");
    assert_eq!(
        (n.role(), n.name()),
        (Some(Role::Button), Some("Saving\u{2026}"))
    );
    assert!(n.disabled() && !n.focusable() && !n.clickable());
    assert_eq!(ui.focused(), Some(save.clone()), "its place kept");
    ui.press("enter");
    assert_eq!(ui.writes(), 1, "which presses nothing");
    ui.cx.simulate_keystrokes("tab");
    ui.settle();
    assert_eq!(ui.focused(), Some(after.clone()), "Tab goes on after it");
    let before = ui.back_tab_from(&after);
    assert!(
        before.is_some() && before != Some(save.clone()),
        "Shift-Tab skips the disabled Save"
    );

    // Saved (not dirty, still disabled), then dirty again: a stop again.
    ui.data.release(Gate::Write);
    ui.settle();
    assert!(ui.find("keybindings-save").disabled());
    ui.click("keybindings-add");
    assert!(!ui.find("keybindings-save").disabled());
    let next = ui.tab_from(&save).expect("the stop after Save");
    assert_eq!(ui.back_tab_from(&next), Some(save));
}
