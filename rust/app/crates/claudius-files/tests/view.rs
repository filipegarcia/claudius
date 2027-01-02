//! The Files screen in a headless GPUI window (`TestAppContext`, CoreText
//! for real glyph widths) over the in-memory fixture: clicks, typing and
//! keys go in as a user's would, and the fixture's request log and files
//! say what reached the "server". macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_files::fixture::FixtureFilesData;
use claudius_files::model::{FilesPage, Pane, Request};
use claudius_files::view::RouteInfo;
use claudius_files::{FilesEvent, FilesScreen};
use claudius_gpui_theme::ThemeName;
use gpui::{
    Entity, Focusable as _, Modifiers, MouseButton, TestAppContext, TestDispatcher,
    VisualTestContext, px, size,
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
    });
    cx
}

fn demo() -> FixtureFilesData {
    FixtureFilesData::new(ROOT)
        .with_file("primary", "README.md", "# demo\nhello world\n")
        .with_file("primary", "src/main.rs", MAIN)
        .with_file("primary", "src/lib.rs", "pub mod tree;\n")
        .with_file("primary", "notes.txt", "Hello hello HELLO\nhello again\n")
        .with_file("primary", "r.txt", "a.b a+b (a [x\n")
        .with_binary("primary", "data/metrics.parquet", 482_113.0)
        .with_file("primary", ".env", "X=1\n")
}

type Events = Arc<Mutex<Vec<FilesEvent>>>;

struct Screen<'a> {
    view: Entity<FilesScreen>,
    cx: &'a mut VisualTestContext,
    data: Arc<FixtureFilesData>,
    events: Events,
}

fn info(root: Option<&str>, path: Option<&str>) -> RouteInfo {
    RouteInfo {
        on_files: true,
        workspace: Some((WS.into(), ROOT.into())),
        list: 0,
        root: root.map(str::to_owned),
        path: path.map(str::to_owned),
        line: None,
        last_open: None,
        theme: ThemeName::Dark,
    }
}

fn open(app: &mut TestAppContext, data: FixtureFilesData) -> Screen<'_> {
    open_at(app, data, info(None, None))
}

fn open_at(app: &mut TestAppContext, data: FixtureFilesData, route: RouteInfo) -> Screen<'_> {
    let data = Arc::new(data);
    let shared: Arc<dyn claudius_files::FilesData> = data.clone();
    let (view, cx) = app.add_window_view(|window, cx| FilesScreen::new(shared, window, cx));
    cx.simulate_resize(size(px(1280.), px(820.)));
    let events: Events = Arc::default();
    let log = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, ev: &FilesEvent, _| {
            log.lock().unwrap().push(ev.clone());
        })
        .detach();
    });
    view.update_in(cx, |v, window, cx| {
        v.sync_route(route, window, cx);
        window.focus(&v.focus_handle(cx), cx);
    });
    let mut s = Screen {
        view,
        cx,
        data,
        events,
    };
    s.settle();
    s
}

impl Screen<'_> {
    /// Runs the tasks (answers, debounces), then draws.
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

    fn drawn(&mut self, selector: &str) -> bool {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx.debug_bounds(s).is_some()
    }

    fn bounds(&mut self, selector: &str) -> gpui::Bounds<gpui::Pixels> {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} is drawn"))
    }

    fn click_with(&mut self, selector: &str, button: MouseButton) {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let b = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} is drawn"));
        let at = b.center();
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

    fn typed(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.settle();
    }

    fn page<T>(&mut self, f: impl FnOnce(&claudius_files::model::FilesPage) -> T) -> T {
        self.cx.update(|_, cx| f(self.view.read(cx).page()))
    }

    fn editor_text(&mut self) -> Option<String> {
        self.cx.update(|_, cx| {
            self.view
                .read(cx)
                .editor()
                .map(|e| e.read(cx).value().to_string())
        })
    }

    fn requests(&self) -> Vec<Request> {
        self.data.requests()
    }

    fn count(&self, f: impl Fn(&Request) -> bool) -> usize {
        self.requests().iter().filter(|r| f(r)).count()
    }

    fn events(&self) -> Vec<FilesEvent> {
        self.events.lock().unwrap().clone()
    }

    fn open_file(&mut self, rel: &str) {
        let mut at = 0;
        while let Some(i) = rel[at..].find('/') {
            let dir = format!("{}/", &rel[..at + i]);
            if !self.page(|p| p.trees[0].is_open(&dir)) {
                self.click(&format!("files-row-{dir}"));
            }
            at += i + 1;
        }
        self.click(&format!("files-row-{rel}"));
    }

    fn focus_editor(&mut self) {
        let lang = self
            .page(|p| claudius_files::rules::editor_language(&p.open.as_ref().unwrap().rel_path));
        self.click(&format!("files-editor-{lang}"));
    }
}

#[test]
fn the_tree_lists_the_root_folders_first_without_hidden_entries() {
    let mut app = app();
    let mut s = open(&mut app, demo());
    for row in ["data/", "src/", "README.md", "notes.txt"] {
        assert!(s.drawn(&format!("files-row-{row}")), "{row}");
    }
    assert!(!s.drawn("files-row-.env"));
    assert!(s.drawn("files-pick-a-file"));
}

#[test]
fn expanding_a_folder_loads_its_children_once() {
    let mut app = app();
    let mut s = open(&mut app, demo());
    let src = |r: &Request| matches!(r, Request::List { path, .. } if path == "src/");
    assert!(!s.drawn("files-row-src/main.rs"));
    s.click("files-row-src/");
    assert!(s.drawn("files-row-src/main.rs"));
    assert!(s.drawn("files-row-src/lib.rs"));
    assert_eq!(s.count(src), 1);
    // Redraws and other clicks don't list it again.
    s.click("files-row-README.md");
    s.settle();
    assert_eq!(s.count(src), 1);
    // Its chevron closes it.
    s.click("files-row-src/");
    assert!(!s.drawn("files-row-src/main.rs"));
    assert_eq!(s.count(src), 1);
}

#[test]
fn the_filter_lists_matching_files_across_folders() {
    let mut app = app();
    let mut s = open(&mut app, demo());
    s.click("files-search");
    s.typed("main");
    // FileTree.tsx:107 nothing is sent before the debounce.
    assert_eq!(s.count(|r| matches!(r, Request::Search { .. })), 0);
    s.wait();
    assert_eq!(
        s.requests().last(),
        Some(&Request::Search {
            root: None,
            q: "main".into()
        })
    );
    assert!(s.drawn("files-hit-src/main.rs"));
    assert!(!s.drawn("files-row-README.md"));
    s.click("files-hit-src/main.rs");
    assert_eq!(s.editor_text().as_deref(), Some(MAIN));
}

#[test]
fn opening_a_file_shows_it_in_the_highlighted_editor() {
    let mut app = app();
    let mut s = open(&mut app, demo());
    s.open_file("src/main.rs");
    assert!(s.drawn("files-open-path"));
    assert!(s.drawn("files-editor-rust"));
    assert_eq!(s.editor_text().as_deref(), Some(MAIN));
    let lang = s.cx.update(|_, cx| {
        s.view
            .read(cx)
            .editor()
            .map(|e| e.read(cx).language_name().to_string())
    });
    assert_eq!(lang.as_deref(), Some("rust"));
    assert_eq!(
        s.events(),
        vec![
            FilesEvent::ReplaceUrl("/w1/files?path=src%2Fmain.rs".into()),
            FilesEvent::Store {
                key: "claudius.files.lastOpen.w1".into(),
                value: Some("{\"root\":\"primary\",\"relPath\":\"src/main.rs\"}".into()),
            },
        ]
    );
    assert!(!s.drawn("files-dirty"));
}

#[test]
fn editing_marks_the_file_dirty_and_save_sends_the_ts_request() {
    let mut app = app();
    let mut s = open(&mut app, demo());
    s.open_file("notes.txt");
    s.focus_editor();
    s.keys("cmd-a");
    s.typed("rewritten\n");
    assert!(s.drawn("files-dirty"));
    assert!(s.page(|p| p.can_save()));
    s.click("files-save");
    assert!(s.requests().contains(&Request::Save {
        root: "primary".into(),
        rel: "notes.txt".into(),
        text: "rewritten\n".into()
    }));
    assert_eq!(
        s.data.text("primary", "notes.txt").as_deref(),
        Some("rewritten\n")
    );
    assert!(!s.drawn("files-dirty"));
}

