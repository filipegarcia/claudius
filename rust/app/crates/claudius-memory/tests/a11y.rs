//! The Memory page's accessibility (U22j) through claudius-a11y's probe
//! and the keyboard: the roles, names and states the React page gives its
//! controls (app/[workspaceId]/memory/page.tsx, and
//! components/nav/ScopeToggle.tsx), the Tab order against the DOM order,
//! and Enter / Space on a tabbed-to control doing what a click does.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::{Live, Role, Toggled, probe, scroller};
use claudius_gpui_theme::ThemeName;
use claudius_memory::MemoryData;
use claudius_memory::data::{Kind, Reply};
use claudius_memory::fixture::{Call, FixtureMemoryData, Gate, demo_route, present};
use claudius_memory::page::{MemoryPage, Section};
use claudius_memory::types::{self, IaScope, RuleScope, Scope};
use claudius_memory::view::{MemoryEvent, MemoryScreen, Slot};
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
    screen: Entity<MemoryScreen>,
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
    screen: Entity<MemoryScreen>,
    data: FixtureMemoryData,
    events: Arc<Mutex<Vec<MemoryEvent>>>,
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

fn open(app: &mut TestAppContext, data: FixtureMemoryData) -> Ui {
    probe::enable();
    let d: Arc<dyn MemoryData> = Arc::new(data.clone());
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                let screen = cx.new(|cx| MemoryScreen::new(d, cx));
                cx.new(|cx| Host {
                    focus: cx.focus_handle(),
                    screen,
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1440.), px(900.)));
    let (screen, focus) = cx.read(|cx| {
        let host = host.read(cx);
        (host.screen.clone(), host.focus.clone())
    });
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&screen, move |_, ev: &MemoryEvent, _| {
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
        self.glide();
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
        self.glide();
    }

    /// Settles after a key, past a keyboard scroller's motion (U22k2d1m13).
    fn glide(&mut self) {
        self.cx.executor().advance_clock(scroller::GLIDE);
        self.settle();
    }

    fn type_into(&mut self, slot: Slot, text: &str) {
        let screen = self.screen.clone();
        let text = text.to_owned();
        self.cx.update(|window, cx| {
            screen.update(cx, |s, cx| s.type_into(slot, &text, window, cx));
        });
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

    fn page<T>(&mut self, f: impl FnOnce(&MemoryPage) -> T) -> T {
        let screen = self.screen.clone();
        self.cx
            .read(|cx| f(screen.read(cx).page().expect("a mounted page")))
    }

    fn saves(&self) -> usize {
        self.data
            .calls()
            .iter()
            .filter(|c| matches!(c, Call::SaveClaudeMd { .. }))
            .count()
    }

    fn events(&self) -> Vec<MemoryEvent> {
        self.events.lock().unwrap().clone()
    }

    /// A button that is there, enabled, and a tab stop.
    #[track_caller]
    fn button(&mut self, id: &str, name: &str) {
        let b = self.find(id);
        assert_eq!(
            (b.role(), b.name()),
            (Some(Role::Button), Some(name)),
            "{id}"
        );
        assert!(!b.disabled(), "{id}");
        assert!(b.focusable() && b.clickable(), "{id}");
    }

    /// A `disabled` button: marked, and neither a tab stop nor clickable.
    #[track_caller]
    fn disabled_button(&mut self, id: &str, name: &str) {
        let b = self.find(id);
        assert_eq!(
            (b.role(), b.name()),
            (Some(Role::Button), Some(name)),
            "{id}"
        );
        assert!(b.disabled(), "{id}");
        assert!(!b.focusable() && !b.clickable(), "{id}");
    }
}

#[test]
fn the_header_has_a_chat_link_the_scope_radio_group_and_clear_search() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    // page.tsx:35-37.
    let chat = ui.find("memory-chat-link");
    assert_eq!((chat.role(), chat.name()), (Some(Role::Link), Some("Chat")));
    assert!(chat.focusable() && chat.clickable());
    // ScopeToggle.tsx:32-42.
    let group = ui.find("memory-scope-toggle");
    assert_eq!(
        (group.role(), group.name()),
        (Some(Role::RadioGroup), Some("Scope"))
    );
    assert!(!group.focusable());
    // ScopeToggle.tsx:43-72.
    let ws = ui.find("memory-scope-workspace");
    assert_eq!(
        (ws.role(), ws.name(), ws.toggled()),
        (
            Some(Role::RadioButton),
            Some("Workspace"),
            Some(Toggled::True)
        )
    );
    assert!(ws.focusable() && ws.clickable());
    let acc = ui.find("memory-scope-account");
    assert_eq!(
        (acc.role(), acc.name(), acc.toggled()),
        (
            Some(Role::RadioButton),
            Some("Account"),
            Some(Toggled::False)
        )
    );
    ui.click("memory-scope-account");
    assert_eq!(
        ui.find("memory-scope-workspace").toggled(),
        Some(Toggled::False)
    );
    assert_eq!(
        ui.find("memory-scope-account").toggled(),
        Some(Toggled::True)
    );
    // page.tsx:56-63: there only with a query; `aria-label`.
    assert!(!ui.drawn("memory-search-clear"));
    ui.type_into(Slot::Search, "test");
    ui.button("memory-search-clear", "Clear search");
}

