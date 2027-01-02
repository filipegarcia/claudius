//! Unsaved text in the Files and the Git editor over every way out of them
//! (GF294, GF366, GF369): another page and another workspace keep it, Quit
//! and a file window's close ask. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::menu_bar::{self, CloseWindow, Quit};
use claudius_app::shell::{Appearance, Shell};
use claudius_files::fixture::FixtureFilesData;
use claudius_git::changes::{DiffMode, DiffSelection};
use claudius_git::fixture::FixtureGitData;
use claudius_gpui_theme::ThemeName;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;

const W1: &str = "wks_3f2a9c81d0e4";
const W2: &str = "wks_7b41e05c92aa";
const LIST: &str = "components/git/ChangesList.tsx";

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    cx
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

fn open(app: &mut TestAppContext) -> (Entity<Shell>, &mut VisualTestContext) {
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::new(data, Appearance::Fixed(ThemeName::Dark), window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    shell.update(cx, |s, cx| {
        s.set_files_data(Arc::new(FixtureFilesData::builtin()), cx);
        s.set_git_data(Arc::new(FixtureGitData::demo()), cx);
    });
    settle(cx);
    (shell, cx)
}

fn go(shell: &Entity<Shell>, cx: &mut VisualTestContext, url: &str) {
    shell.update(cx, |s, cx| s.open_url(url, cx));
    settle(cx);
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

/// `README.md`'s draft on the Files page.
fn files_draft(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| {
        let s = shell.read(cx).files_screen()?;
        let p = s.read(cx).page();
        p.open.as_ref().map(|_| p.draft.clone())
    })
}

fn git_draft(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| {
        let s = shell.read(cx).git_screen()?.read(cx);
        Some(s.page()?.editor.as_ref()?.draft.clone())
    })
}

fn edit_files(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    go(
        shell,
        cx,
        &format!("/{W1}/files?path=README.md&root=primary"),
    );
    let screen = cx.read(|cx| shell.read(cx).files_screen()).unwrap();
    screen.update(cx, |s, cx| s.act(cx, |p| p.edit("mine")));
    settle(cx);
    assert_eq!(files_draft(shell, cx).as_deref(), Some("mine"));
}

fn edit_git(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    go(shell, cx, &format!("/{W1}/git"));
    let screen = cx.read(|cx| shell.read(cx).git_screen().cloned()).unwrap();
    let sel = DiffSelection::new(LIST, DiffMode::Worktree);
    screen.update(cx, |s, cx| s.act(|p| p.select_change(Some(sel)), cx));
    settle(cx);
    screen.update(cx, |s, cx| {
        s.act(
            |p| {
                p.editor_edit("mine");
                Vec::new()
            },
            cx,
        )
    });
    settle(cx);
    assert_eq!(git_draft(shell, cx).as_deref(), Some("mine"));
}

#[test]
fn another_page_or_workspace_keeps_the_text() {
    let mut app = app();
    let (shell, cx) = open(&mut app);
    edit_files(&shell, cx);
    edit_git(&shell, cx);
    go(&shell, cx, &format!("/{W2}/files"));
    assert_ne!(files_draft(&shell, cx).as_deref(), Some("mine"));
    go(&shell, cx, &format!("/{W2}/git"));
    assert_eq!(git_draft(&shell, cx), None);
    go(&shell, cx, &format!("/{W1}/git"));
    assert_eq!(git_draft(&shell, cx).as_deref(), Some("mine"));
    go(&shell, cx, &format!("/{W1}/files"));
    assert_eq!(files_draft(&shell, cx).as_deref(), Some("mine"));
    // A link to another file asks.
    go(&shell, cx, &format!("/{W1}"));
    go(
        &shell,
        cx,
        &format!("/{W1}/files?path=Cargo.toml&root=primary"),
    );
    assert!(cx.debug_bounds("files-dialog").is_some());
    click(cx, "files-dialog-cancel");
    assert_eq!(files_draft(&shell, cx).as_deref(), Some("mine"));
}

