//! The Files page's accessibility (U22k) through claudius-a11y's probe and
//! the keyboard, over the in-memory fixture: every control has the role and
//! the name of its React twin (`app/[workspaceId]/files/page.tsx`,
//! `components/files/{FileTree,FindInFile,FindInFolder,FilePathContextMenu}.tsx`),
//! the tree's rows are tree items with their level and, for a folder,
//! whether it is open; Tab walks the controls in the DOM's order and Enter
//! or Space presses the focused one; a mouse press focuses the control it
//! lands on (U22j2); a disabled control says so and Tab skips it. The context menu
//! (U22k6): its layout, its items from the keyboard, and the reveal item
//! while its request runs. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_a11y::{Live, Role, Toggled, probe};
use claudius_files::data::{
    ContentSearch, FileContent, FilesFuture, Listing, NewKind, SearchResult, WorkspaceRoot,
};
use claudius_files::fixture::FixtureFilesData;
use claudius_files::model::{Dialog, Request};
use claudius_files::view::RouteInfo;
use claudius_files::{FilesData, FilesEvent, FilesScreen};
use claudius_gpui_theme::ThemeName;
use futures::channel::oneshot;
use gpui::{
    AppContext as _, Entity, Focusable as _, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers,
    MouseButton, TestAppContext, TestDispatcher, VisualTestContext, WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;

const WS: &str = "w1";
const ROOT: &str = "/Users/me/proj";
const MAIN: &str = "fn main() {\n    println!(\"hello\");\n}\n";

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
        claudius_files::view::bind(cx);
        claudius_context_menu::init(cx);
    });
    cx
}

fn demo() -> FixtureFilesData {
    FixtureFilesData::new(ROOT)
        .with_file("primary", "README.md", "# demo\nhello world\n")
        .with_file("primary", "src/main.rs", MAIN)
        .with_file("primary", "src/lib.rs", "pub mod tree;\n")
        .with_file("primary", "notes.txt", "Hello hello HELLO\nhello again\n")
        .with_binary("primary", "data/metrics.parquet", 482_113.0)
}

type Events = Arc<Mutex<Vec<FilesEvent>>>;

struct Ui {
    view: Entity<FilesScreen>,
    cx: VisualTestContext,
    data: Arc<FixtureFilesData>,
    events: Events,
}

fn route(workspace: bool) -> RouteInfo {
    RouteInfo {
        on_files: true,
        workspace: workspace.then(|| (WS.into(), ROOT.into())),
        list: 0,
        root: None,
        path: None,
        line: None,
        last_open: None,
        theme: ThemeName::Dark,
    }
}

fn open(app: &mut TestAppContext, data: FixtureFilesData) -> Ui {
    open_at(app, data, route(true))
}

/// The screen under gpui-kit's root view, which binds Tab and Shift-Tab.
fn open_at(app: &mut TestAppContext, data: FixtureFilesData, route: RouteInfo) -> Ui {
    let data = Arc::new(data);
    let shared: Arc<dyn FilesData> = data.clone();
    open_over(app, data, shared, route)
}

/// The screen over `shared`, which answers from `data` (the fixture
/// itself, or a wrapper around it).
fn open_over(
    app: &mut TestAppContext,
    data: Arc<FixtureFilesData>,
    shared: Arc<dyn FilesData>,
    route: RouteInfo,
) -> Ui {
    probe::enable();
    let (handle, view) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| FilesScreen::new(shared, window, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1280.), px(820.)));
    let events: Events = Arc::default();
    let log = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, ev: &FilesEvent, _| {
            log.lock().unwrap().push(ev.clone());
        })
        .detach();
    });
    view.update_in(&mut cx, |v, window, cx| {
        v.sync_route(route, window, cx);
        window.focus(&v.focus_handle(cx), cx);
    });
    let mut ui = Ui {
        view,
        cx,
        data,
        events,
    };
    ui.settle();
    ui
}