#[test]
fn the_claude_md_tabs_the_resolved_toggle_and_save() {
    let mut app = app();
    let data = FixtureMemoryData::demo();
    data.hold(Gate::Save);
    let mut ui = open(&mut app, data);
    // page.tsx:126-144: named by the label, the `title` its description.
    for (id, s) in [
        ("claudemd-tab-project", Scope::Project),
        ("claudemd-tab-project-claude", Scope::ProjectClaude),
        ("claudemd-tab-local", Scope::Local),
    ] {
        ui.button(id, types::scope_label(s));
        let tab = ui.find(id);
        assert_eq!(tab.description(), Some(types::scope_hint(s)), "{id}");
        assert_eq!(tab.toggled(), None, "no pressed state in the TS");
    }
    assert_eq!(
        ui.find("claudemd-tab-project-claude").name(),
        Some("Project (.claude)")
    );
    // page.tsx:148-156: named by its text.
    let resolved = ui.page(|p| types::resolved_label(false, p.claude_md.total_chars()));
    assert!(resolved.starts_with("Resolved ("), "{resolved}");
    ui.button("claudemd-resolved-toggle", &resolved);
    assert_eq!(ui.find("claudemd-resolved-toggle").toggled(), None);
    ui.click("claudemd-resolved-toggle");
    ui.button("claudemd-resolved-toggle", "Editor");
    ui.click("claudemd-resolved-toggle");
    // page.tsx:157-165: `disabled={!dirty || saving}`.
    ui.disabled_button("claudemd-save", "Save");
    ui.type_into(Slot::ClaudeMd, "x");
    ui.button("claudemd-save", "Save");
    ui.click("claudemd-save");
    assert_eq!(ui.saves(), 1);
    ui.disabled_button("claudemd-save", "Saving\u{2026}");
    ui.data.release(Gate::Save);
    ui.settle();
    ui.disabled_button("claudemd-save", "Save");
}

#[test]
fn a_refused_claude_md_save_s_error_is_an_alert() {
    let mut app = app();
    let data = FixtureMemoryData::demo();
    data.set_save_reply(Some(Reply::Failed {
        status: 500,
        error: "Couldn't save /x: EACCES (permission denied)".into(),
    }));
    let mut ui = open(&mut app, data);
    assert!(!ui.drawn("claudemd-save-error"));
    ui.type_into(Slot::ClaudeMd, "x");
    ui.click("claudemd-save");
    // page.tsx:193-201.
    let e = ui.find("claudemd-save-error");
    assert_eq!(e.role(), Some(Role::Alert));
    assert_eq!(e.live(), Some(Live::Assertive));
    assert_eq!(
        e.value(),
        Some("Couldn't save /x: EACCES (permission denied)")
    );
    assert!(!e.focusable() && !e.clickable());
}

#[test]
fn each_section_s_add_button_is_named_by_its_title() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    // page.tsx:300-307, :782-788.
    ui.button("auto-add", "Add memory");
    ui.button("rules-add", "Add rule");
    ui.click("auto-add");
    ui.button("auto-add", "Cancel");
    ui.button("rules-add", "Add rule");
    ui.click("rules-add");
    ui.button("rules-add", "Cancel");
    ui.click("auto-add");
    ui.button("auto-add", "Add memory");
}

#[test]
fn the_memory_add_button_is_disabled_while_the_list_loads() {
    let mut app = app();
    let data = FixtureMemoryData::demo();
    data.hold(Gate::List);
    let mut ui = open(&mut app, data);
    // page.tsx:302-303: `disabled={!creating && loading}`; the rules' has
    // no `disabled` (page.tsx:782-788).
    ui.disabled_button("auto-add", "Loading\u{2026}");
    ui.button("rules-add", "Add rule");
    ui.data.release(Gate::List);
    ui.settle();
    ui.button("auto-add", "Add memory");
}

#[test]
fn the_file_rows_are_buttons_named_by_their_text() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    // page.tsx:337-353: the name, then "<size> · <age>".
    let files = ui.page(|p| {
        p.shown(Section::Auto)
            .iter()
            .map(|f| (f.name.clone(), f.size_label()))
            .collect::<Vec<_>>()
    });
    assert_eq!(files.len(), 4);
    for (name, size) in files {
        let id = format!("auto-row-{name}");
        let row = ui.find(&id);
        assert_eq!(row.role(), Some(Role::Button), "{id}");
        let said = row.name().unwrap().to_owned();
        let lead = format!("{name} {size} \u{b7} ");
        assert!(said.starts_with(&lead), "{said}");
        assert!(said.len() > lead.len(), "{said}: the age");
        assert!(row.focusable() && row.clickable(), "{id}");
        assert_eq!(row.toggled(), None);
    }
    // page.tsx:818-831: the name, then the size.
    let rules = ui.page(|p| {
        p.shown(Section::Rules)
            .iter()
            .map(|f| (f.name.clone(), f.size_label()))
            .collect::<Vec<_>>()
    });
    assert_eq!(rules.len(), 2);
    for (name, size) in rules {
        ui.button(&format!("rules-row-{name}"), &format!("{name} {size}"));
    }
}

#[test]
fn the_create_forms_select_and_buttons() {
    let mut app = app();
    let data = FixtureMemoryData::demo();
    data.hold(Gate::Create);
    let mut ui = open(&mut app, data);
    ui.click("auto-add");
    // page.tsx:476-488: the `<label>` over the `<select>`.
    let kind = ui.find("auto-create-type");
    assert_eq!(
        (kind.role(), kind.name(), kind.expanded()),
        (Some(Role::ComboBox), Some("Type"), Some(false))
    );
    ui.click("auto-create-type");
    assert_eq!(ui.find("auto-create-type").expanded(), Some(true));
    ui.click("auto-create-type-feedback");
    // page.tsx:539-552: `disabled={!canSubmit}`.
    ui.button("auto-create-cancel", "Cancel");
    ui.disabled_button("auto-create-submit", "Create");
    ui.type_into(Slot::AutoName, "Code review");
    ui.type_into(Slot::AutoDescription, "inline suggestions");
    ui.type_into(Slot::AutoBody, "Prefer suggestions.\n");
    ui.button("auto-create-submit", "Create");
    ui.click("auto-create-submit");
    ui.disabled_button("auto-create-submit", "Creating\u{2026}");
    // page.tsx:944-957: the rule form's.
    ui.click("rules-add");
    ui.button("rules-create-cancel", "Cancel");
    ui.disabled_button("rules-create-submit", "Create");
    ui.type_into(Slot::RulesFilename, "deploy.md");
    ui.type_into(Slot::RulesBody, "Ship on green.\n");
    ui.button("rules-create-submit", "Create");
    ui.click("rules-create-cancel");
    assert!(!ui.drawn("rules-create-submit"));
}

