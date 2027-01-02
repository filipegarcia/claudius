//! U12b's parts of the Git page in a headless window (`TestAppContext`,
//! CoreText) over the fixture: the change's context menu, the console, the
//! file editor, the Unified / Split toggle, the toggles kept in the host's
//! store across a remount, and the file window. macOS (CoreText).

#![cfg(target_os = "macos")]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use claudius_git::changes::{DiffMode, DiffSelection};
use claudius_git::console::ConsoleStatus;
use claudius_git::data::{GitData, StageOp};
use claudius_git::fixture::{Call, FixtureGitData};
use claudius_git::menu;
use claudius_git::page::{Busy, GitPage, Scope};
use claudius_git::types::{DiffPayload, ShellOut};
use claudius_git::view::{GitEvent, GitScreen};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AnyWindowHandle, AppContext as _, Entity, Modifiers, MouseButton, Point, TestAppContext,
    TestDispatcher, VisualTestContext, WindowOptions, point, px, size,
};
use gpui_apple::AppleTextSystem;

const WS: &str = "wks_3f2a9c81d0e4";
const PAGE: &str = "app/[workspaceId]/git/page.tsx";
const LIST: &str = "components/git/ChangesList.tsx";
const VIEWER: &str = "components/git/DiffViewer.tsx";
const POLL: &str = "lib/client/git-poll.ts";
const GONE: &str = "docs/old-notes.md";

type Store = Arc<Mutex<HashMap<String, String>>>;

