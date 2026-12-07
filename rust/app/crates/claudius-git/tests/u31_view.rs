//! U31: the `/git/file` route's page ([`GitScreen::file_page`], the
//! `GitFileWindow` that `app/[workspaceId]/git/file/page.tsx` renders) in a
//! headless window over the fixture: a missing, an unknown and a known
//! `?path=`, the `?mode=` and the Staged / Unstaged toggle, a new `?path=`
//! on the same page ([`GitScreen::sync_file`]), a repo-less workspace, and
//! none of the Git page's keys or its "Open in new window". macOS
//! (CoreText).

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Duration;

use claudius_git::changes::{DiffMode, DiffSelection};
use claudius_git::data::GitData;
use claudius_git::fixture::{Call, FixtureGitData};
use claudius_git::page::{GitPage, Scope};
use claudius_git::view::{GitScreen, Prefs};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;

const WS: &str = "wks_3f2a9c81d0e4";
/// `MM` in the demo repo: a staged and an unstaged side.
const BOTH: &str = "app/[workspaceId]/git/page.tsx";
/// ` M`, its file on disk in the demo repo (the editor).
const VIEWER: &str = "components/git/DiffViewer.tsx";
/// ` M`, a diff only.
const LIST: &str = "components/git/ChangesList.tsx";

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

struct Ui {
    screen: Entity<GitScreen>,
    data: FixtureGitData,
    cx: VisualTestContext,
}

fn leak(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

/// The route's page for `?path=` / `?mode=` over `data`.
fn open_with(
    app: &mut TestAppContext,
    data: FixtureGitData,
    path: &str,
    mode: Option<DiffMode>,
) -> Ui {
    let git: Arc<dyn GitData> = Arc::new(data.clone());
    let path = path.to_owned();
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| {
                    GitScreen::file_page(
                        git,
                        scope(),
                        &path,
                        mode,
                        ThemeName::Dark,
                        Prefs::default(),
                        cx,
                    )
                })
            })
        })
        .unwrap();
    let cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1280.), px(820.)));
    let mut ui = Ui { screen, data, cx };
    ui.settle();
    ui
}

fn open(app: &mut TestAppContext, path: &str, mode: Option<DiffMode>) -> Ui {
    open_with(app, FixtureGitData::demo(), path, mode)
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
        self.cx.debug_bounds(leak(selector)).is_some()
    }

    fn click(&mut self, selector: &str) {
        let at = self
            .cx
            .debug_bounds(leak(selector))
            .unwrap_or_else(|| panic!("{selector} isn't on screen"))
            .center();
        self.cx.simulate_click(at, Modifiers::none());
        self.settle();
    }

    fn page<T>(&mut self, f: impl FnOnce(&GitPage) -> T) -> T {
        let screen = self.screen.clone();
        self.cx
            .read(|cx| f(screen.read(cx).page().expect("a mounted page")))
    }

    fn statuses(&self) -> usize {
        self.data
            .calls()
            .iter()
            .filter(|c| **c == Call::Status)
            .count()
    }

    fn route(&mut self, path: &str) {
        let screen = self.screen.clone();
        let path = path.to_owned();
        self.cx.update(|_, cx| {
            screen.update(cx, |s, cx| s.sync_file(scope(), &path, ThemeName::Dark, cx))
        });
        self.settle();
    }
}

#[test]
fn a_missing_path_says_so_and_fetches_nothing() {
    let mut app = app();
    let mut ui = open(&mut app, "", Some(DiffMode::Staged));
    assert!(ui.drawn("git-window-header"));
    assert!(ui.drawn("git-window-no-path"));
    assert!(!ui.drawn("git-window-branch"), "no status, no branch");
    assert_eq!(ui.statuses(), 0, "useGitStatus(null) fetches nothing");
    // Refresh: the spinner (the button disabled) and still nothing.
    ui.click("git-window-refresh");
    assert_eq!(ui.statuses(), 0);
    assert!(ui.page(|p| p.status_loading));
    ui.click("git-window-refresh");
    assert_eq!(ui.statuses(), 0, "disabled while loading");
}

#[test]
fn an_unknown_path_has_no_pending_changes() {
    let mut app = app();
    let mut ui = open(&mut app, "docs/nope.md", None);
    assert!(ui.drawn("git-window-no-changes"));
    assert!(ui.drawn("git-window-branch"));
    assert!(!ui.drawn("diff-pane"));
    assert_eq!(ui.statuses(), 1);
}