#[test]
fn the_edit_forms_select_and_buttons() {
    let mut app = app();
    let data = FixtureMemoryData::demo();
    data.hold(Gate::Update);
    let mut ui = open(&mut app, data);
    ui.click("auto-row-user_role.md");
    // page.tsx:681-693.
    let kind = ui.find("auto-edit-type");
    assert_eq!(
        (kind.role(), kind.name()),
        (Some(Role::ComboBox), Some("Type"))
    );
    // page.tsx:717-738: Save is `disabled={!dirty || submitting}`, Delete
    // `disabled={deleting || submitting}`.
    ui.button("auto-edit-delete", "Delete");
    ui.disabled_button("auto-edit-save", "Save");
    ui.type_into(Slot::AutoEditBody, "Changed.\n");
    ui.button("auto-edit-save", "Save");
    ui.click("auto-edit-save");
    ui.disabled_button("auto-edit-save", "Saving\u{2026}");
    ui.disabled_button("auto-edit-delete", "Delete");
    // page.tsx:1025-1046: a rule's.
    ui.click("rules-row-testing.md");
    ui.button("rules-edit-delete", "Delete");
    ui.disabled_button("rules-edit-save", "Save");
    ui.type_into(Slot::RulesEditBody, "Changed.\n");
    ui.button("rules-edit-save", "Save");
}

#[test]
fn tab_walks_the_header_in_the_dom_s_order_and_enter_presses() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    // 1: the Chat link (page.tsx:35).
    ui.tab(1);
    ui.press("enter");
    assert_eq!(ui.events(), [MemoryEvent::Navigate("/".into())]);
    // 3: the Account radio (ScopeToggle.tsx:58), after Workspace.
    ui.tab(2);
    ui.press("space");
    assert_eq!(ui.page(|p| p.ia_scope), IaScope::Account);
    // 2: back one, the Workspace radio (ScopeToggle.tsx:43).
    ui.keys("shift-tab");
    ui.press("enter");
    assert_eq!(ui.page(|p| p.ia_scope), IaScope::Workspace);
    // 4: the search field (page.tsx:48): typing goes to it.
    ui.tab(2);
    ui.cx.simulate_input("zzz");
    ui.settle();
    assert_eq!(ui.page(|p| p.query.clone()), "zzz");
    // 5: its Clear button (page.tsx:56), there now.
    ui.tab(1);
    ui.press("enter");
    assert_eq!(ui.page(|p| p.query.clone()), "");
    assert_eq!(ui.events().len(), 1, "no second navigation");
}

#[test]
fn tab_goes_on_to_the_claude_md_bar_and_skips_a_disabled_save() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    assert_eq!(ui.page(|p| p.claude_md.active), Scope::Project);
    // Chat, the two radios, the search (no Clear: no query), then the
    // tabs (page.tsx:126): 7 is Local, the third.
    ui.tab(7);
    ui.press("enter");
    assert_eq!(ui.page(|p| p.claude_md.active), Scope::Local);
    // 8: the Resolved toggle (page.tsx:148).
    ui.tab(1);
    ui.press("space");
    assert!(ui.page(|p| p.claude_md.show_resolved));
    ui.press("enter");
    assert!(!ui.page(|p| p.claude_md.show_resolved));
    // Save is `disabled` (not dirty): 9 is the editor (page.tsx:207).
    ui.tab(1);
    ui.cx.simulate_input("x");
    ui.settle();
    assert!(ui.page(|p| p.claude_md.dirty));
    assert_eq!(ui.saves(), 0, "Save was not a stop");
}

#[test]
fn tab_stops_on_an_enabled_claude_md_save() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    ui.type_into(Slot::ClaudeMd, "x");
    // Chat, two radios, search, three tabs, Resolved, then Save
    // (page.tsx:157), a stop now that the draft is dirty.
    ui.tab(9);
    ui.press("enter");
    assert_eq!(ui.saves(), 1);
}

#[test]
fn tab_reaches_a_section_s_add_button_and_its_rows() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    // The editor is gpui-kit's `Textarea`, which keeps Tab (it indents),
    // so the walk goes on from the resolved view, which fits (no stop,
    // U22k2d1b): the Resolved toggle is the eighth, Save is `disabled`,
    // and the auto-memory `+` (page.tsx:300) comes next.
    ui.tab(8);
    ui.press("space");
    assert!(ui.page(|p| p.claude_md.show_resolved));
    ui.tab(1);
    ui.press("enter");
    assert!(ui.page(|p| p.auto.create.is_some()));
    ui.press("space");
    assert!(ui.page(|p| p.auto.create.is_none()));
    // The next two stops are the first two rows (page.tsx:337); the
    // second is opened.
    let second = ui.page(|p| p.shown(Section::Auto)[1].name.clone());
    ui.tab(2);
    ui.press("enter");
    assert_eq!(ui.page(|p| p.auto.active.clone()), Some(second));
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

/// The CLAUDE.md editor has no label in the TS (page.tsx:207-217): its
/// placeholder names it.
const EDITOR: &str = "(empty \u{2014} start typing to create the file)";

fn named(fields: &[(Role, &str)]) -> Vec<(Role, String)> {
    fields.iter().map(|(r, n)| (*r, (*n).to_owned())).collect()
}

