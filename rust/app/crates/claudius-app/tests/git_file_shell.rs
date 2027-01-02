//! U31: `/<ws>/git/file?path=…&mode=…` in the shell (headless, CoreText)
//! over the bundled shell fixture and claudius-git's demo repository. The
//! route mounts the file page (`GitFileWindow`), not the placeholder, as
//! the whole content area without the rails (the TS page mounts no
//! `SideNav`); the title bar's Back leaves it and unmounts it; a missing,
//! unknown or bogus `?path=` / `?mode=` shows as the TS does; another
//! `?path=` on the same workspace keeps the page; another workspace gets a
//! new one; an unlisted workspace's draws nothing until the guard's 404
//! sends it to `/` (U21p6i3); the route isn't kept in the route memory; the
//! Unified / Split choice reaches the store and the Git page. macOS
//! (CoreText).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_git::changes::{DiffMode, DiffSelection};
use claudius_git::data::GitData;
use claudius_git::fixture::{Call, FixtureGitData};
use claudius_git::page::GitPage;
use claudius_git::view::GitScreen;
use claudius_gpui_theme::ThemeName;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;

const W1: &str = "wks_3f2a9c81d0e4";
const W2: &str = "wks_7b41e05c92aa";
/// `MM` in the demo repo.
const BOTH: &str = "app/[workspaceId]/git/page.tsx";
/// ` M` in the demo repo.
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

