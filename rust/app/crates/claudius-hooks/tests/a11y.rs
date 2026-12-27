//! The Hooks page's accessibility (U22j) through claudius-a11y's probe and
//! the keyboard: the roles, names and states the React page gives its
//! controls (app/[workspaceId]/hooks/page.tsx,
//! components/nav/ScopeToggle.tsx), the Tab order against the DOM order,
//! and Enter / Space on a tabbed-to control doing what a click does.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::{Role, Toggled, probe};
use claudius_gpui_theme::ThemeName;
use claudius_hooks::HooksData;
use claudius_hooks::fixture::{Call, DEMO_CWD, FixtureHooksData, Gate, demo_route, path_for};
use claudius_hooks::form::Toggle;
use claudius_hooks::page::HooksPage;
use claudius_hooks::types::{HOOK_EVENTS, HandlerType, IaScope, SettingsScope};
use claudius_hooks::view::{Field, HooksEvent, HooksScreen};
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, ParentElement as _, Render, Styled as _,
    TestAppContext, TestDispatcher, VisualTestContext, Window, WindowOptions, div, px, size,
};
use gpui_apple::AppleTextSystem;

/// The page under a focused host, as the shell focuses a page on arrival:
/// gpui-kit's `Root` binds Tab / Shift-Tab, and its binding needs a
/// focused element under it (the host is not a tab stop itself).
struct Host {
    focus: FocusHandle,
    screen: Entity<HooksScreen>,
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
    screen: Entity<HooksScreen>,
    data: FixtureHooksData,
    events: Arc<Mutex<Vec<HooksEvent>>>,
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

fn open(app: &mut TestAppContext, data: FixtureHooksData) -> Ui {
    probe::enable();
    let d: Arc<dyn HooksData> = Arc::new(data.clone());
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                let screen = cx.new(|cx| HooksScreen::new(d, cx));
                cx.new(|cx| Host {
                    focus: cx.focus_handle(),
                    screen,
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1280.), px(2400.)));
    let (screen, focus) = cx.read(|cx| {
        let host = host.read(cx);
        (host.screen.clone(), host.focus.clone())
    });
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&screen, move |_, ev: &HooksEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| s.sync(Some(demo_route()), ThemeName::Dark, cx));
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

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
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

    fn drawn(&mut self, id: &str) -> bool {
        self.cx
            .update(|window, _| probe::find(window, id))
            .is_some()
    }

    fn page<T>(&mut self, f: impl FnOnce(&HooksPage) -> T) -> T {
        let screen = self.screen.clone();
        self.cx
            .read(|cx| f(screen.read(cx).page().expect("a mounted page")))
    }

    fn screen(&mut self, f: impl FnOnce(&mut HooksScreen, &mut Window, &mut Context<HooksScreen>)) {
        let screen = self.screen.clone();
        self.cx.update(|window, cx| {
            screen.update(cx, |s, cx| f(s, window, cx));
        });
        self.settle();
    }

    fn lists(&self) -> usize {
        self.data
            .calls()
            .iter()
            .filter(|c| matches!(c, Call::List { .. }))
            .count()
    }

    fn events(&self) -> Vec<HooksEvent> {
        self.events.lock().unwrap().clone()
    }
}

