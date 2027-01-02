//! The shell in a headless GPUI window (`TestAppContext`, CoreText for real
//! glyph widths): clicks on the rails, tabs and title bar, the shortcuts as
//! key presses, focus mode, the overflow menu, "Close all", the appearance
//! toggle and a data-source change. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Duration;

use claudius_app::data::{ShellChange, ShellData};
use claudius_app::fixture::FixtureShellData;
use claudius_app::nav::FocusLevel;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_gpui_theme::{ThemeName, hsla};
use claudius_theme::Theme as Tokens;
use claudius_ui_driver::Drive as _;
use gpui::{Entity, TestAppContext, VisualTestContext, WindowAppearance, px, size};
use gpui_kit::component::ActiveTheme as _;

const W1: &str = "wks_3f2a9c81d0e4";
const W2: &str = "wks_7b41e05c92aa";
const W3: &str = "wks_c09d4e7f1b36";
const PINNED: &str = "8c1f0b2e-5d4a-4f7e-9a61-2b3c4d5e6f70";
const RUNNING: &str = "3e9a7c41-0b2d-4e8f-8c6a-1d2e3f405162";
const NEEDS: &str = "b7d24f19-6c3e-4a5b-9d8e-7f6a5b4c3d2e";
const UNTITLED: &str = "51c0e8a3-9f7b-4d2c-a1e6-0b9c8d7e6f5a";
const NO_ROW: &str = "0f4b8c2a-7e6d-4c5b-9a3f-2e1d0c9b8a7f";

fn app() -> TestAppContext {
    let cx = claudius_ui_driver::app();
    cx.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    cx
}

fn open(
    app: &mut TestAppContext,
    data: Arc<FixtureShellData>,
    appearance: Appearance,
) -> (Entity<Shell>, &mut VisualTestContext) {
    let data: Arc<dyn ShellData> = data;
    claudius_ui_driver::open(app, size(px(1440.), px(900.)), |window, cx| {
        Shell::new(data, appearance, window, cx)
    })
}

fn builtin(app: &mut TestAppContext) -> (Entity<Shell>, &mut VisualTestContext) {
    open(
        app,
        Arc::new(FixtureShellData::builtin()),
        Appearance::Fixed(ThemeName::Dark),
    )
}

fn route(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Route {
    cx.read(|cx| shell.read(cx).state().route().clone())
}

fn active_tab(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| {
        let s = shell.read(cx).state();
        let ws = s.active_workspace()?.id.clone();
        s.strip(&ws)?.active().map(str::to_owned)
    })
}

fn tabs(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.read(|cx| {
        let s = shell.read(cx).state();
        let ws = s.active_workspace().unwrap().id.clone();
        s.strip(&ws).unwrap().tabs().to_vec()
    })
}

fn workspace(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> String {
    cx.read(|cx| {
        shell
            .read(cx)
            .state()
            .active_workspace()
            .unwrap()
            .id
            .clone()
    })
}

#[test]
fn boot_draws_the_rails_the_tabs_and_the_bound_session() {
    let mut app = app();
    let (shell, cx) = builtin(&mut app);
    assert_eq!(route(&shell, cx), Route::chat(W1));
    for sel in [
        "workspace-rail",
        "nav-rail",
        "session-tabs",
        "ws-0",
        "ws-1",
        "ws-2",
        "nav-nav.chat",
        "nav-nav.workspace",
        "sys-Settings",
        "tab-0",
        "tab-5",
        "tabs-new",
        "tabs-close-all",
        "chat-session",
        "history-back",
        "appearance",
    ] {
        assert!(cx.drawn(sel), "{sel}");
    }
    // The gated tiles hide until the customizations are known.
    assert!(!cx.drawn("nav-nav.docker"));
    // Wide enough for every tab: no overflow chevron.
    assert!(!cx.drawn("tabs-overflow"));
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(RUNNING));
    // The rails sit left to right, the tabs over the screen.
    let ws = cx.bounds("workspace-rail");
    let nav = cx.bounds("nav-rail");
    let strip = cx.bounds("session-tabs");
    let screen = cx.bounds("screen");
    assert_eq!(f32::from(ws.size.width), 56.);
    assert_eq!(f32::from(nav.size.width), 56.);
    assert_eq!(f32::from(strip.size.height), 36.);
    assert!(nav.origin.x >= ws.origin.x + ws.size.width);
    assert!(strip.origin.x >= nav.origin.x + nav.size.width);
    assert!(screen.origin.y >= strip.origin.y + strip.size.height);
    // The pinned tab is compact; the active one is wider than its label's
    // minimum.
    let pinned = cx.bounds("tab-0");
    let active = cx.bounds("tab-1");
    assert!(pinned.size.width < px(48.), "{:?}", pinned.size);
    assert!(active.size.width > pinned.size.width);
}

