//! The Git page's own keys (GF330) and a key held over its questions
//! (GF345), in a headless window over the fixture: every key bound for the
//! whole page is read from the keymap and pressed on every surface that must
//! keep it. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_git::changes::DiffMode;
use claudius_git::data::{GitData, StageOp};
use claudius_git::fixture::{Call, FixtureGitData, file_payload};
use claudius_git::menu::MenuItem;
use claudius_git::page::{GitPage, Scope};
use claudius_git::view::{CONTEXT, GitEvent, GitScreen};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Entity, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton,
    TestAppContext, TestDispatcher, VisualTestContext, WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;

const LIST: &str = "components/git/ChangesList.tsx";

struct Ui {
    screen: Entity<GitScreen>,
    data: FixtureGitData,
    events: Arc<Mutex<Vec<GitEvent>>>,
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
        claudius_git::view::bind(cx);
    });
    cx
}

/// The page with `LIST` selected, its file and index known.
fn open(app: &mut TestAppContext, read_only: bool) -> Ui {
    let data = FixtureGitData::demo();
    let mut file = file_payload(LIST, "alpha\nbeta\n");
    if read_only {
        file.editable = Some(false);
        file.read_only_reason = Some("Saving isn't supported for Latin-1 files.".into());
    }
    data.put_file_payload(file);
    data.put_shown(LIST, "", "alpha\n");
    let diff = "@@ -1,1 +1,2 @@\n alpha\n+beta\n";
    data.put_diff(LIST, DiffMode::Worktree, diff);
    let git: Arc<dyn GitData> = Arc::new(data.clone());
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| GitScreen::new(git, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1440.), px(900.)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let scope = Scope {
        id: "wks_3f2a9c81d0e4".into(),
        name: "claudius".into(),
        root_path: "/Users/demo/src/claudius".into(),
        commit_prefix: None,
    };
    cx.update(|_, cx| {
        cx.subscribe(&screen, move |_, ev: &GitEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| s.sync(Some(scope), ThemeName::Dark, cx));
    });
    let mut ui = Ui {
        screen,
        data,
        events,
        cx,
    };
    ui.settle();
    ui.click(&row());
    ui
}

fn row() -> String {
    format!("change-row-worktree-{LIST}")
}

/// What a key of the page's could change: the selection, the question, and
/// the links and requests it made.
type Seen = (Option<String>, Option<(u64, String)>, usize, Vec<Call>);

/// (`Keystroke::parse` wants a `'static` key.)
fn key_of(key: &str) -> Keystroke {
    Keystroke::parse(Box::leak(key.to_owned().into_boxed_str())).unwrap()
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

    fn drawn(&mut self, selector: &str) -> bool {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx.debug_bounds(s).is_some()
    }

    fn center(&mut self, selector: &str) -> gpui::Point<gpui::Pixels> {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"))
            .center()
    }

    fn click(&mut self, selector: &str) {
        let at = self.center(selector);
        self.cx.simulate_click(at, Modifiers::none());
        self.settle();
    }

    fn right_click(&mut self, selector: &str) {
        let at = self.center(selector);
        let none = Modifiers::none();
        self.cx.simulate_mouse_down(at, MouseButton::Right, none);
        self.cx.simulate_mouse_up(at, MouseButton::Right, none);
        self.settle();
    }

    fn down(&mut self, key: &str, is_held: bool) {
        self.cx.simulate_event(KeyDownEvent {
            keystroke: key_of(key),
            is_held,
            prefer_character_input: false,
        });
        self.settle();
    }

    fn up(&mut self, key: &str) {
        let keystroke = key_of(key);
        self.cx.simulate_event(KeyUpEvent { keystroke });
        self.settle();
    }

    fn press(&mut self, key: &str) {
        self.down(key, false);
        self.up(key);
    }

    fn type_text(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.settle();
    }

    fn page<T>(&mut self, f: impl FnOnce(&GitPage) -> T) -> T {
        let screen = self.screen.clone();
        self.cx
            .read(|cx| f(screen.read(cx).page().expect("a mounted page")))
    }

    fn focus_page(&mut self) {
        let screen = self.screen.clone();
        self.cx
            .update(|window, cx| screen.update(cx, |s, cx| s.focus_root(window, cx)));
        self.settle();
    }

    fn typing(&mut self) -> bool {
        self.cx
            .update(|window, _| window.context_stack().iter().any(|c| c.contains("Input")))
    }

    /// The requests that change a file.
    fn stages(&self) -> Vec<Call> {
        let mut calls = self.data.calls();
        calls.retain(|c| matches!(c, Call::Stage { .. }));
        calls
    }

    fn seen(&mut self) -> Seen {
        let (selected, question) = self.page(|p| {
            (
                p.selected.as_ref().map(|s| s.path.clone()),
                p.question.as_ref().map(|q| (q.id, q.message.clone())),
            )
        });
        let mut links = self.events.lock().unwrap().clone();
        links.retain(|e| matches!(e, GitEvent::Navigate(_)));
        let links = links.len();
        (selected, question, links, self.stages())
    }
}