#[test]
fn the_header_s_controls_have_the_ts_s_roles_and_names() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    // page.tsx:101.
    let chat = ui.find("hooks-chat-link");
    assert_eq!((chat.role(), chat.name()), (Some(Role::Link), Some("Chat")));
    assert!(chat.focusable() && chat.clickable());
    // ScopeToggle.tsx:32-34 (`role="radiogroup"`, labelled "Scope").
    let group = ui.find("hooks-scope-toggle");
    assert_eq!(
        (group.role(), group.name()),
        (Some(Role::RadioGroup), Some("Scope"))
    );
    assert!(!group.focusable(), "the group is not a tab stop");
    // ScopeToggle.tsx:43-72 (`role="radio"`, `aria-checked`).
    let ws = ui.find("hooks-scope-workspace");
    assert_eq!(
        (ws.role(), ws.name(), ws.toggled()),
        (
            Some(Role::RadioButton),
            Some("Workspace"),
            Some(Toggled::True)
        )
    );
    let acc = ui.find("hooks-scope-account");
    assert_eq!(
        (acc.role(), acc.name(), acc.toggled()),
        (
            Some(Role::RadioButton),
            Some("Account"),
            Some(Toggled::False)
        )
    );
    assert!(acc.focusable() && acc.clickable());
    // page.tsx:133-138, :139-144: named by their text.
    let refresh = ui.find("hooks-refresh");
    assert_eq!(
        (refresh.role(), refresh.name()),
        (Some(Role::Button), Some("Refresh"))
    );
    let add = ui.find("hooks-add");
    assert_eq!((add.role(), add.name()), (Some(Role::Button), Some("Add")));
    assert_eq!(add.expanded(), None, "the TS gives Add no expanded state");
    assert!(add.focusable() && add.clickable());
    // page.tsx:122-129: there while the search holds text; `aria-label`.
    assert!(!ui.drawn("hooks-search-clear"));
    ui.screen(|s, w, cx| s.search("compact", w, cx));
    let clear = ui.find("hooks-search-clear");
    assert_eq!(
        (clear.role(), clear.name()),
        (Some(Role::Button), Some("Clear search"))
    );
    assert!(clear.focusable() && clear.clickable());
    ui.click("hooks-scope-account");
    assert_eq!(
        ui.find("hooks-scope-workspace").toggled(),
        Some(Toggled::False)
    );
    assert_eq!(
        ui.find("hooks-scope-account").toggled(),
        Some(Toggled::True)
    );
}

#[test]
fn the_scope_bar_s_buttons_and_the_disable_box() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    // page.tsx:152-163: the label and the count's inline `<span>` run
    // together in the name; the `title` (the file's path) describes it.
    for (scope, label) in [
        (SettingsScope::Project, "Project"),
        (SettingsScope::Local, "Local"),
    ] {
        let n = ui.page(|p| p.scope_total(scope));
        let b = ui.find(&format!("hooks-tab-{}", scope.as_str()));
        assert_eq!(b.role(), Some(Role::Button));
        assert_eq!(b.name(), Some(format!("{label}{n}").as_str()));
        assert_eq!(b.description(), Some(path_for(scope).as_str()));
        assert!(b.focusable() && b.clickable());
    }
    assert!(ui.page(|p| p.scope_total(SettingsScope::Project)) > 0);
    // page.tsx:167-176: a checkbox named by its `<label>`.
    let off = ui.find("hooks-disable-all");
    assert_eq!(
        (off.role(), off.name(), off.toggled()),
        (
            Some(Role::CheckBox),
            Some("disableAllHooks"),
            Some(Toggled::False)
        )
    );
    assert!(off.focusable() && off.clickable());
    ui.click("hooks-disable-all");
    assert_eq!(ui.find("hooks-disable-all").toggled(), Some(Toggled::True));
}

#[test]
fn an_event_s_row_is_a_named_button_that_says_whether_it_is_open() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    // page.tsx:246-268: the name, the description, "can block", the count.
    let row = ui.find("hook-event-PreToolUse");
    assert_eq!(row.role(), Some(Role::Button));
    assert_eq!(
        row.name(),
        Some("PreToolUse \u{2014} Before any tool execution. Can deny. can block 2")
    );
    assert_eq!(row.expanded(), Some(false));
    assert!(row.focusable() && row.clickable());
    ui.click("hook-event-PreToolUse");
    assert_eq!(ui.find("hook-event-PreToolUse").expanded(), Some(true));
    // One that can't block.
    let spec = HOOK_EVENTS
        .iter()
        .find(|e| e.name == "PostToolUse")
        .unwrap();
    let n = ui.page(|p| p.count("PostToolUse"));
    let row = ui.find("hook-event-PostToolUse");
    assert_eq!(
        row.name(),
        Some(format!("PostToolUse \u{2014} {} {n}", spec.description).as_str())
    );
    // page.tsx:276-284: an icon button, named by its `title`.
    for i in 0..2 {
        let b = ui.find(&format!("hook-remove-PreToolUse-{i}"));
        assert_eq!((b.role(), b.name()), (Some(Role::Button), Some("Remove")));
        assert!(b.focusable() && b.clickable());
    }
    ui.click("hook-event-PreToolUse");
    assert_eq!(ui.find("hook-event-PreToolUse").expanded(), Some(false));
}