fn sel(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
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

    /// Past the debounces (200 / 250 ms).
    fn wait(&mut self) {
        self.cx.executor().advance_clock(Duration::from_millis(300));
        self.settle();
    }

    fn click_with(&mut self, selector: &str, button: MouseButton) {
        let at = self
            .cx
            .debug_bounds(sel(selector))
            .unwrap_or_else(|| panic!("{selector} is drawn"))
            .center();
        if button == MouseButton::Left {
            self.cx.simulate_click(at, Modifiers::default());
        } else {
            self.cx
                .simulate_mouse_down(at, button, Modifiers::default());
            self.cx.simulate_mouse_up(at, button, Modifiers::default());
        }
        self.settle();
    }

    fn click(&mut self, selector: &str) {
        self.click_with(selector, MouseButton::Left);
    }

    fn keys(&mut self, k: &str) {
        self.cx.simulate_keystrokes(k);
        self.settle();
    }

    fn tabs(&mut self, n: usize) {
        for _ in 0..n {
            self.keys("tab");
        }
    }

    fn typed(&mut self, text: &str) {
        self.cx.simulate_input(text);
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

    /// The drawn text field named `name`: its role and its placeholder.
    fn field(&mut self, name: &str) -> Option<(Option<Role>, Option<String>)> {
        self.cx.update(|window, _| {
            probe::field(window, name).map(|f| (f.role(), f.placeholder().map(str::to_owned)))
        })
    }

    fn maybe(&mut self, id: &str) -> Option<probe::Snapshot> {
        self.cx.update(|window, _| probe::find(window, id))
    }

    /// The drawn nodes with `role`.
    fn with_role(&mut self, role: Role) -> Vec<probe::Snapshot> {
        self.cx.update(|window, _| {
            probe::all(window)
                .into_iter()
                .filter(|s| s.role() == Some(role))
                .collect()
        })
    }

    fn page<T>(&mut self, f: impl FnOnce(&claudius_files::model::FilesPage) -> T) -> T {
        self.cx.update(|_, cx| f(self.view.read(cx).page()))
    }

    /// Whether the screen itself (not a control in it) has the focus.
    fn screen_focused(&mut self) -> bool {
        self.cx
            .update(|window, cx| self.view.read(cx).focus_handle(cx).is_focused(window))
    }

    fn events(&self) -> Vec<FilesEvent> {
        self.events.lock().unwrap().clone()
    }
}

/// `(role, name, description)`.
fn says(s: &probe::Snapshot) -> (Option<Role>, Option<&str>, Option<&str>) {
    (s.role(), s.name(), s.description())
}

/// A control Tab reaches and Enter, Space or VoiceOver presses.
fn live(s: &probe::Snapshot) -> bool {
    s.focusable() && s.clickable() && !s.disabled()
}

/// A `<button disabled>`: named, marked, and without a click.
fn off(s: &probe::Snapshot) -> bool {
    s.disabled() && !s.clickable()
}

// ---- roles and names -------------------------------------------------

#[test]
fn the_header_s_controls_are_named() {
    let mut app = app();
    let mut ui = open(&mut app, demo());
    // page.tsx:322 `<Link href="/">`.
    let back = ui.find("files-back");
    assert_eq!(says(&back), (Some(Role::Link), Some("Chat"), None));
    assert!(live(&back));
    for (id, name) in [
        ("files-find-folder", "Find in folder"),
        // page.tsx:363-367, :372-376.
        ("files-new-file", "New file"),
        ("files-new-folder", "New folder"),
    ] {
        let b = ui.find(id);
        assert_eq!(says(&b), (Some(Role::Button), Some(name), None), "{id}");
        assert!(live(&b), "{id}");
    }
}

#[test]
fn without_a_workspace_the_header_s_buttons_are_disabled() {
    let mut app = app();
    let mut ui = open_at(&mut app, demo(), route(false));
    for (id, name) in [
        ("files-find-folder", "Find in folder"),
        ("files-new-file", "New file"),
        ("files-new-folder", "New folder"),
    ] {
        let b = ui.find(id);
        assert_eq!((b.role(), b.name()), (Some(Role::Button), Some(name)));
        assert!(off(&b), "{id}: `disabled={{!wsId}}`");
    }
    assert!(live(&ui.find("files-back")), "the link stays");
    // Tab: the link, then nothing else to press (the search box is disabled
    // too): Enter on whatever has the focus opens no dialog and no panel.
    ui.tabs(2);
    ui.press("enter");
    assert!(ui.page(|p| p.dialog.is_none() && p.folder_find.is_none()));
}

#[test]
fn the_tree_s_rows_are_tree_items_with_their_level_and_whether_they_are_open() {
    let mut app = app();
    let mut ui = open(&mut app, demo());
    let trees = ui.with_role(Role::Tree);
    assert_eq!(trees.len(), 1, "one tree");
    // FileTree.tsx:318: the `<ul>` has no name.
    assert_eq!(trees[0].name(), None);

    let level = |s: &probe::Snapshot| s.node().level();
    let src = ui.find("files-row-1-src/");
    assert_eq!(says(&src), (Some(Role::TreeItem), Some("src"), None));
    assert_eq!((level(&src), src.expanded()), (Some(1), Some(false)));
    assert!(live(&src));
    // A file: its name and its size (FileTree.tsx:421-429), no `expanded`.
    let readme = ui.find("files-row-1-README.md");
    assert_eq!(
        says(&readme),
        (Some(Role::TreeItem), Some("README.md 19 B"), None)
    );
    assert_eq!((level(&readme), readme.expanded()), (Some(1), None));
    assert!(ui.maybe("files-row-1-src/main.rs").is_none());

    ui.click("files-row-src/");
    assert_eq!(ui.find("files-row-1-src/").expanded(), Some(true));
    let main = ui.find("files-row-1-src/main.rs");
    assert_eq!(main.role(), Some(Role::TreeItem));
    assert_eq!((level(&main), main.expanded()), (Some(2), None));
    assert_eq!(
        level(&ui.find("files-row-1-data/")),
        Some(1),
        "a sibling stays"
    );

    ui.click("files-row-src/");
    assert_eq!(ui.find("files-row-1-src/").expanded(), Some(false));
    assert!(ui.maybe("files-row-1-src/main.rs").is_none());
}

#[test]
fn the_file_bar_s_buttons_are_named_and_save_says_when_it_is_off() {
    let mut app = app();
    let mut ui = open(&mut app, demo());
    ui.click("files-row-notes.txt");
    for (id, name) in [
        ("files-find-button", "Find in file"),
        // page.tsx:510-514, :519-523.
        ("files-rename", "Rename / move"),
        ("files-delete", "Delete"),
    ] {
        let b = ui.find(id);
        assert_eq!(says(&b), (Some(Role::Button), Some(name), None), "{id}");
        assert!(live(&b), "{id}");
    }
    // page.tsx:528-536: `disabled={!dirty || …}`, no `title` for a text file.
    let save = ui.find("files-save");
    assert_eq!(says(&save), (Some(Role::Button), Some("Save"), None));
    assert!(off(&save), "nothing to save");

    let view = ui.view.clone();
    view.update_in(&mut ui.cx, |v, window, cx| {
        v.type_in_editor("changed\n", window, cx)
    });
    ui.settle();
    assert!(live(&ui.find("files-save")), "dirty: Save is on");

    // A binary file: the `title` says why Save is off.
    ui.click("files-row-data/");
    ui.click("files-row-data/metrics.parquet");
    // The unsaved text goes only after a yes (GF294).
    ui.click("files-dialog-ok");
    let save = ui.find("files-save");
    assert_eq!(
        says(&save),
        (
            Some(Role::Button),
            Some("Save"),
            Some(claudius_files::rules::BINARY_SAVE_TITLE)
        )
    );
    assert!(off(&save));
    assert!(
        ui.maybe("files-find-button").is_none(),
        "no find in a binary"
    );
}

/// U22k4: the text fields carry the TS's `aria-label`, not their
/// placeholder, as the editors gpui-component draws say.
#[test]
fn the_text_fields_are_named() {
    let mut app = app();
    let mut ui = open(&mut app, demo());
    // page.tsx:346-347.
    assert_eq!(
        ui.field("Search files"),
        Some((
            Some(Role::TextInput),
            Some("Search files (incl. nested folders)".to_owned())
        ))
    );
    assert_eq!(ui.field("Search files (incl. nested folders)"), None);
    assert_eq!(ui.field("Find in file"), None, "closed");
    // FindInFile.tsx:165-166: the placeholder and the label are the same.
    ui.click("files-row-notes.txt");
    ui.click("files-find-button");
    assert_eq!(
        ui.field("Find in file"),
        Some((Some(Role::TextInput), Some("Find in file".to_owned())))
    );

    // FindInFolder.tsx:172-173: "Search in <folder>…" is the placeholder.
    let mut app = self::app();
    let mut ui = open(&mut app, demo());
    assert_eq!(ui.field("Find in folder"), None, "closed");
    ui.click("files-find-folder");
    let (role, placeholder) = ui.field("Find in folder").expect("the panel's field");
    assert_eq!(role, Some(Role::TextInput));
    let placeholder = placeholder.expect("it has a placeholder");
    assert!(
        placeholder.starts_with("Search in ") && placeholder.ends_with('\u{2026}'),
        "{placeholder}"
    );
}

#[test]
fn find_in_file_s_controls_are_named_and_say_their_state() {
    let mut app = app();
    let mut ui = open(&mut app, demo());
    ui.click("files-row-notes.txt");
    ui.click("files-find-button");
    // FindInFile.tsx:169-173: the `title` and `aria-pressed`.
    let case = ui.find("files-find-case");
    assert_eq!(
        says(&case),
        (Some(Role::Button), Some("Case sensitive (off)"), None)
    );
    assert_eq!(case.toggled(), Some(Toggled::False));
    assert!(live(&case));
    // FindInFile.tsx:185-201: `disabled={matches.length === 0}`.
    for (id, name) in [
        ("files-find-prev", "Previous match (Shift+Enter)"),
        ("files-find-next", "Next match (Enter)"),
    ] {
        let b = ui.find(id);
        assert_eq!(says(&b), (Some(Role::Button), Some(name), None), "{id}");
        assert!(off(&b), "{id}: no match yet");
    }
    let close = ui.find("files-find-close");
    assert_eq!(
        says(&close),
        (Some(Role::Button), Some("Close find (Esc)"), None)
    );
    assert!(live(&close));

    ui.click("files-find-input");
    ui.typed("hello");
    assert!(live(&ui.find("files-find-prev")));
    assert!(live(&ui.find("files-find-next")));
    ui.click("files-find-case");
    let case = ui.find("files-find-case");
    assert_eq!(case.name(), Some("Case sensitive (on)"));
    assert_eq!(case.toggled(), Some(Toggled::True));
}

#[test]
fn find_in_folder_s_controls_and_results_are_named() {
    let mut app = app();
    let mut ui = open(&mut app, demo());
    ui.click("files-find-folder");
    // FindInFolder.tsx:150-153.
    let close = ui.find("files-folder-close");
    assert_eq!(
        says(&close),
        (Some(Role::Button), Some("Close (Esc)"), None)
    );
    assert!(live(&close));
    // FindInFolder.tsx:188-200: its text, `aria-pressed`, its `title`.
    let case = ui.find("files-folder-case");
    assert_eq!(
        says(&case),
        (Some(Role::Button), Some("Aa"), Some("Case sensitive (off)"))
    );
    assert_eq!(case.toggled(), Some(Toggled::False));

    ui.typed("hello");
    ui.wait();
    // FindInFolder.tsx:240-257: the path and the count.
    let file = ui.find("files-folder-file-notes.txt");
    assert_eq!(says(&file), (Some(Role::Button), Some("notes.txt 2"), None));
    assert!(live(&file));
    // FindInFolder.tsx:262-274: the line number and the line.
    let hits = ui.page(|p| {
        let f = p.folder_find.as_ref().unwrap();
        f.matches.clone().unwrap_or_default()
    });
    let i = hits
        .iter()
        .position(|m| m.rel_path == "notes.txt" && m.line == 2.0)
        .expect("notes.txt:2 matches");
    let hit = ui.find(&format!("files-folder-hit-{i}"));
    assert_eq!(
        says(&hit),
        (Some(Role::Button), Some("2 hello again"), None)
    );
    assert!(live(&hit));

    ui.click("files-folder-case");
    let case = ui.find("files-folder-case");
    assert_eq!(case.description(), Some("Case sensitive (on)"));
    assert_eq!(case.toggled(), Some(Toggled::True));
}

#[test]
fn the_context_menu_is_a_named_menu_of_menu_items() {
    let mut app = app();
    let mut ui = open(&mut app, demo());
    ui.click_with("files-row-src/", MouseButton::Right);
    // FilePathContextMenu.tsx:117-118.
    let menu = ui.find("file-path-context-menu");
    assert_eq!(
        says(&menu),
        (Some(Role::Menu), Some("Actions for src/"), None)
    );
    // FilePathContextMenu.tsx:123-134.
    let reveal = ui.find("files-menu-reveal");
    assert_eq!(
        says(&reveal),
        (
            Some(Role::MenuItem),
            Some(claudius_files::rules::reveal_label()),
            None
        )
    );
    assert!(live(&reveal));
    let find = ui.find("files-menu-find");
    assert_eq!(
        says(&find),
        (Some(Role::MenuItem), Some("Find in folder"), None)
    );
    assert!(live(&find));
    ui.click("files-menu-find");
    assert!(ui.page(|p| p.folder_find.is_some() && p.menu.is_none()));
    ui.keys("escape");

    // A press on an item focuses it (U22j2), and it goes away with the
    // menu: the focus goes to the screen, off the row the first press
    // focused.
    ui.click("files-row-src/");
    assert!(!ui.screen_focused());
    ui.click_with("files-row-README.md", MouseButton::Right);
    assert!(ui.maybe("files-menu-find").is_none(), "a file: Reveal only");
    ui.click("files-menu-reveal");
    assert!(ui.page(|p| p.menu.is_none()));
    assert!(ui.screen_focused());
}

#[test]
fn a_root_s_group_and_a_search_result_are_named_buttons() {
    let mut app = app();
    let data = demo()
        .with_root("extra:0", "/Users/me/shared", "settings")
        .with_file("extra:0", "lib/util.ts", "export const x = 1;\n");
    let mut ui = open(&mut app, data);
    // page.tsx:439-456: the label and the source badge; `title` the path.
    let primary = ui.find("files-group-primary");
    assert_eq!(primary.role(), Some(Role::Button));
    assert_eq!(primary.description(), Some(ROOT));
    assert!(live(&primary));
    let extra = ui.find("files-group-extra:0");
    let label = claudius_files::rules::root_label("settings", "/Users/me/shared");
    let badge = claudius_files::rules::source_badge("settings");
    let name = match badge {
        Some(b) => format!("{label} {b}"),
        None => label.to_owned(),
    };
    assert_eq!(
        says(&extra),
        (
            Some(Role::Button),
            Some(name.as_str()),
            Some("/Users/me/shared")
        )
    );
    // The button has no `aria-expanded` in the TS: none here.
    assert_eq!(extra.expanded(), None);

    // FileTree.tsx:254-274: a result is a button named by its path.
    ui.click("files-search");
    ui.typed("main");
    ui.wait();
    // (Its element id carries its tree's number.)
    let hits: Vec<probe::Snapshot> = ui
        .with_role(Role::Button)
        .into_iter()
        .filter(|s| s.path.last().is_some_and(|id| id.starts_with("files-hit-")))
        .collect();
    assert_eq!(hits.len(), 1, "one result");
    let hit = hits[0].clone();
    assert_eq!(says(&hit), (Some(Role::Button), Some("src/main.rs"), None));
    assert!(live(&hit));
    assert!(
        ui.with_role(Role::TreeItem).is_empty(),
        "no tree while searching"
    );
}

#[test]
fn a_local_settings_root_group_is_named_with_its_settings_local_json_badge() {
    let mut app = app();
    let data = demo()
        .with_root("extra:0", "/Users/me/team-shared-notes", "local-settings")
        .with_file(
            "extra:0",
            "shared-notes.md",
            "# notes kept outside the repo\n",
        );
    let mut ui = open(&mut app, data);
    let extra = ui.find("files-group-extra:0");
    assert_eq!(
        says(&extra),
        (
            Some(Role::Button),
            Some("team-shared-notes settings.local.json"),
            Some("/Users/me/team-shared-notes")
        )
    );
    assert!(live(&extra));
    ui.click("files-group-extra:0");
    let row = ui
        .with_role(Role::TreeItem)
        .into_iter()
        .find(|s| {
            s.path
                .last()
                .is_some_and(|id| id.ends_with("-shared-notes.md"))
        })
        .expect("shared-notes.md tree item drawn");
    assert_eq!(row.role(), Some(Role::TreeItem));
    assert!(
        row.name().is_some_and(|n| n.starts_with("shared-notes.md")),
        "row name: {:?}",
        row.name()
    );
    assert!(live(&row));
}

// ---- the keyboard ----------------------------------------------------

/// The DOM's order (page.tsx:322-378, then the `<aside>`): the Chat link,
/// the search box, Find in folder (the native page's own button), New
/// file, New folder, then the tree's rows.
#[test]
fn tab_walks_the_header_in_the_dom_s_order_and_enter_presses() {
    let mut app = app();
    // 1: the Chat link.
    let mut ui = open(&mut app, demo());
    ui.tabs(1);
    ui.press("enter");
    assert_eq!(ui.events().last(), Some(&FilesEvent::OpenUrl("/".into())));
    drop(ui);

    // 2: the search box takes what is typed.
    let mut ui = open(&mut app, demo());
    ui.tabs(2);
    ui.typed("main");
    assert_eq!(ui.page(|p| p.query.clone()), "main");
    drop(ui);

    // 3: Find in folder.
    let mut ui = open(&mut app, demo());
    ui.tabs(3);
    ui.press("enter");
    assert!(ui.page(|p| p.folder_find.is_some()));
    drop(ui);

    // 4: New file.
    let mut ui = open(&mut app, demo());
    ui.tabs(4);
    ui.press("enter");
    assert!(ui.page(|p| matches!(&p.dialog, Some(Dialog::Create { .. }))));
    let file_message = ui.page(|p| p.dialog.clone());
    drop(ui);

    // 5: New folder (another prompt than New file's).
    let mut ui = open(&mut app, demo());
    ui.tabs(5);
    ui.press("enter");
    let folder_message = ui.page(|p| p.dialog.clone());
    assert!(matches!(&folder_message, Some(Dialog::Create { .. })));
    assert_ne!(folder_message, file_message);
    drop(ui);

    // 6 and 7: the tree's first rows, `data/` then `src/`.
    let mut ui = open(&mut app, demo());
    ui.tabs(6);
    ui.press("enter");
    assert!(ui.page(|p| p.trees[0].is_open("data/") && !p.trees[0].is_open("src/")));
    drop(ui);
    let mut ui = open(&mut app, demo());
    ui.tabs(7);
    ui.press("enter");
    assert!(ui.page(|p| p.trees[0].is_open("src/") && !p.trees[0].is_open("data/")));
}

#[test]
fn space_presses_a_focused_row_and_shift_tab_walks_back() {
    let mut app = app();
    let mut ui = open(&mut app, demo());
    ui.tabs(6);
    ui.press("space");
    assert!(ui.page(|p| p.trees[0].is_open("data/")));
    // The same row again closes it: the focus stayed on it.
    ui.press("space");
    assert!(ui.page(|p| !p.trees[0].is_open("data/")));
    // Back to New folder.
    ui.keys("shift-tab");
    ui.press("space");
    assert!(ui.page(|p| matches!(&p.dialog, Some(Dialog::Create { .. }))));
}

#[test]
fn a_file_row_opens_its_file_from_the_keyboard() {
    let mut app = app();
    let mut ui = open(&mut app, demo());
    // data/, src/, README.md.
    ui.tabs(8);
    ui.press("enter");
    assert_eq!(
        ui.page(|p| p.open.as_ref().map(|o| o.rel_path.clone())),
        Some("README.md".into())
    );
    assert!(
        ui.data
            .requests()
            .iter()
            .any(|r| matches!(r, Request::Read { rel, .. } if rel == "README.md"))
    );
}

#[test]
fn tab_skips_find_s_disabled_arrows() {
    let mut app = app();
    let mut ui = open(&mut app, demo());
    ui.click("files-row-notes.txt");
    ui.click("files-find-button");
    ui.click("files-find-input");
    // No query: Previous and Next are disabled. Tab: the case toggle, then
    // Close.
    ui.tabs(1);
    ui.press("enter");
    assert!(ui.page(|p| p.find.as_ref().unwrap().case_sensitive));
    ui.tabs(1);
    ui.press("enter");
    assert!(ui.page(|p| p.find.is_none()), "Close, not an arrow");

    // With matches the arrows are stops: the toggle, Previous, Next.
    ui.click("files-find-button");
    ui.click("files-find-input");
    ui.typed("hello");
    let active = |ui: &mut Ui| ui.page(|p| p.find.as_ref().unwrap().active);
    let n = ui.page(|p| p.find_matches().len());
    assert!(n > 1);
    assert_eq!(active(&mut ui), 0);
    ui.tabs(2);
    ui.press("enter");
    assert_eq!(active(&mut ui), n - 1, "Previous wraps to the last");
    ui.tabs(1);
    ui.press("enter");
    assert_eq!(active(&mut ui), 0, "Next");
}

#[test]
fn the_match_stays_painted_as_tab_walks_find_s_controls() {
    // U12e over U22k's keyboard access: Tab from find's box to its case
    // toggle and arrows moves the focus off the box, and the editor's
    // selection (the active match) stays painted, as the unfocused
    // textarea's does in the TS (FindInFile.tsx:81-96).
    let mut app = app();
    let mut ui = open(&mut app, demo());
    ui.click("files-row-notes.txt");
    ui.click("files-find-button");
    ui.click("files-find-input");
    ui.typed("hello");
    let linked = |ui: &mut Ui| {
        ui.cx.update(|window, cx| {
            let e = ui.view.read(cx).editor().expect("an editor").read(cx);
            (
                e.focus_handle(cx).is_focused(window),
                e.has_selection_focus(window, cx),
                e.selected_range(),
            )
        })
    };
    let (focused, painted, range) = linked(&mut ui);
    assert!(!focused && painted, "the box");
    assert_eq!(range, 0..5);
    for stop in 1..=3 {
        ui.tabs(1);
        assert!(
            ui.page(|p| p.find.as_ref().is_some_and(|f| f.query == "hello")),
            "Tab {stop} moves the focus, it types nothing"
        );
        let (focused, painted, range) = linked(&mut ui);
        assert!(!focused && painted, "Tab {stop}");
        assert_eq!(range, 0..5, "Tab {stop}");
    }
}

/// U22j2: a mouse press on a control gives it the focus, as Chromium's on
/// a `<button>` (claudius-a11y's rule for every page): the key after it
/// presses that control, and the page's keys still work.
#[test]
fn a_mouse_press_on_a_control_gives_it_the_focus() {
    let mut app = app();
    let mut ui = open(&mut app, demo());
    assert!(ui.screen_focused());
    ui.click("files-row-src/");
    assert!(!ui.screen_focused(), "a row");
    assert_eq!(ui.find("files-row-1-src/").expanded(), Some(true));
    // Space presses the row the mouse focused: `src/` closes again.
    ui.press("space");
    assert_eq!(ui.find("files-row-1-src/").expanded(), Some(false));
    ui.click("files-row-notes.txt");
    ui.click("files-find-button");
    // Find's box took the focus; a press on a button takes it out of the
    // box, as Chromium's takes it out of an `<input>`.
    ui.click("files-find-case");
    assert!(!ui.screen_focused(), "the case toggle");
    assert_eq!(ui.find("files-find-case").toggled(), Some(Toggled::True));
    ui.press("space");
    assert_eq!(ui.find("files-find-case").toggled(), Some(Toggled::False));
    // The page's keys still work after a click on a control.
    ui.keys("escape");
    assert!(ui.page(|p| p.find.is_none()));
    // A press on a disabled control holds its place (T07b2d6): the focus
    // leaves the box, and nothing is pressed.
    ui.click("files-find-button");
    assert!(!ui.screen_focused());
    ui.click("files-find-next");
    assert!(!ui.screen_focused(), "a disabled arrow");
    ui.click("files-save");
    assert!(!ui.screen_focused(), "a disabled Save");
    assert_eq!(
        ui.data
            .requests()
            .iter()
            .filter(|r| matches!(r, Request::Save { .. }))
            .count(),
        0,
        "and it saved nothing"
    );
}

/// U22k2: Tab scrolls the row it focuses into the tree's column, as a
/// browser does in the TS's `overflow-y-auto` aside.
#[test]
fn tab_scrolls_the_focused_row_into_the_tree() {
    let mut app = app();
    let mut ui = open(&mut app, demo());
    // A short window: the tree's four rows (80 px) have 52 px.
    ui.cx.simulate_resize(size(px(1280.), px(88.)));
    ui.settle();
    let area = ui.find("files-aside").bounds.unwrap();
    let row = |ui: &mut Ui, name: &str| ui.find(&format!("files-row-1-{name}")).bounds.unwrap();
    assert_eq!(row(&mut ui, "data/").top(), area.top());
    assert!(
        row(&mut ui, "notes.txt").top() > area.bottom(),
        "the last row is below the fold"
    );

    // The focus comes in (the Chat link), then Tab's presses and releases:
    // the search box, Find in folder, New file, New folder, `data/` and
    // `src/`, all in view.
    ui.tabs(1);
    for _ in 0..6 {
        ui.press("tab");
    }
    assert_eq!(
        row(&mut ui, "data/").top(),
        area.top(),
        "nothing to show yet"
    );
    // `README.md` ends past the area, `notes.txt` is wholly outside.
    ui.press("tab");
    assert_eq!(row(&mut ui, "README.md").bottom(), area.bottom());
    ui.press("tab");
    assert_eq!(row(&mut ui, "notes.txt").bottom(), area.bottom());
    ui.press("enter");
    assert_eq!(
        ui.page(|p| p.trees[0].selected.clone()).as_deref(),
        Some("notes.txt"),
        "the row Tab focused is the one that was shown"
    );

    // Shift-Tab back to `data/`: its start at the area's start again.
    for _ in 0..3 {
        ui.press("shift-tab");
    }
    assert_eq!(row(&mut ui, "data/").top(), area.top());
}

/// U22k2a: the same in Find in folder's results (FindInFolder.tsx's
/// `overflow-y-auto` list): a hit below the fold comes into view by its
/// end when Tab reaches it, and typing the query (which keeps the focus
/// in the field) scrolls nothing.
#[test]
fn tab_scrolls_the_focused_hit_into_the_folder_results() {
    let mut app = app();
    let long: String = (0..40).map(|i| format!("hello {i}\n")).collect();
    let mut ui = open(&mut app, demo().with_file("primary", "long.txt", &long));
    ui.cx.simulate_resize(size(px(1280.), px(400.)));
    ui.click("files-find-folder");
    ui.typed("hello");
    ui.wait();
    let area = ui.find("files-folder-results").bounds.unwrap();
    let hits = ui.page(|p| {
        let f = p.folder_find.as_ref().unwrap();
        f.matches.clone().unwrap_or_default()
    });
    let i = hits
        .iter()
        .position(|m| m.rel_path == "long.txt" && m.line == 30.0)
        .expect("long.txt:30 matches");
    let id = format!("files-folder-hit-{i}");
    let was = ui.find(&id).bounds.unwrap();
    assert!(was.top() > area.bottom(), "below the fold");

    let mut steps = 0;
    while ui.find(&id).bounds.unwrap().bottom() != area.bottom() {
        assert!(steps < 80, "the hit never came into view");
        if steps > 0 {
            let at = ui.find(&id).bounds.unwrap();
            assert!(at.bottom() > area.bottom(), "step {steps}: not yet");
        }
        ui.press("tab");
        steps += 1;
    }
    ui.press("enter");
    ui.wait();
    assert!(ui.page(|p| p.folder_find.is_none()), "the hit was picked");
    assert_eq!(
        ui.page(|p| p.trees[0].selected.clone()).as_deref(),
        Some("long.txt"),
        "the hit Tab focused is the one that was shown"
    );

    // Opened again: the results start at their top.
    ui.click("files-find-folder");
    ui.typed("hello");
    ui.wait();
    let area = ui.find("files-folder-results").bounds.unwrap();
    let first = ui.find("files-folder-hit-0").bounds.unwrap();
    assert!(first.top() >= area.top() && first.bottom() <= area.bottom());
}

// ---- U22k6: the context menu ---------------------------------------------------

/// The fixture, with the reveal request held until the test lets it go
/// (the fixture's own answers at once).
struct HeldReveal {
    inner: Arc<FixtureFilesData>,
    gate: Mutex<Option<oneshot::Receiver<()>>>,
}

impl FilesData for HeldReveal {
    fn roots(&self, ws: &str) -> FilesFuture<Vec<WorkspaceRoot>> {
        self.inner.roots(ws)
    }
    fn list(&self, ws: &str, root: Option<&str>, path: &str) -> FilesFuture<Listing> {
        self.inner.list(ws, root, path)
    }
    fn search(&self, ws: &str, root: Option<&str>, q: &str) -> FilesFuture<SearchResult> {
        self.inner.search(ws, root, q)
    }
    fn read(&self, ws: &str, root: &str, rel: &str) -> FilesFuture<FileContent> {
        self.inner.read(ws, root, rel)
    }
    fn save(&self, ws: &str, root: &str, rel: &str, text: &str) -> FilesFuture<()> {
        self.inner.save(ws, root, rel, text)
    }
    fn delete(&self, ws: &str, root: &str, rel: &str) -> FilesFuture<()> {
        self.inner.delete(ws, root, rel)
    }
    fn rename(&self, ws: &str, root: &str, rel: &str, next: &str) -> FilesFuture<()> {
        self.inner.rename(ws, root, rel, next)
    }
    fn create(&self, ws: &str, root: &str, path: &str, kind: NewKind) -> FilesFuture<()> {
        self.inner.create(ws, root, path, kind)
    }
    fn content_search(
        &self,
        ws: &str,
        root: &str,
        folder: &str,
        q: &str,
        case_sensitive: bool,
    ) -> FilesFuture<ContentSearch> {
        self.inner
            .content_search(ws, root, folder, q, case_sensitive)
    }
    fn reveal(&self, ws: &str, root: Option<&str>, rel: &str) -> FilesFuture<()> {
        let answer = self.inner.reveal(ws, root, rel);
        let gate = self.gate.lock().unwrap().take();
        Box::pin(async move {
            if let Some(gate) = gate {
                let _ = gate.await;
            }
            answer.await
        })
    }
    fn image(&self, ws: &str, root: &str, rel: &str) -> FilesFuture<(Vec<u8>, String)> {
        self.inner.image(ws, root, rel)
    }
}

impl Ui {
    fn reveals(&self) -> Vec<String> {
        self.data
            .requests()
            .into_iter()
            .filter_map(|r| match r {
                Request::Reveal { rel, .. } => Some(rel),
                _ => None,
            })
            .collect()
    }

    fn menu_busy(&mut self) -> Option<bool> {
        self.page(|p| p.menu.as_ref().map(|m| m.busy))
    }
}

/// FilePathContextMenu.tsx:94-112, :126 (`disabled={busy}`): while the
/// reveal request runs the item keeps its role and name, is disabled, has
/// no press and is no Tab stop; the menu stays until the answer, then
/// closes (`finally { onClose() }`).
#[test]
fn the_reveal_item_is_disabled_while_its_request_runs() {
    let mut app = app();
    let data = Arc::new(demo());
    let (release, gate) = oneshot::channel();
    let held: Arc<dyn FilesData> = Arc::new(HeldReveal {
        inner: data.clone(),
        gate: Mutex::new(Some(gate)),
    });
    let mut ui = open_over(&mut app, data, held, route(true));
    ui.click_with("files-row-README.md", MouseButton::Right);
    assert_eq!(ui.menu_busy(), Some(false));
    assert!(live(&ui.find("files-menu-reveal")));

    ui.click("files-menu-reveal");
    assert_eq!(ui.menu_busy(), Some(true), "the menu stays while it runs");
    assert_eq!(ui.reveals(), ["README.md"]);
    let busy = ui.find("files-menu-reveal");
    assert_eq!(
        says(&busy),
        (
            Some(Role::MenuItem),
            Some(claudius_files::rules::reveal_label()),
            None
        )
    );
    assert!(off(&busy), "disabled, and without a press");
    // A second click and the keyboard send nothing more: the item was the
    // last Tab stop (see the next test) and is none now. The first press
    // focused it (U22j2); disabled, it holds that place (T07b2d6).
    ui.click("files-menu-reveal");
    assert_eq!(ui.reveals(), ["README.md"]);
    assert!(!ui.screen_focused());
    ui.keys("shift-tab");
    let in_menu = ui.cx.update(|window, _| {
        let stack = window.context_stack();
        stack.iter().any(|c| c.contains("FilesMenu"))
    });
    assert!(!in_menu, "Shift-Tab passed the disabled item");
    ui.press("enter");
    ui.press("space");
    assert_eq!(ui.reveals(), ["README.md"]);
    assert_eq!(ui.menu_busy(), Some(true));

    // The answer closes the menu.
    release.send(()).unwrap();
    ui.settle();
    assert_eq!(ui.menu_busy(), None);
    assert!(ui.maybe("file-path-context-menu").is_none());
    assert_eq!(ui.reveals(), ["README.md"]);
}

/// The menu's items are the page's last Tab stops (the menu is drawn over
/// the page, after it): Shift-Tab from the screen reaches them, last
/// first, and Enter or Space presses the focused one.
#[test]
fn the_keyboard_reaches_the_context_menu_s_items() {
    // A folder: "Find in folder" is the last, Reveal the one before.
    let mut app = app();
    let mut ui = open(&mut app, demo());
    ui.click_with("files-row-src/", MouseButton::Right);
    assert!(ui.screen_focused(), "the right-click left the focus there");
    ui.keys("shift-tab");
    assert!(!ui.screen_focused());
    ui.press("enter");
    assert!(ui.page(|p| p.folder_find.is_some() && p.menu.is_none()));
    assert!(ui.reveals().is_empty());
    drop(ui);

    let mut ui = open(&mut app, demo());
    ui.click_with("files-row-src/", MouseButton::Right);
    ui.keys("shift-tab");
    ui.keys("shift-tab");
    ui.press("space");
    assert_eq!(ui.reveals(), ["src/"]);
    assert!(ui.page(|p| p.menu.is_none() && p.folder_find.is_none()));
    assert!(ui.screen_focused());
    drop(ui);

    // A file: Reveal is the only item, and the last stop.
    let mut ui = open(&mut app, demo());
    ui.click_with("files-row-notes.txt", MouseButton::Right);
    ui.keys("shift-tab");
    ui.press("enter");
    assert_eq!(ui.reveals(), ["notes.txt"]);
    // The item went away with the menu: the focus is back on the screen,
    // whose keys go on working (in the TS the page listens on the
    // document).
    assert!(ui.page(|p| p.menu.is_none()));
    assert!(ui.screen_focused());
    ui.keys("cmd-shift-f");
    assert!(ui.page(|p| p.folder_find.is_some()));
    drop(ui);

    // Escape on a focused item closes the menu, and the same holds.
    let mut ui = open(&mut app, demo());
    ui.click_with("files-row-src/", MouseButton::Right);
    ui.keys("shift-tab");
    assert!(!ui.screen_focused());
    ui.keys("escape");
    assert!(ui.page(|p| p.menu.is_none()));
    assert!(ui.reveals().is_empty());
    assert!(ui.screen_focused());
    ui.keys("cmd-shift-f");
    assert!(ui.page(|p| p.folder_find.is_some()));
    drop(ui);

    // Escape with the focus in the search field leaves it there.
    let mut ui = open(&mut app, demo());
    ui.click("files-search");
    assert!(!ui.screen_focused());
    ui.click_with("files-row-src/", MouseButton::Right);
    ui.keys("escape");
    assert!(ui.page(|p| p.menu.is_none()));
    assert!(!ui.screen_focused(), "the field keeps the focus");
    ui.typed("ma");
    assert_eq!(ui.page(|p| p.query.clone()), "ma");
    drop(ui);

    // Tab from the item wraps to the page's first control, the Chat link.
    let mut ui = open(&mut app, demo());
    ui.click_with("files-row-notes.txt", MouseButton::Right);
    ui.keys("shift-tab");
    ui.keys("tab");
    ui.press("enter");
    assert_eq!(ui.events().last(), Some(&FilesEvent::OpenUrl("/".into())));
}

/// FilePathContextMenu.tsx:119-131: `w-56 … border … py-1 text-xs` around
/// `flex w-full items-center gap-2 px-3 py-1.5` items, at the pointer
/// (`clamp`, :164-170, keeps it 8 px inside the window).
#[test]
fn the_context_menu_is_laid_out_as_in_ts() {
    let mut app = app();
    let mut ui = open(&mut app, demo());
    let at = ui.cx.debug_bounds(sel("files-row-src/")).unwrap().center();
    ui.click_with("files-row-src/", MouseButton::Right);
    let menu = ui.find("file-path-context-menu").bounds.unwrap();
    let reveal = ui.find("files-menu-reveal").bounds.unwrap();
    let find = ui.find("files-menu-find").bounds.unwrap();
    // At the pointer (`clamp` rounds it, :169), `w-56` wide.
    let round =
        |x: gpui::Pixels| px(claudius_files::rules::js_round(f64::from(f32::from(x))) as f32);
    assert_eq!(menu.origin, gpui::point(round(at.x), round(at.y)));
    assert_eq!(menu.size.width, px(224.));
    // An item: `text-xs` (a 16 px line) in `py-1.5`, the panel's width
    // inside its 1 px border.
    for item in [reveal, find] {
        assert_eq!(item.left(), menu.left() + px(1.));
        assert_eq!(item.size.width, px(222.));
        assert_eq!(item.size.height, px(28.));
    }
    // `py-1` inside the border, the items one under the other.
    assert_eq!(reveal.top(), menu.top() + px(5.));
    assert_eq!(find.top(), reveal.bottom());
    assert_eq!(menu.bottom(), find.bottom() + px(5.));

    // A file's menu has the one item (the TS's whole menu).
    ui.click_with("files-row-notes.txt", MouseButton::Right);
    let menu = ui.find("file-path-context-menu").bounds.unwrap();
    assert_eq!(menu.size, size(px(224.), px(38.)));

    // Near the window's corner it is kept 8 px inside by its own size, as
    // the TS's second `clamp` does with the measured panel (:60-65).
    let view = ui.view.clone();
    ui.cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.act(cx, |p| {
                let tree = p.trees[0].id;
                p.open_menu(tree, "notes.txt", false, 5000., 5000.);
                Vec::new()
            });
            cx.notify();
        })
    });
    ui.settle();
    let menu = ui.find("file-path-context-menu").bounds.unwrap();
    assert_eq!(menu.size, size(px(224.), px(38.)));
    assert_eq!(
        menu.origin,
        gpui::point(px(1280. - 224. - 8.), px(820. - 38. - 8.))
    );
    // A folder's, two items high, and just inside the gutter: it moves by
    // the few pixels it is over, on each axis.
    let view = ui.view.clone();
    ui.cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.act(cx, |p| {
                let tree = p.trees[0].id;
                p.open_menu(tree, "src/", true, 1050., 750.);
                Vec::new()
            });
            cx.notify();
        })
    });
    ui.settle();
    let menu = ui.find("file-path-context-menu").bounds.unwrap();
    assert_eq!(menu.size, size(px(224.), px(66.)));
    assert_eq!(
        menu.origin,
        gpui::point(px(1280. - 224. - 8.), px(820. - 66. - 8.))
    );
    // And at the window's start.
    ui.cx.update(|_, cx| {
        view.update(cx, |s, cx| {
            s.act(cx, |p| {
                let tree = p.trees[0].id;
                p.open_menu(tree, "src/", true, 2., 3.);
                Vec::new()
            });
            cx.notify();
        })
    });
    ui.settle();
    let menu = ui.find("file-path-context-menu").bounds.unwrap();
    assert_eq!(menu.origin, gpui::point(px(8.), px(8.)));
}

