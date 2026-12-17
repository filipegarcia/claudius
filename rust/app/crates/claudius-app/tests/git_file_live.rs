//! U31: the `/git/file` route in the shell over the engine in this process
//! (a temporary HOME and config dir, the fake CLI) and a temporary git repo
//! registered as the workspace. `?mode=staged` on a file with only an
//! unstaged side falls back to it; once the file is staged (by `git add`
//! outside the app) a refresh shows the staged side the URL asked for; an
//! edit saved from the page's editor lands on disk and in the refreshed
//! status; another `?path=` on the page shows that file (an untracked one,
//! an unknown one); Back leaves the page. Every `git` here runs with
//! `-C <the temp repo>` and no global config. macOS (the CoreText text
//! system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_git::changes::{DiffMode, DiffSelection};
use claudius_git::data::{GitData, TransportGitData};
use claudius_git::page::GitPage;
use claudius_gpui_theme::ThemeName;
use claudius_transport::CookieJar;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use world::world;

const LIMIT: Duration = Duration::from_secs(30);

/// `git -C <repo> <args>`, hermetic: no global or system config.
fn git(repo: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A repo on `main` with one commit, then a modified tracked file and an
/// untracked one. The repo's own config pins the identity, no signing and
/// no hooks.
fn make_repo(repo: &Path, hooks: &Path) {
    std::fs::create_dir_all(hooks).unwrap();
    git(repo, &["init", "-q", "-b", "main"]);
    for (k, v) in [
        ("user.name", "Claudius Test"),
        ("user.email", "test@example.invalid"),
        ("commit.gpgsign", "false"),
        ("core.hooksPath", &hooks.display().to_string()),
    ] {
        git(repo, &["config", k, v]);
    }
    std::fs::write(repo.join("tracked.txt"), "one\n").unwrap();
    git(repo, &["add", "tracked.txt"]);
    git(repo, &["commit", "-q", "-m", "first"]);
    std::fs::write(repo.join("tracked.txt"), "one\ntwo\n").unwrap();
    std::fs::write(repo.join("new.txt"), "fresh\n").unwrap();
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

/// Settles until `f` answers over the shell's Git file page.
fn wait<T>(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext, Option<&GitPage>) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        let screen = cx.read(|cx| shell.read(cx).git_file_screen());
        let page = screen.and_then(|s| cx.read(|cx| s.read(cx).page().cloned()));
        if let Some(v) = f(cx, page.as_ref()) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn file_route(ws: &str, path: &str, mode: Option<&str>) -> Route {
    Route::page(
        ws,
        WorkspacePage::GitFile {
            path: path.into(),
            mode: mode.map(str::to_owned),
        },
    )
}

#[test]
fn the_git_file_route_runs_over_the_in_process_engine() {
    let w = world(test_bins::fake_claude(), &["Repo"]);
    let ws = w.workspaces[0].clone();
    let repo = Path::new(&ws.root_path).to_path_buf();
    make_repo(&repo, &w.root.path().join("no-hooks"));

    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Light, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    let store = LocalStore::open(w.root.path().join("local-storage.json"));
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(data, Appearance::Fixed(ThemeName::Light), store, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    // As main.rs does: the live Git data over the engine's transport.
    let git_data: Arc<dyn GitData> = Arc::new(TransportGitData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    shell.update(cx, |s, cx| s.set_git_data(git_data, cx));
    let t0 = Instant::now();
    loop {
        settle(cx);
        // Wait for the live chat to bind its session (`?session=…`) before
        // snapshotting `before`, so the initial history entry is already
        // settled when we later navigate Back to it.
        if cx.read(|cx| {
            let state = shell.read(cx).state();
            state.active_workspace().is_some()
                && matches!(
                    state.route(),
                    Route::Workspace {
                        page: WorkspacePage::Chat { session: Some(_) },
                        ..
                    }
                )
        }) {
            break;
        }
        assert!(
            t0.elapsed() < LIMIT,
            "timed out waiting for the workspace and bound chat route"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let before = cx.read(|cx| shell.read(cx).state().route().clone());

    // ── `?mode=staged` on a file with only an unstaged side: that side, in
    //    the editor over the file on disk
    shell.update(cx, |s, cx| {
        s.navigate(file_route(&ws.id, "tracked.txt", Some("staged")), cx)
    });
    let root = wait(cx, &shell, "the unstaged side", |cx, p| {
        let p = p?;
        let e = p.editor.as_ref()?;
        (p.selected == Some(DiffSelection::new("tracked.txt", DiffMode::Worktree))
            && !e.loading
            && drawn(cx, "git-file-editor-textarea")
            && drawn(cx, "git-window-branch"))
        .then(|| p.window_data().and_then(|d| d.repo_root.clone()))
    });
    assert!(!drawn(cx, "placeholder"));
    assert!(!drawn(cx, "nav-rail"));
    assert_eq!(
        cx.read(|cx| shell
            .read(cx)
            .git_file_screen()
            .unwrap()
            .read(cx)
            .page()
            .unwrap()
            .branch_label()),
        Some("main".into())
    );
    let root = root.expect("the repo root");
    assert_eq!(
        std::fs::canonicalize(&root).unwrap(),
        std::fs::canonicalize(&repo).unwrap()
    );
    let screen = cx.read(|cx| shell.read(cx).git_file_screen()).unwrap();
    assert_eq!(
        cx.read(|cx| screen.read(cx).editor_text(cx)),
        Some("one\ntwo\n".into())
    );

    // ── staged outside the app: the refresh shows the staged side the URL
    //    asked for
    git(&repo, &["add", "tracked.txt"]);
    click(cx, "git-window-refresh");
    wait(cx, &shell, "the staged side", |cx, p| {
        let p = p?;
        (p.selected == Some(DiffSelection::new("tracked.txt", DiffMode::Staged))
            && drawn(cx, "diff-mode-label"))
        .then_some(())
    });

    // ── another `?path=` on the page: the untracked file, in its editor;
    //    an edit saved there lands on disk and in the refreshed status
    shell.update(cx, |s, cx| {
        s.navigate(file_route(&ws.id, "new.txt", None), cx)
    });
    wait(cx, &shell, "the untracked file", |cx, p| {
        let p = p?;
        let e = p.editor.as_ref()?;
        (p.selected == Some(DiffSelection::new("new.txt", DiffMode::Untracked))
            && !e.loading
            && e.draft == "fresh\n"
            && drawn(cx, "git-file-editor-textarea"))
        .then_some(())
    });
    click(cx, "git-file-editor-textarea");
    cx.simulate_keystrokes("cmd-end");
    cx.simulate_input("more\n");
    settle(cx);
    wait(cx, &shell, "the dirty draft", |_, p| {
        p?.editor.as_ref()?.dirty().then_some(())
    });
    cx.simulate_keystrokes("cmd-s");
    wait(cx, &shell, "the saved edit", |_, p| {
        let e = p?.editor.as_ref()?;
        (!e.dirty() && !e.saving).then_some(())
    });
    assert_eq!(
        std::fs::read_to_string(repo.join("new.txt")).unwrap(),
        "fresh\nmore\n"
    );

    // ── an unknown path: nothing pending
    shell.update(cx, |s, cx| {
        s.navigate(file_route(&ws.id, "nope.txt", None), cx)
    });
    wait(cx, &shell, "the notice", |cx, p| {
        (p?.selected.is_none() && drawn(cx, "git-window-no-changes")).then_some(())
    });

    // ── Back, three times: the page gone, the rails back
    for _ in 0..3 {
        click(cx, "history-back");
    }
    assert_eq!(cx.read(|cx| shell.read(cx).state().route().clone()), before);
    assert!(cx.read(|cx| shell.read(cx).git_file_screen()).is_none());
    assert!(!drawn(cx, "git-window-header"));
    assert!(drawn(cx, "nav-rail"));
    // The repo itself: only the edit and the `git add`.
    assert_eq!(
        git(&repo, &["diff", "--cached", "--name-only"]),
        "tracked.txt\n"
    );
    assert_eq!(
        git(&repo, &["status", "--porcelain"]),
        "M  tracked.txt\n?? new.txt\n"
    );

    w.shutdown();
}