struct Ui {
    screen: Entity<GitScreen>,
    data: FixtureGitData,
    events: Arc<Mutex<Vec<GitEvent>>>,
    store: Store,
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

fn scope() -> Scope {
    Scope {
        id: WS.into(),
        name: "claudius".into(),
        root_path: "/Users/demo/src/claudius".into(),
        commit_prefix: None,
    }
}

fn open(app: &mut TestAppContext) -> Ui {
    let data = FixtureGitData::demo();
    open_with(app, data, Store::default())
}

/// The page over `data`, its toggles read from (and written to) `store`, as
/// the shell's `set_git_data` wires its LocalStore.
fn open_with(app: &mut TestAppContext, data: FixtureGitData, store: Store) -> Ui {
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
    let (sink, kept) = (events.clone(), store.clone());
    cx.update(|_, cx| {
        let read = store.lock().unwrap().clone();
        screen.update(cx, |s, _| s.load_prefs(|k| read.get(k).cloned()));
        cx.subscribe(&screen, move |_, ev: &GitEvent, _| {
            if let GitEvent::Store { key, value } = ev {
                kept.lock().unwrap().insert(key.clone(), value.clone());
            }
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| s.sync(Some(scope()), ThemeName::Dark, cx));
    });
    let mut ui = Ui {
        screen,
        data,
        events,
        store,
        cx,
    };
    ui.settle();
    ui
}

fn settle_window(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

fn leak(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

impl Ui {
    fn settle(&mut self) {
        settle_window(&mut self.cx);
    }

    fn drawn(&mut self, selector: &str) -> bool {
        self.cx.debug_bounds(leak(selector)).is_some()
    }

    fn center(&mut self, selector: &str) -> Point<gpui::Pixels> {
        self.cx
            .debug_bounds(leak(selector))
            .unwrap_or_else(|| panic!("{selector} isn't on screen"))
            .center()
    }

    fn click(&mut self, selector: &str) {
        let at = self.center(selector);
        self.cx.simulate_click(at, Modifiers::none());
        self.settle();
    }

    fn right_click(&mut self, selector: &str) -> Point<gpui::Pixels> {
        let at = self.center(selector);
        self.right_click_at(at);
        at
    }

    fn right_click_at(&mut self, at: Point<gpui::Pixels>) {
        self.cx
            .simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        self.cx
            .simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        self.settle();
    }

    fn keys(&mut self, keystrokes: &str) {
        self.cx.simulate_keystrokes(keystrokes);
        self.settle();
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

    fn events(&self) -> Vec<GitEvent> {
        self.events.lock().unwrap().clone()
    }

    fn clipboard(&mut self) -> Option<String> {
        self.cx.read_from_clipboard().and_then(|c| c.text())
    }

    /// The menu of `row`, then a click on its `item`.
    fn menu(&mut self, row: &str, item: &str) {
        self.right_click(row);
        assert!(self.drawn("change-context-menu"), "{row}'s menu");
        self.click(item);
    }

    fn remount(&mut self) {
        let screen = self.screen.clone();
        self.cx.update(|_, cx| {
            screen.update(cx, |s, cx| {
                s.sync(None, ThemeName::Dark, cx);
                s.sync(Some(scope()), ThemeName::Dark, cx);
            })
        });
        self.settle();
    }
}

fn row(mode: &str, path: &str) -> String {
    format!("change-row-{mode}-{path}")
}

// ---- the context menu (ChangeContextMenu.tsx) ------------------------------

#[test]
fn the_menu_opens_at_the_pointer_selects_the_row_and_closes() {
    let mut app = app();
    let mut ui = open(&mut app);
    let at = ui.right_click(&row("worktree", LIST));
    assert!(ui.drawn("change-context-menu"));
    // The row is selected (ChangesList.tsx:447) and the host told.
    let sel = ui.page(|p| p.selected.clone().unwrap());
    assert_eq!((sel.path.as_str(), sel.mode), (LIST, DiffMode::Worktree));
    assert!(ui.events().iter().any(|e| matches!(
        e,
        GitEvent::ContextMenu { path, mode: DiffMode::Worktree, .. } if path == LIST
    )));
    // At the pointer (ChangeContextMenu.tsx:345, the window is big enough).
    let b = ui.cx.debug_bounds("change-context-menu").unwrap();
    assert_eq!(
        (b.origin.x, b.origin.y),
        (px(f32::from(at.x).round()), px(f32::from(at.y).round()))
    );
    assert_eq!(b.size.width, px(288.));
    // The first item has the focus; Escape closes it.
    assert_eq!(ui.page(|p| p.menu.as_ref().unwrap().focus), Some(0));
    ui.keys("escape");
    assert!(!ui.drawn("change-context-menu"));
    // A press outside closes it too; a right press elsewhere moves it.
    ui.right_click(&row("worktree", LIST));
    ui.click("diff-mode-label");
    assert!(!ui.drawn("change-context-menu"));
    ui.right_click(&row("worktree", LIST));
    ui.right_click(&row("untracked", POLL));
    assert!(ui.drawn("change-context-menu"));
    assert_eq!(
        ui.page(|p| p.menu.as_ref().unwrap().file.path.clone()),
        POLL
    );
    // A right press off the rows closes it (ChangeContextMenu.tsx:362
    // listens to every `mousedown`).
    let off = ui.center("diff-mode-label");
    ui.right_click_at(off);
    assert!(!ui.drawn("change-context-menu"));
}

#[test]
fn the_menu_stays_inside_the_window() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.cx.simulate_resize(size(px(1000.), px(500.)));
    ui.settle();
    let at = ui.center(&row("worktree", LIST));
    // Far right, low: clamped to 8 px from the right and bottom edges with
    // the panel's real height (ChangeContextMenu.tsx:356).
    let far = point(px(990.), at.y.max(px(300.)));
    ui.cx
        .simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    ui.cx
        .simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    ui.settle();
    let (x, y, items) = ui.page(|p| {
        let m = p.menu.as_ref().unwrap();
        (m.x, m.y, p.menu_items())
    });
    let h = menu::panel_height(&items);
    let want = menu::clamp(x, y, 288., h, 1000., 500.);
    let b = ui.cx.debug_bounds("change-context-menu").unwrap();
    assert_eq!(b.size.height, px(h as f32), "the panel's drawn height");
    assert_eq!(
        (
            f64::from(f32::from(b.origin.x)),
            f64::from(f32::from(b.origin.y))
        ),
        want
    );
    ui.keys("escape");
    // From a point near the corner: both edges.
    ui.cx.update(|_, cx| {
        let screen = ui.screen.clone();
        screen.update(cx, |s, cx| {
            s.act(
                |p| {
                    p.open_menu(
                        LIST,
                        DiffMode::Worktree,
                        f64::from(f32::from(far.x)),
                        480.,
                        1000.,
                        500.,
                    );
                    Vec::new()
                },
                cx,
            )
        });
    });
    ui.settle();
    let b = ui.cx.debug_bounds("change-context-menu").unwrap();
    assert_eq!(
        (f32::from(b.origin.x), f32::from(b.origin.y)),
        (1000. - 288. - 8., (500. - h - 8.) as f32)
    );
}

#[test]
fn each_menu_item_runs_its_action() {
    let mut app = app();
    let mut ui = open(&mut app);
    let worktree = row("worktree", LIST);

    // Copy Path: the clipboard (page.tsx:829).
    ui.menu(&worktree, "change-menu-copy-path");
    assert!(!ui.drawn("change-context-menu"), "an item closes the menu");
    assert_eq!(ui.clipboard().as_deref(), Some(LIST));

    // Reveal: the reveal route with the repo path.
    ui.right_click(&worktree);
    ui.data.clear_calls();
    ui.click("change-menu-reveal");
    assert_eq!(ui.data.actions(), vec![Call::Reveal { path: LIST.into() }]);

    // Refresh: git status again.
    ui.right_click(&worktree);
    ui.data.clear_calls();
    ui.click("change-menu-refresh");
    assert_eq!(ui.data.calls(), vec![Call::PrStatus, Call::Status]);

    // Jump to Source: the Files page on the file.
    ui.menu(&worktree, "change-menu-jump");
    let url = format!("/{WS}/files?path=components%2Fgit%2FChangesList.tsx");
    assert!(ui.events().contains(&GitEvent::Navigate(url)));

    // Show Diff: the row's selection.
    ui.menu(&row("staged", PAGE), "change-menu-show-diff");
    let sel = ui.page(|p| p.selected.clone().unwrap());
    assert_eq!((sel.path.as_str(), sel.mode), (PAGE, DiffMode::Staged));

    // Commit File…: only this file checked.
    ui.click(&format!("change-check-worktree-{VIEWER}"));
    ui.menu(&worktree, "change-menu-commit");
    assert_eq!(
        ui.page(|p| p.checked.paths().to_vec()),
        vec![LIST.to_owned()]
    );

    // Rollback… and Delete… ask first.
    ui.menu(&worktree, "change-menu-rollback");
    assert!(ui.drawn("git-question"));
    ui.click("git-question-cancel");
    ui.menu(&worktree, "change-menu-delete");
    assert!(ui.drawn("git-question"));
    ui.click("git-question-cancel");

    // Add to VCS on an unversioned row; Git › Add / Unstage.
    ui.right_click(&row("untracked", POLL));
    ui.data.clear_calls();
    ui.click("change-menu-add");
    assert_eq!(
        ui.data.actions()[0],
        Call::Stage {
            paths: vec![POLL.into()],
            op: StageOp::Stage
        }
    );
    ui.right_click(&worktree);
    ui.data.clear_calls();
    ui.click("change-menu-git");
    assert!(ui.drawn("change-context-submenu"));
    ui.click("change-menu-git-add");
    assert_eq!(
        ui.data.actions()[0],
        Call::Stage {
            paths: vec![LIST.into()],
            op: StageOp::Stage
        }
    );
    ui.right_click(&row("staged", PAGE));
    ui.data.clear_calls();
    ui.click("change-menu-git");
    ui.click("change-menu-git-unstage");
    assert_eq!(
        ui.data.actions()[0],
        Call::Stage {
            paths: vec![PAGE.into()],
            op: StageOp::Unstage
        }
    );

    // Git › Show History: `git log --follow` in the opened console (the
    // unstaged file is all in the worktree group now).
    ui.right_click(&row("worktree", PAGE));
    ui.data.clear_calls();
    ui.click("change-menu-git");
    ui.click("change-menu-git-history");
    assert_eq!(
        ui.data.actions(),
        vec![Call::Shell {
            command: menu::history_command(PAGE)
        }]
    );
    assert!(ui.page(|p| p.console.open));
    assert!(ui.drawn("git-console-open"));

    // Shelve Changes…: asks, then `git stash push` through the console.
    ui.right_click(&row("worktree", VIEWER));
    ui.data.clear_calls();
    ui.click("change-menu-shelve");
    assert!(ui.drawn("git-question"));
    ui.click("git-question-ok");
    assert_eq!(
        ui.data.actions()[0],
        Call::Shell {
            // page.tsx:840.
            command: format!(
                "git stash push -m {} -- {}",
                menu::sh_quote(&format!("Shelved {VIEWER}")),
                menu::sh_quote(&format!(":(top,literal){VIEWER}"))
            )
        }
    );
}

#[test]
fn the_patch_items_copy_or_save_the_diff() {
    let mut app = app();
    let mut ui = open(&mut app);
    let diff = futures::executor::block_on(ui.data.diff(WS, PAGE, DiffMode::Staged)).unwrap();
    ui.data.clear_calls();
    ui.menu(&row("staged", PAGE), "change-menu-copy-patch");
    assert!(ui.data.actions().contains(&Call::Diff {
        path: PAGE.into(),
        mode: DiffMode::Staged
    }));
    let want = menu::patch_text(PAGE, DiffMode::Staged, &diff).unwrap();
    assert_eq!(ui.clipboard(), Some(want.clone()));
    assert_eq!(
        ui.page(|p| p
            .console
            .entries
            .last()
            .map(|e| (e.status, e.command.clone()))),
        Some((ConsoleStatus::Info, "copy patch".into()))
    );
    // Create Patch…: the save dialog, then the file.
    ui.menu(&row("staged", PAGE), "change-menu-create-patch");
    assert!(ui.cx.did_prompt_for_new_path());
    let out = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("u12b-page.patch");
    let _ = std::fs::remove_file(&out);
    let target = out.clone();
    ui.cx.simulate_new_path_selection(move |_| Some(target));
    ui.settle();
    assert_eq!(std::fs::read_to_string(&out).unwrap(), want);
    let _ = std::fs::remove_file(&out);
    let logged = |ui: &mut Ui| ui.page(|p| p.console.entries.len());
    let count = logged(&mut ui);
    // Cancelled, nothing was saved and the console says nothing (GF186).
    ui.menu(&row("staged", PAGE), "change-menu-create-patch");
    ui.cx.simulate_new_path_selection(|_| None);
    ui.settle();
    assert_eq!(logged(&mut ui), count);
    // One that can't be written says so (GF877).
    ui.menu(&row("staged", PAGE), "change-menu-create-patch");
    let nowhere = out.join("no/such/folder.patch");
    ui.cx.simulate_new_path_selection(move |_| Some(nowhere));
    ui.settle();
    let said = ui.page(|p| p.op_error.clone()).unwrap_or_default();
    assert!(said.starts_with("Couldn't save the patch:"), "{said}");
    assert_eq!(logged(&mut ui), count, "not \"Saved\"");
    // A binary diff can't be a patch: the error banner says why.
    ui.data.put_diff_payload(
        VIEWER,
        DiffMode::Worktree,
        DiffPayload {
            diff: String::new(),
            binary: true,
        },
    );
    ui.menu(&row("worktree", VIEWER), "change-menu-copy-patch");
    assert!(
        ui.page(|p| p.op_error.clone())
            .is_some_and(|e| e.contains("binary"))
    );
}

#[test]
fn the_disabled_items_do_nothing() {
    let mut app = app();
    let mut ui = open(&mut app);
    // An unversioned row: no Rollback, no History.
    ui.right_click(&row("untracked", POLL));
    ui.data.clear_calls();
    ui.click("change-menu-rollback");
    assert!(
        ui.drawn("change-context-menu"),
        "a disabled item keeps the menu"
    );
    assert!(!ui.drawn("git-question"));
    // A file gone from disk: no Jump to Source.
    ui.keys("escape");
    ui.right_click(&row("worktree", GONE));
    ui.data.clear_calls();
    let before = ui.events().len();
    ui.click("change-menu-jump");
    assert!(ui.drawn("change-context-menu"));
    assert!(
        !ui.events()[before..]
            .iter()
            .any(|e| matches!(e, GitEvent::Navigate(_)))
    );
    assert!(ui.data.actions().is_empty());
}

#[test]
fn the_git_submenu_closes_when_the_pointer_leaves_it() {
    // ChangeContextMenu.tsx:473-478: the trigger's wrapper (the row and the
    // submenu panel) opens it on enter and closes it on leave.
    let mut app = app();
    let mut ui = open(&mut app);
    ui.right_click(&row("worktree", LIST));
    let sub_open = |ui: &mut Ui| ui.page(|p| p.menu.as_ref().is_some_and(|m| m.sub_open));
    let hover = |ui: &mut Ui, at: Point<gpui::Pixels>| {
        ui.cx.simulate_mouse_move(at, None, Modifiers::none());
        ui.settle();
    };
    let trigger = ui.center("change-menu-git");
    hover(&mut ui, trigger);
    assert!(sub_open(&mut ui));
    assert!(ui.drawn("change-context-submenu"));
    // Into the submenu: still open.
    let add = ui.center("change-menu-git-add");
    hover(&mut ui, add);
    assert!(sub_open(&mut ui));
    // Out of both, onto the page: closed (the menu stays).
    let away = ui.center("diff-mode-label");
    hover(&mut ui, away);
    assert!(!sub_open(&mut ui));
    assert!(ui.drawn("change-context-menu"));
    // Opened from the keyboard with the pointer elsewhere, a move that
    // never entered it leaves it open.
    ui.keys("end");
    ui.keys("right");
    assert!(sub_open(&mut ui));
    let elsewhere = ui.center(&row("worktree", VIEWER));
    hover(&mut ui, elsewhere);
    assert!(sub_open(&mut ui));
}

#[test]
fn the_keys_walk_the_menu_and_its_submenu() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.right_click(&row("worktree", LIST));
    // ↑ from the first wraps to the Git trigger; → opens it; ↓ ↓ (Add,
    // then Show History: Unstage is disabled); Enter runs it.
    ui.keys("up");
    let items = ui.page(|p| p.menu_items());
    let git = items.len() - 1;
    assert_eq!(ui.page(|p| p.menu.as_ref().unwrap().focus), Some(git));
    ui.keys("right");
    assert!(ui.drawn("change-context-submenu"));
    assert_eq!(ui.page(|p| p.menu.as_ref().unwrap().sub_focus), Some(0));
    ui.keys("down");
    assert_eq!(ui.page(|p| p.menu.as_ref().unwrap().sub_focus), Some(3));
    // ← back to the panel; → and Enter on Add stages.
    ui.keys("left");
    assert!(!ui.page(|p| p.menu.as_ref().unwrap().sub_open));
    ui.keys("right");
    ui.data.clear_calls();
    ui.keys("enter");
    assert_eq!(
        ui.data.actions()[0],
        Call::Stage {
            paths: vec![LIST.into()],
            op: StageOp::Stage
        }
    );
    assert!(!ui.drawn("change-context-menu"));
    // Home / End, then Enter on Refresh-from-the-end's neighbour.
    ui.right_click(&row("worktree", VIEWER));
    ui.keys("end");
    assert_eq!(ui.page(|p| p.menu.as_ref().unwrap().focus), Some(git));
    ui.keys("home");
    assert_eq!(ui.page(|p| p.menu.as_ref().unwrap().focus), Some(0));
}

#[test]
fn delete_in_the_open_menu_doesnt_delete_the_row() {
    // page.tsx:758: a focused menu item is not "the selected file".
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click(&row("worktree", LIST));
    ui.right_click(&row("worktree", LIST));
    assert!(ui.drawn("change-context-menu"));
    ui.keys("backspace");
    assert!(!ui.drawn("git-question"));
    assert!(ui.page(|p| p.question.is_none()));
    // Closed, the key asks to delete the selection again.
    ui.keys("escape");
    assert!(!ui.drawn("change-context-menu"));
    ui.keys("backspace");
    assert!(ui.drawn("git-question"));
}

#[test]
fn f4_and_the_rollback_chord_act_on_the_selection() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click(&row("worktree", GONE));
    ui.click(&row("worktree", LIST));
    ui.keys("f4");
    let url = format!("/{WS}/files?path=components%2Fgit%2FChangesList.tsx");
    assert!(ui.events().contains(&GitEvent::Navigate(url)));
    ui.keys("alt-cmd-z");
    assert!(ui.drawn("git-question"));
    ui.click("git-question-cancel");
    // Not while typing: F4 in the console's prompt does nothing.
    ui.click("git-console-toggle");
    ui.click("git-console-prompt-input");
    let before = ui.events().len();
    ui.keys("f4");
    assert!(
        !ui.events()[before..]
            .iter()
            .any(|e| matches!(e, GitEvent::Navigate(_)))
    );
}

// ---- the console (GitConsole.tsx) -------------------------------------------

#[test]
fn the_console_runs_a_command_and_keeps_its_history() {
    let mut app = app();
    let mut ui = open(&mut app);
    assert!(ui.drawn("git-console"));
    assert!(!ui.drawn("git-console-open"));
    ui.click("git-console-toggle");
    assert!(ui.drawn("git-console-open"));
    assert!(ui.drawn("git-console-prompt"));
    ui.click("git-console-prompt-input");
    ui.type_text("  git status -sb ");
    ui.data.clear_calls();
    ui.keys("enter");
    // Trimmed to the shell route; not mutating, so no refresh.
    assert_eq!(
        ui.data.actions(),
        vec![Call::Shell {
            command: "git status -sb".into()
        }]
    );
    assert!(!ui.data.calls().contains(&Call::Status));
    let (command, status, output) = ui.page(|p| {
        let e = p.console.entries.last().unwrap();
        (e.command.clone(), e.status, e.output.clone())
    });
    assert_eq!(command, "git status -sb");
    assert_eq!(status, ConsoleStatus::Ok);
    assert!(
        output.starts_with("## feat/4715-add-search-filter"),
        "{output}"
    );
    assert!(ui.drawn("git-console-entry-0"));
    assert_eq!(ui.page(|p| p.console.prompt.input.clone()), "");
    // ↑ recalls it, ↓ returns to the (empty) draft.
    ui.keys("up");
    assert_eq!(
        ui.page(|p| p.console.prompt.input.clone()),
        "git status -sb"
    );
    ui.keys("down");
    assert_eq!(ui.page(|p| p.console.prompt.input.clone()), "");
    // A failing command: an error entry, the badge, the copy button.
    ui.data.answer_shell(
        "ls nope",
        ShellOut {
            stdout: String::new(),
            stderr: "ls: nope: No such file or directory\n".into(),
            truncated: false,
            exit_code: Some(serde_json::json!(1)),
            signal: None,
        },
    );
    ui.type_text("ls nope");
    ui.keys("enter");
    assert_eq!(
        ui.page(|p| p
            .console
            .entries
            .last()
            .map(|e| (e.status, e.output.clone()))),
        Some((
            ConsoleStatus::Error,
            "ls: nope: No such file or directory".into()
        ))
    );
    assert!(ui.drawn("git-console-errors"));
    ui.click("git-console-copy-errors");
    assert!(
        ui.clipboard()
            .unwrap()
            .ends_with("ls nope\nls: nope: No such file or directory")
    );
    // Clear empties it; Hide folds it.
    ui.click("git-console-clear");
    assert!(ui.page(|p| p.console.entries.is_empty()));
    ui.click("git-console-hide");
    assert!(!ui.drawn("git-console-open"));
}

#[test]
fn a_mutating_command_refreshes_the_status() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click("git-console-toggle");
    ui.click("git-console-prompt-input");
    ui.type_text("git commit -am wip");
    ui.data.clear_calls();
    ui.keys("enter");
    // page.tsx:1009: the refresh after the shell's answer.
    assert_eq!(
        ui.data.calls(),
        vec![
            Call::Shell {
                command: "git commit -am wip".into()
            },
            Call::PrStatus,
            Call::Status
        ]
    );
    assert_eq!(
        ui.page(|p| p.console.entries.last().map(|e| e.output.clone())),
        Some("(no output)".into())
    );
}

// ---- the editor (FileEditor.tsx) ---------------------------------------------

#[test]
fn the_editor_loads_edits_and_saves() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.data.put_file(LIST, "alpha\nbeta\n");
    ui.data.put_shown(LIST, "", "alpha\n");
    ui.data
        .put_diff(LIST, DiffMode::Worktree, "@@ -1,1 +1,2 @@\n alpha\n+beta\n");
    ui.click(&row("worktree", LIST));
    assert!(ui.drawn("git-file-editor"));
    assert!(ui.drawn("git-file-editor-textarea"));
    // Split by default: the index on the left, read-only.
    assert!(ui.drawn("git-file-editor-readonly"));
    let screen = ui.screen.clone();
    let texts = ui.cx.read(|cx| {
        let s = screen.read(cx);
        (s.editor_text(cx), s.old_text(cx))
    });
    assert_eq!(
        texts,
        (Some("alpha\nbeta\n".into()), Some("alpha\n".into()))
    );
    // The added line's stripe: line 2 ("beta\n").
    let marks = ui.cx.read(|cx| screen.read(cx).editor_marks(cx).unwrap());
    assert_eq!(marks[0], vec![6..11]);
    assert_eq!(marks[1], vec![6..11]);
    assert!(ui.drawn("git-file-editor-added"));
    assert!(!ui.drawn("git-file-editor-removed"));
    // Typing makes it dirty; ⌘S writes it.
    ui.click("git-file-editor-textarea");
    ui.keys("cmd-end");
    ui.type_text("gamma\n");
    assert!(ui.page(|p| p.editor.as_ref().unwrap().dirty()));
    assert!(ui.drawn("git-file-editor-state"));
    ui.data.clear_calls();
    ui.keys("cmd-s");
    assert_eq!(
        ui.data.calls()[0],
        Call::SaveFile {
            path: LIST.into(),
            text: "alpha\nbeta\ngamma\n".into()
        }
    );
    // Ctrl+S saves too (FileEditor.tsx:673 `metaKey || ctrlKey`).
    ui.type_text("delta\n");
    ui.data.clear_calls();
    ui.keys("ctrl-s");
    assert_eq!(
        ui.data.calls()[0],
        Call::SaveFile {
            path: LIST.into(),
            text: "alpha\nbeta\ngamma\ndelta\n".into()
        }
    );
    // Then the status (onSaved → refresh) and "✓ written" for 1.2 s.
    assert!(ui.data.calls().contains(&Call::Status));
    assert!(!ui.page(|p| p.editor.as_ref().unwrap().dirty()));
    assert!(ui.drawn("git-file-editor-written"));
    ui.cx
        .executor()
        .advance_clock(std::time::Duration::from_millis(1300));
    ui.settle();
    assert!(!ui.drawn("git-file-editor-written"));
}