/// U22j2: a mouse press on an item focuses it, as Chromium's on a
/// `<button>`, and the item goes away with the menu, so the focus goes to
/// the screen (the TS's goes to the body), as after a press from the
/// keyboard: not back to the header's Chat link it was on.
#[test]
fn a_mouse_press_on_an_item_takes_the_focus_away_with_the_menu() {
    let mut app = app();
    let mut ui = open(&mut app, demo());
    ui.tabs(1);
    assert!(!ui.screen_focused());
    let link = ui.cx.update(|window, cx| window.focused(cx));
    ui.click_with("files-row-notes.txt", MouseButton::Right);
    ui.click("files-menu-reveal");
    assert_eq!(ui.reveals(), ["notes.txt"]);
    assert!(ui.page(|p| p.menu.is_none()));
    assert!(ui.screen_focused());
    assert_ne!(ui.cx.update(|window, cx| window.focused(cx)), link);
}

// ---- U22m: live regions --------------------------------------------------------

#[test]
fn files_live_regions_carry_role_live_and_value() {
    let mut app = app();
    let data = demo().with_encoded("primary", "sjis.txt", "?", "unsupported", "Shift_JIS");
    data.fail("search", "boom", "Search failed (HTTP 500)");
    data.fail("content_search", "bad", "Content search failed (HTTP 400)");
    let mut ui = open(&mut app, data);

    // 1. Read-only encoding banner (`files/page.tsx:550`, role="status").
    ui.click("files-row-sjis.txt");
    let ro = ui.find("files-encoding-readonly");
    assert_eq!(ro.role(), Some(Role::Status));
    assert_eq!(ro.live(), Some(Live::Polite));
    assert!(
        ro.value().unwrap_or_default().contains("UTF-8"),
        "{:?}",
        ro.value()
    );

    // 2. Binary placeholder (`BinaryFilePlaceholder.tsx:48`, role="status").
    ui.click("files-row-data/");
    ui.click("files-row-data/metrics.parquet");
    let bin = ui.find("files-binary-placeholder");
    assert_eq!(bin.role(), Some(Role::Status));
    assert_eq!(bin.live(), Some(Live::Polite));
    assert!(
        bin.value().unwrap_or_default().contains("metrics.parquet"),
        "{:?}",
        bin.value()
    );

    // 3. FileTree search error (`FileTree.tsx:243`, role="alert").
    ui.click("files-search");
    ui.typed("boom");
    ui.wait();
    let err = ui.find("file-search-error");
    assert_eq!(err.role(), Some(Role::Alert));
    assert_eq!(err.live(), Some(Live::Assertive));
    assert_eq!(err.value(), Some("Search failed (HTTP 500)"));

    // 4. FindInFolder counts (`FindInFolder.tsx:200`, role="status") and
    //    error (`FindInFolder.tsx:221`, role="alert").
    ui.click("files-find-folder");
    ui.typed("hello");
    ui.wait();
    let status = ui.find("files-folder-status");
    assert_eq!(status.role(), Some(Role::Status));
    assert_eq!(status.live(), Some(Live::Polite));
    assert!(
        status.value().unwrap_or_default().contains("match"),
        "{:?}",
        status.value()
    );

    ui.cx.update(|window, cx| {
        ui.view
            .update(cx, |s, cx| s.type_find_in_folder("bad", window, cx))
    });
    ui.wait();
    let ferr = ui.find("find-in-folder-error");
    assert_eq!(ferr.role(), Some(Role::Alert));
    assert_eq!(ferr.live(), Some(Live::Assertive));
    assert_eq!(ferr.value(), Some("Content search failed (HTTP 400)"));
}