#[test]
fn nav_tiles_and_history_route() {
    let mut app = app();
    let (shell, cx) = builtin(&mut app);
    cx.click("nav-nav.git");
    assert_eq!(route(&shell, cx), Route::page(W1, WorkspacePage::Git));
    // The strip is the chat's.
    assert!(!cx.drawn("session-tabs"));
    assert!(cx.drawn("placeholder"));
    cx.click("nav-nav.sessions");
    assert_eq!(route(&shell, cx), Route::page(W1, WorkspacePage::Sessions));
    cx.click("history-back");
    assert_eq!(route(&shell, cx), Route::page(W1, WorkspacePage::Git));
    cx.click("history-back");
    assert_eq!(route(&shell, cx), Route::chat(W1));
    assert!(cx.drawn("session-tabs"));
    cx.click("history-forward");
    assert_eq!(route(&shell, cx), Route::page(W1, WorkspacePage::Git));
    cx.click("sys-Plugins");
    assert_eq!(route(&shell, cx), Route::Plugins);
    cx.click("sys-Account");
    assert_eq!(route(&shell, cx), Route::Usage);
    // A global page keeps the rails.
    assert!(cx.drawn("nav-rail") && cx.drawn("workspace-rail"));
    cx.click("nav-nav.chat");
    assert_eq!(route(&shell, cx), Route::chat(W1));
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(RUNNING));
}

#[test]
fn nav_and_history_shortcuts() {
    let mut app = app();
    let (shell, cx) = builtin(&mut app);
    cx.press("cmd-alt-g");
    assert_eq!(route(&shell, cx), Route::page(W1, WorkspacePage::Git));
    cx.press("cmd-alt-f");
    assert_eq!(
        route(&shell, cx),
        Route::page(
            W1,
            WorkspacePage::Files {
                root: None,
                path: None,
                line: None,
            }
        )
    );
    cx.press("cmd-alt-w");
    assert_eq!(route(&shell, cx), Route::page(W1, WorkspacePage::Workspace));
    cx.press("cmd-alt-m");
    assert_eq!(route(&shell, cx), Route::page(W1, WorkspacePage::Memory));
    cx.press("cmd-[");
    assert_eq!(route(&shell, cx), Route::page(W1, WorkspacePage::Workspace));
    cx.press("cmd-]");
    assert_eq!(route(&shell, cx), Route::page(W1, WorkspacePage::Memory));
    cx.press("cmd-,");
    assert_eq!(route(&shell, cx), Route::Settings);
    // The nav shortcuts work off the workspace pages too.
    cx.press("cmd-alt-c");
    assert_eq!(route(&shell, cx), Route::chat(W1));
    // A gated tile's shortcut does nothing while it's hidden.
    cx.press("cmd-alt-d");
    assert_eq!(route(&shell, cx), Route::chat(W1));
}