#[test]
fn the_split_old_side_marks_the_removed_lines() {
    // FileEditor.tsx:799: the left pane fills `removedLines` red, its
    // minimap marks them; the marks follow the diff even when the old side
    // answered first.
    let mut app = app();
    let mut ui = open(&mut app);
    ui.data.put_file(LIST, "alpha\ngamma\n");
    ui.data.put_shown(LIST, "", "alpha\nbeta\n");
    ui.data.put_diff(
        LIST,
        DiffMode::Worktree,
        "@@ -1,2 +1,2 @@\n alpha\n-beta\n+gamma\n",
    );
    ui.click(&row("worktree", LIST));
    assert!(ui.drawn("git-file-editor-readonly"));
    assert!(ui.drawn("git-file-editor-removed"));
    let screen = ui.screen.clone();
    let old = ui.cx.read(|cx| screen.read(cx).old_marks(cx).unwrap());
    // Line 2 ("beta\n"), on the stripes and on the ruler.
    let line_2 = 6..11;
    assert_eq!(old[0], std::slice::from_ref(&line_2));
    assert_eq!(old[1], std::slice::from_ref(&line_2));
    let new = ui.cx.read(|cx| screen.read(cx).editor_marks(cx).unwrap());
    assert_eq!(new[0], vec![6..12]);
}