/// The shell over the bundled fixture with the demo Git data.
fn open(app: &mut TestAppContext) -> (Entity<Shell>, &mut VisualTestContext, FixtureGitData) {
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::new(data, Appearance::Fixed(ThemeName::Dark), window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    let git = FixtureGitData::demo();
    let data: Arc<dyn GitData> = Arc::new(git.clone());
    shell.update(cx, |s, cx| s.set_git_data(data, cx));
    settle(cx);
    (shell, cx, git)
}

fn sel(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

fn drawn(cx: &mut VisualTestContext, selector: &str) -> bool {
    cx.debug_bounds(sel(selector)).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let b = cx
        .debug_bounds(sel(selector))
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

fn go(shell: &Entity<Shell>, cx: &mut VisualTestContext, url: &str) {
    shell.update(cx, |s, cx| s.open_url(url, cx));
    settle(cx);
}

fn route(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Route {
    cx.read(|cx| shell.read(cx).state().route().clone())
}

fn file_screen(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<Entity<GitScreen>> {
    cx.read(|cx| shell.read(cx).git_file_screen())
}

fn file_page<T>(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    f: impl FnOnce(&GitPage) -> T,
) -> T {
    let screen = file_screen(shell, cx).expect("the file page is mounted");
    cx.read(|cx| f(screen.read(cx).page().expect("its page")))
}

fn file_url(ws: &str, path: &str, mode: Option<&str>) -> String {
    Route::page(
        ws,
        WorkspacePage::GitFile {
            path: path.into(),
            mode: mode.map(str::to_owned),
        },
    )
    .path()
}

fn statuses(git: &FixtureGitData) -> usize {
    git.calls().iter().filter(|c| **c == Call::Status).count()
}

#[test]
fn the_route_mounts_the_file_page_without_the_rails() {
    let mut app = app();
    let (shell, cx, _git) = open(&mut app);
    assert!(drawn(cx, "nav-rail") && drawn(cx, "workspace-rail"));
    assert!(file_screen(&shell, cx).is_none(), "made on the route only");
    let url = file_url(W1, BOTH, Some("worktree"));
    assert_eq!(
        url,
        format!("/{W1}/git/file?path=app%2F%5BworkspaceId%5D%2Fgit%2Fpage.tsx&mode=worktree")
    );
    go(&shell, cx, &url);
    assert!(matches!(
        route(&shell, cx),
        Route::Workspace {
            page: WorkspacePage::GitFile { .. },
            ..
        }
    ));
    for s in [
        "git-screen",
        "git-window-header",
        "git-window-branch",
        "diff-pane",
    ] {
        assert!(drawn(cx, s), "{s}");
    }
    assert!(!drawn(cx, "placeholder"), "not the placeholder");
    // `page.tsx` mounts no SideNav: no rails; the title bar stays.
    assert!(!drawn(cx, "nav-rail"));
    assert!(!drawn(cx, "workspace-rail"));
    assert!(drawn(cx, "history-back"));
    // The page fills the content area from the window's left edge.
    let screen = cx.debug_bounds("git-screen").unwrap();
    assert_eq!(f32::from(screen.origin.x), 0.);
    assert_eq!(
        file_page(&shell, cx, |p| p.selected.clone()),
        Some(DiffSelection::new(BOTH, DiffMode::Worktree))
    );
    let screen = file_screen(&shell, cx).unwrap();
    assert!(cx.read(|cx| screen.read(cx).is_file_window()));
    // The Git page itself isn't mounted.
    let git = cx.read(|cx| shell.read(cx).git_screen().cloned()).unwrap();
    assert!(cx.read(|cx| git.read(cx).page().is_none()));
}

#[test]
fn back_leaves_the_page_and_unmounts_it() {
    let mut app = app();
    let (shell, cx, git) = open(&mut app);
    go(&shell, cx, &format!("/{W1}/git"));
    go(&shell, cx, &file_url(W1, LIST, None));
    assert!(drawn(cx, "git-window-header"));
    click(cx, "history-back");
    assert_eq!(route(&shell, cx), Route::page(W1, WorkspacePage::Git));
    assert!(file_screen(&shell, cx).is_none());
    assert!(!drawn(cx, "git-window-header"));
    assert!(drawn(cx, "nav-rail"), "the rails are back");
    // Forward: a new page (Next mounts the page anew), a new status.
    let before = statuses(&git);
    click(cx, "history-forward");
    assert!(drawn(cx, "git-window-header"));
    assert!(statuses(&git) > before);
    assert_eq!(
        file_page(&shell, cx, |p| p.selected.clone()),
        Some(DiffSelection::new(LIST, DiffMode::Worktree))
    );
}

#[test]
fn a_missing_an_unknown_path_and_a_bogus_mode() {
    let mut app = app();
    let (shell, cx, git) = open(&mut app);
    go(&shell, cx, &format!("/{W1}/git/file"));
    assert!(drawn(cx, "git-window-no-path"));
    assert!(!drawn(cx, "git-window-branch"));
    assert_eq!(statuses(&git), 0, "no path: no status");
    assert!(!drawn(cx, "placeholder"));
    go(
        &shell,
        cx,
        &format!("/{W1}/git/file?path=docs/nope.md&mode=staged"),
    );
    assert!(drawn(cx, "git-window-no-changes"));
    assert!(drawn(cx, "git-window-branch"));
    // `parseMode`: anything else is no mode, the file's own group.
    go(&shell, cx, &format!("/{W1}/sessions"));
    go(
        &shell,
        cx,
        &format!("/{W1}/git/file?path={LIST}&mode=bogus"),
    );
    assert_eq!(
        route(&shell, cx),
        Route::page(
            W1,
            WorkspacePage::GitFile {
                path: LIST.into(),
                mode: None
            }
        )
    );
    assert_eq!(
        file_page(&shell, cx, |p| p.selected.clone()),
        Some(DiffSelection::new(LIST, DiffMode::Worktree))
    );
}

#[test]
fn another_path_keeps_the_page_another_workspace_makes_a_new_one() {
    let mut app = app();
    let (shell, cx, git) = open(&mut app);
    go(&shell, cx, &file_url(W1, BOTH, Some("worktree")));
    let first = file_screen(&shell, cx).unwrap();
    let polled = statuses(&git);
    // Another `?path=` (a pasted URL): the same page, its status and its
    // pick kept (`useState(initialMode)` ignores the new `?mode=`).
    go(&shell, cx, &file_url(W1, LIST, Some("staged")));
    let same = file_screen(&shell, cx).unwrap();
    assert_eq!(same.entity_id(), first.entity_id());
    assert_eq!(statuses(&git), polled, "no new status");
    assert_eq!(
        file_page(&shell, cx, |p| p.selected.clone()),
        Some(DiffSelection::new(LIST, DiffMode::Worktree))
    );
    // Another workspace's file page: a new page for that workspace.
    go(&shell, cx, &file_url(W2, BOTH, Some("staged")));
    let other = file_screen(&shell, cx).unwrap();
    assert_ne!(other.entity_id(), first.entity_id());
    assert_eq!(file_page(&shell, cx, |p| p.scope().id.clone()), W2);
    assert_eq!(
        file_page(&shell, cx, |p| p.selected.clone()),
        Some(DiffSelection::new(BOTH, DiffMode::Staged))
    );
}

#[test]
fn a_workspace_switch_leaves_the_page_and_it_isnt_remembered() {
    let mut app = app();
    let (shell, cx, _git) = open(&mut app);
    go(&shell, cx, &format!("/{W1}/git"));
    go(&shell, cx, &file_url(W1, LIST, None));
    // The route memory keeps W1's Git page, not the file page.
    let last = cx.read(|cx| shell.read(cx).store().last_path(W1));
    assert_eq!(last, Some(format!("/{W1}/git")));
    // ⌘⌥2 (no rail here, the shortcut still switches): W2, the page gone.
    cx.simulate_keystrokes("cmd-alt-2");
    settle(cx);
    assert_eq!(route(&shell, cx).workspace(), Some(W2));
    assert!(file_screen(&shell, cx).is_none());
    assert!(drawn(cx, "workspace-rail"));
    // Back to W1 from its tile: its Git page, as the memory had it.
    click(cx, "ws-0");
    assert_eq!(route(&shell, cx), Route::page(W1, WorkspacePage::Git));
}

#[test]
fn the_layout_choice_reaches_the_store_and_the_git_page() {
    let mut app = app();
    let (shell, cx, _git) = open(&mut app);
    go(&shell, cx, &file_url(W1, BOTH, Some("worktree")));
    assert!(file_page(&shell, cx, |p| p.split_mode));
    click(cx, "diff-layout-unified");
    assert!(!file_page(&shell, cx, |p| p.split_mode));
    let stored = cx.read(|cx| {
        shell
            .read(cx)
            .store()
            .get("claudius.git.splitMode")
            .map(str::to_owned)
    });
    assert_eq!(stored.as_deref(), Some("0"));
    go(&shell, cx, &format!("/{W1}/git"));
    let git = cx.read(|cx| shell.read(cx).git_screen().cloned()).unwrap();
    assert_eq!(
        cx.read(|cx| git.read(cx).page().map(|p| p.split_mode)),
        Some(false)
    );
    // And a new file page starts from it.
    go(&shell, cx, &file_url(W1, BOTH, Some("worktree")));
    assert!(!file_page(&shell, cx, |p| p.split_mode));
}

#[test]
fn an_unlisted_workspace_draws_nothing_while_the_guard_asks() {
    // `WorkspaceIdGuard` renders null while it asks
    // `GET /api/workspaces/<id>` about an id the list doesn't hold
    // (U21p6i3); the 404 replaces the route with `/`.
    let mut app = app();
    let (shell, cx, git) = open(&mut app);
    let unknown = file_url("wks_000000000000", LIST, None);
    let route_in = Route::parse(&unknown).unwrap();
    cx.update(|window, cx| {
        shell.update(cx, |s, cx| s.navigate(route_in.clone(), cx));
        window.refresh();
        window.draw(cx).clear(cx);
    });
    assert_eq!(route(&shell, cx), route_in);
    assert!(drawn(cx, "screen"));
    for sel in ["git-file-waiting", "placeholder", "git-screen"] {
        assert!(!drawn(cx, sel), "{sel}");
    }
    assert!(file_screen(&shell, cx).is_none());
    settle(cx);
    assert_eq!(
        route(&shell, cx),
        Route::page(W1, WorkspacePage::Chat { session: None })
    );
    assert!(file_screen(&shell, cx).is_none());
    assert_eq!(statuses(&git), 0);
}

#[test]
fn without_git_data_the_route_is_the_placeholder() {
    let mut app = app();
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::new(data, Appearance::Fixed(ThemeName::Dark), window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    settle(cx);
    go(&shell, cx, &file_url(W1, LIST, None));
    assert!(drawn(cx, "placeholder"));
    assert!(!drawn(cx, "git-file-waiting"));
}

/// GF564: a new palette reaches the Git page and the file windows it opened
/// at once.
#[test]
fn a_theme_change_reaches_the_git_page_and_its_file_windows() {
    let mut app = app();
    let (shell, cx, _) = open(&mut app);
    go(&shell, cx, &Route::page(W1, WorkspacePage::Git).path());
    let git = cx
        .read(|cx| shell.read(cx).git_screen().cloned())
        .expect("the Git page");
    git.update(cx, |s, cx| {
        s.open_file_window(
            DiffSelection {
                path: LIST.into(),
                mode: DiffMode::Worktree,
            },
            cx,
        )
    });
    settle(cx);
    let (_, child) = cx.read(|cx| git.read(cx).file_windows())[0].clone();
    // No forced redraw after the change.
    cx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.set_appearance(Appearance::Fixed(ThemeName::Paper), window, cx)
        })
    });
    assert_eq!(cx.read(|cx| git.read(cx).theme()), ThemeName::Paper);
    assert_eq!(cx.read(|cx| child.read(cx).theme()), ThemeName::Paper);
}

/// GF476: the change list hears its keys after the branch switcher goes, by
/// Escape or by a checkout.
#[test]
fn the_arrows_work_after_the_branch_switcher() {
    let mut app = app();
    let (shell, cx, _) = open(&mut app);
    go(&shell, cx, &Route::page(W1, WorkspacePage::Git).path());
    let git = cx.read(|cx| shell.read(cx).git_screen().cloned()).unwrap();
    let selected =
        |cx: &mut VisualTestContext| cx.read(|cx| git.read(cx).page().unwrap().selected.clone());
    let row = format!("change-row-staged-{BOTH}");
    click(cx, &row);
    let first = selected(cx);
    assert!(first.is_some());
    click(cx, "branch-switcher-button");
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert!(!drawn(cx, "branch-switcher-popover"));
    cx.simulate_keystrokes("down");
    settle(cx);
    assert_ne!(selected(cx), first, "after Escape");

    click(cx, &row);
    click(cx, "branch-switcher-button");
    click(cx, "branch-row-local-main");
    assert!(!drawn(cx, "branch-switcher-popover"));
    let before = selected(cx);
    cx.simulate_keystrokes("down");
    settle(cx);
    assert_ne!(selected(cx), before, "after a checkout");
}

/// GF348: the Close chord of Linux and Windows closes a Git file window, and
/// asks about unsaved text first.
#[test]
fn ctrl_w_closes_a_git_file_window() {
    let mut app = app();
    app.update(|cx| {
        let keys = claudius_app::shortcuts::window_bindings(false, &Default::default(), cx);
        cx.bind_keys(keys);
    });
    let (shell, cx, _) = open(&mut app);
    go(&shell, cx, &Route::page(W1, WorkspacePage::Git).path());
    let git = cx.read(|cx| shell.read(cx).git_screen().cloned()).unwrap();
    let sel = DiffSelection::new(LIST, DiffMode::Worktree);
    git.update(cx, |s, cx| s.open_file_window(sel, cx));
    settle(cx);
    let (handle, child) = cx.read(|cx| git.read(cx).file_windows())[0].clone();
    let mut own = VisualTestContext::from_window(handle, cx);
    own.update(|window, _| window.activate_window());
    settle(&mut own);
    click(&mut own, "git-file-editor-textarea");
    own.simulate_input("x");
    settle(&mut own);
    own.simulate_keystrokes("ctrl-w");
    settle(&mut own);
    assert!(own.read(|cx| child.read(cx).page().unwrap().question.is_some()));
    own.simulate_keystrokes("escape");
    settle(&mut own);
    child.update(&mut own, |s, _| drop(s.take_unsaved()));
    own.simulate_keystrokes("ctrl-w");
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| cx.windows().len()), 1);
}