#[test]
fn shift_f10_and_show_context_menu_open_a_tree_row_s_menu() {
    let mut app = app();
    let mut ui = open(&mut app, demo());
    let row = ui.find("files-row-1-src/");
    assert!(
        row.node()
            .supports_action(gpui::accesskit::Action::ShowContextMenu),
        "tree row offers VoiceOver's ShowContextMenu action"
    );
    // Tab to src/ (data/ is 6, src/ is 7), then press Shift-F10.
    ui.tabs(7);
    assert!(ui.page(|p| p.menu.is_none()));
    ui.keys("shift-f10");
    assert!(
        ui.page(|p| p.menu.as_ref().is_some_and(|m| m.rel_path == "src/")),
        "Shift-F10 opens the focused tree row's context menu"
    );
}

// ---- U21p: cc-parity 2.1.299 / 2.1.301, over the specs' own bytes -----------

/// 2.1.299 :25-30: "café au lait" with a lone 0xE9, valid Windows-1252 and
/// invalid UTF-8.
const CP1252_BYTES: &[u8] = b"caf\xe9 au lait\n";
/// 2.1.299 :31.
const UTF16_TEXT: &str = "h\u{e9}llo w\u{f6}rld\n";

/// 2.1.299 :32: a UTF-16LE BOM, then the text.
fn utf16le_bytes() -> Vec<u8> {
    let mut out = vec![0xff, 0xfe];
    for u in UTF16_TEXT.encode_utf16() {
        out.extend(u.to_le_bytes());
    }
    out
}