#[test]
fn the_split_sides_scroll_together_line_for_line() {
    // FileEditor.tsx:576-631: scrolling one side puts the other at the
    // diff's matching line (`buildLineMap`), both ways.
    let mut app = app();
    let mut ui = open(&mut app);
    let old: String = (1..=200).map(|n| format!("line {n}\n")).collect();
    let added: String = (1..=10).map(|n| format!("new {n}\n")).collect();
    let new = old.replacen("line 50\n", &format!("line 50\n{added}"), 1);
    let hunk: String = std::iter::once(" line 50\n".to_owned())
        .chain((1..=10).map(|n| format!("+new {n}\n")))
        .chain(std::iter::once(" line 51\n".to_owned()))
        .collect();
    ui.data.put_file(LIST, &new);
    ui.data.put_shown(LIST, "", &old);
    ui.data.put_diff(
        LIST,
        DiffMode::Worktree,
        &format!("@@ -50,2 +50,12 @@\n{hunk}"),
    );
    ui.click(&row("worktree", LIST));
    assert!(ui.drawn("git-file-editor-readonly"));
    let screen = ui.screen.clone();
    let line_h = ui
        .cx
        .read(|cx| screen.read(cx).split_line_height(cx))
        .expect("laid out");
    let tops = |ui: &mut Ui| {
        let screen = ui.screen.clone();
        ui.cx
            .read(|cx| screen.read(cx).split_scroll_tops(cx))
            .unwrap()
    };
    assert_eq!(tops(&mut ui), (0., 0.));
    let wheel = |ui: &mut Ui, pane: &str, lines: f32| {
        let at = ui.center(pane);
        ui.cx.simulate_event(gpui::ScrollEvent {
            position: at,
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-lines * line_h))),
            ..Default::default()
        });
        ui.settle();
    };
    // The old side down to line 100: the new one shows line 110 (ten
    // lines were added above it).
    wheel(&mut ui, "git-file-editor-readonly", 99.);
    let (l, r) = tops(&mut ui);
    assert!((l - 99. * line_h).abs() < 0.5, "{l}");
    assert!((r - 109. * line_h).abs() < 0.5, "{r}");
    // Back up on the new side, into the added lines (new line 55): the
    // old side shows line 50, the one they follow.
    wheel(&mut ui, "git-file-editor-textarea", -55.);
    let (l, r) = tops(&mut ui);
    assert!((r - 54. * line_h).abs() < 0.5, "{r}");
    assert!((l - 49. * line_h).abs() < 0.5, "{l}");
    // A scroll we set is not echoed back.
    let still = tops(&mut ui);
    ui.settle();
    assert_eq!(tops(&mut ui), still);
}