#[test]
fn the_add_form_s_selects_are_named_by_their_labels() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    ui.click("hooks-add");
    // page.tsx:541, :568: the `Field`'s `<label>`.
    let event = ui.find("hook-form-event");
    assert_eq!(
        (event.role(), event.name(), event.expanded()),
        (Some(Role::ComboBox), Some("Event"), Some(false))
    );
    let kind = ui.find("hook-form-type");
    assert_eq!(
        (kind.role(), kind.name()),
        (Some(Role::ComboBox), Some("Handler type"))
    );
    assert!(!ui.drawn("hook-form-method"));
    // page.tsx:614: the http handler's Method.
    ui.click("hook-form-type");
    ui.click("hook-form-type-option-http");
    assert_eq!(
        ui.page(|p| p.form.as_ref().unwrap().handler),
        HandlerType::Http
    );
    let method = ui.find("hook-form-method");
    assert_eq!(
        (method.role(), method.name()),
        (Some(Role::ComboBox), Some("Method"))
    );
    // page.tsx:631-643: the hint under the select is in the label too.
    ui.click("hook-form-event");
    assert_eq!(ui.find("hook-form-event").expanded(), Some(true));
    ui.click("hook-form-event-option-PermissionRequest");
    assert_eq!(
        ui.find("hook-form-type").name(),
        Some(
            "Handler type agent handlers can't run on PermissionRequest \u{2014} use command or http."
        )
    );
    ui.click("hook-form-event");
    ui.click("hook-form-event-option-PreSkillShellCommand");
    assert_eq!(
        ui.find("hook-form-type").name(),
        Some(
            "Handler type prompt and agent handlers can't run on PreSkillShellCommand \u{2014} use command or http."
        )
    );
    ui.click("hook-form-event");
    ui.keys("i enter");
    assert_eq!(ui.page(|p| p.form.as_ref().unwrap().event), "Interrupt");
    assert_eq!(ui.find("hook-form-type").name(), Some("Handler type"));
}

#[test]
fn the_add_form_s_toggles_and_buttons() {
    let mut app = app();
    let data = FixtureHooksData::demo();
    let mut ui = open(&mut app, data);
    ui.click("hooks-add");
    // page.tsx:708-717, :819-832: checkboxes named by their `<label>`s; the
    // `title` is the label's, so the checkbox has no description.
    for (id, name) in [
        ("async", "async"),
        ("async-rewake", "asyncRewake"),
        ("once", "once"),
        ("onfailure-block", "onFailure: block"),
    ] {
        let t = ui.find(&format!("hook-form-toggle-{id}"));
        assert_eq!(
            (t.role(), t.name(), t.toggled()),
            (Some(Role::CheckBox), Some(name), Some(Toggled::False)),
            "{id}"
        );
        assert_eq!(t.description(), None, "{id}");
        assert!(t.focusable() && t.clickable());
    }
    ui.click("hook-form-toggle-once");
    assert_eq!(
        ui.find("hook-form-toggle-once").toggled(),
        Some(Toggled::True)
    );
    assert_eq!(
        ui.find("hook-form-toggle-async").toggled(),
        Some(Toggled::False)
    );
    // page.tsx:778-791.
    let cancel = ui.find("hook-form-cancel");
    assert_eq!(
        (cancel.role(), cancel.name()),
        (Some(Role::Button), Some("Cancel"))
    );
    let save = ui.find("hook-form-save");
    assert_eq!(
        (save.role(), save.name()),
        (Some(Role::Button), Some("Save"))
    );
    assert!(!save.disabled());
    assert!(save.focusable() && save.clickable());
    // `disabled={submitting}`: marked, renamed, and out of the Tab order.
    ui.data.hold(Gate::Add);
    ui.screen(|s, w, cx| s.fill(Field::Command, "./notify.sh", w, cx));
    ui.click("hook-form-save");
    let save = ui.find("hook-form-save");
    assert_eq!(
        (save.role(), save.name()),
        (Some(Role::Button), Some("Saving\u{2026}"))
    );
    assert!(save.disabled());
    assert!(!save.focusable() && !save.clickable());
    ui.data.release(Gate::Add);
    ui.settle();
    assert!(!ui.drawn("hook-form-save"), "the form closed");
}

