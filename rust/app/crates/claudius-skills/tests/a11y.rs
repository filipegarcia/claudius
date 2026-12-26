//! The Skills page's accessibility (U22i) through claudius-a11y's probe and
//! the keyboard, over the fixture: the roles and names
//! app/[workspaceId]/skills/page.tsx gives its controls (Chat is a `<Link>`;
//! the `ScopeToggle`'s radiogroup and radios; "Clear search", Refresh, a
//! scope's "New skill", the rows, Delete and Save are `<button>`s), the Tab
//! order against the DOM's, Enter / Space pressing the focused control, and
//! Tab leaving the editor's `<textarea>`. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::{Role, Toggled, probe};
use claudius_gpui_theme::ThemeName;
use claudius_skills::SkillsData;
use claudius_skills::fixture::{Call, DEMO_CWD, FixtureSkillsData, Gate, demo_route};
use claudius_skills::page::{Dialog, SkillsPage};
use claudius_skills::types::{IaScope, SkillScope};
use claudius_skills::view::{SkillsEvent, SkillsScreen};
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, ParentElement as _, Render, Styled as _,
    TestAppContext, TestDispatcher, VisualTestContext, Window, WindowOptions, div, px, size,
};
use gpui_apple::AppleTextSystem;

/// The page under a focused root, as the shell draws it: gpui-kit's Tab
/// binding needs a focused element above the controls.
struct Host {
    focus: FocusHandle,
    screen: Entity<SkillsScreen>,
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
    screen: Entity<SkillsScreen>,
    data: FixtureSkillsData,
    events: Arc<Mutex<Vec<SkillsEvent>>>,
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

fn open(app: &mut TestAppContext, data: FixtureSkillsData) -> Ui {
    probe::enable();
    let skills: Arc<dyn SkillsData> = Arc::new(data.clone());
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| Host {
                    focus: cx.focus_handle(),
                    screen: cx.new(|cx| SkillsScreen::new(skills, cx)),
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1280.), px(900.)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let screen = cx.update(|window, cx| {
        let (focus, screen) = {
            let h = host.read(cx);
            (h.focus.clone(), h.screen.clone())
        };
        window.focus(&focus, cx);
        cx.subscribe(&screen, move |_, ev: &SkillsEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| s.sync(Some(demo_route()), ThemeName::Dark, cx));
        screen
    });
    let mut ui = Ui {
        screen,
        data,
        events,
        cx,
    };
    ui.settle();
    ui.data.clear_calls();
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

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.settle();
    }