/// 2.1.301 :27-32: a ZIP local-file header, the first entry's name, and
/// 2 KiB of deflate-ish bytes.
fn xlsm_bytes() -> Vec<u8> {
    let mut out = vec![
        0x50, 0x4b, 0x03, 0x04, 0x14, 0x00, 0x06, 0x00, 0x08, 0x00, 0x00, 0x00, 0x21, 0x00,
    ];
    out.extend(b"[Content_Types].xml");
    out.extend((0..2048u32).map(|i| ((i * 37) % 256) as u8));
    out
}

/// `GET …/files?path=` as the route answers a file's bytes
/// (`app/api/workspaces/[id]/files/route.ts:136-196`): a known binary
/// extension gets `binaryPayload`; otherwise the sniffed encoding picks
/// the content, and a file it can't write back is read-only with the
/// sniffer's reason.
fn served(rel: &str, bytes: &[u8]) -> String {
    use claudius_core::text_encoding::{self, Detected};
    let mut body = serde_json::json!({
        "rootId": "primary", "rootPath": ROOT, "relPath": rel, "kind": "file",
    });
    let b = body.as_object_mut().unwrap();
    if claudius_core::file_types::is_known_binary_path(rel) {
        b.extend(
            serde_json::json!({
                "content": "", "binary": true, "sizeBytes": bytes.len(),
                "modifiedMs": 1_795_723_200_000.0, "encoding": "unsupported",
                "encodingLabel": "binary", "editable": false,
                "readOnlyReason": "Binary file \u{2014} not shown as text.",
            })
            .as_object()
            .unwrap()
            .clone(),
        );
        return body.to_string();
    }
    let detected = text_encoding::detect(bytes);
    if detected == Detected::Unsupported(text_encoding::Guess::Binary) {
        b.extend(
            serde_json::json!({
                "content": "", "binary": true, "sizeBytes": bytes.len(),
                "modifiedMs": 1_795_723_200_000.0, "encoding": "unsupported",
                "encodingLabel": "binary", "editable": false,
                "readOnlyReason": "Binary file \u{2014} not shown as text.",
            })
            .as_object()
            .unwrap()
            .clone(),
        );
        return body.to_string();
    }
    b.extend(
        serde_json::json!({
            "content": text_encoding::content(bytes, detected),
            "sizeBytes": bytes.len(), "modifiedMs": 1_795_723_200_000.0,
            "encoding": detected.encoding(), "encodingLabel": detected.label(),
            "editable": matches!(detected, Detected::Editable(_)),
        })
        .as_object()
        .unwrap()
        .clone(),
    );
    if let Detected::Unsupported(guess) = detected {
        b.insert("readOnlyReason".into(), guess.reason().into());
    }
    body.to_string()
}