#[test]
fn cmd_s_in_the_editor_saves() {
    let mut app = app();
    let mut s = open(&mut app, demo());
    s.open_file("README.md");
    s.focus_editor();
    s.keys("cmd-a");
    s.typed("# saved by keyboard\n");
    s.keys("cmd-s");
    assert_eq!(
        s.data.text("primary", "README.md").as_deref(),
        Some("# saved by keyboard\n")
    );
    assert!(!s.page(|p| p.dirty));
}

#[test]
fn rename_moves_the_open_file() {
    let mut app = app();
    let mut s = open(&mut app, demo());
    s.open_file("notes.txt");
    s.click("files-rename");
    assert!(s.drawn("files-dialog"));
    // The prompt's default is the path, selected: typing replaces it.
    s.typed("docs/notes.md");
    s.keys("enter");
    assert!(!s.drawn("files-dialog"));
    assert!(s.data.exists("primary", "docs/notes.md"));
    assert!(!s.data.exists("primary", "notes.txt"));
    assert_eq!(
        s.page(|p| p.open.as_ref().map(|o| o.rel_path.clone())),
        Some("docs/notes.md".into())
    );
    assert!(s.events().contains(&FilesEvent::ReplaceUrl(
        "/w1/files?path=docs%2Fnotes.md".into()
    )));
    // The tree remounted and shows the new folder.
    assert!(s.drawn("files-row-docs/"));
}

#[test]
fn new_file_creates_and_opens_it_and_new_folder_creates_it() {
    let mut app = app();
    let mut s = open(&mut app, demo());
    s.click("files-new-file");
    assert!(s.drawn("files-dialog-input"));
    s.typed("todo.md");
    s.click("files-dialog-ok");
    assert!(s.requests().contains(&Request::Create {
        root: "primary".into(),
        path: "todo.md".into(),
        kind: claudius_files::rules::NewKind::File
    }));
    assert_eq!(
        s.page(|p| p.open.as_ref().map(|o| o.rel_path.clone())),
        Some("todo.md".into())
    );
    assert_eq!(s.page(|p| p.busy), None);
    assert!(s.drawn("files-row-todo.md"));
    s.click("files-new-folder");
    s.typed("assets");
    s.keys("enter");
    assert!(s.data.exists("primary", "assets"));
    assert!(s.drawn("files-row-assets/"));
}

#[test]
fn cancel_leaves_everything_as_it_was() {
    let mut app = app();
    let mut s = open(&mut app, demo());
    s.open_file("notes.txt");
    s.click("files-delete");
    assert!(s.drawn("files-dialog"));
    s.click("files-dialog-cancel");
    assert!(!s.drawn("files-dialog"));
    assert!(s.data.exists("primary", "notes.txt"));
    s.click("files-delete");
    s.click("files-dialog-ok");
    assert!(!s.data.exists("primary", "notes.txt"));
    assert!(s.drawn("files-pick-a-file"));
}

#[test]
fn find_in_file_moves_between_matches() {
    let mut app = app();
    let mut s = open(&mut app, demo());
    s.open_file("notes.txt");
    s.focus_editor();
    s.keys("cmd-f");
    assert!(s.drawn("files-find-in-file"));
    s.typed("hello");
    let state = |s: &mut Screen| {
        s.page(|p| {
            (
                p.find_matches().len(),
                p.find.as_ref().unwrap().active,
                p.active_match().map(|m| (m.start, m.end)),
            )
        })
    };
    assert_eq!(state(&mut s), (4, 0, Some((0, 5))));
    let selected = |s: &mut Screen| {
        s.cx.update(|_, cx| {
            s.view
                .read(cx)
                .editor()
                .map(|e| e.read(cx).selected_range())
        })
    };
    assert_eq!(selected(&mut s), Some(0..5));
    s.keys("enter");
    assert_eq!(state(&mut s), (4, 1, Some((6, 11))));
    assert_eq!(selected(&mut s), Some(6..11));
    s.click("files-find-next");
    s.click("files-find-next");
    assert_eq!(state(&mut s).1, 3);
    s.click("files-find-next");
    assert_eq!(state(&mut s).1, 0, "wraps");
    // The arrows took the focus (a button's, in the TS): back in the box.
    s.click("files-find-input");
    s.keys("shift-enter");
    assert_eq!(state(&mut s).1, 3, "back wraps");
    s.click("files-find-case");
    assert_eq!(state(&mut s), (2, 0, Some((6, 11))));
    s.keys("escape");
    assert!(!s.drawn("files-find-in-file"));
}