#[test]
fn tab_clicks_activate_close_and_open() {
    let mut app = app();
    let (shell, cx) = builtin(&mut app);
    cx.click("tab-2");
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(NEEDS));
    cx.click("tab-0");
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(PINNED));
    // Active, the pinned tab draws its label and buttons.
    assert!(cx.drawn("tab-close-0"));
    cx.click("tab-close-0");
    assert_eq!(tabs(&shell, cx).len(), 5);
    assert!(!tabs(&shell, cx).contains(&PINNED.to_owned()));
    // The first tab's "left neighbour" is the new first tab.
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(RUNNING));
    cx.click("tabs-new");
    let all = tabs(&shell, cx);
    assert_eq!(all.len(), 6);
    let new = active_tab(&shell, cx).unwrap();
    assert_eq!(all.last(), Some(&new));
    assert!(cx.drawn("chat-session"));
    // Pin from the strip: it moves first.
    cx.click("tab-pin-1");
    assert_eq!(tabs(&shell, cx)[0], NEEDS);
}

/// GF976: without an action of the user's, and with the strip of then.
#[test]
fn a_strip_that_couldnt_be_saved_is_saved_later() {
    let mut app = app();
    let data = Arc::new(FixtureShellData::builtin());
    let (shell, cx) = open(&mut app, data.clone(), Appearance::Fixed(ThemeName::Dark));
    let saved = || data.snapshot().open_tabs[W1].clone();
    let before = saved();
    data.fail_tab_saves(true);
    let close = |cx: &mut VisualTestContext, id: &str| {
        shell.update(cx, |s, cx| s.update_state(cx, |st| st.close_tab(id)));
        cx.settle();
    };
    close(cx, UNTITLED);
    cx.advance(Duration::from_secs(5));
    // It failed again; another tab goes meanwhile, and the labels' width.
    close(cx, NO_ROW);
    shell.update(cx, |s, cx| {
        s.update_state(cx, |st| st.set_label_width(333.))
    });
    cx.settle();
    assert_eq!(saved(), before);
    data.fail_tab_saves(false);
    cx.advance(Duration::from_secs(70));
    assert_eq!(saved().tabs, tabs(&shell, cx));
    assert!(!saved().tabs.iter().any(|t| t == UNTITLED || t == NO_ROW));
    assert_eq!(saved().label_max_width, 333.);
}

/// GF976: a chat that comes back saves its strip before it reads it.
#[test]
fn a_chat_that_comes_back_keeps_a_strip_that_couldnt_be_saved() {
    for fails in [false, true] {
        let mut app = app();
        let data = Arc::new(FixtureShellData::builtin());
        let (shell, cx) = open(&mut app, data.clone(), Appearance::Fixed(ThemeName::Dark));
        data.fail_tab_saves(true);
        shell.update(cx, |s, cx| {
            s.update_state(cx, |st| st.session_created(W1, "opened"))
        });
        cx.settle();
        cx.click("nav-nav.git");
        data.fail_tab_saves(fails);
        cx.click("nav-nav.chat");
        cx.settle();
        let shown = tabs(&shell, cx);
        assert!(shown.iter().any(|t| t == "opened"), "{shown:?}");
        data.fail_tab_saves(false);
        cx.advance(Duration::from_secs(70));
        assert_eq!(data.snapshot().open_tabs[W1].tabs, shown);
    }
}

#[test]
fn tab_shortcuts() {
    let mut app = app();
    let (shell, cx) = builtin(&mut app);
    cx.press("cmd-alt-right");
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(NEEDS));
    cx.press("cmd-alt-left");
    cx.press("cmd-alt-left");
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(PINNED));
    cx.press("cmd-alt-left");
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(NO_ROW));
    cx.press("cmd-4");
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(UNTITLED));
    cx.press("cmd-shift-2");
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(RUNNING));
    // macOS can report ⌘⇧3 as ⌘#.
    cx.press("cmd-#");
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(NEEDS));
    cx.press("cmd-9");
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(NO_ROW));
    cx.press("cmd-w");
    assert_eq!(tabs(&shell, cx).len(), 5);
    assert_eq!(
        active_tab(&shell, cx).as_deref(),
        Some("e2a96d07-4b1c-4f3e-8d5a-6c7b8a9f0e1d")
    );
    cx.press("cmd-shift-t");
    assert_eq!(tabs(&shell, cx).len(), 6);
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(NO_ROW));
    cx.press("cmd-t");
    assert_eq!(tabs(&shell, cx).len(), 7);
    // Off the chat the tab shortcuts do nothing.
    cx.press("cmd-alt-g");
    let before = tabs(&shell, cx);
    cx.press("cmd-w");
    cx.press("cmd-t");
    cx.press("cmd-1");
    assert_eq!(tabs(&shell, cx), before);
}