#[test]
fn a_known_path_shows_its_diff_in_the_url_mode() {
    let mut app = app();
    let mut ui = open(&mut app, BOTH, Some(DiffMode::Staged));
    assert!(ui.drawn("diff-pane"));
    assert!(ui.drawn("diff-mode-toggle"), "MM: both sides");
    assert_eq!(
        ui.page(|p| p.selected.clone()),
        Some(DiffSelection::new(BOTH, DiffMode::Staged))
    );
    assert!(ui.data.calls().contains(&Call::Diff {
        path: BOTH.into(),
        mode: DiffMode::Staged
    }));
    // The toggle: Unstaged becomes the pick.
    ui.click("diff-mode-worktree");
    assert_eq!(
        ui.page(|p| p.selected.clone()),
        Some(DiffSelection::new(BOTH, DiffMode::Worktree))
    );
    assert_eq!(
        ui.page(|p| p.window.as_ref().and_then(|w| w.preferred)),
        Some(DiffMode::Worktree)
    );
    // No pop-out from the page, and the file sits in its editor when it's
    // on disk.
    assert!(!ui.drawn("diff-open-window"));
    let mut ui = open(&mut app, VIEWER, Some(DiffMode::Staged));
    assert_eq!(
        ui.page(|p| p.selected.clone()),
        Some(DiffSelection::new(VIEWER, DiffMode::Worktree)),
        "a mode the file doesn't have falls back to its group"
    );
    assert!(ui.drawn("diff-mode-label"));
    assert!(ui.drawn("git-file-editor"));
}

#[test]
fn a_new_path_on_the_same_page_keeps_its_status_and_its_pick() {
    let mut app = app();
    let mut ui = open(&mut app, BOTH, Some(DiffMode::Worktree));
    assert_eq!(ui.statuses(), 1);
    ui.route(LIST);
    assert_eq!(ui.statuses(), 1, "no new status: the page is kept");
    assert_eq!(
        ui.page(|p| p.selected.clone()),
        Some(DiffSelection::new(LIST, DiffMode::Worktree))
    );
    assert!(ui.drawn("diff-pane"));
    // Back to the first: the Worktree pick stays.
    ui.route(BOTH);
    assert_eq!(
        ui.page(|p| p.selected.clone()),
        Some(DiffSelection::new(BOTH, DiffMode::Worktree))
    );
    // No path: the notice, no branch, the poll stopped.
    ui.route("");
    assert!(ui.drawn("git-window-no-path"));
    assert!(!ui.drawn("git-window-branch"));
    ui.cx.executor().advance_clock(Duration::from_secs(30));
    ui.settle();
    assert_eq!(ui.statuses(), 1, "the armed tick was dropped");
    // A path again: a status request, the file at once.
    ui.route(LIST);
    assert_eq!(ui.statuses(), 2);
    assert!(ui.drawn("git-window-branch"));
    assert!(ui.drawn("diff-pane"));
}

#[test]
fn the_page_follows_the_status_poll() {
    let mut app = app();
    let mut ui = open(&mut app, LIST, None);
    assert!(ui.drawn("diff-pane"));
    // Committed elsewhere: the next status has no such file.
    let mut status = ui.data.repo().status;
    status.files.retain(|f| f.path != LIST);
    ui.data.set_status(status);
    ui.click("git-window-refresh");
    assert!(ui.drawn("git-window-no-changes"));
    assert!(ui.page(|p| p.selected.is_none()));
}

#[test]
fn a_workspace_without_a_repo_says_so() {
    let mut app = app();
    let data = FixtureGitData::demo();
    let mut status = data.repo().status;
    status.is_repo = false;
    status.files.clear();
    status.branch = None;
    status.repo_root = None;
    data.set_status(status);
    let mut ui = open_with(&mut app, data, LIST, None);
    assert!(ui.drawn("git-window-not-repo"));
    assert!(!ui.drawn("git-window-branch"));
}

#[test]
fn the_page_has_none_of_the_git_pages_keys() {
    let mut app = app();
    let mut ui = open(&mut app, BOTH, None);
    let screen = ui.screen.clone();
    assert!(ui.cx.read(|cx| screen.read(cx).is_file_window()));
    let before = ui.page(|p| p.selected.clone());
    ui.cx
        .update(|window, cx| screen.update(cx, |s, cx| s.focus_root(window, cx)));
    ui.cx.simulate_keystrokes("down backspace f4");
    ui.settle();
    assert_eq!(ui.page(|p| p.selected.clone()), before);
    assert!(ui.page(|p| p.question.is_none()));
}

#[test]
fn the_workspace_record_follows_on_the_same_page() {
    let mut app = app();
    let mut ui = open(&mut app, LIST, None);
    let screen = ui.screen.clone();
    let mut moved = scope();
    moved.name = "renamed".into();
    moved.root_path = "/Users/demo/src/moved".into();
    let sent = moved.clone();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.sync_file(sent, LIST, ThemeName::Dark, cx)));
    ui.settle();
    assert_eq!(ui.page(|p| p.scope().clone()), moved);
    assert_eq!(ui.statuses(), 1, "the same page, no new status");
    // Another workspace's record isn't taken: the host mounts a new page.
    let mut other = scope();
    other.id = "wks_000000000000".into();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.sync_file(other, LIST, ThemeName::Dark, cx)));
    ui.settle();
    assert_eq!(ui.page(|p| p.scope().clone()), moved);
}