/// GF885: the bar shows the count the last change made.
#[test]
fn a_redraw_doesnt_search_the_file() {
    let mut app = app();
    let mut s = open(&mut app, demo());
    s.open_file("notes.txt");
    s.focus_editor();
    s.keys("cmd-f");
    s.typed("hello");
    let counted = |s: &mut Screen| {
        s.page(|p| assert_eq!(p.find_count(), p.find_matches().len()));
        s.page(FilesPage::find_count)
    };
    assert_eq!(counted(&mut s), 4);
    let before = claudius_files::rules::searches();
    for _ in 0..10 {
        s.view.update(s.cx, |_, cx| cx.notify());
        s.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    let searched = claudius_files::rules::searches() - before;
    eprintln!("10 redraws searched the file {searched} times");
    assert_eq!(searched, 0);
    // The case, the query, another file and an edit count again.
    s.click("files-find-case");
    assert_eq!(counted(&mut s), 2);
    s.click("files-find-case");
    s.click("files-find-input");
    s.typed("!");
    assert_eq!(counted(&mut s), 0);
    s.keys("backspace");
    assert_eq!(counted(&mut s), 4);
    s.open_file("README.md");
    assert_eq!(counted(&mut s), 1);
    s.focus_editor();
    s.keys("cmd-a");
    s.typed("none");
    assert_eq!(s.editor_text().as_deref(), Some("none"));
    assert_eq!(counted(&mut s), 0);
}

#[test]
fn find_in_file_takes_regex_characters_literally() {
    // FindInFile.tsx has no regex mode: `(a` and `[x` are text, never a
    // pattern (and so never "a bad regex").
    let mut app = app();
    let mut s = open(&mut app, demo());
    s.open_file("r.txt");
    s.click("files-find-button");
    s.typed("(a");
    assert_eq!(s.page(|p| p.find_matches().len()), 1);
    s.keys("cmd-a");
    s.typed("[x");
    assert_eq!(s.page(|p| p.find_matches().len()), 1);
    s.keys("cmd-a");
    s.typed("a.b");
    assert_eq!(s.page(|p| p.find_matches().len()), 1);
}

// ---- U12e: the active match while the editor is unfocused -------------------

/// The editor's selection, in bytes.
fn selection(s: &mut Screen) -> Option<std::ops::Range<usize>> {
    s.cx.update(|_, cx| {
        s.view
            .read(cx)
            .editor()
            .map(|e| e.read(cx).selected_range())
    })
}

/// Whether the editor has the focus, and whether gpui-kit paints its
/// selection (`has_selection_focus`: the editor's focus, or the focus of
/// the handle linked with `set_selection_focus`).
fn editor_focus(s: &mut Screen) -> (bool, bool) {
    s.cx.update(|window, cx| {
        let e = s.view.read(cx).editor().expect("an editor").read(cx);
        (
            e.focus_handle(cx).is_focused(window),
            e.has_selection_focus(window, cx),
        )
    })
}

/// Puts the focus on the page itself (as a click on its background does).
fn focus_page(s: &mut Screen) {
    s.cx.update(|window, cx| {
        let h = s.view.read(cx).focus_handle(cx);
        window.focus(&h, cx);
    });
    s.settle();
}

fn find_counter(s: &mut Screen) -> String {
    s.page(|p| {
        let f = p.find.as_ref().expect("find in file is open");
        claudius_files::rules::find_counter(&f.query, p.find_matches().len(), f.active)
    })
}

#[test]
fn find_in_file_paints_the_active_match_while_the_editor_is_unfocused_find_in_file_tsx_81() {
    // FindInFile.tsx:81-88: the box keeps the focus, and the textarea's
    // selection (the active match) stays painted.
    let mut app = app();
    let mut s = open(&mut app, demo());
    s.open_file("notes.txt");
    s.focus_editor();
    assert_eq!(editor_focus(&mut s), (true, true));
    s.keys("cmd-f");
    s.typed("hello");
    assert_eq!(selection(&mut s), Some(0..5));
    assert_eq!(editor_focus(&mut s), (false, true), "the box has the focus");
    s.keys("enter");
    assert_eq!(selection(&mut s), Some(6..11));
    assert_eq!(editor_focus(&mut s), (false, true));
    // A press on an arrow gives it the focus (U22j2), not to the box.
    s.click("files-find-next");
    assert_eq!(selection(&mut s), Some(12..17));
    assert_eq!(editor_focus(&mut s), (false, true), "after the arrow");
    s.click("files-find-prev");
    assert_eq!(selection(&mut s), Some(6..11));
    // Case-sensitive, the second of the two exact matches.
    s.click("files-find-case");
    assert_eq!(find_counter(&mut s), "2 / 2");
    assert_eq!(selection(&mut s), Some(18..23));
    assert_eq!(editor_focus(&mut s), (false, true));
}

#[test]
fn closing_find_in_file_leaves_the_match_as_the_editor_s_own_selection_find_in_file_tsx_139() {
    let mut app = app();
    let mut s = open(&mut app, demo());
    s.open_file("notes.txt");
    s.focus_editor();
    s.keys("cmd-f");
    s.typed("hello");
    // A press on the arrow takes the focus (U22j2), the link stays; Escape
    // there.
    s.click("files-find-next");
    assert_eq!(editor_focus(&mut s), (false, true));
    s.keys("escape");
    assert!(!s.drawn("files-find-in-file"));
    assert_eq!(
        editor_focus(&mut s),
        (true, true),
        "the editor has the focus back"
    );
    assert_eq!(selection(&mut s), Some(6..11), "the match stays selected");
    // Unlinked: with the focus on the page again it no longer paints.
    focus_page(&mut s);
    assert_eq!(editor_focus(&mut s), (false, false));
    // The close button does the same.
    s.keys("cmd-f");
    s.typed("again");
    assert_eq!(selection(&mut s), Some(24..29));
    assert_eq!(editor_focus(&mut s), (false, true));
    s.click("files-find-close");
    assert!(!s.drawn("files-find-in-file"));
    assert_eq!(editor_focus(&mut s), (true, true));
    assert_eq!(selection(&mut s), Some(24..29));
    focus_page(&mut s);
    assert_eq!(editor_focus(&mut s), (false, false));
}

#[test]
fn the_match_stays_painted_while_a_dialog_has_the_focus() {
    // The link follows whatever holds the focus while find in file is open:
    // the rename dialog's field (U35) keeps the textarea's selection
    // painted, as the unfocused textarea's selection stays in the TS, and
    // cancelling the dialog links it again. (Tab: `a11y.rs`, whose window
    // binds it.)
    let mut app = app();
    let mut s = open(&mut app, demo());
    s.open_file("notes.txt");
    s.focus_editor();
    s.keys("cmd-f");
    s.typed("hello");
    s.keys("enter");
    assert_eq!(selection(&mut s), Some(6..11));
    assert_eq!(editor_focus(&mut s), (false, true), "the box");
    s.click("files-rename");
    assert!(s.drawn("files-dialog-input"));
    // The field has the focus: what is typed goes there, not into find.
    s.typed("x");
    assert_eq!(
        s.page(|p| p.find.as_ref().map(|f| f.query.clone())),
        Some("hello".into())
    );
    assert_eq!(editor_focus(&mut s), (false, true), "the dialog's field");
    assert_eq!(selection(&mut s), Some(6..11));
    s.keys("escape");
    assert!(!s.drawn("files-dialog"));
    assert_eq!(editor_focus(&mut s), (false, true), "after the dialog");
    assert_eq!(selection(&mut s), Some(6..11));
    assert_eq!(find_counter(&mut s), "2 / 4");
}

#[test]
fn the_link_is_set_when_the_focus_moves_not_on_every_frame() {
    let mut app = app();
    let mut s = open(&mut app, demo());
    s.open_file("notes.txt");
    s.focus_editor();
    s.keys("cmd-f");
    s.typed("hello");
    let notified = Rc::new(Cell::new(0usize));
    let n = notified.clone();
    s.cx.update(|_, cx| {
        let e = s.view.read(cx).editor().expect("an editor").clone();
        cx.observe(&e, move |_, _| n.set(n.get() + 1)).detach();
    });
    s.settle();
    assert_eq!(notified.get(), 0, "the box has the focus");
    focus_page(&mut s);
    assert_eq!(editor_focus(&mut s), (false, true));
    notified.set(0);
    s.settle();
    assert_eq!(notified.get(), 0, "the page has the focus");
    s.keys("escape");
    focus_page(&mut s);
    notified.set(0);
    s.settle();
    assert_eq!(notified.get(), 0, "closed");
    assert_eq!(editor_focus(&mut s), (false, false));
}

#[test]
fn refocusing_the_editor_keeps_the_match_selected() {
    let mut app = app();
    let mut s = open(&mut app, demo());
    s.open_file("notes.txt");
    s.click("files-find-button");
    s.typed("hello");
    s.keys("enter");
    assert_eq!(selection(&mut s), Some(6..11));
    // Back in the editor without a click (a click would move the caret).
    s.cx.update(|window, cx| {
        let e = s.view.read(cx).editor().expect("an editor").clone();
        e.update(cx, |e, cx| e.focus(window, cx));
    });
    s.settle();
    assert_eq!(editor_focus(&mut s), (true, true));
    assert_eq!(selection(&mut s), Some(6..11));
    assert!(s.drawn("files-find-in-file"));
    // And into the box again: still painted, still there.
    s.click("files-find-input");
    assert_eq!(editor_focus(&mut s), (false, true));
    assert_eq!(selection(&mut s), Some(6..11));
}

#[test]
fn a_query_with_no_results_leaves_the_last_match_painted_find_in_file_tsx_110() {
    let mut app = app();
    let mut s = open(&mut app, demo());
    s.open_file("notes.txt");
    s.focus_editor();
    s.keys("cmd-f");
    s.typed("hello");
    s.keys("enter");
    s.keys("cmd-a");
    s.typed("zzz");
    assert_eq!(find_counter(&mut s), "No results");
    assert_eq!(selection(&mut s), Some(6..11));
    assert_eq!(editor_focus(&mut s), (false, true));
}

#[test]
fn a_dropped_selection_link_comes_back_on_the_next_frame() {
    // gpui-kit's editor resets the link when its context menu opens; the
    // page links it again while the toolbar is open.
    let mut app = app();
    let mut s = open(&mut app, demo());
    s.open_file("notes.txt");
    s.focus_editor();
    s.keys("cmd-f");
    s.typed("hello");
    s.cx.update(|_, cx| {
        let e = s.view.read(cx).editor().expect("an editor").clone();
        e.update(cx, |e, cx| e.set_selection_focus(None, cx));
    });
    s.settle();
    assert_eq!(editor_focus(&mut s), (false, true));
    assert_eq!(selection(&mut s), Some(0..5));
}

#[test]
fn a_file_opened_under_find_in_file_gets_its_match_painted_find_in_file_tsx_69_110() {
    let mut app = app();
    let mut s = open(&mut app, demo());
    s.open_file("notes.txt");
    s.focus_editor();
    s.keys("cmd-f");
    s.typed("hello");
    s.keys("shift-enter");
    assert_eq!(selection(&mut s), Some(18..23));
    s.open_file("README.md");
    assert!(s.drawn("files-find-in-file"));
    assert_eq!(find_counter(&mut s), "1 / 1", "clamped to its one match");
    assert_eq!(selection(&mut s), Some(7..12));
    assert_eq!(editor_focus(&mut s), (false, true));
}

#[test]
fn find_in_folder_lists_hits_and_opens_one_at_its_line() {
    let mut app = app();
    let mut s = open(&mut app, demo());
    s.keys("cmd-shift-f");
    assert!(s.drawn("files-find-in-folder"));
    s.typed("println");
    assert_eq!(s.count(|r| matches!(r, Request::ContentSearch { .. })), 0);
    s.wait();
    assert_eq!(
        s.requests().last(),
        Some(&Request::ContentSearch {
            root: "primary".into(),
            folder: "".into(),
            q: "println".into(),
            case_sensitive: false
        })
    );
    assert!(s.drawn("files-folder-file-src/main.rs"));
    assert!(s.drawn("files-folder-hit-0"));
    s.click("files-folder-hit-0");
    assert!(!s.drawn("files-find-in-folder"));
    assert_eq!(s.editor_text().as_deref(), Some(MAIN));
    let line = s.cx.update(|_, cx| {
        s.view
            .read(cx)
            .editor()
            .map(|e| e.read(cx).cursor_position().line)
    });
    assert_eq!(line, Some(1), "the caret on line 2");
}

#[test]
fn find_in_folder_says_when_nothing_matches() {
    let mut app = app();
    let mut s = open(&mut app, demo());
    s.click("files-find-folder");
    s.typed("zzz-nothing");
    s.wait();
    assert!(s.drawn("files-folder-none"));
    assert_eq!(
        s.page(|p| p.folder_find.as_ref().unwrap().status()),
        "No matches"
    );
    s.keys("escape");
    assert!(!s.drawn("files-find-in-folder"));
}

#[test]
fn a_folder_s_context_menu_finds_in_it_and_a_file_s_reveals_it() {
    let mut app = app();
    let mut s = open(&mut app, demo());
    s.click_with("files-row-README.md", MouseButton::Right);
    assert!(s.drawn("file-path-context-menu"));
    assert!(!s.drawn("files-menu-find"), "files have no find in folder");
    s.click("files-menu-reveal");
    assert!(!s.drawn("file-path-context-menu"));
    assert!(s.requests().contains(&Request::Reveal {
        root: None,
        rel: "README.md".into()
    }));
    s.click_with("files-row-src/", MouseButton::Right);
    s.click("files-menu-find");
    assert!(s.drawn("files-find-in-folder"));
    s.typed("pub");
    s.wait();
    assert_eq!(
        s.requests().last(),
        Some(&Request::ContentSearch {
            root: "primary".into(),
            folder: "src/".into(),
            q: "pub".into(),
            case_sensitive: false
        })
    );
    assert!(s.drawn("files-folder-file-src/lib.rs"));
}

#[test]
fn escape_closes_the_context_menu() {
    let mut app = app();
    let mut s = open(&mut app, demo());
    s.click_with("files-row-README.md", MouseButton::Right);
    assert!(s.drawn("file-path-context-menu"));
    s.keys("escape");
    assert!(!s.drawn("file-path-context-menu"));
}

#[test]
fn a_binary_file_shows_the_placeholder_and_save_is_off() {
    let mut app = app();
    let mut s = open(&mut app, demo());
    s.open_file("data/metrics.parquet");
    assert!(s.drawn("files-binary-placeholder"));
    assert!(!s.drawn("files-editor-text"));
    assert_eq!(s.page(|p| p.pane()), Pane::Binary);
    assert!(!s.page(|p| p.can_save()));
    let saves = |r: &Request| matches!(r, Request::Save { .. });
    s.click("files-save");
    assert_eq!(s.count(saves), 0);
}

#[test]
fn an_error_shows_as_the_ts_text() {
    let mut app = app();
    let data = demo();
    data.fail("read", "README.md", "File too large to edit (3.1 MB)");
    let mut s = open(&mut app, data);
    s.click("files-row-README.md");
    assert!(s.drawn("files-error"));
    assert_eq!(
        s.page(|p| p.error.clone()).as_deref(),
        Some("File too large to edit (3.1 MB)")
    );
    // A tree error is the tree's own.
    let mut app2 = self::app();
    let data = demo();
    data.fail("list", "", "Failed to fetch");
    let mut s = open(&mut app2, data);
    assert!(s.drawn("file-tree-error"));
}

#[test]
fn the_roots_switcher_draws_a_group_per_root() {
    let mut app = app();
    let data = demo()
        .with_root("extra:0", "/Users/me/shared", "settings")
        .with_file("extra:0", "lib/util.ts", "export const x = 1;\n");
    let mut s = open(&mut app, data);
    assert!(s.drawn("files-group-primary"));
    assert!(s.drawn("files-group-extra:0"));
    assert!(s.drawn("files-extra-roots"));
    assert!(s.drawn("files-row-README.md"));
    assert!(!s.drawn("files-row-lib/"));
    s.click("files-group-extra:0");
    assert!(s.drawn("files-row-lib/"));
    s.click("files-row-lib/");
    s.click("files-row-lib/util.ts");
    assert_eq!(
        s.page(|p| p
            .open
            .as_ref()
            .map(|o| (o.root.clone(), o.rel_path.clone()))),
        Some(("extra:0".into(), "lib/util.ts".into()))
    );
    assert!(s.events().contains(&FilesEvent::ReplaceUrl(
        "/w1/files?path=lib%2Futil.ts&root=extra%3A0".into()
    )));
    s.click("files-group-primary");
    assert!(!s.drawn("files-row-README.md"));
}

#[test]
fn a_deep_link_opens_its_file_and_back_to_chat_is_a_link() {
    let mut app = app();
    let mut s = open_at(&mut app, demo(), info(None, Some("src/main.rs")));
    assert_eq!(s.editor_text().as_deref(), Some(MAIN));
    assert!(s.drawn("files-row-src/main.rs"), "the tree walked to it");
    s.click("files-back");
    assert_eq!(s.events().last(), Some(&FilesEvent::OpenUrl("/".into())));
}

#[test]
fn leaving_the_route_unmounts_and_coming_back_mounts_again() {
    let mut app = app();
    let mut s = open(&mut app, demo());
    s.open_file("README.md");
    let away = RouteInfo {
        on_files: false,
        ..info(None, None)
    };
    s.view
        .update_in(s.cx, |v, window, cx| v.sync_route(away, window, cx));
    s.settle();
    assert!(s.page(|p| p.open.is_none()));
    let roots = |r: &Request| matches!(r, Request::Roots);
    assert_eq!(s.count(roots), 1);
    s.view.update_in(s.cx, |v, window, cx| {
        v.sync_route(info(None, None), window, cx)
    });
    s.settle();
    assert_eq!(s.count(roots), 2);
}

/// U21p6b10: another client moves the workspace's root while its Files
/// page shows. React keeps the page (files/page.tsx:63-131): `wsId` and
/// the trees' keys stay and only `active` changes, so the roots are read
/// again (:110-131) and nothing else is. The open file, its draft and its
/// editor stay, and so do the trees, with the old root's rows, open
/// folders and search results (FileTree.tsx:83-112, :132-177 read again
/// only on a new `workspaceId`, `root` or query) until Save's `refreshKey`
/// remounts them. The header shows the new root, and Save writes the draft
/// to the same relative path, which the server resolves under the new root.
#[test]
fn a_new_root_keeps_the_page() {
    let mut app = app();
    let at = |root: &str| RouteInfo {
        workspace: Some((WS.into(), root.into())),
        ..info(None, Some("src/main.rs"))
    };
    let mut s = open_at(&mut app, demo(), at(ROOT));
    assert_eq!(s.editor_text().as_deref(), Some(MAIN));
    s.click("files-row-data/");
    s.focus_editor();
    s.keys("cmd-a");
    s.typed("fn main() {}\n");
    assert!(s.drawn("files-dirty"));
    s.click("files-search");
    s.typed("lib");
    s.wait();
    assert!(s.drawn("files-hit-src/lib.rs"));
    let editor = |s: &mut Screen| {
        s.cx.read(|cx| s.view.read(cx).editor().map(|e| e.entity_id()))
    };
    let before_editor = editor(&mut s);
    let tree = s.page(|p| p.trees[0].id);
    let before = s.requests().len();

    s.view.update_in(s.cx, |v, window, cx| {
        v.sync_route(at("/Users/me/moved"), window, cx)
    });
    s.wait();
    assert_eq!(
        s.requests()[before..],
        [Request::Roots],
        "nothing else read"
    );
    assert_eq!(
        s.page(|p| p.workspace.clone()),
        Some((WS.into(), "/Users/me/moved".into()))
    );
    assert_eq!(editor(&mut s), before_editor, "the same editor");
    assert_eq!(s.editor_text().as_deref(), Some("fn main() {}\n"));
    assert!(s.drawn("files-dirty"));
    assert_eq!(
        s.page(|p| (p.trees[0].id, p.query.clone())),
        (tree, "lib".into())
    );
    assert!(s.drawn("files-hit-src/lib.rs"), "the old root's hits");

    // ── the search cleared: the tree as it was, its folders open
    s.view
        .update_in(s.cx, |v, window, cx| v.type_search("", window, cx));
    s.settle();
    assert!(s.drawn("files-row-src/main.rs"));
    assert!(s.drawn("files-row-data/metrics.parquet"));
    assert_eq!(s.requests()[before..], [Request::Roots]);

    // ── Save: the draft to the same path; the trees are read again in place
    // (GF644)
    s.focus_editor();
    s.keys("cmd-s");
    assert_eq!(
        s.requests()[before + 1],
        Request::Save {
            root: "primary".into(),
            rel: "src/main.rs".into(),
            text: "fn main() {}\n".into(),
        }
    );
    assert_eq!(
        s.data.text("primary", "src/main.rs").as_deref(),
        Some("fn main() {}\n")
    );
    s.wait();
    assert_eq!(s.page(|p| p.trees[0].id), tree);
    let asked = s.requests()[before + 2..].to_vec();
    let src = |r: &Request| matches!(r, Request::List { path, .. } if path == "src/");
    assert!(asked.iter().any(src), "{asked:?}");
}

/// U21p6b12: another client edits the workspace list while the Files
/// page shows, the workspace's id and root unchanged (here its
/// `defaults.additionalDirectories`, which the server's `/roots` then
/// lists). `useWorkspaces` swaps its `items` for the answer's new entries
/// (useWorkspaces.ts:104-109), so `active` is a new object and the roots
/// effect runs again (files/page.tsx:110-131): the new extra root's group
/// shows. The editor and its draft stay; a frame with the same stamp reads
/// nothing, and a new stamp with a new root reads the roots once.
#[test]
fn a_list_change_shows_the_extra_roots_another_client_added() {
    let mut app = app();
    let at = |list: u64, root: &str| RouteInfo {
        workspace: Some((WS.into(), root.into())),
        list,
        ..info(None, Some("src/main.rs"))
    };
    let mut s = open_at(&mut app, demo(), at(0, ROOT));
    assert_eq!(s.editor_text().as_deref(), Some(MAIN));
    s.focus_editor();
    s.keys("cmd-a");
    s.typed("fn main() {}\n");
    assert!(s.drawn("files-dirty"));
    let editor = |s: &mut Screen| {
        s.cx.read(|cx| s.view.read(cx).editor().map(|e| e.entity_id()))
    };
    let before_editor = editor(&mut s);
    let route = |s: &mut Screen, r: RouteInfo| {
        s.view
            .update_in(s.cx, |v, window, cx| v.sync_route(r, window, cx));
        s.settle();
    };
    s.data.add_root("extra:0", "/Users/me/shared", "workspace");
    let before = s.requests().len();

    route(&mut s, at(1, ROOT));
    assert_eq!(s.requests()[before], Request::Roots);
    assert_eq!(s.count(|r| matches!(r, Request::Roots)), 2);
    assert!(s.drawn("files-group-extra:0"), "the new extra root's group");
    assert!(s.drawn("files-group-primary"));
    assert_eq!(editor(&mut s), before_editor, "the same editor");
    assert_eq!(s.editor_text().as_deref(), Some("fn main() {}\n"));
    assert!(s.drawn("files-dirty"));

    // ── the same stamp again: nothing is read
    let before = s.requests().len();
    route(&mut s, at(1, ROOT));
    assert_eq!(s.requests().len(), before);

    // ── a new stamp with a new root: one read
    route(&mut s, at(2, "/Users/me/moved"));
    assert_eq!(s.requests()[before..], [Request::Roots]);
}

/// The fixture with its `/roots` reads held, each until the test answers
/// it, in any order.
struct HeldRoots {
    inner: FixtureFilesData,
    held: Mutex<Vec<Option<RootsReply>>>,
}

type RootsReply = futures::channel::oneshot::Sender<
    claudius_files::data::FilesResult<Vec<claudius_files::data::WorkspaceRoot>>,
>;

impl HeldRoots {
    /// Answers the `i`th roots read with `roots` (a primary root at
    /// `primary`, and an extra one at `extra`).
    fn answer(&self, i: usize, primary: &str, extra: Option<&str>) {
        use claudius_files::data::WorkspaceRoot;
        let root = |id: &str, abs: &str, source: &str| WorkspaceRoot {
            id: id.into(),
            abs_path: abs.into(),
            source: source.into(),
        };
        let mut roots = vec![root("primary", primary, "primary")];
        roots.extend(extra.map(|e| root("extra:0", e, "workspace")));
        let tx = self.held.lock().unwrap()[i].take().expect("held");
        tx.send(Ok(roots)).ok();
    }

    fn reads(&self) -> usize {
        self.held.lock().unwrap().len()
    }
}

mod held_roots {
    use claudius_files::FilesData;
    use claudius_files::data::{
        ContentSearch, FileContent, FilesFuture, Listing, SearchResult, WorkspaceRoot,
    };
    use claudius_files::rules::NewKind;
    use futures::FutureExt as _;

    use super::HeldRoots;

    impl FilesData for HeldRoots {
        fn roots(&self, _ws: &str) -> FilesFuture<Vec<WorkspaceRoot>> {
            let (tx, rx) = futures::channel::oneshot::channel();
            self.held.lock().unwrap().push(Some(tx));
            rx.map(|r| r.unwrap_or_else(|_| Err("dropped".into())))
                .boxed()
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
            self.inner.reveal(ws, root, rel)
        }
        fn image(&self, ws: &str, root: &str, rel: &str) -> FilesFuture<(Vec<u8>, String)> {
            self.inner.image(ws, root, rel)
        }
    }
}

/// U21p6b13: a roots read the page superseded lands late and is dropped,
/// as the TS's effect's `cancelled` drops it (files/page.tsx:113-131): a
/// read from before leaving the page answered on another workspace's Files
/// page (the unmount's cleanup cancelled it, :128-130), and the previous
/// root's read answered after the new root's. Neither shows its extra root.
#[test]
fn a_superseded_roots_read_that_lands_late_is_dropped() {
    let mut app = app();
    let data = Arc::new(HeldRoots {
        inner: demo(),
        held: Mutex::new(Vec::new()),
    });
    let shared: Arc<dyn claudius_files::FilesData> = data.clone();
    let (view, cx) = app.add_window_view(|window, cx| FilesScreen::new(shared, window, cx));
    cx.simulate_resize(size(px(1280.), px(820.)));
    let settle = |cx: &mut VisualTestContext| {
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
    };
    let route = |cx: &mut VisualTestContext, r: RouteInfo| {
        view.update_in(cx, |v, window, cx| v.sync_route(r, window, cx));
        settle(cx);
    };
    let drawn = |cx: &mut VisualTestContext, s: &'static str| cx.debug_bounds(s).is_some();
    let roots = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            view.read(cx)
                .page()
                .roots
                .iter()
                .flatten()
                .map(|r| r.abs_path.clone())
                .collect::<Vec<_>>()
        })
    };
    let at = |ws: &str, root: &str| RouteInfo {
        workspace: Some((ws.into(), root.into())),
        ..info(None, None)
    };

    // ── the mount's read, out when the page is left, answered on another
    // workspace's page
    route(cx, at(WS, ROOT));
    assert!(drawn(cx, "files-row-README.md"));
    route(
        cx,
        RouteInfo {
            on_files: false,
            ..at(WS, ROOT)
        },
    );
    route(cx, at("wks_other", "/Users/me/other"));
    assert_eq!(data.reads(), 2);
    data.answer(1, "/Users/me/other", None);
    settle(cx);
    data.answer(0, ROOT, Some("/Users/me/w1-only"));
    settle(cx);
    assert_eq!(
        roots(cx),
        ["/Users/me/other"],
        "w1's read doesn't land on wks_other's page"
    );
    assert!(!drawn(cx, "files-group-extra:0"));

    // ── the previous root's read, answered after the new root's
    route(cx, at("wks_other", "/Users/me/moved"));
    route(cx, at("wks_other", "/Users/me/again"));
    assert_eq!(data.reads(), 4);
    data.answer(3, "/Users/me/again", None);
    settle(cx);
    data.answer(2, "/Users/me/moved", Some("/Users/me/stale"));
    settle(cx);
    assert_eq!(roots(cx), ["/Users/me/again"], "the late read is dropped");
    assert!(!drawn(cx, "files-group-extra:0"));
}