#[test]
fn quit_asks_first() {
    let mut app = app();
    let (shell, cx) = open(&mut app);
    edit_git(&shell, cx);
    edit_files(&shell, cx);
    let quits = |cx: &mut VisualTestContext| cx.cx.update(|cx| menu_bar::quit_requests(cx));
    for _ in 0..2 {
        cx.dispatch_action(Quit);
    }
    settle(cx);
    let message = cx.read(|cx| shell.read(cx).confirm().map(|c| c.message.clone()));
    let want = format!("Discard unsaved changes to README.md, {LIST}?");
    assert_eq!(message, Some(want));
    click(cx, "confirm-no");
    assert_eq!(quits(cx), 0);
    assert_eq!(files_draft(&shell, cx).as_deref(), Some("mine"));
    for _ in 0..2 {
        cx.dispatch_action(Quit);
    }
    settle(cx);
    click(cx, "confirm-yes");
    assert_eq!(quits(cx), 1);
}

#[test]
fn a_file_window_asks_before_it_closes() {
    let mut app = app();
    let handle = app.clone();
    let (shell, cx) = open(&mut app);
    go(&shell, cx, &format!("/{W1}/git"));
    let screen = cx.read(|cx| shell.read(cx).git_screen().cloned()).unwrap();
    let sel = DiffSelection::new(LIST, DiffMode::Worktree);
    screen.update(cx, |s, cx| s.open_file_window(sel, cx));
    settle(cx);
    let (window, child) = cx.read(|cx| screen.read(cx).file_windows().remove(0));
    let mut win = VisualTestContext::from_window(window, &handle);
    settle(&mut win);
    child.update(&mut win, |s, cx| {
        s.act(
            |p| {
                p.editor_edit("mine");
                Vec::new()
            },
            cx,
        )
    });
    settle(&mut win);
    assert!(!win.simulate_close(), "it waits for the answer");
    settle(&mut win);
    click(&mut win, "git-question-cancel");
    assert_eq!(cx.read(|cx| screen.read(cx).file_windows().len()), 1);
    assert!(!win.simulate_close());
    settle(&mut win);
    let yes = win.debug_bounds("git-question-ok").unwrap();
    win.simulate_click(yes.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(cx.read(|cx| screen.read(cx).file_windows().is_empty()));
}

#[test]
fn closing_the_last_window_asks_first() {
    let mut app = app();
    let (shell, cx) = open(&mut app);
    cx.cx
        .update(|cx| claudius_app::main_window::keep(&shell, |_, _| {}, |_| {}, cx));
    edit_files(&shell, cx);
    // The shortcut, then the red button.
    cx.dispatch_action(CloseWindow);
    settle(cx);
    click(cx, "confirm-no");
    assert!(!cx.simulate_close());
    settle(cx);
    assert_eq!(files_draft(&shell, cx).as_deref(), Some("mine"));
    let yes = cx.debug_bounds("confirm-yes").unwrap();
    cx.simulate_click(yes.center(), Modifiers::none());
    assert!(cx.cx.update(|cx| cx.windows().is_empty()));
}

/// GF375: the Skills, Agents, Memory and Keybindings pages keep their text
/// too, and Quit names it.
#[test]
fn every_page_s_editor_keeps_its_text() {
    use claudius_keybindings::types::Field;
    let mut app = app();
    let (shell, cx) = open(&mut app);
    shell.update(cx, |s, cx| {
        s.set_skills_data(
            Arc::new(claudius_skills::fixture::FixtureSkillsData::demo()),
            cx,
        );
        s.set_agents_data(
            Arc::new(claudius_agents_page::fixture::FixtureAgentsData::demo()),
            cx,
        );
        s.set_memory_data(
            Arc::new(claudius_memory::fixture::FixtureMemoryData::demo()),
            cx,
        );
        s.set_keybindings_data(
            Arc::new(claudius_keybindings::fixture::FixtureKeybindingsData::demo()),
            cx,
        );
    });
    settle(cx);
    let (skills, agents, memory, keys) = cx.read(|cx| {
        let s = shell.read(cx);
        (
            s.skills_screen().unwrap(),
            s.agents_screen().unwrap(),
            s.memory_screen().unwrap(),
            s.keybindings_screen().unwrap(),
        )
    });
    go(&shell, cx, &format!("/{W1}/skills"));
    cx.update(|w, cx| skills.update(cx, |s, cx| s.edit("mine", w, cx)));
    go(&shell, cx, &format!("/{W1}/agents"));
    agents.update(cx, |s, cx| {
        s.act(
            |p| {
                let f = p.scopes.iter().find_map(|s| s.files.first()).unwrap();
                let (scope, name) = (f.scope, f.name.clone());
                p.select(scope, &name);
                Vec::new()
            },
            cx,
        )
    });
    settle(cx);
    cx.update(|w, cx| agents.update(cx, |s, cx| s.edit("mine", w, cx)));
    go(&shell, cx, &format!("/{W1}/memory"));
    memory.update(cx, |s, cx| s.update_page(|p| p.edit_draft("mine"), cx));
    go(&shell, cx, &format!("/{W1}/keybindings"));
    cx.update(|w, cx| keys.update(cx, |s, cx| s.type_into(0, Field::Key, "f5", w, cx)));
    settle(cx);

    for page in ["skills", "agents", "memory", "keybindings"] {
        go(&shell, cx, &format!("/{W2}/{page}"));
    }
    go(&shell, cx, &format!("/{W1}/skills"));
    let draft = cx.read(|cx| {
        let e = skills.read(cx).page().unwrap().editor.as_ref().unwrap();
        (e.draft.clone(), e.dirty)
    });
    assert_eq!(draft, ("mine".to_owned(), true));
    go(&shell, cx, &format!("/{W1}/agents"));
    assert_eq!(
        cx.read(|cx| agents.read(cx).editor_text(cx)).as_deref(),
        Some("mine")
    );
    go(&shell, cx, &format!("/{W1}/memory"));
    let draft = cx.read(|cx| memory.read(cx).page().unwrap().claude_md.draft.clone());
    assert_eq!(draft, "mine");
    go(&shell, cx, &format!("/{W1}/keybindings"));
    assert_eq!(
        cx.read(|cx| keys.read(cx).input_text(0, Field::Key, cx))
            .as_deref(),
        Some("f5")
    );

    for _ in 0..2 {
        cx.dispatch_action(Quit);
    }
    settle(cx);
    let message = cx.read(|cx| shell.read(cx).confirm().map(|c| c.message.clone()));
    let message = message.unwrap();
    assert!(message.contains("keybindings.json"), "{message}");
    assert_eq!(message.matches(", ").count(), 3, "{message}");
}

/// GF538.
#[test]
fn a_file_window_shows_the_quit_warning() {
    let mut app = app();
    let handle = app.clone();
    let (shell, cx) = open(&mut app);
    go(&shell, cx, &format!("/{W1}/git"));
    let screen = cx.read(|cx| shell.read(cx).git_screen().cloned()).unwrap();
    let sel = DiffSelection::new(LIST, DiffMode::Worktree);
    screen.update(cx, |s, cx| s.open_file_window(sel, cx));
    settle(cx);
    let (window, _) = cx.read(|cx| screen.read(cx).file_windows().remove(0));
    let mut win = VisualTestContext::from_window(window, &handle);
    settle(&mut win);
    assert!(win.debug_bounds("quit-warning-toast").is_none());
    win.dispatch_action(Quit);
    settle(&mut win);
    assert!(win.debug_bounds("quit-warning-toast").is_some());
}