#[test]
fn workspace_tiles_and_shortcuts_switch() {
    let mut app = app();
    let data = Arc::new(FixtureShellData::builtin());
    let (shell, cx) = open(&mut app, data.clone(), Appearance::Fixed(ThemeName::Dark));
    cx.click("ws-1");
    assert_eq!(workspace(&shell, cx), W2);
    assert_eq!(route(&shell, cx), Route::chat(W2));
    assert_eq!(tabs(&shell, cx).len(), 3);
    // The store heard the selection.
    assert_eq!(data.snapshot().workspaces.active_id.as_deref(), Some(W2));
    // W2's rail is in its saved order: Files third.
    let files = cx.bounds("nav-nav.files");
    let sessions = cx.bounds("nav-nav.sessions");
    assert!(files.origin.y < sessions.origin.y);
    cx.press("cmd-alt-g");
    cx.press("cmd-shift-]");
    assert_eq!(route(&shell, cx), Route::chat(W3));
    cx.press("cmd-}");
    assert_eq!(workspace(&shell, cx), W1);
    cx.press("cmd-shift-[");
    assert_eq!(workspace(&shell, cx), W3);
    cx.press("cmd-{");
    // Back on W2: the page last open there.
    assert_eq!(route(&shell, cx), Route::page(W2, WorkspacePage::Git));
    cx.press("cmd-alt-1");
    assert_eq!(route(&shell, cx), Route::chat(W1));
    cx.press("cmd-alt-9");
    assert_eq!(workspace(&shell, cx), W1);
    cx.click("ws-2");
    assert_eq!(workspace(&shell, cx), W3);
}

#[test]
fn focus_mode_hides_the_rails_on_the_chat() {
    let mut app = app();
    let (shell, cx) = builtin(&mut app);
    cx.press("cmd-.");
    assert_eq!(
        cx.read(|cx| shell.read(cx).state().focus()),
        FocusLevel::Focus
    );
    assert!(!cx.drawn("nav-rail"));
    assert!(cx.drawn("workspace-rail"));
    cx.press("cmd-.");
    assert!(!cx.drawn("nav-rail") && !cx.drawn("workspace-rail"));
    // The strip stays.
    assert!(cx.drawn("session-tabs"));
    // Other pages show the rails, and ⌘. does nothing there.
    cx.press("cmd-alt-g");
    assert!(cx.drawn("nav-rail") && cx.drawn("workspace-rail"));
    cx.press("cmd-.");
    assert_eq!(
        cx.read(|cx| shell.read(cx).state().focus()),
        FocusLevel::Zen
    );
    cx.press("cmd-alt-c");
    assert!(!cx.drawn("nav-rail"));
    cx.press("cmd-.");
    assert!(cx.drawn("nav-rail") && cx.drawn("workspace-rail"));
}

#[test]
fn close_all_asks_first() {
    let mut app = app();
    let (shell, cx) = builtin(&mut app);
    cx.click("tabs-close-all");
    let message = cx.read(|cx| shell.read(cx).confirm().map(|c| c.message.clone()));
    assert_eq!(
        message.as_deref(),
        Some("Close 5 unpinned tabs? 1 pinned tab and sessions on disk remain.")
    );
    assert!(cx.drawn("confirm-yes"));
    cx.click("confirm-no");
    assert!(cx.read(|cx| shell.read(cx).confirm().is_none()));
    assert_eq!(tabs(&shell, cx).len(), 6);
    cx.click("tabs-close-all");
    cx.click("confirm-yes");
    assert_eq!(tabs(&shell, cx), [PINNED]);
    assert!(!cx.drawn("confirm-yes"));
    // The bound session lingers: the chat still shows it, no tab is active.
    assert_eq!(active_tab(&shell, cx), None);
}