/// What the user sees at a point of the editor's empty lower half: the
/// color of the topmost quad painted there (text is sprites, not quads),
/// and how many opaque quads lie under it.
fn editor_fill(s: &mut Screen<'_>, lang: &str) -> (Option<gpui::Hsla>, usize) {
    let sel: &'static str = Box::leak(format!("files-editor-{lang}").into_boxed_str());
    let b = s.cx.debug_bounds(sel).expect("the editor is drawn");
    s.cx.update(|window, _| {
        let at = gpui::point(
            b.origin.x + b.size.width * 0.5,
            b.origin.y + b.size.height * 0.75,
        )
        .scale(window.scale_factor());
        let mut under: Vec<_> = window
            .painted_quads()
            .into_iter()
            .filter(|q| q.bounds.intersect(&q.content_mask.bounds).contains(&at))
            .filter_map(|q| Some((q.order, q.background.as_solid()?)))
            .filter(|(_, c)| c.a > 0.)
            .collect();
        under.sort_by_key(|(order, _)| *order);
        (under.last().map(|(_, c)| *c), under.len())
    })
}

#[test]
fn the_editor_paints_on_each_palette_s_background() {
    // HighlightedEditor.tsx:61 / :71 paints on `var(--background)`, and so
    // does each palette's code editor (U03e): on a light palette it isn't
    // the chat block's black, and a theme change repaints it.
    let mut app = app();
    let at = |theme| RouteInfo {
        theme,
        ..info(None, Some("src/main.rs"))
    };
    let mut s = open_at(&mut app, demo(), at(ThemeName::Dark));
    assert_eq!(s.editor_text().as_deref(), Some(MAIN));
    let black = claudius_gpui_theme::hsla(claudius_theme::color::parse("#0a0a0a").unwrap());
    for name in ThemeName::ALL {
        s.cx.update(|_, cx| claudius_gpui_theme::apply(name, cx));
        s.view
            .update_in(s.cx, |v, window, cx| v.sync_route(at(name), window, cx));
        s.settle();
        let want = claudius_gpui_theme::hsla(claudius_theme::Theme::of(name).palette.background);
        let (top, layers) = editor_fill(&mut s, "rust");
        assert_eq!(top, Some(want), "{}", name.id());
        assert_ne!(top, Some(black), "{}", name.id());
        // The code editor's own fill over the pane's: the editor paints it.
        assert!(layers >= 2, "{}: {layers} opaque quads", name.id());
    }
}