/// Each field is named by its `aria-label` (the search, page.tsx:52) or
/// its `<label>`'s text (page.tsx:490, :500, :509, :524, :912, :929), and
/// the textareas are multi-line fields.
#[test]
fn the_create_forms_fields_are_named_by_their_labels() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    assert_eq!(
        ui.fields(),
        named(&[(LINE, "Search memory files"), (AREA, EDITOR)]),
        "no form yet"
    );
    ui.click("auto-add");
    assert_eq!(
        ui.fields(),
        named(&[
            (LINE, "Search memory files"),
            (AREA, EDITOR),
            (LINE, "Name"),
            (LINE, "Description"),
            (LINE, "Filename"),
            (AREA, "Body"),
        ]),
        "the memory form"
    );
    ui.click("auto-add");
    ui.click("rules-add");
    assert_eq!(
        ui.fields(),
        named(&[
            (LINE, "Search memory files"),
            (AREA, EDITOR),
            (LINE, "Filename"),
            (AREA, "Body"),
        ]),
        "the rule form"
    );
    // page.tsx:911-927: while the name lint speaks, the `<label>` holds
    // the hint under the field too.
    ui.type_into(Slot::RulesFilename, "bad name");
    let hint = format!(
        "Filename {}{}{}",
        types::RULE_FILENAME_HINT_LEAD,
        types::RULE_FILENAME_PATTERN,
        types::RULE_FILENAME_HINT_TAIL
    );
    assert_eq!(ui.fields()[2], (LINE, hint));
}

/// The edit forms' fields (page.tsx:695, :703, :1011).
#[test]
fn the_edit_forms_fields_are_named_by_their_labels() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    ui.click("auto-row-user_role.md");
    assert_eq!(
        ui.fields(),
        named(&[
            (LINE, "Search memory files"),
            (AREA, EDITOR),
            (LINE, "Description"),
            (AREA, "Body"),
        ]),
        "a memory"
    );
    ui.click("rules-row-testing.md");
    assert_eq!(
        ui.fields(),
        named(&[
            (LINE, "Search memory files"),
            (AREA, EDITOR),
            (AREA, "Body"),
            (LINE, "Description"),
            (AREA, "Body"),
        ]),
        "and a rule (its section is drawn beside the memories')"
    );
}

/// Tab and Shift-Tab leave every textarea of the page, as a browser's
/// `<textarea>` (page.tsx:207, :525, :930): the whole ring is lapped both
/// ways with both create forms open, through the fields in the DOM's
/// order.
#[test]
fn tab_laps_the_ring_both_ways_through_the_editor_and_the_create_forms() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    ui.click("auto-add");
    ui.click("rules-add");
    assert_eq!(ui.fields_that_keep_tab(), []);
    let forth = ui.lap("tab");
    assert_eq!(
        starting_at(fields_of(&forth), "Search memory files"),
        [
            (LINE, "Search memory files"),
            (AREA, EDITOR),
            (LINE, "Name"),
            (LINE, "Description"),
            (LINE, "Filename"),
            (AREA, "Body"),
            (LINE, "Filename"),
            (AREA, "Body"),
        ]
    );
    let back = ui.lap("shift-tab");
    assert_mirrored(&forth, &back);
    // Neither key wrote into a field.
    assert!(!ui.page(|p| p.claude_md.dirty));
}

/// The same with both edit forms open (page.tsx:704, :1012).
#[test]
fn tab_laps_the_ring_both_ways_through_the_edit_forms() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    ui.click("auto-row-user_role.md");
    ui.click("rules-row-testing.md");
    assert_eq!(ui.fields_that_keep_tab(), []);
    let forth = ui.lap("tab");
    assert_eq!(
        starting_at(fields_of(&forth), "Search memory files"),
        [
            (LINE, "Search memory files"),
            (AREA, EDITOR),
            (LINE, "Description"),
            (AREA, "Body"),
            (AREA, "Body"),
        ]
    );
    let back = ui.lap("shift-tab");
    assert_mirrored(&forth, &back);
}

// ---- U22k2d1: the file lists and panes follow Tab's focus --------------------

impl Ui {
    fn bounds(&mut self, selector: &str) -> gpui::Bounds<gpui::Pixels> {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"))
    }

    /// A window that ends just above what `selector` draws (measured in
    /// the one it has): it starts below `area`'s fold.
    fn cut_above(&mut self, area: &str, selector: &str) {
        let top = self.bounds(selector).top();
        self.cx.simulate_resize(size(px(1440.), top - px(8.)));
        self.settle();
        let a = self.bounds(area);
        assert!(self.bounds(selector).top() > a.bottom(), "below the fold");
    }

    /// Tab, pressed and released, until what `selector` draws is shown in
    /// `area` by the least scroll: its end at the area's end, or its start
    /// at the area's start when it is the taller. How many it took. Until
    /// then it stays below the area.
    fn tab_until_shown(&mut self, area: &str, selector: &str) -> usize {
        let mut steps = 0;
        loop {
            let a = self.bounds(area);
            let b = self.bounds(selector);
            let taller = b.size.height > a.size.height;
            if b.bottom() == a.bottom() || (taller && b.top() == a.top()) {
                return steps;
            }
            assert!(b.top() > a.top(), "step {steps}: above the area?");
            assert!(steps < 120, "never came into view");
            self.press("tab");
            steps += 1;
        }
    }

    /// The row drawn lowest in a section's list.
    fn last_row(&mut self, section: &str) -> String {
        let prefix = format!("{section}-row-");
        self.cx
            .update(|window, _| probe::all(window))
            .iter()
            .filter(|s| s.path.last().is_some_and(|id| id.starts_with(&prefix)))
            .max_by(|a, b| {
                let top = |s: &probe::Snapshot| f32::from(s.bounds.unwrap().top());
                top(a).total_cmp(&top(b))
            })
            .and_then(|s| s.path.last().cloned())
            .expect("a row")
    }
}