/// The fixture's tree, with the specs' files read from their bytes
/// through the client's parser, and searches refused while the folder is
/// unreadable (2.1.301 :89, `chmod 000`).
struct SpecFiles {
    inner: Arc<FixtureFilesData>,
    bytes: Vec<(&'static str, Vec<u8>)>,
    unreadable: std::sync::atomic::AtomicBool,
}

/// The search route's answer for a folder it can't read
/// (`files/route.ts:280-288`, `searchFailed` on `EACCES`).
const SEARCH_DENIED: &str =
    r#"{"error":"Search failed: permission denied — can't read this folder (EACCES)"}"#;

impl FilesData for SpecFiles {
    fn roots(&self, ws: &str) -> FilesFuture<Vec<WorkspaceRoot>> {
        self.inner.roots(ws)
    }
    fn list(&self, ws: &str, root: Option<&str>, path: &str) -> FilesFuture<Listing> {
        self.inner.list(ws, root, path)
    }
    fn search(&self, ws: &str, root: Option<&str>, q: &str) -> FilesFuture<SearchResult> {
        if self.unreadable.load(std::sync::atomic::Ordering::SeqCst) {
            return Box::pin(futures::future::ready(claudius_files::data::parse_search(
                403,
                SEARCH_DENIED,
            )));
        }
        self.inner.search(ws, root, q)
    }
    fn read(&self, ws: &str, root: &str, rel: &str) -> FilesFuture<FileContent> {
        match self.bytes.iter().find(|(p, _)| *p == rel) {
            Some((_, bytes)) => Box::pin(futures::future::ready(claudius_files::data::parse_file(
                200,
                &served(rel, bytes),
                root,
            ))),
            None => self.inner.read(ws, root, rel),
        }
    }
    fn save(&self, ws: &str, root: &str, rel: &str, text: &str) -> FilesFuture<()> {
        self.inner.save(ws, root, rel, text)
    }
    fn delete(&self, ws: &str, root: &str, rel: &str) -> FilesFuture<()> {
        self.inner.delete(ws, root, rel)
    }
    fn rename(&self, ws: &str, root: &str, rel: &str, next: &str) -> FilesFuture<()> {
        self.inner.rename(ws, root, rel, next)
    }
    fn create(&self, ws: &str, root: &str, path: &str, kind: NewKind) -> FilesFuture<()> {
        self.inner.create(ws, root, path, kind)
    }
    fn content_search(
        &self,
        ws: &str,
        root: &str,
        folder: &str,
        q: &str,
        case_sensitive: bool,
    ) -> FilesFuture<ContentSearch> {
        self.inner
            .content_search(ws, root, folder, q, case_sensitive)
    }
    fn reveal(&self, ws: &str, root: Option<&str>, rel: &str) -> FilesFuture<()> {
        self.inner.reveal(ws, root, rel)
    }
    fn image(&self, ws: &str, root: &str, rel: &str) -> FilesFuture<(Vec<u8>, String)> {
        self.inner.image(ws, root, rel)
    }
}

/// A scratch workspace holding `files` (listed by the fixture, read from
/// their bytes).
fn spec_workspace(
    app: &mut TestAppContext,
    files: Vec<(&'static str, Vec<u8>)>,
) -> (Ui, Arc<SpecFiles>) {
    let mut fixture = FixtureFilesData::new(ROOT);
    for (rel, bytes) in &files {
        fixture = fixture.with_file("primary", rel, &String::from_utf8_lossy(bytes));
    }
    let data = Arc::new(fixture);
    let spec = Arc::new(SpecFiles {
        inner: data.clone(),
        bytes: files,
        unreadable: std::sync::atomic::AtomicBool::new(false),
    });
    let shared: Arc<dyn FilesData> = spec.clone();
    (open_over(app, data, shared, route(true)), spec)
}

impl Ui {
    fn editor_value(&mut self) -> Option<String> {
        self.cx.update(|_, cx| {
            self.view
                .read(cx)
                .editor()
                .map(|e| e.read(cx).value().to_string())
        })
    }

    fn drawn(&mut self, selector: &str) -> bool {
        self.cx.debug_bounds(sel(selector)).is_some()
    }

    /// The open file's editor (`files-editor-<language>`).
    fn editor_selector(&mut self) -> String {
        let lang = self
            .page(|p| claudius_files::rules::editor_language(&p.open.as_ref().unwrap().rel_path));
        format!("files-editor-{lang}")
    }
}

/// 2.1.299 :64-100: the Windows-1252 file opens read-only with the
/// server's reason, Save off, its preview decoded, and neither typing nor
/// Enter / Backspace edits it; the UTF-16LE file decodes, shows its
/// encoding badge, has no banner and is editable.
#[test]
fn cc_2_1_299_a_windows_1252_file_is_read_only_and_a_utf16le_one_decodes() {
    let mut app = app();
    let (mut ui, _) = spec_workspace(
        &mut app,
        vec![
            ("legacy-cp1252.txt", CP1252_BYTES.to_vec()),
            ("notes-utf16le.txt", utf16le_bytes()),
        ],
    );

    // :73-77: the banner, with the server's reason.
    ui.click("files-row-legacy-cp1252.txt");
    let banner = ui.find("files-encoding-readonly");
    let reason = banner.value().unwrap_or_default().to_owned();
    assert!(reason.contains("Read-only"), "{reason}");
    assert!(reason.contains("Windows-1252"), "{reason}");
    // :78-81: Save off, the preview readable, the editor read-only.
    assert!(off(&ui.find("files-save")));
    assert_eq!(ui.editor_value().as_deref(), Some("caf\u{e9} au lait\n"));
    assert!(ui.page(|p| p.read_only()));
    // :83-89: typing, Enter and Backspace leave it as it was, not dirty.
    let editor = ui.editor_selector();
    ui.click(&editor);
    ui.typed("x");
    ui.keys("enter");
    ui.keys("backspace");
    assert_eq!(ui.editor_value().as_deref(), Some("caf\u{e9} au lait\n"));
    assert!(!ui.page(|p| p.dirty));
    assert!(!ui.drawn("files-dirty"));

    // :95-99: the UTF-16LE file: its badge, the decoded text, no banner,
    // editable.
    ui.click("files-row-notes-utf16le.txt");
    assert!(ui.drawn("files-encoding-badge"));
    let badge = ui.page(|p| {
        let o = p.open.as_ref().unwrap();
        claudius_files::rules::encoding_badge(
            o.binary,
            o.encoding.as_deref(),
            o.encoding_label.as_deref(),
        )
        .map(str::to_uppercase)
    });
    assert_eq!(badge.as_deref(), Some("UTF-16LE"));
    assert_eq!(ui.editor_value().as_deref(), Some(UTF16_TEXT));
    assert!(ui.maybe("files-encoding-readonly").is_none());
    assert!(!ui.page(|p| p.read_only()));
    let editor = ui.editor_selector();
    ui.click(&editor);
    ui.typed("!");
    let edited = ui.editor_value().unwrap_or_default();
    assert!(edited != UTF16_TEXT && edited.contains('!'), "{edited:?}");
    assert!(ui.drawn("files-dirty"));
}

/// 2.1.301 :59-78: a binary .xlsm shows the placeholder (its headline and
/// its name), no editor and Save off; a text file next to it opens in the
/// editor again.
#[test]
fn cc_2_1_301_a_binary_xlsm_shows_the_placeholder_and_a_text_file_the_editor() {
    let mut app = app();
    let (mut ui, _) = spec_workspace(
        &mut app,
        vec![
            ("budget-2026.xlsm", xlsm_bytes()),
            (
                "README.md",
                b"# Quarterly numbers\n\nSee budget-2026.xlsm.\n".to_vec(),
            ),
        ],
    );
    ui.click("files-row-budget-2026.xlsm");
    let placeholder = ui.find("files-binary-placeholder");
    let summary = placeholder.value().unwrap_or_default().to_owned();
    assert!(
        summary.contains("Binary file \u{2014} not shown as text"),
        "{summary}"
    );
    assert!(summary.contains("budget-2026.xlsm"), "{summary}");
    let editor = ui.editor_selector();
    assert!(!ui.drawn(&editor), "no editor under the placeholder");
    assert!(off(&ui.find("files-save")));

    // :74-77: README.md opens in the editor; the placeholder goes.
    ui.click("files-row-README.md");
    assert!(
        ui.editor_value()
            .is_some_and(|v| v.contains("Quarterly numbers"))
    );
    let editor = ui.editor_selector();
    assert!(ui.drawn(&editor));
    assert!(ui.maybe("files-binary-placeholder").is_none());
}

/// 2.1.301 :81-105: a search over a folder that can't be read says it
/// failed (the server's words), not "No files match."; readable again,
/// the next search finds the file and the error goes.
#[test]
fn cc_2_1_301_a_search_that_cant_read_the_folder_says_it_failed() {
    let mut app = app();
    let (mut ui, spec) = spec_workspace(
        &mut app,
        vec![
            ("budget-2026.xlsm", xlsm_bytes()),
            (
                "README.md",
                b"# Quarterly numbers\n\nSee budget-2026.xlsm.\n".to_vec(),
            ),
        ],
    );
    assert!(ui.drawn("files-row-README.md"));

    spec.unreadable
        .store(true, std::sync::atomic::Ordering::SeqCst);
    ui.click("files-search");
    ui.typed("budget");
    ui.wait();
    let err = ui.find("file-search-error");
    let text = err.value().unwrap_or_default().to_owned();
    assert!(text.contains("Search failed: permission denied"), "{text}");
    assert!(ui.page(|p| matches!(
        p.trees[0].body(&p.query),
        claudius_files::model::TreeBody::SearchError(_)
    )));
    assert!(!ui.drawn("files-hit-budget-2026.xlsm"));

    // :100-104: readable again, `budget-` finds the file.
    spec.unreadable
        .store(false, std::sync::atomic::Ordering::SeqCst);
    ui.typed("-");
    ui.wait();
    assert!(ui.drawn("files-hit-budget-2026.xlsm"));
    assert!(ui.maybe("file-search-error").is_none());
}

/// CC 2.1.348 (U47b): BOM-less UTF-16LE and UTF-16BE files preview as
/// read-only text (with encoding badge, read-only banner, Save disabled, and
/// no binary placeholder), while genuine NUL-bearing binary data still shows
/// the binary placeholder.
#[test]
fn cc_2_1_348_bomless_utf16_previews_as_read_only_text_instead_of_binary() {
    const CSV_TEXT: &str =
        "Name,Region,Total\r\nCaf\u{e9} Lumi\u{e8}re,EU,1204\r\nNorthwind,US,877\r\n";
    const BE_TEXT: &str = "# Rules\n- be nice\n";
    let utf16le: Vec<u8> = CSV_TEXT.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let utf16be: Vec<u8> = BE_TEXT.encode_utf16().flat_map(u16::to_be_bytes).collect();

    let mut app = app();
    let (mut ui, _) = spec_workspace(
        &mut app,
        vec![
            ("export-utf16.csv", utf16le),
            ("rules-utf16be.md", utf16be),
            ("raw.dat", vec![0x89, 0x50, 0x4e, 0x47, 0x00, 0x00]),
            ("README.md", b"# Exports\n".to_vec()),
        ],
    );

    // BOM-less UTF-16LE CSV: readable text, badge, read-only banner, Save off.
    ui.click("files-row-export-utf16.csv");
    assert!(ui.maybe("files-binary-placeholder").is_none());
    let val = ui.editor_value().unwrap_or_default();
    assert!(
        val.replace("\r\n", "\n")
            == "Name,Region,Total\nCaf\u{e9} Lumi\u{e8}re,EU,1204\nNorthwind,US,877\n",
        "unexpected preview: {val:?}"
    );
    assert!(ui.drawn("files-encoding-badge"));
    let (badge, badge_title) = ui.page(|p| {
        let o = p.open.as_ref().unwrap();
        (
            claudius_files::rules::encoding_badge(
                o.binary,
                o.encoding.as_deref(),
                o.encoding_label.as_deref(),
            )
            .map(str::to_owned),
            claudius_files::rules::encoding_badge_title(o.read_only_reason.as_deref()),
        )
    });
    assert_eq!(badge.as_deref(), Some("UTF-16LE (no BOM)"));
    assert_eq!(badge_title, "Detected encoding (read-only)");
    let banner = ui.find("files-encoding-readonly");
    let reason = banner.value().unwrap_or_default().to_owned();
    assert!(reason.contains("Read-only"), "{reason}");
    assert!(reason.contains("UTF-16LE (no BOM)"), "{reason}");
    assert!(off(&ui.find("files-save")));
    assert!(ui.page(|p| p.read_only()));

    // Read-only editor rejects edits.
    let editor = ui.editor_selector();
    ui.click(&editor);
    ui.typed("x");
    ui.keys("enter");
    ui.keys("backspace");
    assert_eq!(ui.editor_value().as_deref(), Some(val.as_str()));
    assert!(!ui.page(|p| p.dirty));

    // BOM-less UTF-16BE Markdown: byte-swapped preview, badge, read-only.
    ui.click("files-row-rules-utf16be.md");
    assert!(ui.maybe("files-binary-placeholder").is_none());
    assert_eq!(ui.editor_value().as_deref(), Some(BE_TEXT));
    assert!(ui.drawn("files-encoding-badge"));
    let banner = ui.find("files-encoding-readonly");
    let reason = banner.value().unwrap_or_default().to_owned();
    assert!(reason.contains("UTF-16BE (no BOM)"), "{reason}");
    assert!(off(&ui.find("files-save")));

    // Genuine binary data with NULs on both sides still shows the placeholder.
    ui.click("files-row-raw.dat");
    assert!(ui.maybe("files-binary-placeholder").is_some());
    assert!(off(&ui.find("files-save")));
}