/// The keys bound for the whole page, from the keymap: all of them, and
/// those with no Cmd, Ctrl or Option.
fn page_keys(app: &mut TestAppContext) -> (Vec<String>, Vec<String>) {
    app.update(|cx| {
        let os = cx.platform_info().os;
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        let keys: Vec<Keystroke> = keymap
            .bindings()
            .filter(|b| b.predicate().is_some_and(|p| p.to_string() == CONTEXT))
            .map(|b| b.keystrokes()[0].inner().clone())
            .collect();
        let name = |k: &Keystroke| k.unparse(os);
        let plain = |k: &&Keystroke| {
            let m = k.modifiers;
            !m.platform && !m.control && !m.alt
        };
        (
            keys.iter().map(name).collect(),
            keys.iter().filter(plain).map(name).collect(),
        )
    })
}

/// A new key of the page's shows up here, and is then pressed on every
/// surface below.
#[test]
fn the_page_s_keys() {
    let mut app = app();
    let (mut all, plain) = page_keys(&mut app);
    assert_eq!(
        plain,
        ["down", "up", "delete", "backspace", "escape", "f4"],
        "the plain ones"
    );
    all.retain(|k| !plain.contains(k));
    // Rollback's chord, and Copy's two (Ctrl+C as the browser has it).
    assert_eq!(all.len(), 3, "{all:?}");
}

/// None of them opens a question, moves the selection, follows a link or
/// sends anything from a text field, an editor (read-only ones too), the
/// console, or behind anything open over the page. Escape is the exception:
/// it closes what is open, from anywhere.
#[test]
fn no_page_key_leaks() {
    type Set = fn(&mut Ui);
    // Its name, whether the file is read-only, whether the focus is in a
    // text field, and how to get there.
    let surfaces: [(&str, bool, bool, Set); 14] = [
        ("empty commit message", false, true, |ui| {
            ui.click("commit-message")
        }),
        ("start of the commit message", false, true, |ui| {
            ui.click("commit-message");
            ui.type_text("fix: x");
            ui.press("cmd-up");
        }),
        ("console", false, true, |ui| {
            ui.click("git-console-toggle");
            ui.click("git-console-prompt-input");
        }),
        ("branch search", false, true, |ui| {
            ui.click("branch-switcher-button")
        }),
        ("editor's start", false, true, |ui| {
            ui.click("git-file-editor-textarea");
            ui.press("cmd-up");
        }),
        ("editor's old side", false, true, |ui| {
            ui.click("git-file-editor-readonly");
            ui.press("cmd-up");
        }),
        ("a read-only file", true, true, |ui| {
            ui.click("git-file-editor-textarea");
            ui.press("cmd-up");
        }),
        ("a read-only file's old side", true, true, |ui| {
            ui.click("git-file-editor-readonly");
            ui.press("cmd-up");
        }),
        ("a question", false, false, |ui| {
            ui.press("delete");
            assert!(ui.drawn("git-question"));
        }),
        ("behind a question", false, false, |ui| {
            ui.press("delete");
            ui.focus_page();
            assert!(ui.drawn("git-question"));
        }),
        ("behind the branch prompt", false, false, |ui| {
            ui.click("branch-switcher-button");
            ui.click("branch-switcher-new");
            ui.focus_page();
            assert!(ui.drawn("git-prompt"));
        }),
        ("behind the branch list", false, false, |ui| {
            ui.click("branch-switcher-button");
            ui.focus_page();
            assert!(ui.drawn("branch-switcher-popover"));
        }),
        ("the row menu", false, false, |ui| {
            ui.right_click(&row());
            assert!(ui.drawn("change-context-menu"));
        }),
        ("the view options", false, false, |ui| {
            ui.click("changes-view-options");
            assert!(ui.drawn("changes-group-by-directory"));
        }),
    ];
    let mut app = app();
    let (keys, _) = page_keys(&mut app);
    let mut leaks = Vec::new();
    for (name, read_only, typing, set) in surfaces {
        let mut kept = None;
        for key in keys.iter().filter(|k| *k != "escape") {
            let mut ui = kept.take().unwrap_or_else(|| {
                let mut ui = open(&mut app, read_only);
                set(&mut ui);
                ui
            });
            assert_eq!(ui.typing(), typing, "{name}");
            let before = ui.seen();
            assert_eq!(before.0.as_deref(), Some(LIST), "{name}");
            ui.press(key);
            if ui.seen() != before {
                leaks.push(format!("{key} in {name}"));
            } else if !typing {
                // (In a field the key may have moved the caret.)
                kept = Some(ui);
            }
        }
    }
    assert_eq!(leaks, [""; 0]);
}