/// `kind` with `n` more files than the demo's.
fn with_files(kind: Kind, n: usize) -> FixtureMemoryData {
    let data = FixtureMemoryData::demo();
    for i in 0..n {
        data.put_file(
            kind,
            &format!("zz-note-{i:02}.md"),
            "Extra file for the scroll test.\n",
            1_796_572_800_000.,
        );
    }
    data
}

/// page.tsx:329's `overflow-y-auto` file list: its last row, below the
/// fold, comes into view by its end when Tab reaches it, and is the row
/// Enter then opens.
#[test]
fn tab_scrolls_the_focused_memory_row_into_its_list() {
    let mut app = app();
    let mut ui = open(&mut app, with_files(Kind::Auto, 40));
    let area = ui.bounds("auto-list");
    let id = ui.last_row("auto");
    assert!(ui.bounds(&id).top() > area.bottom(), "below the fold");
    assert!(ui.tab_until_shown("auto-list", &id) > 0);
    ui.press("enter");
    let name = id.trim_start_matches("auto-row-").to_owned();
    assert_eq!(ui.page(|p| p.auto.active.clone()), Some(name));
}

/// page.tsx:810's rule list: the same.
#[test]
fn tab_scrolls_the_focused_rule_row_into_its_list() {
    let mut app = app();
    let mut ui = open(&mut app, with_files(Kind::Rules(RuleScope::Project), 40));
    let area = ui.bounds("rules-list");
    let id = ui.last_row("rules");
    assert!(ui.bounds(&id).top() > area.bottom(), "below the fold");
    assert!(ui.tab_until_shown("rules-list", &id) > 0);
    ui.press("enter");
    let name = id.trim_start_matches("rules-row-").to_owned();
    assert_eq!(ui.page(|p| p.rules.active.clone()), Some(name));
}

/// page.tsx:358's memory pane: the edit form's Description (page.tsx:696,
/// in its frame), below the fold, comes into view by its end when Tab
/// reaches it, and takes what is typed.
#[test]
fn tab_scrolls_the_focused_memory_field_into_its_pane() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    ui.click("auto-row-user_role.md");
    ui.cut_above("auto-detail", "auto-edit-description");
    assert!(ui.tab_until_shown("auto-detail", "auto-edit-description") > 0);
    let before = ui.page(|p| p.auto.edit.as_ref().map(|e| e.description.clone()));
    ui.cx.simulate_input("x");
    ui.settle();
    let after = ui.page(|p| p.auto.edit.as_ref().map(|e| e.description.clone()));
    let (before, after) = (before.expect("a form"), after.expect("a form"));
    // Tab selects the whole single-line description (T07b2d3).
    assert_eq!(before, "senior engineer, prefers terse answers");
    assert_eq!(after, "x", "typing replaces the description Tab selected");
}

/// page.tsx:836's rule pane: the rule's Body (page.tsx:1012, a textarea
/// taller than what shows of the pane) comes into view by its start, and
/// takes what is typed.
#[test]
fn tab_scrolls_the_focused_rule_body_into_its_pane() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureMemoryData::demo());
    ui.click("rules-row-testing.md");
    ui.cut_above("rules-detail", "rules-edit-body");
    assert!(ui.tab_until_shown("rules-detail", "rules-edit-body") > 0);
    let before = ui.page(|p| p.rules.edit.as_ref().map(|e| e.body.clone()));
    ui.cx.simulate_input("x");
    ui.settle();
    let after = ui.page(|p| p.rules.edit.as_ref().map(|e| e.body.clone()));
    let (before, after) = (before.expect("a form"), after.expect("a form"));
    assert_eq!(after.len(), before.len() + 1, "the field Tab focused");
    assert!(after.contains('x'));
}

// ---- U22k2d1b: a box that holds no control is a Tab stop ----------------------

impl Ui {
    fn focused(&mut self) -> Option<FocusHandle> {
        self.cx.update(|window, cx| window.focused(cx))
    }

    /// How far below `area`'s top what `selector` draws starts: less as
    /// `area` scrolls down.
    fn below(&mut self, area: &str, selector: &str) -> f32 {
        f32::from(self.bounds(selector).top() - self.bounds(area).top())
    }

    /// How far to the right of `area`'s left edge what `selector` draws
    /// starts: less as `area` scrolls right.
    fn right_of(&mut self, area: &str, selector: &str) -> f32 {
        f32::from(self.bounds(selector).left() - self.bounds(area).left())
    }

    /// Tab from the row of `name` (focused) past the rows after it in its
    /// list: onto what follows the list.
    fn tab_past_rows(&mut self, section: Section, name: &str) {
        let names: Vec<String> =
            self.page(|p| p.shown(section).iter().map(|f| f.name.clone()).collect());
        let at = names.iter().position(|n| n == name).expect("its row");
        self.tab(names.len() - at);
    }

    /// A keyboard scroller that is a Tab stop now: a `Group` node (role
    /// `generic` in Chromium) with the Focus action.
    #[track_caller]
    fn keyboard_scroller(&mut self, id: &str) {
        let node = self.find(id);
        assert_eq!(node.role(), Some(Role::Group), "{id}");
        assert!(node.focusable(), "{id} is a stop");
        assert!(!node.clickable(), "{id}");
    }

    #[track_caller]
    fn no_stop(&mut self, id: &str) {
        assert!(!self.find(id).focusable(), "{id} is no stop");
    }
}