#[test]
fn tab_walks_the_header_in_the_dom_s_order_and_enter_presses() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    // 1: the Chat link (page.tsx:101).
    ui.tab(1);
    ui.press("enter");
    assert_eq!(ui.events(), [HooksEvent::Navigate("/".into())]);
    // 3: the Account radio (ScopeToggle.tsx:58), after Workspace.
    ui.tab(2);
    ui.press("space");
    assert_eq!(ui.page(|p| p.ia_scope), IaScope::Account);
    // 2: back one, the Workspace radio (ScopeToggle.tsx:43).
    ui.keys("shift-tab");
    ui.press("enter");
    assert_eq!(ui.page(|p| p.ia_scope), IaScope::Workspace);
    // 4: the search field (page.tsx:114): typing goes to it.
    ui.tab(2);
    ui.cx.simulate_input("zzz");
    ui.settle();
    assert_eq!(ui.page(|p| p.query.clone()), "zzz");
    // 5: its Clear button (page.tsx:122), there now.
    ui.tab(1);
    ui.press("enter");
    assert_eq!(ui.page(|p| p.query.clone()), "");
    assert_eq!(ui.events().len(), 1, "no second navigation");
}

#[test]
fn tab_goes_on_to_refresh_add_the_scope_bar_and_the_form() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    // Chat, Workspace, Account, the search field, then 5: Refresh
    // (page.tsx:133).
    ui.tab(5);
    assert_eq!(ui.lists(), 1);
    ui.press("enter");
    assert_eq!(ui.lists(), 2);
    // 6: Add (page.tsx:139).
    ui.tab(1);
    ui.press("space");
    assert!(ui.page(|p| p.form.is_some()));
    // 8: Local (page.tsx:152), after Project.
    ui.tab(2);
    ui.press("enter");
    assert_eq!(ui.page(|p| p.scope), SettingsScope::Local);
    // 7: Project.
    ui.keys("shift-tab");
    ui.press("enter");
    assert_eq!(ui.page(|p| p.scope), SettingsScope::Project);
    // 9: disableAllHooks (page.tsx:168).
    ui.tab(2);
    ui.press("space");
    assert!(ui.data.calls().contains(&Call::SetDisabled {
        scope: SettingsScope::Project,
        cwd: DEMO_CWD.into(),
        disabled: true
    }));
    // The form comes before the rows (page.tsx:181): the Event select,
    // the Matcher, the Handler type, the Command, the Timeout, then 15:
    // the async toggle (page.tsx:708).
    ui.tab(6);
    ui.press("space");
    assert!(ui.page(|p| p.form.as_ref().unwrap().is_on(Toggle::Async)));
}

// ---- T07b2d6a: a disabled control's place ------------------------------------

impl Ui {
    fn focused(&mut self) -> Option<FocusHandle> {
        self.cx.update(|window, cx| window.focused(cx))
    }

    /// The focus a middle-button press on `selector` leaves: GPUI focuses a
    /// focusable element on any button's press, and only a left press
    /// clicks.
    fn press_focus(&mut self, selector: &'static str) -> Option<FocusHandle> {
        let at = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"))
            .center();
        self.cx
            .simulate_mouse_down(at, gpui::MouseButton::Middle, Modifiers::none());
        self.cx
            .simulate_mouse_up(at, gpui::MouseButton::Middle, Modifiers::none());
        self.settle();
        self.focused()
    }

    /// Tab (what gpui-kit's `Root` binds it to) from `from`.
    fn tab_from(&mut self, from: &FocusHandle) -> Option<FocusHandle> {
        self.cx.update(|window, cx| {
            window.focus(from, cx);
            window.focus_next(cx);
        });
        self.settle();
        self.focused()
    }
}