    fn tab(&mut self, times: usize) {
        for _ in 0..times {
            self.keys("tab");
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

    fn click(&mut self, selector: &str) {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let b = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn find(&mut self, id: &str) -> probe::Snapshot {
        self.cx
            .update(|window, _| probe::find(window, id))
            .unwrap_or_else(|| panic!("{id} wasn't drawn"))
    }

    fn page<T>(&mut self, f: impl FnOnce(&SkillsPage) -> T) -> T {
        let screen = self.screen.clone();
        self.cx
            .read(|cx| f(screen.read(cx).page().expect("a mounted page")))
    }

    fn screen(
        &mut self,
        f: impl FnOnce(&mut SkillsScreen, &mut gpui::Window, &mut gpui::Context<SkillsScreen>),
    ) {
        let screen = self.screen.clone();
        self.cx.update(|window, cx| {
            screen.update(cx, |s, cx| f(s, window, cx));
        });
        self.settle();
    }

    fn events(&self) -> Vec<SkillsEvent> {
        self.events.lock().unwrap().clone()
    }

    fn open_skill(&mut self) -> String {
        self.page(|p| p.editor.as_ref().expect("an open skill").name.clone())
    }
}

/// A control the keyboard reaches: its role and name, a tab stop, clickable.
#[track_caller]
fn control(n: &probe::Snapshot, role: Role, name: &str) {
    assert_eq!((n.role(), n.name()), (Some(role), Some(name)));
    assert!(n.in_tree() && n.focusable() && n.clickable(), "{name}");
    assert!(!n.disabled(), "{name}");
}

#[test]
fn the_header_is_a_link_a_heading_the_scope_radios_and_refresh() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureSkillsData::demo());
    let chat = ui.find("skills-chat-link");
    control(&chat, Role::Link, "Chat");
    assert_eq!(chat.description(), None);
    let title = ui.find("skills-title");
    assert_eq!(
        (title.role(), title.name()),
        (Some(Role::Heading), Some("Skills"))
    );
    assert_eq!(title.node().level(), Some(1));
    assert!(title.in_tree() && !title.focusable() && !title.clickable());
    // ScopeToggle.tsx: a radiogroup "Scope" of two radios.
    let group = ui.find("skills-scope-toggle");
    assert_eq!(
        (group.role(), group.name()),
        (Some(Role::RadioGroup), Some("Scope"))
    );
    assert!(group.in_tree() && !group.focusable() && !group.clickable());
    let workspace = ui.find("skills-scope-workspace");
    control(&workspace, Role::RadioButton, "Workspace");
    assert_eq!(workspace.toggled(), Some(Toggled::True));
    let account = ui.find("skills-scope-account");
    control(&account, Role::RadioButton, "Account");
    assert_eq!(account.toggled(), Some(Toggled::False));
    ui.click("skills-scope-account");
    assert_eq!(
        ui.find("skills-scope-workspace").toggled(),
        Some(Toggled::False)
    );
    assert_eq!(
        ui.find("skills-scope-account").toggled(),
        Some(Toggled::True)
    );
    let refresh = ui.find("skills-refresh");
    control(&refresh, Role::Button, "Refresh");
    assert_eq!(refresh.description(), None);
    // The clear button only with a query.
    assert!(
        ui.cx
            .update(|window, _| probe::find(window, "skills-search-clear"))
            .is_none()
    );
    ui.screen(|s, w, cx| s.search("pdf", w, cx));
    let clear = ui.find("skills-search-clear");
    control(&clear, Role::Button, "Clear search");
    assert_eq!(clear.description(), None);
}

#[test]
fn a_row_is_a_button_named_by_its_text() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureSkillsData::demo());
    let new = ui.find("skills-new-project");
    control(&new, Role::Button, "New skill");
    assert_eq!(new.description(), None);
    for (key, said) in [
        // The SKILL.md name, the description, five of seven tools and "+2".
        (
            "project-db-migration",
            "db-migration \u{b7} schema-change Author a new SQLite migration with the next free id. Read Write Edit Glob Grep +2",
        ),
        // Not offered: the badge, no alias; the hidden character shown.
        (
            "project-deploy\u{3164}",
            "deploy\u{2039}U+3164\u{203a} Not offered to Claude until renamed Ship the current branch to staging.",
        ),
        (
            "project-release-notes",
            "release-notes Draft release notes from the merged PRs since the last tag. Groups by area and links each PR. Read Grep Bash",
        ),
        // An ignored SKILL.md name.
        (
            "project-triage",
            "triage \u{b7} name: \u{2039}U+0020\u{203a}triage\u{2039}U+0020\u{203a} ignored Label and route new issues.",
        ),
    ] {
        let row = ui.find(&format!("skill-row-{key}"));
        control(&row, Role::Button, said);
        // The TS marks the open row with a class only.
        assert_eq!((row.selected(), row.toggled()), (None, None), "{key}");
        assert_eq!(row.description(), None);
    }
}