#[test]
fn the_route_leaves_the_global_highlight_theme_alone() {
    // The page paints with the theme's own highlight style; it doesn't
    // write the global theme. The route names another palette than the one
    // applied, so a write would show.
    let mut app = app();
    app.update(|cx| claudius_gpui_theme::apply(ThemeName::Paper, cx));
    let global = |cx: &gpui::App| {
        gpui_kit::component::Theme::global(cx)
            .highlight_theme
            .clone()
    };
    let before = app.update(|cx| global(cx));
    let route = RouteInfo {
        theme: ThemeName::Light,
        ..info(None, Some("src/main.rs"))
    };
    let mut s = open_at(&mut app, demo(), route.clone());
    assert_eq!(s.editor_text().as_deref(), Some(MAIN));
    s.focus_editor();
    s.keys("cmd-f");
    s.typed("main");
    s.wait();
    s.view.update_in(s.cx, |v, window, cx| {
        v.sync_route(
            RouteInfo {
                on_files: false,
                ..route.clone()
            },
            window,
            cx,
        )
    });
    s.settle();
    s.view
        .update_in(s.cx, |v, window, cx| v.sync_route(route, window, cx));
    s.settle();
    let after = s.cx.update(|_, cx| global(cx));
    assert!(std::sync::Arc::ptr_eq(&before, &after), "the same theme");
    assert_eq!(
        after.style,
        claudius_gpui_theme::code::highlight_style(ThemeName::Paper)
    );
    // The editor shows the applied palette's background.
    let paper = claudius_gpui_theme::hsla(
        claudius_theme::Theme::of(ThemeName::Paper)
            .palette
            .background,
    );
    assert_eq!(editor_fill(&mut s, "rust").0, Some(paper));
}