/// The form's `<button disabled={submitting}>` (page.tsx:892) is no Tab
/// stop while it saves (T07b2d6a): Tab from Cancel, the stop before it,
/// passes it by. Pressed from the keyboard, it keeps its place: the focus
/// stays on it and Shift-Tab goes back to Cancel, as from Chromium's
/// starting point (a focus no frame paints never reaches `Root`'s
/// binding). A refused save leaves it a stop again.
#[test]
fn a_disabled_save_leaves_the_tab_order_and_keeps_its_place() {
    let mut app = app();
    let data = FixtureHooksData::demo();
    data.hold(Gate::Add);
    data.set_add_reply(Some(claudius_hooks::data::Reply::Failed(400)));
    let mut ui = open(&mut app, data);
    ui.click("hooks-add");
    ui.screen(|s, w, cx| s.fill(Field::Command, "./notify.sh", w, cx));
    let cancel = ui
        .press_focus("hook-form-cancel")
        .expect("Cancel is focusable");
    let save = ui.press_focus("hook-form-save").expect("Save is focusable");
    assert_ne!(save, cancel);
    assert_eq!(ui.tab_from(&cancel), Some(save.clone()));

    // Tab put the focus on Save: Enter sends the form.
    ui.press("enter");
    assert!(ui.page(|p| p.form.as_ref().unwrap().submitting));
    let n = ui.find("hook-form-save");
    assert_eq!(
        (n.role(), n.name()),
        (Some(Role::Button), Some("Saving\u{2026}"))
    );
    assert!(n.disabled() && !n.focusable() && !n.clickable());
    assert_eq!(ui.focused(), Some(save.clone()), "its place kept");
    let adds = |ui: &Ui| {
        ui.data
            .calls()
            .iter()
            .filter(|c| matches!(c, Call::Add { .. }))
            .count()
    };
    ui.press("enter");
    assert_eq!(adds(&ui), 1, "Enter on it sends nothing more");
    ui.keys("shift-tab");
    assert_eq!(
        ui.focused(),
        Some(cancel.clone()),
        "Shift-Tab goes on from it"
    );
    let after = ui.tab_from(&cancel);
    assert!(
        after.is_some() && after != Some(save.clone()),
        "Tab skips the disabled Save"
    );

    // The POST is refused: the form stays, and Save is a stop again.
    ui.data.release(Gate::Add);
    ui.settle();
    assert!(!ui.page(|p| p.form.as_ref().unwrap().submitting));
    assert_eq!(ui.tab_from(&cancel), Some(save));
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

/// A lap's fields from the field named `first` on (a lap starts wherever
/// the focus was).
#[track_caller]
fn starting_at<'a>(fields: Vec<(Role, &'a str)>, first: &str) -> Vec<(Role, &'a str)> {
    let at = fields
        .iter()
        .position(|(_, name)| *name == first)
        .unwrap_or_else(|| panic!("{first:?} is not among {fields:?}"));
    let mut fields = fields;
    fields.rotate_left(at);
    fields
}

const LINE: Role = Role::TextInput;
const AREA: Role = Role::MultilineTextInput;

fn named(fields: &[(Role, &str)]) -> Vec<(Role, String)> {
    fields.iter().map(|(r, n)| (*r, (*n).to_owned())).collect()
}

const SEARCH: (Role, &str) = (LINE, "Search hooks");
const MATCHER: (Role, &str) = (LINE, "Matcher (string, pipe-list, or regex)");
const TIMEOUT: (Role, &str) = (LINE, "Timeout (seconds)");
const IF: (Role, &str) = (
    LINE,
    "If (rule filter \u{2014} runs only when tool call matches, e.g. Bash(git *))",
);
/// The `<label>` holds the hint under the field too (page.tsx:657-668).
const MODEL: (Role, &str) = (
    LINE,
    "Model (optional) An alias like haiku or a full model id.",
);

/// The add form's fields for each handler type, top to bottom.
fn form_fields(kind: &str) -> Vec<(Role, &'static str)> {
    let own: &[(Role, &str)] = match kind {
        // page.tsx:594.
        "command" => &[(LINE, "Command"), TIMEOUT],
        // page.tsx:606, :625.
        "http" => &[(LINE, "URL"), (AREA, "Headers (JSON)"), TIMEOUT],
        // page.tsx:639, :657.
        "prompt" => &[(AREA, "Prompt"), MODEL, TIMEOUT],
        "agent" => &[(AREA, "What to verify"), MODEL, TIMEOUT],
        // page.tsx:728-758, :813: server, tool, input and timeout for an MCP tool.
        "mcp_tool" => &[
            (LINE, "Server (an already-configured MCP server)"),
            (LINE, "Tool (its name on that server)"),
            (AREA, "Input (JSON)"),
            TIMEOUT,
        ],
        _ => unreachable!(),
    };
    let mut all = vec![SEARCH, MATCHER];
    all.extend_from_slice(own);
    all.push(IF);
    all
}

fn with_form(app: &mut TestAppContext, kind: &str) -> Ui {
    let mut ui = open(app, FixtureHooksData::demo());
    ui.click("hooks-add");
    if kind != "command" {
        ui.click("hook-form-type");
        ui.click(&format!("hook-form-type-option-{kind}"));
    }
    ui
}