#[test]
fn a_failed_save_shows_the_servers_error_and_keeps_the_edit() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click(&row("worktree", LIST));
    ui.click("git-file-editor-textarea");
    ui.type_text("x");
    ui.data.fail("save_file", "EACCES: permission denied");
    ui.click("git-file-editor-save");
    assert!(ui.drawn("git-file-editor-error"));
    assert_eq!(
        ui.page(|p| p.editor.as_ref().unwrap().error.clone()),
        Some("EACCES: permission denied".into())
    );
    assert!(ui.page(|p| p.editor.as_ref().unwrap().dirty()));
    // Discard edits: back to the file.
    ui.click("git-file-editor-discard");
    assert!(!ui.page(|p| p.editor.as_ref().unwrap().dirty()));
    let screen = ui.screen.clone();
    assert_eq!(
        ui.cx.read(|cx| screen.read(cx).editor_text(cx)),
        Some("line one\nline 2\n".into())
    );
}

#[test]
fn a_read_error_and_a_read_only_file_show_as_the_ts_does() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.data.fail("read_file", "HTTP 404");
    ui.click(&row("worktree", LIST));
    assert!(ui.drawn("git-file-editor-error"));
    assert_eq!(
        ui.page(|p| p.editor.as_ref().unwrap().error.clone()),
        Some("HTTP 404".into())
    );
    ui.data.heal("read_file");
    let mut latin = claudius_git::fixture::file_payload(VIEWER, "caf\u{e9}\n");
    latin.encoding = Some("latin1".into());
    latin.editable = Some(false);
    latin.read_only_reason = Some("Saving isn't supported for Latin-1 files.".into());
    ui.data.put_file_payload(latin);
    ui.click(&row("worktree", VIEWER));
    assert!(ui.drawn("git-file-editor-encoding-readonly"));
    assert!(ui.page(|p| p.editor.as_ref().unwrap().read_only()));
    assert!(ui.drawn("git-file-editor-new-header"));
}