// U35: Escape in the shared dialog is Cancel, ahead of the page's own
// Escape (`Dismiss`).

#[test]
fn escape_cancels_the_prompt_and_the_confirm() {
    let mut app = app();
    let mut s = open(&mut app, demo());
    s.open_file("notes.txt");
    s.click("files-rename");
    assert!(s.drawn("files-dialog-input"));
    s.typed("gone.txt");
    s.keys("escape");
    assert!(!s.drawn("files-dialog"));
    assert!(s.data.exists("primary", "notes.txt"));
    assert!(!s.data.exists("primary", "gone.txt"));
    s.click("files-delete");
    assert!(s.drawn("files-dialog"));
    s.keys("escape");
    assert!(!s.drawn("files-dialog"));
    assert!(s.data.exists("primary", "notes.txt"));
    // Enter is OK.
    s.click("files-delete");
    s.keys("enter");
    assert!(!s.data.exists("primary", "notes.txt"));
}

// U22k6a: Tailwind's `text-xs` is 12 px on a 16 px line (GPUI's default is
// ~19.4 px).
#[test]
fn text_xs_places_use_a_16_px_line_height() {
    let mut app = app();
    let mut s = open(&mut app, demo());
    // Header (`text-xs`) and tree rows (`py-0.5` around a 16 px line).
    assert_eq!(s.bounds("files-back").size.height, px(16.));
    assert_eq!(s.bounds("files-row-README.md").size.height, px(20.));

    // File bar and find-in-file bar (`text-xs`).
    s.open_file("README.md");
    assert_eq!(s.bounds("files-open-path").size.height, px(16.));
    s.click("files-find-button");
    s.typed("hello");
    s.wait();
    assert_eq!(s.bounds("files-find-counter").size.height, px(16.));

    // Tree search results (`py-0.5` around a 16 px line).
    s.view.update_in(s.cx, |v, window, cx| {
        v.type_search("README", window, cx);
    });
    s.wait();
    assert_eq!(s.bounds("files-hit-README.md").size.height, px(20.));

    // Find-in-folder results (`py-1` on file groups, `py-0.5` on hit rows).
    s.click("files-find-folder");
    s.typed("hello");
    s.wait();
    assert_eq!(
        s.bounds("files-folder-file-src/main.rs").size.height,
        px(24.)
    );
    assert_eq!(s.bounds("files-folder-hit-0").size.height, px(20.));

    // Empty tree note (`py-3` around a 16 px line).
    let mut empty = open(&mut app, FixtureFilesData::new(ROOT));
    assert_eq!(empty.bounds("file-tree-empty").size.height, px(40.));

    // Tree error box (1 px border + `py-2` around a 16 px line).
    let failing = FixtureFilesData::new(ROOT);
    failing.fail("list", "", "boom");
    let mut err = open(&mut app, failing);
    assert_eq!(err.bounds("file-tree-error").size.height, px(34.));
}

/// The aside opens at the top when the route comes back to the page, and
/// on another workspace, as the browser mounts `files/page.tsx` afresh; a
/// URL change on the page (`router.replace(…, { scroll: false })`) and a
/// re-render keep it (U21p6e), and so does a new root of the same
/// workspace, which keeps the page (U21p6b10).
#[test]
fn coming_back_to_the_page_opens_the_aside_at_the_top() {
    let mut app = app();
    let mut data = demo();
    for i in 0..60 {
        data = data.with_file("primary", &format!("file-{i:02}.txt"), "x\n");
    }
    let mut s = open(&mut app, data);
    let y = |s: &mut Screen| {
        s.cx.read(|cx| f32::from(s.view.read(cx).aside_scroll().offset().y))
    };
    let scroll = |s: &mut Screen, by: f32| {
        let h = s.cx.read(|cx| s.view.read(cx).aside_scroll().clone());
        h.set_offset(gpui::point(px(0.), px(-by)));
        s.settle();
    };
    let route = |s: &mut Screen, r: RouteInfo| {
        s.view
            .update_in(s.cx, |v, window, cx| v.sync_route(r, window, cx));
        s.settle();
    };
    scroll(&mut s, 300.);
    assert_eq!(y(&mut s), -300., "the tree overflows the 820 px window");
    s.settle();
    assert_eq!(y(&mut s), -300.);
    // A file opened on the page: the URL changes, the aside stays.
    route(&mut s, info(None, Some("README.md")));
    assert_eq!(y(&mut s), -300.);
    // Off the page and back.
    route(
        &mut s,
        RouteInfo {
            on_files: false,
            ..info(None, None)
        },
    );
    route(&mut s, info(None, None));
    assert_eq!(y(&mut s), 0.);
    // The same workspace over a new root (another client moved it).
    scroll(&mut s, 250.);
    route(
        &mut s,
        RouteInfo {
            workspace: Some((WS.into(), "/Users/me/moved".into())),
            ..info(None, None)
        },
    );
    assert_eq!(y(&mut s), -250.);
    // Another workspace's Files page.
    scroll(&mut s, 200.);
    assert_eq!(y(&mut s), -200.);
    route(
        &mut s,
        RouteInfo {
            workspace: Some(("wks_other".into(), ROOT.into())),
            ..info(None, None)
        },
    );
    assert_eq!(y(&mut s), 0.);
}