/// page.tsx:621: an unparsed file's raw `<pre className="overflow-x-auto
/// …">` holds no control, so while a long file overflows it Chromium
/// makes it a Tab stop (U22k2d1b), right after the file list (the pane
/// around it holds it, so is none); its keys scroll it: ArrowDown 40 px,
/// PageDown its page, End to its end, Home back.
#[test]
fn tab_reaches_a_long_raw_file_and_its_keys_scroll_it() {
    let mut app = app();
    let data = FixtureMemoryData::demo();
    let raw: String = (1..=80)
        .map(|i| format!("Raw line {i} of a long note.\n"))
        .collect();
    data.put_file(Kind::Auto, "notes.md", &raw, 1.0);
    let mut ui = open(&mut app, data);
    ui.click("auto-row-notes.md");
    ui.keyboard_scroller("auto-edit-raw");
    ui.no_stop("auto-detail");

    ui.tab_past_rows(Section::Auto, "notes.md");
    let raw = ui.focused();
    let (area, text) = ("auto-edit-raw", "auto-edit-raw-text");
    // `p-3`.
    assert_eq!(ui.below(area, text), 12.);
    ui.press("down");
    assert_eq!(ui.below(area, text), 12. - 40.);
    let page = f32::from(scroller::page_step(ui.bounds(area).size.height));
    assert!(page > 40.);
    ui.press("pagedown");
    assert_eq!(ui.below(area, text), 12. - 40. - page);
    ui.press("end");
    // The last line 12 px above the box's end.
    assert_eq!(ui.bounds(text).bottom(), ui.bounds(area).bottom() - px(12.));
    ui.press("home");
    assert_eq!(ui.below(area, text), 12.);
    assert_eq!(ui.focused(), raw, "the keys leave the focus on it");

    // Shift-Tab goes back to the list, Tab comes back to it.
    ui.keys("shift-tab");
    assert_ne!(ui.focused(), raw);
    ui.tab(1);
    assert_eq!(ui.focused(), raw);
    ui.press("down");
    assert_eq!(ui.below(area, text), 12. - 40.);
}

/// A raw file that fits is no stop: Tab goes from the list on to the
/// rules section, past it.
#[test]
fn a_short_raw_file_is_no_stop() {
    let mut app = app();
    let data = FixtureMemoryData::demo();
    data.put_file(Kind::Auto, "notes.md", "plain notes\n", 1.0);
    let mut ui = open(&mut app, data);
    ui.click("auto-row-notes.md");
    ui.no_stop("auto-edit-raw");
    assert_eq!(ui.find("auto-edit-raw").role(), None);
    ui.no_stop("auto-detail");
}

/// page.tsx:358: MEMORY.md's pane (`flex-1 overflow-y-auto`, the text in a
/// `<pre>`) holds no control: a long MEMORY.md makes it a Tab stop after
/// the file list, whose keys scroll it.
#[test]
fn tab_reaches_a_long_memory_md_s_pane_and_its_keys_scroll_it() {
    let mut app = app();
    let data = FixtureMemoryData::demo();
    let text: String = (1..=80)
        .map(|i| format!("Line {i} of MEMORY.md.\n"))
        .collect();
    data.put_file(Kind::Auto, "MEMORY.md", &text, 1.0);
    let mut ui = open(&mut app, data);
    ui.click("auto-row-MEMORY.md");
    ui.keyboard_scroller("auto-detail");
    ui.no_stop("auto-index");

    ui.tab_past_rows(Section::Auto, "MEMORY.md");
    let pane = ui.focused();
    let (area, text) = ("auto-detail", "auto-index");
    assert_eq!(ui.below(area, text), 0.);
    ui.press("down");
    assert_eq!(ui.below(area, text), -40.);
    let page = f32::from(scroller::page_step(ui.bounds(area).size.height));
    ui.press("pagedown");
    assert_eq!(ui.below(area, text), -40. - page);
    ui.press("end");
    assert_eq!(ui.bounds(text).bottom(), ui.bounds(area).bottom());
    ui.press("home");
    assert_eq!(ui.below(area, text), 0.);
    assert_eq!(ui.focused(), pane);

    // A file whose form has fields and buttons: the pane is no stop, even
    // where it overflows (a window that ends above the form's field).
    ui.click("auto-row-user_role.md");
    ui.no_stop("auto-detail");
    ui.cut_above("auto-detail", "auto-edit-description");
    ui.no_stop("auto-detail");
    ui.click("rules-row-testing.md");
    ui.cut_above("rules-detail", "rules-edit-body");
    ui.no_stop("rules-detail");
}

/// page.tsx:226: the resolved CLAUDE.md view (`flex-1 overflow-y-auto`)
/// holds no control: when it overflows it is the Tab stop after the
/// Resolved toggle (Save is `disabled`), whose keys scroll it.
#[test]
fn tab_reaches_a_long_resolved_view_and_its_keys_scroll_it() {
    let mut app = app();
    let data = FixtureMemoryData::demo();
    let mut scopes = data.scopes();
    let long: String = (1..=80).map(|i| format!("Rule {i}.\n")).collect();
    scopes[0] = present(Scope::User, &long);
    data.set_scopes(scopes);
    let mut ui = open(&mut app, data);
    ui.click("claudemd-resolved-toggle");
    ui.keyboard_scroller("claudemd-resolved");
    ui.no_stop("claudemd-segment-user-0");

    ui.tab(1);
    let view = ui.focused();
    let (area, head) = ("claudemd-resolved", "claudemd-resolved-head-user");
    assert_eq!(ui.below(area, head), 0.);
    ui.press("down");
    assert_eq!(ui.below(area, head), -40.);
    ui.press("end");
    let end = ui.below(area, head);
    assert!(end < -400., "a long view: {end}");
    ui.press("down");
    assert_eq!(ui.below(area, head), end, "nothing past its end");
    ui.press("home");
    assert_eq!(ui.below(area, head), 0.);
    assert_eq!(ui.focused(), view);
}

/// A long path with no break opportunity in it, overflowing a `<pre>`
/// sideways (U22k2d1l).
fn long_path() -> String {
    format!(
        "/Users/me/projects/claudius/{}index.js",
        "node_modules/some_package/dist/".repeat(6)
    )
}