#[test]
fn delete_is_described_by_its_title_and_save_is_disabled_until_dirty() {
    let mut app = app();
    let data = FixtureSkillsData::demo();
    let mut ui = open(&mut app, data.clone());
    let delete = ui.find("skill-delete-button");
    control(&delete, Role::Button, "Delete");
    assert_eq!(delete.description(), Some("Delete skill"));
    let save = ui.find("skill-save-button");
    assert_eq!(
        (save.role(), save.name()),
        (Some(Role::Button), Some("Save"))
    );
    assert!(save.disabled() && !save.focusable(), "clean: disabled");
    ui.screen(|s, w, cx| s.edit("---\nname: x\n---\n", w, cx));
    let save = ui.find("skill-save-button");
    control(&save, Role::Button, "Save");
    assert_eq!(save.description(), None);
    data.hold(Gate::Put);
    ui.click("skill-save-button");
    let save = ui.find("skill-save-button");
    assert_eq!(
        (save.role(), save.name()),
        (Some(Role::Button), Some("Saving\u{2026}"))
    );
    assert!(save.disabled() && !save.focusable(), "saving: disabled");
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

/// `<button disabled={!dirty || saving}>` (page.tsx:450) is no Tab stop
/// while disabled (T07b2d6a): Tab from Delete, the stop before it, passes
/// it by. Pressed from the keyboard, it keeps its place while it saves: the
/// focus stays on it and Shift-Tab goes back to Delete, as from Chromium's
/// starting point (a focus no frame paints never reaches `Root`'s
/// binding). A failed save leaves the draft dirty and Save a stop again.
#[test]
fn a_disabled_save_leaves_the_tab_order_and_keeps_its_place() {
    let mut app = app();
    let data = FixtureSkillsData::demo();
    data.hold(Gate::Put);
    data.set_put_reply(Some(claudius_skills::data::Reply::Failed("nope".into())));
    let mut ui = open(&mut app, data);
    let delete = ui
        .press_focus("skill-delete-button")
        .expect("Delete is focusable");
    let after = ui.tab_from(&delete);
    assert!(
        after.is_some() && after != Some(delete.clone()),
        "clean: Tab goes past the disabled Save"
    );
    ui.screen(|s, w, cx| s.edit("---\nname: x\n---\n", w, cx));
    let save = ui
        .press_focus("skill-save-button")
        .expect("Save is focusable");
    assert_ne!(Some(save.clone()), after);
    assert_eq!(ui.tab_from(&delete), Some(save.clone()));

    // Tab put the focus on Save: Enter saves.
    ui.press("enter");
    let puts = |ui: &Ui| {
        ui.data
            .calls()
            .iter()
            .filter(|c| matches!(c, Call::Put { .. }))
            .count()
    };
    assert_eq!(puts(&ui), 1);
    let n = ui.find("skill-save-button");
    assert_eq!(
        (n.role(), n.name()),
        (Some(Role::Button), Some("Saving\u{2026}"))
    );
    assert!(n.disabled() && !n.focusable() && !n.clickable());
    assert_eq!(ui.focused(), Some(save.clone()), "its place kept");
    ui.press("enter");
    assert_eq!(puts(&ui), 1, "Enter on it sends nothing more");
    ui.keys("shift-tab");
    assert_eq!(
        ui.focused(),
        Some(delete.clone()),
        "Shift-Tab goes on from it"
    );
    assert_eq!(ui.tab_from(&delete), after, "and Tab skips it");

    // The save fails: still dirty, and Save is a stop again.
    ui.data.release(Gate::Put);
    ui.settle();
    assert!(!ui.find("skill-save-button").disabled());
    assert_eq!(ui.tab_from(&delete), Some(save));
}

/// The page after `n` Tabs and `key` on the stop they reach.
fn nth_stop(n: usize, key: &'static str) -> Ui {
    let mut app = app();
    let mut ui = open(&mut app, FixtureSkillsData::demo());
    ui.tab(n);
    ui.press(key);
    ui
}

fn lists(ui: &Ui) -> usize {
    ui.data
        .calls()
        .iter()
        .filter(|c| matches!(c, Call::List { .. }))
        .count()
}

#[test]
fn tab_visits_the_controls_in_the_dom_s_order_and_enter_or_space_presses() {
    for key in ["enter", "space"] {
        // No stop yet: the key presses nothing.
        let mut ui = nth_stop(0, key);
        assert!(
            ui.events().is_empty() && ui.data.calls().is_empty(),
            "{key}"
        );
        assert!(ui.page(|p| p.dialog.is_none() && p.ia_scope == IaScope::Workspace));
        assert_eq!(ui.open_skill(), "db-migration");
        // page.tsx:222 Chat.
        let ui = nth_stop(1, key);
        assert_eq!(ui.events(), [SkillsEvent::Navigate("/".into())], "{key}");
        // The radios: Workspace (already on: nothing), then Account.
        let mut ui = nth_stop(2, key);
        assert!(ui.page(|p| p.ia_scope == IaScope::Workspace), "{key}");
        assert!(ui.events().is_empty() && ui.data.calls().is_empty());
        let mut ui = nth_stop(3, key);
        assert!(ui.page(|p| p.ia_scope == IaScope::Account), "{key}");
        // :255 Refresh, after the search field (the 4th stop).
        let ui = nth_stop(5, key);
        assert_eq!(lists(&ui), 1, "{key}");
        // :281 the scope's "New skill".
        let mut ui = nth_stop(6, key);
        assert_eq!(
            ui.page(|p| p.dialog.clone()),
            Some(Dialog::Create {
                scope: SkillScope::Project,
                cwd: DEMO_CWD.into(),
            }),
            "{key}"
        );
        // :308 the rows, in the list's order.
        for (stop, name) in [
            (7, "db-migration"),
            (8, "deploy\u{3164}"),
            (9, "release-notes"),
            (10, "triage"),
        ] {
            let mut ui = nth_stop(stop, key);
            assert_eq!(ui.open_skill(), name, "{key}");
            assert!(ui.page(|p| p.dialog.is_none()));
            assert_eq!(lists(&ui), 0);
        }
        // :438 Delete (its confirm). The clean Save is no stop.
        let mut ui = nth_stop(11, key);
        assert!(
            matches!(
                ui.page(|p| p.dialog.clone()),
                Some(Dialog::Delete { name, .. }) if name == "db-migration"
            ),
            "{key}"
        );
    }
}

#[test]
fn the_search_field_and_the_editor_are_stops_and_tab_leaves_the_textarea() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureSkillsData::demo());
    // The 4th stop is the search field: it takes what is typed.
    ui.tab(4);
    ui.keys("p d f");
    assert_eq!(ui.page(|p| p.query.clone()), "pdf");
    // With a query, "Clear search" is the next stop, before Refresh.
    ui.tab(1);
    ui.press("enter");
    assert_eq!(ui.page(|p| p.query.clone()), "");
    assert_eq!(lists(&ui), 0);

    // The 12th stop is the `<textarea>` (Save is disabled while clean).
    let mut app2 = self::app();
    let mut ui = open(&mut app2, FixtureSkillsData::demo());
    ui.tab(12);
    ui.keys("x");
    assert!(ui.page(|p| p.can_save()), "typing dirtied the draft");
    let draft = ui.page(|p| p.editor.as_ref().unwrap().draft.clone());
    // Tab leaves it (no indent typed): the focus wraps to the first stop.
    ui.tab(1);
    assert_eq!(
        ui.page(|p| p.editor.as_ref().unwrap().draft.clone()),
        draft,
        "Tab typed nothing"
    );
    ui.press("enter");
    assert_eq!(ui.events(), [SkillsEvent::Navigate("/".into())]);
    // Shift-Tab goes back into it, and once more reaches Save, now enabled
    // and a stop between Delete and the `<textarea>`.
    ui.keys("shift-tab");
    ui.keys("y");
    assert_ne!(
        ui.page(|p| p.editor.as_ref().unwrap().draft.clone()),
        draft,
        "back in the textarea"
    );
    ui.keys("shift-tab");
    ui.press("enter");
    assert!(
        matches!(ui.data.calls().as_slice(), [Call::Put { name, .. }, ..] if name == "db-migration"),
        "{:?}",
        ui.data.calls()
    );
}