#[test]
fn highlight_line_scrolls_to_middle_once_and_draws_accent_band() {
    let mut app = app();
    let long: String = (1..=120)
        .map(|i| format!("let line_{i:03} = {i};\n"))
        .collect();
    let data = demo().with_file("primary", "src/long.rs", &long);
    let mut s = open_at(
        &mut app,
        data,
        RouteInfo {
            line: Some(60),
            ..info(None, Some("src/long.rs"))
        },
    );

    let editor_bounds =
        s.cx.debug_bounds("files-editor-rust")
            .expect("the editor is drawn");
    let band =
        s.cx.read(|cx| s.view.read(cx).highlight_band())
            .expect("the linked-line band is painted");
    let (input_bounds, line_height, scroll_y) = s.cx.read(|cx| {
        let ed = s.view.read(cx).editor().expect("editor").read(cx);
        (
            ed.input_bounds(),
            ed.line_height().expect("laid out"),
            ed.scroll_offset().y,
        )
    });

    // Centered in the viewport.
    assert!(scroll_y < px(0.), "scrolled down to line 60: {scroll_y:?}");
    let delta = (f32::from(band.bounds.center().y) - f32::from(input_bounds.center().y)).abs();
    assert!(
        delta <= f32::from(line_height),
        "line 60 band centered in viewport: band={:?} viewport={:?}",
        band.bounds,
        input_bounds
    );

    // Full-width band with `border-l-2` and 15% accent fill.
    assert_eq!(band.bounds.origin.x, editor_bounds.origin.x);
    assert_eq!(band.bounds.size.width, editor_bounds.size.width);
    assert_eq!(band.bounds.size.height, line_height);
    assert_eq!(band.border_width, px(2.));
    let accent = claudius_theme::Theme::of(ThemeName::Dark).palette.accent;
    assert_eq!(band.border, claudius_gpui_theme::hsla(accent));
    assert_eq!(
        band.fill,
        claudius_gpui_theme::hsla(claudius_theme::color::with_opacity(accent, 15.))
    );

    // Scrolling manually afterwards stays where the user scrolled (scroll once
    // per link, not on every redraw), and the band tracks the scroll offset.
    let ed_entity =
        s.cx.read(|cx| s.view.read(cx).editor().expect("editor").clone());
    s.cx.update(|_, cx| {
        ed_entity.update(cx, |ed, cx| {
            ed.set_scroll_offset(gpui::point(px(0.), px(0.)), cx);
        });
    });
    s.settle();
    let after_scroll_y = s.cx.read(|cx| ed_entity.read(cx).scroll_offset().y);
    assert_eq!(after_scroll_y, px(0.), "manual scroll must not snap back");
    let band_after_scroll =
        s.cx.read(|cx| s.view.read(cx).highlight_band())
            .expect("band still painted");
    assert!(
        band_after_scroll.bounds.origin.y > band.bounds.origin.y,
        "band moves with scroll offset"
    );

    // First edit drops the highlight band and strips `&line=` from the URL.
    s.events.lock().unwrap().clear();
    s.view.update_in(s.cx, |v, window, cx| {
        v.type_in_editor("edited\n", window, cx)
    });
    s.settle();
    assert_eq!(s.cx.read(|cx| s.view.read(cx).highlight_band()), None);
    assert!(
        s.events.lock().unwrap().contains(&FilesEvent::ReplaceUrl(
            "/w1/files?path=src%2Flong.rs".into()
        )),
        "edit strips &line= from URL"
    );
}

/// GF657: the linked line is in place by the page's own redraws.
#[test]
fn a_linked_line_scrolls_without_another_redraw() {
    let mut app = app();
    let long: String = (1..=120).map(|i| format!("let line_{i:03};\n")).collect();
    let data = demo().with_file("primary", "src/long.rs", &long);
    let mut s = open_at(&mut app, data, info(None, None));
    let at = RouteInfo {
        line: Some(60),
        ..info(None, Some("src/long.rs"))
    };
    // The page reads the link as it mounts.
    let away = RouteInfo {
        on_files: false,
        ..info(None, None)
    };
    s.view.update_in(s.cx, |v, window, cx| {
        v.sync_route(away, window, cx);
        v.sync_route(at, window, cx);
    });
    s.cx.run_until_parked();
    let y = s.cx.read(|cx| {
        let editor = s.view.read(cx).editor().expect("editor");
        editor.read(cx).scroll_offset().y
    });
    assert!(y < px(0.), "scrolled down to line 60: {y:?}");
    let band = s.cx.read(|cx| s.view.read(cx).highlight_band());
    s.settle();
    let settled = s.cx.read(|cx| s.view.read(cx).highlight_band());
    assert!(band.is_some() && band == settled, "{band:?} {settled:?}");
}

#[test]
fn highlight_line_repositions_when_wrapping_moves_the_line() {
    let mut app = app();
    let long_line =
        "let value = \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\";\n";
    let text = format!("{long_line}{long_line}{long_line}{long_line}{long_line}let tail = 6;\n");
    let data = demo().with_file("primary", "src/wrap.rs", &text);
    let mut s = open_at(
        &mut app,
        data,
        RouteInfo {
            line: Some(5),
            ..info(None, Some("src/wrap.rs"))
        },
    );

    let wide =
        s.cx.read(|cx| s.view.read(cx).highlight_band())
            .expect("band painted at wide width");
    let line_height = s.cx.read(|cx| {
        s.view
            .read(cx)
            .editor()
            .expect("editor")
            .read(cx)
            .line_height()
            .expect("laid out")
    });
    assert_eq!(
        wide.bounds.size.height, line_height,
        "line 5 fits on one row at 1280px"
    );

    // Narrow the window so lines 1..=5 soft-wrap into multiple display rows.
    s.cx.simulate_resize(size(px(560.), px(820.)));
    s.settle();

    let narrow =
        s.cx.read(|cx| s.view.read(cx).highlight_band())
            .expect("band re-placed at narrow width");
    let narrow_editor =
        s.cx.debug_bounds("files-editor-rust")
            .expect("editor bounds at narrow width");
    assert!(
        narrow.bounds.origin.y > wide.bounds.origin.y,
        "wrapping lines 1..4 moves line 5 down: wide={:?} narrow={:?}",
        wide.bounds,
        narrow.bounds
    );
    assert!(
        narrow.bounds.size.height > wide.bounds.size.height,
        "wrapped line 5 band spans its wrapped rows: wide={:?} narrow={:?}",
        wide.bounds,
        narrow.bounds
    );
    assert_eq!(narrow.bounds.size.width, narrow_editor.size.width);
}

#[test]
fn highlight_line_past_eof_hides_band_and_picking_another_file_clears_it() {
    let mut app = app();
    let s = open_at(
        &mut app,
        demo(),
        RouteInfo {
            line: Some(999),
            ..info(None, Some("README.md"))
        },
    );
    assert_eq!(
        s.cx.read(|cx| s.view.read(cx).highlight_band()),
        None,
        "line past EOF draws no band"
    );

    // Opening with an in-range line shows the band; picking another file drops it.
    let mut s = open_at(
        &mut app,
        demo(),
        RouteInfo {
            line: Some(2),
            ..info(None, Some("src/main.rs"))
        },
    );
    assert!(s.cx.read(|cx| s.view.read(cx).highlight_band()).is_some());
    s.open_file("README.md");
    assert_eq!(s.cx.read(|cx| s.view.read(cx).highlight_band()), None);
}

#[test]
fn local_settings_root_renders_badge_and_browses_files() {
    let mut app = app();
    let data = demo()
        .with_root("extra:0", "/Users/me/team-shared-notes", "local-settings")
        .with_file(
            "extra:0",
            "shared-notes.md",
            "# notes kept outside the repo\n",
        );
    let mut s = open(&mut app, data);

    assert!(s.drawn("files-extra-roots"));
    assert!(s.drawn("files-group-primary"));
    assert!(!s.drawn("files-root-source-primary"));
    assert!(s.drawn("files-group-extra:0"));
    let badge_bounds = s.bounds("files-root-source-extra:0");
    assert!(badge_bounds.size.width > px(0.));
    assert!(badge_bounds.size.height > px(0.));
    // Starts collapsed until expanded.
    assert!(!s.drawn("files-row-shared-notes.md"));

    // Expanding the local-settings root lists its files and allows opening them.
    s.click("files-group-extra:0");
    assert!(s.drawn("files-row-shared-notes.md"));
    s.click("files-row-shared-notes.md");

    let open_file = s.page(|p| p.open.clone()).expect("file opened");
    assert_eq!(open_file.root, "extra:0");
    assert_eq!(open_file.rel_path, "shared-notes.md");
    assert_eq!(
        s.editor_text().as_deref(),
        Some("# notes kept outside the repo\n")
    );
    assert!(
        s.events().contains(&FilesEvent::ReplaceUrl(
            "/w1/files?path=shared-notes.md&root=extra%3A0".into()
        )),
        "opening a file in local-settings root updates URL with root=extra:0"
    );
}