/// page.tsx:366: MEMORY.md's `<pre className="overflow-x-auto …">` becomes
/// the Tab stop once a long path overflows it sideways, and the pane around
/// it is then none (U22k2d1l); ArrowRight / ArrowLeft scroll it sideways,
/// and vertical keys chain to the pane around it.
#[test]
fn tab_reaches_a_sideways_memory_md_pre_and_its_keys_scroll_it() {
    let mut app = app();
    let data = FixtureMemoryData::demo();
    let mut text = format!("{}\n", long_path());
    for i in 1..=80 {
        text.push_str(&format!("Line {i} of MEMORY.md.\n"));
    }
    data.put_file(Kind::Auto, "MEMORY.md", &text, 1.0);
    let mut ui = open(&mut app, data);
    ui.click("auto-row-MEMORY.md");
    ui.keyboard_scroller("auto-index");
    ui.no_stop("auto-detail");

    ui.tab_past_rows(Section::Auto, "MEMORY.md");
    let pre = ui.focused();
    let (area, text) = ("auto-index", "auto-index-text");
    // `p-3`.
    assert_eq!(ui.right_of(area, text), 12.);
    ui.press("right");
    assert_eq!(ui.right_of(area, text), 12. - 40.);
    ui.press("right");
    assert_eq!(ui.right_of(area, text), 12. - 80.);
    ui.press("left");
    assert_eq!(ui.right_of(area, text), 12. - 40.);
    ui.press("left");
    assert_eq!(ui.right_of(area, text), 12.);
    // Vertical keys chain to the surrounding pane.
    assert_eq!(ui.below("auto-detail", area), 0.);
    ui.press("down");
    assert_eq!(ui.below("auto-detail", area), -40.);
    ui.press("home");
    assert_eq!(ui.below("auto-detail", area), 0.);
    assert_eq!(ui.focused(), pre, "the keys leave the focus on it");

    // Shift-Tab goes back to the list, Tab comes back to it.
    ui.keys("shift-tab");
    assert_ne!(ui.focused(), pre);
    ui.tab(1);
    assert_eq!(ui.focused(), pre);
}

/// page.tsx:245: a resolved CLAUDE.md segment's `<pre className="overflow-x-auto
/// …">` becomes the Tab stop once a long path overflows it sideways, and the
/// resolved view around it is then none (U22k2d1l); ArrowRight / ArrowLeft
/// scroll it sideways, and vertical keys chain to the resolved view.
#[test]
fn tab_reaches_a_sideways_resolved_segment_pre_and_its_keys_scroll_it() {
    let mut app = app();
    let data = FixtureMemoryData::demo();
    let mut scopes = data.scopes();
    let mut long = format!("{}\n", long_path());
    for i in 1..=80 {
        long.push_str(&format!("Rule {i}.\n"));
    }
    scopes[0] = present(Scope::User, &long);
    data.set_scopes(scopes);
    let mut ui = open(&mut app, data);
    ui.click("claudemd-resolved-toggle");
    ui.keyboard_scroller("claudemd-segment-user-0");
    ui.no_stop("claudemd-resolved");
    ui.no_stop("claudemd-segment-project-0");

    ui.tab(1);
    let seg = ui.focused();
    let (area, text) = ("claudemd-segment-user-0", "claudemd-segment-user-0-text");
    // `px-3`.
    assert_eq!(ui.right_of(area, text), 12.);
    ui.press("right");
    assert_eq!(ui.right_of(area, text), 12. - 40.);
    ui.press("right");
    assert_eq!(ui.right_of(area, text), 12. - 80.);
    ui.press("left");
    assert_eq!(ui.right_of(area, text), 12. - 40.);
    ui.press("left");
    assert_eq!(ui.right_of(area, text), 12.);
    // Vertical keys chain to the resolved view.
    let head = "claudemd-resolved-head-user";
    assert_eq!(ui.below("claudemd-resolved", head), 0.);
    ui.press("down");
    assert_eq!(ui.below("claudemd-resolved", head), -40.);
    ui.press("home");
    assert_eq!(ui.below("claudemd-resolved", head), 0.);
    assert_eq!(ui.focused(), seg, "the keys leave the focus on it");
}

#[test]
fn u50a_conflict_banner_and_config_dir_notices_are_accessible() {
    // 1. Stale-save conflict alert + Reload button.
    let mut app = app();
    let data = FixtureMemoryData::demo();
    let mut ui = open(&mut app, data);
    ui.click("auto-row-user_role.md");
    ui.data
        .set_update_reply(Some(Reply::Stale(types::STALE_MEMORY_ERROR.into())));
    ui.type_into(Slot::AutoEditBody, "edited\n");
    ui.click("auto-edit-save");

    let conflict = ui.find("memory-save-conflict");
    assert_eq!(conflict.role(), Some(Role::Alert));
    assert_eq!(conflict.live(), Some(Live::Assertive));
    assert_eq!(conflict.value(), Some(types::STALE_MEMORY_ERROR));
    ui.button("memory-save-conflict-reload", "Reload");

    // 2. Stranded CLAUDE_CONFIG_DIR status notice + Dismiss button + User tab hint.
    let mut app = self::app();
    let data = FixtureMemoryData::demo();
    let mut scopes = data.scopes();
    scopes[0].display_path = Some("~/.claude-work/CLAUDE.md".into());
    scopes[0].config_dir_display = Some("~/.claude-work".into());
    scopes[0].stranded_defaults = vec!["~/.claude/CLAUDE.md".into()];
    data.set_scopes(scopes);
    let mut ui = open(&mut app, data);
    ui.click("memory-scope-account");

    let user_tab = ui.find("claudemd-tab-user");
    assert_eq!(user_tab.description(), Some("~/.claude-work/CLAUDE.md"));
    let notice = ui.find("claudemd-config-dir-notice");
    assert_eq!(notice.role(), Some(Role::Status));
    ui.button("claudemd-config-dir-notice-dismiss", "Dismiss");

    // 3. Tilde CLAUDE_CONFIG_DIR status notice (not dismissible) + disabled Save.
    let mut app = self::app();
    let data = FixtureMemoryData::demo();
    let mut scopes = data.scopes();
    scopes[0].config_dir_tilde = Some(types::ConfigDirTilde {
        value: "~/claude-work".into(),
        suggested: Some("/Users/demo/claude-work".into()),
    });
    scopes[0].editable = Some(false);
    scopes[0].read_only_reason = Some(types::TILDE_READ_ONLY_REASON.into());
    data.set_scopes(scopes);
    let mut ui = open(&mut app, data);
    ui.click("memory-scope-account");

    let tilde = ui.find("claudemd-config-dir-tilde-notice");
    assert_eq!(tilde.role(), Some(Role::Status));
    assert!(!ui.drawn("claudemd-config-dir-notice-dismiss"));
    ui.disabled_button("claudemd-save", "Save");
}