/// All of them work from the change list.
#[test]
fn every_page_key_works_from_the_list() {
    let mut app = app();
    let (keys, _) = page_keys(&mut app);
    let copies = ["cmd-c", "ctrl-c"];
    assert!(
        copies.iter().all(|c| keys.iter().any(|k| k == c)),
        "{keys:?}"
    );
    for key in keys
        .iter()
        .filter(|k| *k != "escape" && !copies.contains(&k.as_str()))
    {
        let mut ui = open(&mut app, false);
        let before = ui.seen();
        ui.press(key);
        let after = ui.seen();
        let question = after.1.clone().map(|q| q.1).unwrap_or_default();
        match key.as_str() {
            "up" | "down" => assert_ne!(after.0, before.0, "{key}"),
            "delete" | "backspace" => assert!(question.starts_with("Delete "), "{key}"),
            "f4" => assert_eq!(after.2, before.2 + 1),
            _ => assert!(question.starts_with("Rollback "), "{key}"),
        }
    }
    // Escape, from the branch search.
    let mut ui = open(&mut app, false);
    ui.click("branch-switcher-button");
    ui.press("escape");
    assert!(!ui.drawn("branch-switcher-popover"));
}

/// Enter held on the row menu's "Delete…" and "Rollback…" opens the question
/// and doesn't answer it (GF345); so does Space, the menu's other key.
#[test]
fn a_key_held_on_the_menu_doesn_t_answer_its_question() {
    let items = [
        ("change-menu-delete", StageOp::Remove),
        ("change-menu-rollback", StageOp::Discard),
    ];
    for (item, op) in items {
        for key in ["enter", "space"] {
            let mut app = app();
            let mut ui = open(&mut app, false);
            ui.right_click(&row());
            let at = ui.page(|p| {
                p.menu_items()
                    .iter()
                    .position(|i| matches!(i, MenuItem::Item(i) if i.test_id == item))
            });
            for _ in 0..20 {
                if ui.page(|p| p.menu.as_ref().and_then(|m| m.focus)) == at {
                    break;
                }
                ui.press("down");
            }
            ui.down(key, false);
            assert!(ui.drawn("git-question"), "{item}: asked on {key}");
            ui.down(key, true);
            ui.down(key, false);
            ui.up(key);
            assert!(ui.drawn("git-question"), "{item}: still asked");
            assert_eq!(ui.stages(), []);
            ui.press(key);
            assert!(!ui.drawn("git-question"));
            let paths = vec![LIST.to_owned()];
            assert_eq!(ui.stages(), [Call::Stage { paths, op }]);
        }
    }
}

/// GF33: Cmd/Ctrl+C on the list copies the selected file's path, and its row
/// says "Copied" for 1.2 seconds, as the web list does.
#[test]
fn copy_on_the_list_copies_the_file_s_path() {
    for key in ["cmd-c", "ctrl-c"] {
        let mut app = app();
        let mut ui = open(&mut app, false);
        let marker = format!("change-copied-worktree-{LIST}");
        assert!(!ui.drawn(&marker));
        ui.press(key);
        let copied = ui.cx.read_from_clipboard().and_then(|c| c.text());
        assert_eq!(copied.as_deref(), Some(LIST), "{key}");
        assert!(ui.drawn(&marker));
        let ms = std::time::Duration::from_millis;
        ui.cx.executor().advance_clock(ms(1_100));
        ui.settle();
        assert!(ui.drawn(&marker));
        ui.cx.executor().advance_clock(ms(200));
        ui.settle();
        assert!(!ui.drawn(&marker));
    }
}

/// In the commit message it copies the text selected there.
#[test]
fn copy_in_a_text_field_is_the_field_s() {
    let mut app = app();
    let mut ui = open(&mut app, false);
    ui.click("commit-message");
    ui.type_text("fix: x");
    ui.press("cmd-a");
    ui.press("cmd-c");
    let copied = ui.cx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(copied.as_deref(), Some("fix: x"));
}
