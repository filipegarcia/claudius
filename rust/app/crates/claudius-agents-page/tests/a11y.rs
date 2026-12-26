//! The Agents page's accessibility (U22i) through claudius-a11y's probe and
//! the keyboard, over the fixture: the roles and names
//! app/[workspaceId]/agents/page.tsx and ScopeToggle.tsx give the controls
//! (Chat a `<Link>`, the scope radios, "Clear search", Refresh, the SDK
//! line's `aria-expanded`, "New agent", the rows, the "Isolated worktree"
//! checkbox, Delete, Save), the Tab order against the DOM's, and Enter /
//! Space pressing the focused control. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::{Role, Toggled, probe};
use claudius_agents_page::AgentsData;
use claudius_agents_page::fixture::{Call, DEMO_CWD, FixtureAgentsData, demo_route};
use claudius_agents_page::page::{AgentsPage, Dialog};
use claudius_agents_page::types::{AgentScope, IaScope};
use claudius_agents_page::view::{AgentsEvent, AgentsScreen};
use claudius_gpui_theme::ThemeName;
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
    screen: Entity<AgentsScreen>,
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
    screen: Entity<AgentsScreen>,
    data: FixtureAgentsData,
    events: Arc<Mutex<Vec<AgentsEvent>>>,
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

fn open(app: &mut TestAppContext, data: FixtureAgentsData) -> Ui {
    probe::enable();
    let agents: Arc<dyn AgentsData> = Arc::new(data.clone());
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| Host {
                    focus: cx.focus_handle(),
                    screen: cx.new(|cx| AgentsScreen::new(agents, cx)),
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
        cx.subscribe(&screen, move |_, ev: &AgentsEvent, _| {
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
    ui
}

fn demo(app: &mut TestAppContext) -> Ui {
    open(app, FixtureAgentsData::demo())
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

    fn page<T>(&mut self, f: impl FnOnce(&AgentsPage) -> T) -> T {
        let screen = self.screen.clone();
        self.cx
            .read(|cx| f(screen.read(cx).page().expect("a mounted page")))
    }

    /// Changes the page's state as a click would.
    fn act(&mut self, f: impl FnOnce(&mut AgentsPage)) {
        let screen = self.screen.clone();
        self.cx.update(|_, cx| {
            screen.update(cx, |s, cx| {
                s.act(
                    |p| {
                        f(p);
                        Vec::new()
                    },
                    cx,
                )
            });
        });
        self.settle();
    }

    fn events(&self) -> Vec<AgentsEvent> {
        self.events.lock().unwrap().clone()
    }

    fn lists(&self) -> usize {
        self.data
            .calls()
            .iter()
            .filter(|c| matches!(c, Call::List { .. }))
            .count()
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
fn the_header_s_controls_have_the_ts_roles_and_names() {
    let mut app = app();
    let mut ui = demo(&mut app);
    let chat = ui.find("agents-chat-link");
    control(&chat, Role::Link, "Chat");
    assert_eq!(chat.description(), None);
    let title = ui.find("agents-title");
    assert_eq!(
        (title.role(), title.name()),
        (Some(Role::Heading), Some("Agents"))
    );
    assert_eq!(title.node().level(), Some(1));
    assert!(!title.focusable() && !title.clickable());
    // ScopeToggle.tsx: a radiogroup "Scope" of two radios.
    let group = ui.find("agents-scope-toggle");
    assert_eq!(
        (group.role(), group.name()),
        (Some(Role::RadioGroup), Some("Scope"))
    );
    assert!(!group.focusable() && !group.clickable());
    let (w, a) = (
        ui.find("agents-scope-workspace"),
        ui.find("agents-scope-account"),
    );
    control(&w, Role::RadioButton, "Workspace");
    control(&a, Role::RadioButton, "Account");
    assert_eq!(
        (w.toggled(), a.toggled()),
        (Some(Toggled::True), Some(Toggled::False))
    );
    ui.act(|p| p.set_ia_scope(IaScope::Account));
    assert_eq!(
        (
            ui.find("agents-scope-workspace").toggled(),
            ui.find("agents-scope-account").toggled()
        ),
        (Some(Toggled::False), Some(Toggled::True))
    );
    let refresh = ui.find("agents-refresh");
    control(&refresh, Role::Button, "Refresh");
    assert_eq!(refresh.description(), None);
    // The clear button is there with a query only.
    assert!(
        ui.cx
            .update(|window, _| probe::find(window, "agents-search-clear"))
            .is_none()
    );
    ui.act(|p| p.set_query("rev"));
    control(
        &ui.find("agents-search-clear"),
        Role::Button,
        "Clear search",
    );
}

#[test]
fn the_sdk_line_says_whether_its_list_is_open() {
    let mut app = app();
    let mut ui = demo(&mut app);
    let line = ui.find("agents-loaded-toggle");
    control(
        &line,
        Role::Button,
        "SDK reports 5 agents loaded for this session",
    );
    assert_eq!(line.expanded(), Some(false));
    ui.act(AgentsPage::toggle_loaded);
    assert_eq!(ui.find("agents-loaded-toggle").expanded(), Some(true));
}

#[test]
fn the_list_s_buttons_are_named_by_their_title_and_their_agent() {
    let mut app = app();
    let mut ui = demo(&mut app);
    let new = ui.find("agents-new-project");
    control(&new, Role::Button, "New agent");
    assert_eq!(new.description(), None);
    let row = ui.find("agent-row-project-test-runner");
    control(&row, Role::Button, "test-runner");
    assert_eq!(
        row.description(),
        Some("Run the test suite and triage failures.")
    );
    assert_eq!(row.toggled(), None);
    // A description cut at two lines is still read whole (U36c2): the
    // drawn clamp has no node, the row carries the data's text.
    let long = ui.find("agent-row-project-code-reviewer");
    assert_eq!(
        long.description(),
        Some(
            "Independent code review on the current branch: reads the diff, \
             surfaces correctness, performance and API-contract risks."
        )
    );
    // An agent without a description has none.
    let mut files = ui.data.files();
    files[0].frontmatter = serde_json::json!({"name": "code-reviewer"});
    ui.data.set_files(files);
    ui.act(|_| ());
    let screen = ui.screen.clone();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.act(AgentsPage::refresh, cx)));
    ui.settle();
    let bare = ui.find("agent-row-project-code-reviewer");
    control(&bare, Role::Button, "code-reviewer");
    assert_eq!(bare.description(), None);
    ui.act(|p| p.set_ia_scope(IaScope::Account));
    control(&ui.find("agents-new-user"), Role::Button, "New agent");
    control(
        &ui.find("agent-row-user-explainer"),
        Role::Button,
        "explainer",
    );
}

#[test]
fn the_editor_s_checkbox_and_buttons() {
    let mut app = app();
    let mut ui = demo(&mut app);
    ui.act(|p| p.select(AgentScope::Project, "code-reviewer"));
    let iso = ui.find("agent-isolation-toggle");
    control(&iso, Role::CheckBox, "Isolated worktree");
    assert_eq!(iso.toggled(), Some(Toggled::False));
    let delete = ui.find("agent-delete-button");
    control(&delete, Role::Button, "Delete");
    assert_eq!(delete.description(), Some("Delete agent"));
    // Nothing to save: a disabled button, out of the Tab order.
    let save = ui.find("agent-save-button");
    assert_eq!(
        (save.role(), save.name()),
        (Some(Role::Button), Some("Save"))
    );
    assert!(save.disabled() && !save.focusable());
    ui.act(|p| p.set_isolated(true));
    assert_eq!(
        ui.find("agent-isolation-toggle").toggled(),
        Some(Toggled::True)
    );
    control(&ui.find("agent-save-button"), Role::Button, "Save");
    // The worktree agent starts checked.
    ui.act(|p| p.select(AgentScope::Project, "migration-engineer"));
    assert_eq!(
        ui.find("agent-isolation-toggle").toggled(),
        Some(Toggled::True)
    );
}

/// The demo page after `n` Tabs and `key` on that stop.
fn nth_stop(n: usize, key: &'static str, before: impl FnOnce(&mut Ui)) -> (TestAppContext, Ui) {
    let mut app = app();
    let mut ui = demo(&mut app);
    before(&mut ui);
    ui.tab(n);
    ui.press(key);
    (app, ui)
}

#[test]
fn tab_visits_the_controls_in_the_dom_s_order_and_enter_or_space_presses() {
    for key in ["enter", "space"] {
        // No stop yet: the key presses nothing.
        let (_app, ui) = nth_stop(0, key, |_| ());
        assert_eq!(ui.events(), vec![], "{key}");
        assert_eq!(ui.lists(), 1);
        // page.tsx:248 Chat.
        let (_app, ui) = nth_stop(1, key, |_| ());
        assert_eq!(
            ui.events(),
            vec![AgentsEvent::Navigate("/".into())],
            "{key}"
        );
        // ScopeToggle: Workspace (already on), then Account.
        let (_app, mut ui) = nth_stop(2, key, |ui| {
            ui.act(|p| p.set_ia_scope(IaScope::Account));
        });
        assert_eq!(ui.page(|p| p.ia_scope), IaScope::Workspace, "{key}");
        let (_app, mut ui) = nth_stop(3, key, |_| ());
        assert_eq!(ui.page(|p| p.ia_scope), IaScope::Account, "{key}");
        // :265 the search field: the key is its own, nothing is pressed.
        let (_app, mut ui) = nth_stop(4, key, |_| ());
        assert_eq!(ui.events(), vec![], "{key}");
        assert_eq!(ui.lists(), 1, "{key}");
        ui.page(|p| {
            assert_eq!(p.ia_scope, IaScope::Workspace);
            assert!(!p.show_loaded && p.dialog.is_none() && p.active.is_none());
        });
        // :284 Refresh.
        let (_app, ui) = nth_stop(5, key, |_| ());
        assert_eq!(ui.lists(), 2, "{key}");
        // :305 the SDK line.
        let (_app, mut ui) = nth_stop(6, key, |_| ());
        assert!(ui.page(|p| p.show_loaded), "{key}");
        // :360 "New agent", then the rows.
        let (_app, mut ui) = nth_stop(7, key, |_| ());
        assert_eq!(
            ui.page(|p| p.dialog.clone()),
            Some(Dialog::Create {
                scope: AgentScope::Project,
                cwd: DEMO_CWD.into(),
            }),
            "{key}"
        );
        for (n, name) in [
            (8, "code-reviewer"),
            (9, "migration-engineer"),
            (10, "test-runner"),
        ] {
            let (_app, mut ui) = nth_stop(n, key, |_| ());
            assert_eq!(
                ui.page(|p| p.active.as_ref().map(|a| a.name.clone())),
                Some(name.into()),
                "{key} {n}"
            );
        }
    }
}

#[test]
fn tab_goes_on_into_the_editor_and_skips_a_disabled_save() {
    let opened = |ui: &mut Ui| ui.act(|p| p.select(AgentScope::Project, "code-reviewer"));
    for key in ["enter", "space"] {
        // page.tsx:491 the checkbox, after the list's three rows.
        let (_app, mut ui) = nth_stop(11, key, opened);
        assert!(ui.page(AgentsPage::isolated), "{key}");
        assert!(ui.page(|p| p.dirty));
        // :506 Delete.
        let (_app, mut ui) = nth_stop(12, key, opened);
        assert!(
            matches!(ui.page(|p| p.dialog.clone()), Some(Dialog::Delete { .. })),
            "{key}"
        );
    }
    // :513 Save is disabled: the next stop is the textarea, where Enter is
    // a new line and nothing is saved.
    let (_app, mut ui) = nth_stop(13, "enter", opened);
    assert!(
        !ui.data
            .calls()
            .iter()
            .any(|c| matches!(c, Call::Put { .. }))
    );
    assert!(ui.page(|p| p.dialog.is_none()));
    assert_eq!(ui.events(), vec![]);
    for key in ["enter", "space"] {
        // Tab leaves the `<textarea>` as in the browser: past the last
        // stop it is back on Chat.
        let (_app, ui) = nth_stop(14, key, opened);
        assert_eq!(
            ui.events(),
            vec![AgentsEvent::Navigate("/".into())],
            "{key}"
        );
        // Shift-Tab leaves it too, back to Delete.
        let (_app, mut ui) = nth_stop(0, key, |ui| {
            opened(ui);
            ui.tab(13);
            ui.cx.simulate_keystrokes("shift-tab");
            ui.settle();
        });
        assert!(
            matches!(ui.page(|p| p.dialog.clone()), Some(Dialog::Delete { .. })),
            "{key}"
        );
        // Neither typed an indent into the draft.
        assert!(!ui.page(|p| p.dirty), "{key}");
    }
    // With a draft to save it is the stop after Delete.
    let dirty = |ui: &mut Ui| {
        ui.act(|p| {
            p.select(AgentScope::Project, "code-reviewer");
            p.set_isolated(true);
        })
    };
    for key in ["enter", "space"] {
        let (_app, ui) = nth_stop(13, key, dirty);
        assert!(
            ui.data.calls().iter().any(
                |c| matches!(c, Call::Put { name, scope: AgentScope::Project, .. } if name == "code-reviewer")
            ),
            "{key}"
        );
    }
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
        let none = gpui::Modifiers::none();
        self.cx
            .simulate_mouse_down(at, gpui::MouseButton::Middle, none);
        self.cx
            .simulate_mouse_up(at, gpui::MouseButton::Middle, none);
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

/// `<button disabled={!dirty}>` (page.tsx:515) is no Tab stop while
/// disabled (T07b2d6a): Tab from Delete, the stop before it, passes it by.
/// Saved from the keyboard, it goes disabled under the focus and keeps its
/// place: Shift-Tab goes back to Delete, as from Chromium's starting point
/// (a focus no frame paints never reaches `Root`'s binding). A new edit
/// makes it a stop again.
#[test]
fn a_disabled_save_leaves_the_tab_order_and_keeps_its_place() {
    let mut app = app();
    let mut ui = demo(&mut app);
    ui.act(|p| p.select(AgentScope::Project, "code-reviewer"));
    let delete = ui
        .press_focus("agent-delete-button")
        .expect("Delete is focusable");
    let after = ui.tab_from(&delete);
    assert!(
        after.is_some() && after != Some(delete.clone()),
        "clean: Tab goes past the disabled Save"
    );
    let n = ui.find("agent-save-button");
    assert_eq!((n.role(), n.name()), (Some(Role::Button), Some("Save")));
    assert!(n.disabled() && !n.focusable() && !n.clickable());

    ui.act(|p| p.set_isolated(true));
    let save = ui.tab_from(&delete).expect("a stop after Delete");
    assert_ne!(Some(save.clone()), after, "Save is that stop now");
    // Tab put the focus on Save: Enter saves, and with nothing left to
    // save it is disabled again under the focus.
    ui.press("enter");
    assert_eq!(
        ui.data
            .calls()
            .iter()
            .filter(|c| matches!(c, Call::Put { .. }))
            .count(),
        1
    );
    assert!(ui.find("agent-save-button").disabled());
    assert_eq!(ui.focused(), Some(save.clone()), "its place kept");
    ui.cx.simulate_keystrokes("shift-tab");
    ui.settle();
    assert_eq!(
        ui.focused(),
        Some(delete.clone()),
        "Shift-Tab goes on from it"
    );
    assert_ne!(ui.tab_from(&delete), Some(save.clone()), "and Tab skips it");

    // A new edit: a stop again.
    ui.act(|p| p.set_isolated(false));
    assert!(!ui.find("agent-save-button").disabled());
    assert_eq!(ui.tab_from(&delete), Some(save));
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

/// The search box is named as the TS names it (`aria-label`).
#[test]
fn the_search_field_is_named() {
    let app = &mut app();
    let mut ui = demo(app);
    assert_eq!(field_names(&mut ui.cx), ["Search agents"]);
    let search = ui
        .cx
        .update(|window, _| probe::field(window, "Search agents"))
        .expect("the search box");
    assert_eq!(search.role(), Some(Role::TextInput));
    // The TS gives it the same words as its placeholder.
    assert_eq!(search.placeholder(), Some("Search agents"));
}

// ---- U22k2a: the list follows Tab's focus -------------------------------------

/// The aside (page.tsx's `overflow-auto` list): its last row, below the
/// fold, comes into view by its end when Tab reaches it, and is the row
/// Enter then opens.
#[test]
fn tab_scrolls_the_focused_row_into_the_list() {
    let mut app = app();
    let mut ui = demo(&mut app);
    ui.cx.simulate_resize(size(px(1280.), px(170.)));
    ui.settle();
    let area = ui.find("agents-aside").bounds.unwrap();
    // The lowest row drawn.
    let id = ui
        .cx
        .update(|window, _| probe::all(window))
        .iter()
        .filter(|s| s.path.last().is_some_and(|id| id.starts_with("agent-row-")))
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
    let name = ui
        .page(|p| p.active.as_ref().map(|a| a.name.clone()))
        .expect("an open agent");
    assert!(id.ends_with(&format!("-{name}")), "{id} opened {name}");
}