/// The search is named by its `aria-label` (page.tsx:118), each form field
/// by its `Field`'s `<label>` (page.tsx:797-803), for every handler type;
/// the three textareas are multi-line fields.
#[test]
fn the_text_fields_are_named_by_their_labels() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    assert_eq!(ui.fields(), named(&[SEARCH]), "no form yet");
    for kind in ["command", "http", "prompt", "agent", "mcp_tool"] {
        let mut app = self::app();
        let mut ui = with_form(&mut app, kind);
        assert_eq!(ui.fields(), named(&form_fields(kind)), "{kind}");
    }
}

/// Tab and Shift-Tab leave the form's textareas, as a browser's
/// `<textarea>` (page.tsx:626, :640, :682): the whole ring is lapped both
/// ways for each handler type that has one, through the fields in the
/// DOM's order.
fn laps_both_ways(kind: &str) {
    let mut app = app();
    let mut ui = with_form(&mut app, kind);
    assert_eq!(ui.fields_that_keep_tab(), [], "{kind}");
    let forth = ui.lap("tab");
    assert_eq!(
        starting_at(fields_of(&forth), SEARCH.1),
        form_fields(kind),
        "{kind}"
    );
    let back = ui.lap("shift-tab");
    assert_mirrored(&forth, &back);
    // Neither key wrote into a field.
    let screen = ui.screen.clone();
    let texts = ui.cx.read(|cx| screen.read(cx).texts(cx));
    assert_eq!(
        (
            texts.headers.as_str(),
            texts.prompt.as_str(),
            texts.input.as_str()
        ),
        ("", "", ""),
        "{kind}"
    );
}

#[test]
fn tab_laps_the_ring_both_ways_through_the_headers_textarea() {
    laps_both_ways("http");
}

#[test]
fn tab_laps_the_ring_both_ways_through_the_prompt_textarea() {
    laps_both_ways("prompt");
}

#[test]
fn tab_laps_the_ring_both_ways_through_the_agent_s_textarea() {
    laps_both_ways("agent");
}

#[test]
fn tab_laps_the_ring_both_ways_through_the_arguments_textarea() {
    laps_both_ways("mcp_tool");
}

// ---- U22k2d: the page's scroll area follows Tab's focus ---------------------

/// Tab, pressed and released, until what `at` finds has its end at
/// `area`'s end: how many it took. Until then it stays below the area.
fn tab_until_shown(
    ui: &mut Ui,
    area: gpui::Bounds<gpui::Pixels>,
    at: impl Fn(&mut Ui) -> gpui::Bounds<gpui::Pixels>,
) -> usize {
    let mut steps = 0;
    loop {
        let b = at(ui);
        if b.bottom() == area.bottom() {
            return steps;
        }
        assert!(b.bottom() > area.bottom(), "step {steps}: above the end?");
        assert!(steps < 120, "never came into view");
        ui.press("tab");
        steps += 1;
    }
}

/// page.tsx's `overflow-auto` body: the last event row, below the fold,
/// comes into view by its end when Tab reaches it, and is the row Enter
/// then opens.
#[test]
fn tab_scrolls_the_focused_row_into_the_page() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureHooksData::demo());
    ui.cx.simulate_resize(size(px(1280.), px(240.)));
    ui.settle();
    let area = ui.cx.debug_bounds("hooks-body").unwrap();
    let id = ui
        .cx
        .update(|window, _| probe::all(window))
        .iter()
        .filter(|s| {
            s.path
                .last()
                .is_some_and(|id| id.starts_with("hook-event-"))
        })
        .max_by(|a, b| {
            let top = |s: &probe::Snapshot| f32::from(s.bounds.unwrap().top());
            top(a).total_cmp(&top(b))
        })
        .and_then(|s| s.path.last().cloned())
        .expect("an event row");
    let row = |ui: &mut Ui| ui.find(&id).bounds.unwrap();
    assert!(row(&mut ui).top() > area.bottom(), "below the fold");
    assert_eq!(ui.find(&id).expanded(), Some(false));
    let steps = tab_until_shown(&mut ui, area, row);
    assert!(steps > 0);
    ui.press("enter");
    assert_eq!(ui.find(&id).expanded(), Some(true), "the row Tab focused");
}