/// The page under the question does nothing, as under a browser's
/// `confirm()`, and OK closes the tabs it counted (GF201).
#[test]
fn close_all_closes_the_tabs_it_counted() {
    let mut app = app();
    let (shell, cx) = builtin(&mut app);
    let before = (route(&shell, cx), tabs(&shell, cx));
    cx.click("tabs-close-all");
    for keys in ["cmd-w", "cmd-alt-g", "cmd-k", "cmd-alt-2", "cmd-f", "cmd-,"] {
        cx.press(keys);
    }
    assert_eq!((route(&shell, cx), tabs(&shell, cx)), before);
    assert!(cx.read(|cx| shell.read(cx).overlay_kind().is_none()));
    assert!(!cx.drawn("transcript-search"));
    // A session made before the question joins the strip under it.
    shell.update(cx, |s, cx| {
        s.update_state(cx, |st| st.add_split_tab(W1, "late"))
    });
    cx.click("confirm-yes");
    assert_eq!(tabs(&shell, cx), [PINNED, "late"]);
}

/// "Close all tabs" is the browser's `confirm()` (ChatSurface.tsx:908) on
/// the shared dialog (U35a): the shell's 380px card, OK (the default
/// button) focused on open so Space presses it, Escape keeps the tabs, Tab
/// moves to Cancel, and focus goes back where it was.
#[test]
fn close_all_confirm_has_the_browsers_keys() {
    let mut app = app();
    let (shell, cx) = builtin(&mut app);
    let before = cx.update(|window, cx| window.focused(cx));
    cx.click("tabs-close-all");
    let card = cx.bounds("confirm-card");
    assert_eq!(f32::from(card.size.width), 380.);
    // Over the whole window (1440 wide), in its middle.
    assert_eq!(f32::from(card.center().x), 720.);
    assert!(cx.drawn("confirm-message"));
    assert!(cx.drawn("confirm-no"));
    let focused = cx.update(|window, cx| window.focused(cx));
    assert!(focused.is_some() && focused != before, "OK has focus");

    cx.press("escape");
    assert!(cx.read(|cx| shell.read(cx).confirm().is_none()));
    assert!(!cx.drawn("confirm-card"));
    assert_eq!(tabs(&shell, cx).len(), 6);
    assert_eq!(cx.update(|window, cx| window.focused(cx)), before);

    // OK → Tab → Cancel; Space presses Cancel.
    cx.click("tabs-close-all");
    cx.press("tab");
    cx.press("space");
    assert!(cx.read(|cx| shell.read(cx).confirm().is_none()));
    assert_eq!(tabs(&shell, cx).len(), 6);

    // Space on open presses OK (let go first: a held one does nothing).
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("space").unwrap(),
    });
    cx.click("tabs-close-all");
    cx.press("space");
    assert!(cx.read(|cx| shell.read(cx).confirm().is_none()));
    assert_eq!(tabs(&shell, cx), [PINNED]);
    assert_eq!(cx.update(|window, cx| window.focused(cx)), before);
}

/// Enter is OK, even with Cancel focused (macOS's Return clicks the default
/// button, not the focused one).
#[test]
fn close_all_confirm_enter_closes_the_tabs() {
    let mut app = app();
    let (shell, cx) = builtin(&mut app);
    cx.click("tabs-close-all");
    cx.press("tab");
    cx.press("enter");
    assert!(cx.read(|cx| shell.read(cx).confirm().is_none()));
    assert!(!cx.drawn("confirm-card"));
    assert_eq!(tabs(&shell, cx), [PINNED]);
}