// ---- the layout toggle and the stored toggles --------------------------------

#[test]
fn the_split_toggle_switches_the_layout_and_is_stored() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click(&row("worktree", LIST));
    assert!(ui.page(|p| p.split_mode));
    assert!(ui.drawn("git-file-editor-readonly"));
    ui.click("diff-layout-unified");
    assert!(!ui.page(|p| p.split_mode));
    assert!(!ui.drawn("git-file-editor-readonly"));
    assert_eq!(
        ui.store
            .lock()
            .unwrap()
            .get("claudius.git.splitMode")
            .map(String::as_str),
        Some("0")
    );
    ui.data.clear_calls();
    ui.click("diff-layout-split");
    assert!(ui.drawn("git-file-editor-readonly"));
    // Split again: the old side is read again.
    assert!(
        ui.data
            .actions()
            .iter()
            .any(|c| matches!(c, Call::Show { path, .. } if path == LIST))
    );
    assert_eq!(
        ui.store
            .lock()
            .unwrap()
            .get("claudius.git.splitMode")
            .map(String::as_str),
        Some("1")
    );
    // An unversioned file has no old side: unified only.
    ui.click(&row("untracked", POLL));
    assert!(!ui.drawn("git-file-editor-readonly"));
}

#[test]
fn the_stored_toggles_survive_a_new_page() {
    let mut app = app();
    let store = Store::default();
    let mut ui = open_with(&mut app, FixtureGitData::demo(), store.clone());
    // On mount the console's two keys are written (page.tsx:243-250).
    assert_eq!(
        store
            .lock()
            .unwrap()
            .get("claudius.git.consoleOpen")
            .map(String::as_str),
        Some("0")
    );
    assert_eq!(
        store
            .lock()
            .unwrap()
            .get("claudius.git.consoleHeight")
            .map(String::as_str),
        Some("200")
    );
    ui.click("changes-view-options");
    ui.click("changes-group-by-directory");
    ui.click("git-console-toggle");
    ui.click(&row("worktree", LIST));
    ui.click("diff-layout-unified");
    let kept = store.lock().unwrap().clone();
    assert_eq!(
        kept.get("claudius.git.groupByDirectory")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        kept.get("claudius.git.consoleOpen").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        kept.get("claudius.git.splitMode").map(String::as_str),
        Some("0")
    );
    // The same screen remounted keeps them, and a new screen reads them.
    ui.remount();
    assert!(ui.page(|p| p.group_by_directory && p.console.open && !p.split_mode));
    store
        .lock()
        .unwrap()
        .insert("claudius.git.consoleHeight".into(), "9999".into());
    let mut fresh = open_with(&mut app, FixtureGitData::demo(), store.clone());
    assert!(fresh.page(|p| p.group_by_directory && p.console.open && !p.split_mode));
    assert_eq!(fresh.page(|p| p.console.height), 600., "clamped");
    assert!(fresh.drawn("git-console-open"));
    assert!(fresh.drawn("changes-dir-worktree-components/git"));
}