// ---- U21p13n: the text boxes --------------------------------------------------

impl Screen<'_> {
    /// The box `selector` draws, and the line of the text field inside it
    /// (its editor, as `claudius_a11y`'s probe finds it).
    fn text_box(
        &mut self,
        selector: &str,
    ) -> (gpui::Bounds<gpui::Pixels>, gpui::Bounds<gpui::Pixels>) {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let frame = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't drawn"));
        let line = self.cx.update(|window, _| {
            claudius_a11y::probe::fields(window)
                .into_iter()
                .find(|f| frame.contains(&f.bounds.center()))
                .map(|f| f.bounds)
        });
        (
            frame,
            line.unwrap_or_else(|| panic!("{selector} holds no text field")),
        )
    }

    /// U21p13n: `selector` is the TS's box as headless Chromium draws it
    /// (`rust/scripts/text-inputs-chromium.test.mjs`): `height` tall, its
    /// text `left` px in, on a `line` px line `top` px down. GPUI lays the
    /// line out at a whole pixel, centred on the TS's.
    #[track_caller]
    fn assert_text_box(&mut self, selector: &str, height: f32, left: f32, top: f32, line: f32) {
        let (frame, editor) = self.text_box(selector);
        let at = |v: gpui::Pixels| f32::from(v);
        let (h, x, l, y) = (
            at(frame.size.height),
            at(editor.left() - frame.left()),
            at(editor.size.height),
            at(editor.top() - frame.top()),
        );
        let top = top + (line - line.round()) / 2.;
        let drawn = format!(
            "{selector}: {h} px tall, its text {x} px in on a {l} px line {y} px down; the TS's {height}, {left}, {line}, {top}"
        );
        assert_eq!(h, height, "{drawn}");
        assert!((x - left).abs() <= 0.5, "{drawn}");
        assert_eq!(l, line.round(), "{drawn}");
        assert!((y - top).abs() <= 0.5, "{drawn}");
    }
}

/// U21p13n: the page's text boxes are the TS's: the search `py-1 pl-8 pr-7
/// text-xs` (page.tsx:373-380) and find in folder the same in `font-mono`
/// (FindInFolder.tsx:162-174), 26 px, the icon 10 px and the text 33 px in
/// on a 16 px line 5 px down; find in file `w-64 px-2 py-0.5 font-mono
/// text-xs` (FindInFile.tsx:151-167), 22 px, the text 9 px in, 3 px down.
/// Not gpui-component's 32 px input.
#[test]
fn the_text_boxes_are_the_ts_s() {
    let mut page = app();
    let mut s = open(&mut page, demo());
    s.assert_text_box("files-search", 26., 33., 5., 16.);
    s.open_file("notes.txt");
    s.focus_editor();
    s.keys("cmd-f");
    s.assert_text_box("files-find-input", 22., 9., 3., 16.);
    let mut folder = app();
    let mut s = open(&mut folder, demo());
    s.keys("cmd-shift-f");
    s.assert_text_box("files-folder-find-input", 26., 33., 5., 16.);
}

/// U21p13n3: the search boxes' icon and clear button sit where Chromium
/// draws the TS's (page.tsx:372-390, FindInFolder.tsx:161-186;
/// `rust/scripts/text-inputs-chromium.test.mjs`): the icon 10 px from the
/// box's edge and 6 down, the 20 px clear button `absolute right-1.5
/// top-1/2`, 6 px from the box's right edge and 3 down, named "Clear
/// search" (find in folder's `title="Clear"` its description), a Tab stop;
/// a press empties the box and the button goes. Not gpui-component's
/// `cleanable` button on the box's own 10 px end padding.
#[test]
fn the_search_boxes_clear_button_sits_where_the_ts_s_does() {
    use claudius_a11y::{Role, probe};
    probe::enable();
    let mut page = app();
    let mut s = open(&mut page, demo());
    let place = |s: &mut Screen<'_>, frame: &str, icon: &str, clear: &str| {
        let at = |v: gpui::Pixels| f32::from(v);
        let (f, i, c) = (s.bounds(frame), s.bounds(icon), s.bounds(clear));
        (
            (
                at(i.left() - f.left()),
                at(i.top() - f.top()),
                at(i.size.width),
            ),
            (
                at(f.right() - c.right()),
                at(c.top() - f.top()),
                at(c.size.width),
                at(c.size.height),
            ),
        )
    };
    assert!(!s.drawn("files-search-clear"), "no text, no button");
    s.view
        .update_in(s.cx, |v, window, cx| v.type_search("README", window, cx));
    s.wait();
    assert_eq!(
        place(
            &mut s,
            "files-search",
            "files-search-icon",
            "files-search-clear"
        ),
        ((10., 6., 14.), (6., 3., 20., 20.))
    );
    let node =
        s.cx.update(|window, _| probe::find(window, "files-search-clear"))
            .expect("the clear button's node");
    assert_eq!(
        (node.role(), node.name(), node.description()),
        (Some(Role::Button), Some("Clear search"), None)
    );
    assert!(node.focusable() && node.clickable());
    s.click("files-search-clear");
    assert_eq!(s.page(|p| p.query.clone()), "");
    assert!(!s.drawn("files-search-clear"));

    let mut folder = app();
    let mut s = open(&mut folder, demo());
    s.view.update_in(s.cx, |v, window, cx| {
        v.type_find_in_folder("main", window, cx)
    });
    s.wait();
    assert_eq!(
        place(
            &mut s,
            "files-folder-find-input",
            "files-folder-find-box-icon",
            "files-folder-find-clear"
        ),
        ((10., 6., 14.), (6., 3., 20., 20.))
    );
    let node =
        s.cx.update(|window, _| probe::find(window, "files-folder-find-clear"))
            .expect("the clear button's node");
    assert_eq!(
        (node.role(), node.name(), node.description()),
        (Some(Role::Button), Some("Clear search"), Some("Clear"))
    );
    s.click("files-folder-find-clear");
    assert!(!s.drawn("files-folder-find-clear"));
    assert_eq!(
        s.page(|p| p.folder_find.as_ref().map(|f| f.query.clone())),
        Some(String::new())
    );
}

/// GF903: a picture is read by its bytes, and one that can't be is a
/// binary file like any other.
#[test]
fn a_picture_named_as_another_kind_shows() {
    let gif =
        b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";
    for (bytes, drawn) in [
        (&gif[..], true),
        (b"\0\0\0\x1cftypavif....", false),
        (b"\x89PNG\r\n\x1a\n cut off", false),
    ] {
        let mut app = app();
        let data = demo().with_binary("primary", "logo.avif", 4.0);
        let data = data.with_image("primary", "logo.avif", bytes.to_vec(), "image/avif");
        let mut s = open(&mut app, data);
        s.open_file("logo.avif");
        s.settle();
        assert!(s.drawn("files-image") || !drawn, "{bytes:?}");
        assert_eq!(s.drawn("files-binary-placeholder"), !drawn, "{bytes:?}");
    }
}

/// GF886: with a thousand results a redraw groups and builds only those
/// near the view.
#[test]
fn a_redraw_builds_the_results_near_the_view() {
    let mut app = app();
    let lines = "a needle\n".repeat(500);
    let data = demo()
        .with_file("primary", "a.txt", &lines)
        .with_file("primary", "b.txt", &lines);
    let mut s = open(&mut app, data);
    s.keys("cmd-shift-f");
    s.typed("needle");
    s.wait();
    let before = (
        claudius_a11y::rows::built(),
        claudius_files::rules::times_grouped(),
    );
    for _ in 0..10 {
        s.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    let built = (claudius_a11y::rows::built() - before.0) / 10;
    eprintln!("1,000 results: {built} rows a draw");
    assert!(built < 200, "{built}");
    assert_eq!(claudius_files::rules::times_grouped(), before.1);
    // The ends are there, as far apart as if all were.
    let first = s.bounds("files-folder-file-a.txt");
    let last = s.bounds("files-folder-hit-999");
    assert_eq!(
        last.bottom() - first.top(),
        px(2. * 24. + 1_000. * 20. + 1.)
    );
    assert!(!s.drawn("files-folder-hit-500"));
    // Folded, the next file's come up.
    s.click("files-folder-file-a.txt");
    assert!(s.drawn("files-folder-hit-500"));
    s.click("files-folder-hit-500");
    assert!(!s.drawn("files-find-in-folder"), "it opens the file");
}