#[test]
fn narrow_windows_overflow_into_the_menu() {
    let mut app = app();
    let (shell, cx) = builtin(&mut app);
    cx.simulate_resize(size(px(760.), px(600.)));
    cx.settle();
    let hidden = cx.read(|cx| shell.read(cx).hidden_tabs().to_vec());
    assert!(!hidden.is_empty());
    assert!(
        !hidden.contains(&RUNNING.to_owned()),
        "the active tab stays"
    );
    assert!(cx.drawn("tabs-overflow"));
    // U39 keeps off-screen tabs mounted. Only fully visible tabs fit
    // inside the viewport, and the + button stays outside it.
    let viewport = cx.bounds("session-tabs-scroller");
    let plus = cx.bounds("tabs-new");
    assert!(plus.left() >= viewport.right());
    assert!(plus.right() <= cx.bounds("session-tabs").right());
    for (i, id) in tabs(&shell, cx).iter().enumerate() {
        let b = cx.bounds(&format!("tab-{i}"));
        let fits = b.left() >= viewport.left() - px(1.) && b.right() <= viewport.right() + px(1.);
        assert_eq!(fits, !hidden.contains(id), "tab {i}");
    }
    cx.click("tabs-overflow");
    assert!(cx.read(|cx| shell.read(cx).overflow_open()));
    assert!(cx.drawn("overflow-5"));
    cx.click("overflow-5");
    assert_eq!(active_tab(&shell, cx).as_deref(), Some(NO_ROW));
    assert!(!cx.read(|cx| shell.read(cx).overflow_open()));
    // The newly active tab is drawn now; something else is hidden.
    assert!(cx.drawn("tab-5"));
    let hidden = cx.read(|cx| shell.read(cx).hidden_tabs().to_vec());
    assert!(!hidden.contains(&NO_ROW.to_owned()));
    // Closing a hidden tab from the menu keeps the menu open.
    cx.click("tabs-overflow");
    let first_hidden = cx.read(|cx| shell.read(cx).hidden_tabs()[0].clone());
    let idx = tabs(&shell, cx)
        .iter()
        .position(|t| *t == first_hidden)
        .unwrap();
    cx.click(&format!("overflow-close-{idx}"));
    assert!(!tabs(&shell, cx).contains(&first_hidden));
    assert!(cx.read(|cx| shell.read(cx).overflow_open()));
    // Wide again: everything fits.
    cx.simulate_resize(size(px(1600.), px(900.)));
    cx.settle();
    assert!(cx.read(|cx| shell.read(cx).hidden_tabs().is_empty()));
    assert!(!cx.drawn("tabs-overflow"));
}

#[test]
fn appearance_follows_the_system_and_switches() {
    let mut app = app();
    let (shell, cx) = open(
        &mut app,
        Arc::new(FixtureShellData::builtin()),
        Appearance::System,
    );
    let theme = |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).theme());
    let system = cx.update(|window, _| window.appearance());
    let expect = Appearance::System.theme(system);
    assert_eq!(theme(cx), expect);
    assert_eq!(
        cx.read(|cx| cx.theme().background),
        hsla(Tokens::of(expect).palette.background)
    );
    cx.click("appearance");
    assert_eq!(theme(cx), ThemeName::Light);
    assert_eq!(
        cx.read(|cx| cx.theme().background),
        hsla(Tokens::of(ThemeName::Light).palette.background)
    );
    cx.press("cmd-alt-shift-l");
    assert_eq!(theme(cx), ThemeName::Dark);
    assert!(cx.read(|cx| cx.theme().mode.is_dark()));
    cx.click("appearance");
    assert_eq!(
        cx.read(|cx| shell.read(cx).appearance()),
        Appearance::System
    );
    assert_eq!(theme(cx), expect);

    assert_eq!(
        Appearance::System.theme(WindowAppearance::VibrantDark),
        ThemeName::Dark
    );
    assert_eq!(
        Appearance::System.theme(WindowAppearance::VibrantLight),
        ThemeName::Light
    );
    assert_eq!(
        Appearance::Fixed(ThemeName::Paper).theme(WindowAppearance::Dark),
        ThemeName::Paper
    );
    assert_eq!(Appearance::parse("system"), Some(Appearance::System));
    assert_eq!(
        Appearance::parse("synthwave"),
        Some(Appearance::Fixed(ThemeName::Synthwave))
    );
    assert_eq!(Appearance::parse("nope"), None);
}