/// The text fields drawn, top to bottom, as the editors gpui-component
/// draws name them (U22k4, through U22h5's probe).
fn field_names(cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|window, _| {
        probe::fields(window)
            .iter()
            .map(|f| f.name().unwrap_or_default().to_owned())
            .collect()
    })
}

/// The search box carries the TS's `aria-label`; the editor's textarea has
/// no name, as in the TS (a mirrored quirk).
#[test]
fn the_search_field_is_named() {
    let mut ui = open(&mut app(), FixtureSkillsData::demo());
    assert_eq!(field_names(&mut ui.cx), ["Search skills", ""]);
    let search = ui
        .cx
        .update(|window, _| probe::field(window, "Search skills"))
        .expect("the search box");
    assert_eq!(search.role(), Some(Role::TextInput));
    // The TS gives it the same words as its placeholder.
    assert_eq!(search.placeholder(), Some("Search skills"));
}

// ---- U22k2a: the list follows Tab's focus -------------------------------------

/// The aside (page.tsx's `overflow-auto` list): its last row, below the
/// fold, comes into view by its end when Tab reaches it, and is the row
/// Enter then opens.
#[test]
fn tab_scrolls_the_focused_row_into_the_list() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureSkillsData::demo());
    ui.cx.simulate_resize(size(px(1280.), px(170.)));
    ui.settle();
    let area = ui.find("skills-aside").bounds.unwrap();
    // The lowest row drawn.
    let id = ui
        .cx
        .update(|window, _| probe::all(window))
        .iter()
        .filter(|s| s.path.last().is_some_and(|id| id.starts_with("skill-row-")))
        .max_by(|a, b| {
            let top = |s: &probe::Snapshot| f32::from(s.bounds.unwrap().top());
            top(a).total_cmp(&top(b))
        })
        .and_then(|s| s.path.last().cloned())
        .expect("a row");
    let row = |ui: &mut Ui| ui.find(&id).bounds.unwrap();
    assert!(row(&mut ui).top() > area.bottom(), "below the fold");
    let mut steps = 0;
    while row(&mut ui).bottom() != area.bottom() {
        assert!(row(&mut ui).bottom() > area.bottom(), "step {steps}");
        assert!(steps < 40, "the row never came into view");
        ui.press("tab");
        steps += 1;
    }
    ui.press("enter");
    let name = ui.open_skill();
    assert!(id.ends_with(&format!("-{name}")), "{id} opened {name}");
}