/// U22k2d1m11, as `rust/scripts/keyboard-click-scroll.test.mjs` measures
/// it in Chromium: a click on a segment leaves it unfocused (the page's
/// root, the body's stand-in, holds the focus) and ArrowRight scrolls the
/// segment last clicked; Shift-Tab then reaches the segment clicked, and
/// again the one before it, whose own keys scroll it.
#[test]
fn right_arrow_follows_clicks_between_resolved_segments_then_shift_tab() {
    let mut app = app();
    let data = FixtureMemoryData::demo();
    let mut scopes = data.scopes();
    scopes[0] = present(Scope::User, &long_path());
    scopes[1] = present(Scope::Project, &long_path());
    data.set_scopes(scopes);
    let mut ui = open(&mut app, data);
    ui.click("claudemd-resolved-toggle");
    let user = "claudemd-segment-user-0";
    let project = "claudemd-segment-project-0";
    ui.keyboard_scroller(user);
    ui.keyboard_scroller(project);
    let offsets = |ui: &mut Ui| {
        [
            ui.right_of(user, "claudemd-segment-user-0-text"),
            ui.right_of(project, "claudemd-segment-project-0-text"),
        ]
    };
    assert_eq!(offsets(&mut ui), [12., 12.]);
    // Which segment holds the focus: a keyboard scroller is named (by its
    // contents) only then (U22k2d1m10).
    let at = |ui: &mut Ui| {
        [user, project]
            .into_iter()
            .find(|id| ui.find(id).name().is_some())
    };
    ui.click(user);
    assert_eq!(at(&mut ui), None);
    ui.press("right");
    assert_eq!(offsets(&mut ui), [-28., 12.]);
    ui.click(project);
    assert_eq!(at(&mut ui), None);
    ui.press("right");
    assert_eq!(offsets(&mut ui), [-28., -28.]);
    ui.keys("shift-tab");
    assert_eq!(at(&mut ui), Some(project));
    ui.keys("shift-tab");
    assert_eq!(at(&mut ui), Some(user));
    ui.press("right");
    assert_eq!(offsets(&mut ui), [-68., -28.]);
}

// ---- T07b2d6a: a disabled control leaves the Tab order ------------------------

impl Ui {
    /// Shift-Tab (what gpui-kit's `Root` binds it to) from `from`.
    fn back_tab_from(&mut self, from: &FocusHandle) -> Option<FocusHandle> {
        self.cx.update(|window, cx| {
            window.focus(from, cx);
            window.focus_prev(cx);
        });
        self.settle();
        self.focused()
    }
}

/// The CLAUDE.md Save is `<button disabled={!dirty || saving ||
/// encodingLocked}>` (page.tsx:180): no Tab stop while it saves, a stop
/// again once the draft is dirty (T07b2d6a). A keyboard Enter that starts
/// the save leaves the focus on it, in its place: the Tab key goes on to the
/// editor, as from Chromium's starting point, where a focus with no place
/// left the key stranded.
#[test]
fn a_disabled_claude_md_save_leaves_the_tab_order_and_keeps_its_place() {
    let mut app = app();
    let data = FixtureMemoryData::demo();
    data.hold(Gate::Save);
    let mut ui = open(&mut app, data);
    ui.type_into(Slot::ClaudeMd, "x");
    // Chat, two radios, search, three tabs, Resolved, then Save.
    ui.tab(9);
    let save = ui.focused().expect("Save is a stop once dirty");
    ui.tab(1);
    let editor = ui.focused().expect("the editor after Save");
    assert_ne!(editor, save);
    assert_eq!(ui.back_tab_from(&editor), Some(save.clone()));

    // Enter on Save: it saves, `disabled`, and keeps the focus's place.
    ui.cx.update(|window, cx| window.focus(&save, cx));
    ui.settle();
    ui.press("enter");
    assert_eq!(ui.saves(), 1);
    ui.disabled_button("claudemd-save", "Saving\u{2026}");
    assert_eq!(ui.focused(), Some(save.clone()), "its place kept");
    ui.press("enter");
    assert_eq!(ui.saves(), 1, "which presses nothing");
    ui.cx.simulate_keystrokes("tab");
    ui.settle();
    assert_eq!(ui.focused(), Some(editor.clone()), "Tab goes on after it");
    let before = ui.back_tab_from(&editor);
    assert!(
        before.is_some() && before != Some(save.clone()),
        "Shift-Tab skips the disabled Save"
    );

    // Saved (not dirty, still disabled), then dirty again: a stop again.
    ui.data.release(Gate::Save);
    ui.settle();
    ui.disabled_button("claudemd-save", "Save");
    ui.type_into(Slot::ClaudeMd, "y");
    ui.button("claudemd-save", "Save");
    assert_eq!(ui.back_tab_from(&editor), Some(save));
}