/// The add form's "Timeout (seconds)" (a single-line `Input` in its frame,
/// U22k2d): below the fold in a short window, Tab scrolls it into
/// `hooks-body` and gives it the keyboard.
#[test]
fn tab_scrolls_the_focused_single_line_field_into_the_page() {
    let mut app = app();
    let mut ui = with_form(&mut app, "command");
    ui.cx.simulate_resize(size(px(1280.), px(260.)));
    ui.settle();
    let area = ui.cx.debug_bounds("hooks-body").unwrap();
    let frame = |ui: &mut Ui| ui.cx.debug_bounds("hook-form-timeout").unwrap();
    assert!(frame(&mut ui).top() > area.bottom(), "below the fold");
    let steps = tab_until_shown(&mut ui, area, frame);
    assert!(steps > 0);
    ui.cx.simulate_input("9");
    ui.settle();
    let screen = ui.screen.clone();
    let texts = ui.cx.read(|cx| screen.read(cx).texts(cx));
    assert!(
        texts.timeout.ends_with('9'),
        "the field Tab focused: {texts:?}"
    );
}

/// The add form's "Headers (JSON)" (a `Textarea` in its frame, U22k2d):
/// below the fold in a short window, Tab scrolls it into `hooks-body` and
/// gives it the keyboard.
#[test]
fn tab_scrolls_the_focused_textarea_into_the_page() {
    let mut app = app();
    let mut ui = with_form(&mut app, "http");
    ui.cx.simulate_resize(size(px(1280.), px(260.)));
    ui.settle();
    let area = ui.cx.debug_bounds("hooks-body").unwrap();
    let frame = |ui: &mut Ui| ui.cx.debug_bounds("hook-form-headers").unwrap();
    assert!(frame(&mut ui).top() > area.bottom(), "below the fold");
    let steps = tab_until_shown(&mut ui, area, frame);
    assert!(steps > 0);
    ui.cx.simulate_input("x");
    ui.settle();
    let screen = ui.screen.clone();
    let texts = ui.cx.read(|cx| screen.read(cx).texts(cx));
    assert!(
        texts.headers.ends_with('x'),
        "the textarea Tab focused: {texts:?}"
    );
}

#[test]
fn pre_skill_shell_command_interrupt_and_mcp_tool_on_failure_a11y() {
    let mut app = app();
    let mut ui = with_form(&mut app, "mcp_tool");
    // PreSkillShellCommand (can block) and Interrupt (cannot block) rows.
    let pre_skill = ui.find("hook-event-PreSkillShellCommand");
    assert_eq!(pre_skill.role(), Some(Role::Button));
    assert!(pre_skill.name().is_some_and(
        |n| n.starts_with("PreSkillShellCommand \u{2014} ") && n.ends_with(" can block 0")
    ));
    let interrupt = ui.find("hook-event-Interrupt");
    assert_eq!(interrupt.role(), Some(Role::Button));
    assert!(
        interrupt
            .name()
            .is_some_and(|n| n.starts_with("Interrupt \u{2014} ") && !n.contains("can block"))
    );
    // mcp_tool exposes the once checkbox, without async; CC 2.1.353: its
    // `onFailure` is the "On failure" select (page.tsx:857-866), named by
    // its `Field`'s `<label>`, its value the option's text.
    assert!(!ui.drawn("hook-form-toggle-async"));
    assert!(!ui.drawn("hook-form-toggle-onfailure-block"));
    let once = ui.find("hook-form-toggle-once");
    assert_eq!(
        (once.role(), once.name(), once.toggled()),
        (Some(Role::CheckBox), Some("once"), Some(Toggled::False))
    );
    let on_fail = ui.find("hook-mcp-onfailure-select");
    assert_eq!(
        (
            on_fail.role(),
            on_fail.name(),
            on_fail.value(),
            on_fail.expanded()
        ),
        (
            Some(Role::ComboBox),
            Some("On failure"),
            Some("default (unset)"),
            Some(false)
        )
    );
    assert!(on_fail.focusable());
    ui.click("hook-mcp-onfailure-select");
    assert_eq!(ui.find("hook-mcp-onfailure-select").expanded(), Some(true));
    ui.click("hook-mcp-onfailure-select-option-block");
    assert_eq!(
        ui.find("hook-mcp-onfailure-select").value(),
        Some("block \u{2014} stop the action")
    );
}