#[test]
fn data_changes_reach_the_screen() {
    let mut app = app();
    let data = Arc::new(FixtureShellData::builtin());
    let (shell, cx) = open(&mut app, data.clone(), Appearance::Fixed(ThemeName::Light));
    // A session renamed and finishing its turn elsewhere.
    data.change(
        ShellChange::Sessions {
            workspace_id: W1.into(),
        },
        |f| {
            let s = f.sessions.iter_mut().find(|s| s.id == UNTITLED).unwrap();
            s.title = Some("Renamed elsewhere".into());
        },
    );
    cx.settle();
    let label = cx.read(|cx| {
        let views = shell.read(cx).state().tab_views(None, 2026);
        views
            .iter()
            .find(|v| v.id == UNTITLED)
            .unwrap()
            .label
            .clone()
    });
    assert_eq!(label, "Renamed elsewhere");
    // A workspace added in another window shows on the rail.
    data.change(ShellChange::Workspaces, |f| {
        let mut w = f.workspaces.workspaces[2].clone();
        w.id = "wks_0123456789ab".into();
        w.name = "added".into();
        f.workspaces.workspaces.push(w);
    });
    cx.settle();
    assert!(cx.drawn("ws-3"));
    // The tab changes were saved as they happened.
    cx.click("tab-3");
    assert_eq!(
        data.snapshot().open_tabs[W1].active_id.as_deref(),
        Some(UNTITLED)
    );
}

/// `workspace-cwd-binding.spec.ts`: the Agents list is re-read against the
/// active workspace's root on each tile click (A's agent, then B's, then
/// A's again), with the spec's route memory seeded so each tile lands on
/// its Agents page.
mod workspace_cwd_binding {
    use std::sync::Mutex;

    use claudius_agents_page::AgentsData;
    use claudius_agents_page::data::{LoadedReply, Reply};
    use claudius_agents_page::fixture::{agent, agent_md};
    use claudius_agents_page::types::{AgentScope, ScopeFiles};
    use futures::future::{BoxFuture, FutureExt as _};
    use serde_json::{Value, json};

    use super::*;

    const W1_ROOT: &str = "/Users/demo/src/claudius";
    const W2_ROOT: &str = "/Users/demo/src/claudius-rust";

    /// Each root's one project agent (the spec's scratch workspaces, :30-41),
    /// and the cwds listed.
    #[derive(Default)]
    struct PerRoot {
        listed: Mutex<Vec<String>>,
    }

    impl AgentsData for PerRoot {
        fn list(&self, cwd: &str) -> BoxFuture<'static, Result<Vec<ScopeFiles>, String>> {
            self.listed.lock().unwrap().push(cwd.to_owned());
            let only = match cwd {
                W1_ROOT => Some(("alpha-only", "present in workspace A only", "A-body")),
                W2_ROOT => Some(("beta-only", "present in workspace B only", "B-body")),
                _ => None,
            };
            let files = only
                .map(|(name, description, body)| {
                    let front = format!("name: {name}\ndescription: {description}");
                    agent(
                        AgentScope::Project,
                        name,
                        json!({ "name": name, "description": description }),
                        &agent_md(&front, &format!("{body}\n")),
                    )
                })
                .into_iter()
                .collect();
            let scopes = vec![
                ScopeFiles {
                    scope: AgentScope::User,
                    files: Vec::new(),
                },
                ScopeFiles {
                    scope: AgentScope::Project,
                    files,
                },
            ];
            async move { Ok(scopes) }.boxed()
        }