// ---- the file window (GitFileWindow.tsx) -------------------------------------

fn window_cx(app: &TestAppContext, handle: AnyWindowHandle) -> VisualTestContext {
    let mut cx = VisualTestContext::from_window(handle, app);
    settle_window(&mut cx);
    cx
}

#[test]
fn the_file_window_shows_the_change_and_shares_the_layout() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click(&row("worktree", LIST));
    ui.click("diff-open-window");
    let sel = DiffSelection::new(LIST, DiffMode::Worktree);
    assert!(ui.events().contains(&GitEvent::OpenInWindow(sel.clone())));
    let screen = ui.screen.clone();
    let handles = ui.cx.read(|cx| screen.read(cx).file_windows());
    assert_eq!(handles.len(), 1);
    let mut win = window_cx(&app, handles[0].0);
    assert!(win.debug_bounds("git-window-header").is_some());
    assert!(win.debug_bounds("git-window-branch").is_some());
    assert!(win.debug_bounds("git-file-editor").is_some());
    assert!(
        win.debug_bounds("diff-open-window").is_none(),
        "no window from a window"
    );
    // Its layout toggle is the page's (one store).
    let b = win.debug_bounds("diff-layout-unified").unwrap();
    win.simulate_click(b.center(), Modifiers::none());
    settle_window(&mut win);
    ui.settle();
    assert!(!ui.page(|p| p.split_mode));
    assert_eq!(
        ui.store
            .lock()
            .unwrap()
            .get("claudius.git.splitMode")
            .map(String::as_str),
        Some("0")
    );
    // None of the page's keys there (GitFileWindow.tsx has no handler):
    // ↓ keeps the file, Delete asks nothing.
    let win_screen = handles[0].1.clone();
    let focus = win.update(|window, cx| {
        win_screen.update(cx, |s, cx| s.focus_root(window, cx));
        win_screen.read(cx).page().and_then(|p| p.selected.clone())
    });
    win.simulate_keystrokes("down backspace f4");
    settle_window(&mut win);
    let after = win.read(|cx| {
        let p = win_screen.read(cx).page().unwrap();
        (p.selected.clone(), p.question.is_none())
    });
    assert_eq!(after, (focus, true));
    // From the menu, for a file gone from disk: the read-only diff.
    ui.menu(&row("worktree", GONE), "change-menu-new-window");
    let handles = ui.cx.read(|cx| screen.read(cx).file_windows());
    assert_eq!(handles.len(), 2);
    let mut gone = window_cx(&app, handles[1].0);
    let gone_screen = handles[1].1.clone();
    assert!(gone.debug_bounds("diff-rows").is_some());
    // Once the change is committed: the notice (GitFileWindow.tsx).
    let mut status = ui.data.repo().status;
    status.files.retain(|f| f.path != GONE);
    ui.data.set_status(status);
    gone.update(|_, cx| gone_screen.update(cx, |s, cx| s.act(GitPage::refresh, cx)));
    settle_window(&mut gone);
    assert!(gone.debug_bounds("git-window-notice").is_some());
    let none = gone.read(|cx| gone_screen.read(cx).page().map(|p| p.selected.is_none()));
    assert_eq!(none, Some(true));
}