        fn put(&self, _: AgentScope, _: &str, _: &str, _: &str) -> BoxFuture<'static, Reply> {
            async { Reply::Ok }.boxed()
        }

        fn delete(&self, _: AgentScope, _: &str, _: &str) -> BoxFuture<'static, Reply> {
            async { Reply::Ok }.boxed()
        }

        fn sessions(&self) -> BoxFuture<'static, Result<Value, String>> {
            async { Ok(json!([])) }.boxed()
        }

        fn session_agents(&self, _: &str) -> BoxFuture<'static, LoadedReply> {
            async { LoadedReply::Agents(Vec::new()) }.boxed()
        }
    }

    /// Which of the two agents the Agents sidebar draws.
    fn listed_agents(cx: &mut VisualTestContext) -> Vec<&'static str> {
        let aside = cx.bounds("agents-aside");
        ["alpha-only", "beta-only"]
            .into_iter()
            .filter(|name| {
                cx.try_bounds(&format!("agent-row-project-{name}"))
                    .is_some_and(|row| aside.contains(&row.center()))
            })
            .collect()
    }

    #[test]
    fn the_agents_list_follows_the_workspace_tiles() {
        let mut app = app();
        let (shell, cx) = builtin(&mut app);
        let data = Arc::new(PerRoot::default());
        let d: Arc<dyn AgentsData> = data.clone();
        cx.update(|_, cx| {
            shell.update(cx, |s, cx| {
                s.set_agents_data(d, cx);
                s.update_state(cx, |st| {
                    st.remember_page(W1, WorkspacePage::Agents);
                    st.remember_page(W2, WorkspacePage::Agents);
                    st.navigate(Route::page(W1, WorkspacePage::Agents))
                });
            })
        });
        cx.settle();
        let last_listed = || data.listed.lock().unwrap().last().cloned();
        assert_eq!(route(&shell, cx), Route::page(W1, WorkspacePage::Agents));
        assert_eq!(listed_agents(cx), ["alpha-only"]);
        assert_eq!(last_listed().as_deref(), Some(W1_ROOT));

        cx.click("ws-1");
        assert_eq!(workspace(&shell, cx), W2);
        assert_eq!(route(&shell, cx), Route::page(W2, WorkspacePage::Agents));
        assert_eq!(listed_agents(cx), ["beta-only"]);
        assert_eq!(last_listed().as_deref(), Some(W2_ROOT));

        cx.click("ws-0");
        assert_eq!(workspace(&shell, cx), W1);
        assert_eq!(route(&shell, cx), Route::page(W1, WorkspacePage::Agents));
        assert_eq!(listed_agents(cx), ["alpha-only"]);
        assert_eq!(last_listed().as_deref(), Some(W1_ROOT));
    }
}

/// GF659: a draw of the chat page built a view of every tab for each of its
/// parts that needs the active one.
#[test]
fn a_draw_builds_the_tabs_views_twice_at_most() {
    use claudius_app::state::tab_view_builds;
    let mut app = app();
    let (shell, cx) = builtin(&mut app);
    cx.run_until_parked();
    let count = |cx: &mut VisualTestContext, f: &mut dyn FnMut(&mut VisualTestContext)| {
        let before = tab_view_builds();
        f(cx);
        tab_view_builds() - before
    };
    let frame = count(cx, &mut |cx| {
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
    });
    assert!((1..=2).contains(&frame), "{frame} builds");
    // GP05: nor does it copy the workspaces for the status line again.
    let entries = claudius_app::status::workspace_entries_made();
    for _ in 0..10 {
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    let made = claudius_app::status::workspace_entries_made() - entries;
    assert!(
        (1..=10).contains(&made),
        "{made} copies in ten draws: the chat's own each"
    );
    let active = active_tab(&shell, cx);
    assert!(active.is_some());
    let asked = count(cx, &mut |cx| {
        assert_eq!(cx.read(|cx| shell.read(cx).chat_tab()), active);
    });
    assert_eq!(asked, 0);
}