/// GF656: a closed file window's screen goes, and asks for nothing more; one whose
/// operation still runs goes when that ends.
#[test]
fn a_closed_file_window_goes_with_its_timers() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click(&row("worktree", LIST));
    ui.click("diff-open-window");
    ui.click("diff-open-window");
    let screen = ui.screen.clone();
    let windows = ui.cx.read(|cx| screen.read(cx).file_windows());
    assert_eq!(windows.len(), 2);
    for (window, _) in &windows {
        window_cx(&app, *window);
    }
    let set_busy = |cx: &mut VisualTestContext, s: Entity<GitScreen>, op: Option<Busy>| {
        s.update(cx, |s, cx| {
            s.act(
                |p| {
                    p.busy = op;
                    Vec::new()
                },
                cx,
            )
        });
    };
    set_busy(&mut ui.cx, windows[1].1.clone(), Some(Busy::Commit));
    let weak: Vec<_> = windows.iter().map(|(_, s)| s.downgrade()).collect();
    for (window, _) in windows {
        app.update_window(window, |_, window, _| window.remove_window())
            .unwrap();
    }
    ui.settle();
    assert!(ui.cx.read(|cx| screen.read(cx).file_windows()).is_empty());
    assert!(weak[0].upgrade().is_none(), "its screen is dropped");

    let committing = weak[1].upgrade().expect("its commit runs");
    set_busy(&mut ui.cx, committing, None);
    ui.settle();
    assert!(weak[1].upgrade().is_none(), "dropped after its operation");

    // Only the page itself still polls.
    let statuses = |ui: &Ui| {
        let calls = ui.data.calls();
        calls.iter().filter(|c| **c == Call::Status).count()
    };
    let before = statuses(&ui);
    ui.screen
        .update(&mut ui.cx, |s, cx| s.sync(None, ThemeName::Dark, cx));
    ui.cx
        .executor()
        .advance_clock(std::time::Duration::from_secs(60));
    ui.settle();
    assert_eq!(statuses(&ui), before);
}

// ---- U21p13n: the text boxes --------------------------------------------------

impl Ui {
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

/// U21p13n: the branch filter and the console's prompt are bare inputs on
/// the TS's lines, so their rows are the TS's: the filter's `px-2 py-1.5`
/// row around the 20 px Refresh and its bottom border, 33 px, the text 28
/// px in (`px-2`, the 12 px icon, `gap-2`) on a `text-xs` 16 px line 8 px
/// down (BranchSwitcher.tsx:470-477); the prompt's `px-3 py-1.5` form
/// around the 20 px Run and its top border, 33 px, the text after the `$`
/// on the form's `text-[11px]` and the page's 1.5 line (16.5 px, GPUI's
/// 17) (GitConsole.tsx:408-439). Not rows grown around gpui-component's
/// 32 px input.
#[test]
fn the_branch_filter_and_the_prompt_are_the_ts_s_rows() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click("branch-switcher-button");
    ui.assert_text_box("branch-switcher-search-row", 33., 28., 8., 16.);
    ui.click("branch-switcher-button");
    ui.click("git-console-toggle");
    // `$` is 6.6 px of Geist Mono at 11 px.
    ui.assert_text_box("git-console-prompt", 33., 26.6, 8.75, 16.5);
}

/// U21p13n3: the console prompt's `$` is a `<span>` in the form's
/// `font-mono text-[11px]` on the page's 1.5 (GitConsole.tsx:408-416): a
/// 16.5 px line, on the input's line, not a 14 px one.
#[test]
fn the_prompt_s_dollar_is_on_the_input_s_line() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click("git-console-toggle");
    let (_, editor) = ui.text_box("git-console-prompt");
    let dollar = ui.cx.debug_bounds("git-console-dollar").unwrap();
    assert_eq!(
        (f32::from(dollar.size.height), dollar.top()),
        (16.5, editor.top())
    );
}
