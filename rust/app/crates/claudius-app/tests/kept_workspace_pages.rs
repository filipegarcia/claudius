//! U21p6b7, U21p6b11, U21p6b8, U13g2: the workspace pages on a kept,
//! deleted workspace, in the headless shell over the bundled fixture. The
//! route is a page of docs-site; another client deletes docs-site, the list
//! re-read drops it and the guard keeps the page (U21p6i6). The pages that
//! read `useActiveCwd()` follow `activeId`, which no longer resolves to the
//! route's workspace (`urlMatch` needs the list to hold it,
//! useWorkspaces.ts:72-75) but to the store's other one, so each stays
//! mounted and its `[cwd]` code runs again over that workspace's root. The
//! pages that read the workspace itself read the route's entry
//! (`routeWorkspace`, U21p6b11), which is gone:
//!
//! - Agents, Assets, Hooks, MCP, Memory, Skills and Permissions keep their
//!   local state and read the active workspace's root (Permissions' rules
//!   too, with its `?cwd=`, U13g2);
//! - Cost reads it too, and its 30 s poll answers (no "refreshing…" left on);
//! - Git shows "No active workspace." and reads nothing (git/page.tsx:116-123);
//! - Files shows "No active workspace.", drops the open file and its draft,
//!   keeps the route's pathname, and reads and writes nothing, Save
//!   included (files/page.tsx:72, :114-127); it reads nothing while the
//!   guard asks either, nor when another client moves the active
//!   workspace's root (U21p6b10);
//! - the Workspace settings page shows "No active workspace." with no form,
//!   and its Save and Delete send nothing (workspace/page.tsx, U21p6b8);
//! - the Git file page reads the route's id (git/file/page.tsx:28): it stays
//!   on docs-site and its failing status poll shows the error banner over
//!   the last status (GitFileWindow.tsx:72-77);
//! - the route memory goes under `activeId` (WorkspaceSwitcher.tsx:160-163),
//!   so the active workspace's tile opens the kept page's inner path.
//!
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_app::data::{ShellData, Workspace};
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_gpui_theme::ThemeName;
use claudius_workspaces_ui::WorkspacesData;
use futures::FutureExt as _;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;

/// The bundled fixture's workspaces: claudius, rust-port, docs-site.
const W1: &str = "wks_3f2a9c81d0e4";
const W2: &str = "wks_7b41e05c92aa";
const W3: &str = "wks_c09d4e7f1b36";

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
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

fn route(cx: &mut VisualTestContext, shell: &Entity<Shell>) -> Route {
    cx.read(|cx| shell.read(cx).state().route().clone())
}

fn go(cx: &mut VisualTestContext, shell: &Entity<Shell>, id: &str, page: WorkspacePage) {
    shell.update(cx, |s, cx| s.navigate(Route::page(id, page), cx));
    settle(cx);
}

/// The shell over the bundled fixture, as `main.rs` wires it over no
/// backend: the dialogs' data shares the shell's store, so another client
/// can delete a workspace through it.
fn open(app: &mut TestAppContext) -> (FixtureShellData, Entity<Shell>, &mut VisualTestContext) {
    app.update(|cx| claudius_app::init(ThemeName::Light, cx));
    let fixture = FixtureShellData::builtin();
    let dialogs: Arc<dyn WorkspacesData> = Arc::new(fixture.workspaces_data());
    let data: Arc<dyn ShellData> = Arc::new(fixture.clone());
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::new(data, Appearance::Fixed(ThemeName::Light), window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(1600.)));
    shell.update(cx, |s, cx| s.set_workspaces_data(dialogs, cx));
    settle(cx);
    (fixture, shell, cx)
}

/// Another client deletes `id` (its `DELETE /api/workspaces/<id>`), and
/// this window's list re-read drops it.
fn delete_elsewhere(cx: &mut VisualTestContext, fixture: &FixtureShellData, id: &str) {
    let other = fixture.workspaces_data();
    assert!(other.remove(id).now_or_never().expect("answers at once"));
    settle(cx);
}

/// Another client deletes docs-site while the route shows its `page`: the
/// route stays, the guard keeps it, and the store's other workspace is
/// active. Returns that workspace.
fn delete_docs_site(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    fixture: &FixtureShellData,
    page: WorkspacePage,
) -> Workspace {
    let docs_root = cx.read(|cx| {
        shell
            .read(cx)
            .state()
            .workspaces()
            .iter()
            .find(|w| w.id == W3)
            .map(|w| w.root_path.clone())
            .expect("docs-site is listed")
    });
    delete_elsewhere(cx, fixture, W3);
    assert_eq!(route(cx, shell), Route::page(W3, page));
    let state = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            let st = shell.read(cx).state();
            (
                st.is_checking_workspace(),
                st.workspaces().iter().any(|w| w.id == W3),
                st.active_workspace().cloned(),
            )
        })
    };
    let (checking, listed, active) = state(cx);
    assert!(!checking && !listed);
    let next = active.expect("another workspace is active");
    assert_ne!(next.id, W3);
    assert_ne!(next.root_path, docs_root, "the pages' cwd moves");
    next
}

/// What a workspace page reads (`ShellState::page_workspace`, no GPUI): the
/// route's entry while the list holds it; nothing off workspace routes or
/// while the guard asks; the active workspace once the guard keeps an id
/// the list dropped, or lets one through with a 200; none (`cwd` `""`)
/// when the list holds no workspace; the active one too after a failed
/// list read, which lets the page render (WorkspaceRedirects.tsx:183).
/// `listed()` is the route's entry alone, never the active one.
#[test]
fn a_page_reads_the_route_s_workspace_while_listed_else_the_active_one() {
    use claudius_app::data::ShellChange;
    use claudius_app::state::{Effect, ShellState};
    use futures::executor::block_on;

    let data = FixtureShellData::builtin();
    let mut st = ShellState::new();
    let list = |d: &FixtureShellData| block_on(d.workspaces()).unwrap();
    let ask = |fx: &[Effect]| {
        fx.iter().find_map(|e| match e {
            Effect::CheckWorkspace { ask, .. } => Some(*ask),
            _ => None,
        })
    };
    let read = |st: &ShellState| {
        st.page_workspace()
            .map(|p| (p.route.to_owned(), p.active.map(|w| w.id.clone()), p.cwd()))
    };
    // Before the list: the guard renders nothing (`loading`, no `seenId`).
    st.navigate(Route::page(W3, WorkspacePage::Hooks));
    assert_eq!(read(&st), None);
    st.workspaces_loaded(list(&data));
    st.navigate(Route::page(W3, WorkspacePage::Hooks));
    let docs = st.workspaces()[2].root_path.clone();
    assert_eq!(read(&st), Some((W3.into(), Some(W3.into()), docs)));
    // The route's own entry (`routeWorkspace`, U21p6b11): Files and Git.
    let listed = |st: &ShellState| {
        st.page_workspace()
            .and_then(|p| p.listed())
            .map(|w| w.id.clone())
    };
    assert_eq!(listed(&st).as_deref(), Some(W3));

    // ── another client deletes docs-site: the store's workspace
    data.change(ShellChange::Workspaces, |f| {
        f.workspaces.workspaces.retain(|w| w.id != W3);
    });
    st.workspaces_loaded(list(&data));
    let active = st.active_workspace().cloned().unwrap();
    assert_ne!(active.id, W3);
    let kept = Some((W3.into(), Some(active.id.clone()), active.root_path.clone()));
    assert_eq!(read(&st), kept);
    assert_eq!(listed(&st), None, "not the store's other workspace");

    // ── off workspace routes, then Back: nothing while the guard asks;
    // a 200 lets the page through, over the store's workspace
    st.navigate(Route::Community);
    assert_eq!(read(&st), None);
    let n = ask(&st.back()).expect("the guard asks");
    assert!(st.is_checking_workspace());
    assert_eq!(read(&st), None);
    st.workspace_checked(n, Some(200));
    assert_eq!(read(&st), kept);

    // ── no workspace left: `useActiveCwd()` is `""`
    data.change(ShellChange::Workspaces, |f| f.workspaces.workspaces.clear());
    st.workspaces_loaded(list(&data));
    assert_eq!(read(&st), Some((W3.into(), None, String::new())));

    // ── a failed list read lets an unknown id's page render
    data.change(ShellChange::Workspaces, |f| {
        f.workspaces.workspaces.push(active.clone());
    });
    st.workspaces_loaded(list(&data));
    let unknown = "wks_000000000000";
    assert!(ask(&st.navigate(Route::page(unknown, WorkspacePage::Hooks))).is_some());
    assert_eq!(read(&st), None);
    st.workspaces_load_failed("HTTP 500");
    assert_eq!(
        read(&st),
        Some((unknown.into(), Some(active.id.clone()), active.root_path))
    );
}

/// Agents (agents/page.tsx:60, :80-138): the page stays on its Account
/// side and reads the active workspace's agents, then looks its session
/// up. With no workspace left, `useActiveCwd()` is `""`: the list is read
/// without a cwd.
#[test]
fn agents_read_the_active_workspace() {
    use claudius_agents_page::fixture::{Call, FixtureAgentsData};
    use claudius_agents_page::types::IaScope;

    let mut app = app();
    let (fixture, shell, cx) = open(&mut app);
    let data = FixtureAgentsData::demo();
    shell.update(cx, |s, cx| s.set_agents_data(Arc::new(data.clone()), cx));
    cx.update(|window, cx| shell.update(cx, |s, cx| s.make_all_pages(window, cx)));
    let screen = cx.read(|cx| shell.read(cx).agents_screen()).unwrap();
    let side = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            screen
                .read(cx)
                .page()
                .map(|p| (p.cwd().to_owned(), p.ia_scope))
        })
    };
    go(cx, &shell, W3, WorkspacePage::Agents);
    click(cx, "agents-scope-account");
    data.clear_calls();

    let next = delete_docs_site(cx, &shell, &fixture, WorkspacePage::Agents);
    assert_eq!(side(cx), Some((next.root_path.clone(), IaScope::Account)));
    assert!(drawn(cx, "agents-header"));
    assert_eq!(
        data.calls()[..2],
        [
            Call::List {
                cwd: next.root_path.clone()
            },
            Call::Sessions
        ]
    );

    // ── the others go too: no workspace, the server's own cwd
    data.clear_calls();
    for id in [W1, W2] {
        delete_elsewhere(cx, &fixture, id);
    }
    assert_eq!(route(cx, &shell), Route::page(W3, WorkspacePage::Agents));
    assert_eq!(side(cx), Some((String::new(), IaScope::Account)));
    assert!(data.calls().contains(&Call::List { cwd: String::new() }));
}

/// Assets (assets/page.tsx:16, useAssets.ts:33-63): the image filter stays,
/// the list is read for the active workspace's root.
#[test]
fn assets_read_the_active_workspace() {
    use claudius_assets::fixture::{Call, FixtureAssetsData};
    use claudius_assets::types::TypeFilter;

    let mut app = app();
    let (fixture, shell, cx) = open(&mut app);
    let data = FixtureAssetsData::demo();
    shell.update(cx, |s, cx| s.set_assets_data(Arc::new(data.clone()), cx));
    cx.update(|window, cx| shell.update(cx, |s, cx| s.make_all_pages(window, cx)));
    let screen = cx.read(|cx| shell.read(cx).assets_screen()).unwrap();
    let filter = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            screen
                .read(cx)
                .page()
                .map(|p| (p.cwd().to_owned(), p.type_filter))
        })
    };
    go(cx, &shell, W3, WorkspacePage::Assets);
    click(cx, "assets-type-image");
    let before = data.calls().len();

    let next = delete_docs_site(cx, &shell, &fixture, WorkspacePage::Assets);
    assert_eq!(
        filter(cx),
        Some((next.root_path.clone(), TypeFilter::Image))
    );
    assert!(drawn(cx, "assets-header"));
    let calls = data.calls();
    let Some(Call::List(q)) = calls.get(before) else {
        panic!("{:?}", &calls[before..]);
    };
    assert_eq!(
        (q.cwd.as_str(), q.type_filter),
        (next.root_path.as_str(), TypeFilter::Image)
    );
}

/// Cost (cost/page.tsx:28, `useCost(cwd)`): the Limits view stays, the
/// report, the loops and the limits are read for the active workspace's
/// root, and the 30 s poll's refresh answers ("refreshing…" doesn't stay).
#[test]
fn cost_reads_the_active_workspace() {
    use claudius_cost::fixture::{Call, FixtureCostData};
    use claudius_cost::page::View;

    let mut app = app();
    let (fixture, shell, cx) = open(&mut app);
    let data = FixtureCostData::demo();
    shell.update(cx, |s, cx| s.set_cost_data(Arc::new(data.clone()), cx));
    go(cx, &shell, W3, WorkspacePage::Cost);
    cx.update(|window, cx| shell.update(cx, |s, cx| s.make_all_pages(window, cx)));
    let screen = cx.read(|cx| shell.read(cx).cost_screen()).unwrap();
    screen.update(cx, |s, cx| s.act(|p| p.set_view(View::Limits), cx));
    settle(cx);
    let shown = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            screen
                .read(cx)
                .page()
                .map(|p| (p.cwd.clone(), p.view, p.loading))
        })
    };
    let before = data.calls().len();

    let next = delete_docs_site(cx, &shell, &fixture, WorkspacePage::Cost);
    let root = next.root_path.clone();
    assert_eq!(shown(cx), Some((Some(root.clone()), View::Limits, false)));
    let calls = data.calls()[before..].to_vec();
    assert!(calls.contains(&Call::Cost(root.clone())), "{calls:?}");
    assert!(calls.contains(&Call::Limits(root.clone())), "{calls:?}");

    // ── the poll
    let before = data.calls().len();
    cx.executor().advance_clock(Duration::from_secs(31));
    settle(cx);
    assert_eq!(data.calls()[before..], [Call::Cost(root.clone())]);
    assert_eq!(shown(cx), Some((Some(root), View::Limits, false)));
}

/// Hooks (hooks/page.tsx:49, :61): the search stays, the hooks are read for
/// the active workspace's root.
#[test]
fn hooks_read_the_active_workspace() {
    use claudius_hooks::fixture::{Call, FixtureHooksData};

    let mut app = app();
    let (fixture, shell, cx) = open(&mut app);
    let data = FixtureHooksData::demo();
    shell.update(cx, |s, cx| s.set_hooks_data(Arc::new(data.clone()), cx));
    cx.update(|window, cx| shell.update(cx, |s, cx| s.make_all_pages(window, cx)));
    let screen = cx.read(|cx| shell.read(cx).hooks_screen()).unwrap();
    let query = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            screen
                .read(cx)
                .page()
                .map(|p| (p.cwd().to_owned(), p.query.clone()))
        })
    };
    go(cx, &shell, W3, WorkspacePage::Hooks);
    cx.update(|window, cx| screen.update(cx, |s, cx| s.search("session", window, cx)));
    settle(cx);
    data.clear_calls();

    let next = delete_docs_site(cx, &shell, &fixture, WorkspacePage::Hooks);
    assert_eq!(query(cx), Some((next.root_path.clone(), "session".into())));
    assert!(drawn(cx, "hooks-header"));
    assert_eq!(
        data.calls(),
        [Call::List {
            cwd: next.root_path.clone()
        }]
    );
}

/// MCP (mcp/page.tsx:82): the open add form stays, the servers are read
/// for the active workspace's root.
#[test]
fn mcp_reads_the_active_workspace() {
    use claudius_mcp::fixture::{Call, FixtureMcpData};

    let mut app = app();
    let (fixture, shell, cx) = open(&mut app);
    let data = FixtureMcpData::demo();
    shell.update(cx, |s, cx| s.set_mcp_data(Arc::new(data.clone()), cx));
    cx.update(|window, cx| shell.update(cx, |s, cx| s.make_all_pages(window, cx)));
    let screen = cx.read(|cx| shell.read(cx).mcp_screen()).unwrap();
    let adding = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            screen
                .read(cx)
                .page()
                .map(|p| (p.cwd().to_owned(), p.show_add))
        })
    };
    go(cx, &shell, W3, WorkspacePage::Mcp);
    click(cx, "mcp-add");
    data.clear_calls();

    let next = delete_docs_site(cx, &shell, &fixture, WorkspacePage::Mcp);
    assert_eq!(adding(cx), Some((next.root_path.clone(), true)));
    assert!(drawn(cx, "mcp-header"));
    let calls = data.calls();
    assert!(
        calls
            .iter()
            .any(|c| matches!(c, Call::List { cwd, .. } if *cwd == next.root_path)),
        "{calls:?}"
    );
}

/// Memory (memory/page.tsx:26): the Account side stays, CLAUDE.md is read
/// for the active workspace's root.
#[test]
fn memory_reads_the_active_workspace() {
    use claudius_memory::fixture::{Call, FixtureMemoryData};
    use claudius_memory::types::IaScope;

    let mut app = app();
    let (fixture, shell, cx) = open(&mut app);
    let data = FixtureMemoryData::demo();
    shell.update(cx, |s, cx| s.set_memory_data(Arc::new(data.clone()), cx));
    cx.update(|window, cx| shell.update(cx, |s, cx| s.make_all_pages(window, cx)));
    let screen = cx.read(|cx| shell.read(cx).memory_screen()).unwrap();
    let side = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            screen
                .read(cx)
                .page()
                .map(|p| (p.cwd().to_owned(), p.ia_scope))
        })
    };
    go(cx, &shell, W3, WorkspacePage::Memory);
    click(cx, "memory-scope-account");
    data.clear_calls();

    let next = delete_docs_site(cx, &shell, &fixture, WorkspacePage::Memory);
    assert_eq!(side(cx), Some((next.root_path.clone(), IaScope::Account)));
    assert!(drawn(cx, "memory-header"));
    let calls = data.calls();
    assert!(
        calls.contains(&Call::ClaudeMd {
            cwd: next.root_path.clone()
        }),
        "{calls:?}"
    );
}

/// Skills (skills/page.tsx:82): the Account side stays, the skills are read
/// for the active workspace's root.
#[test]
fn skills_read_the_active_workspace() {
    use claudius_skills::fixture::{Call, FixtureSkillsData};
    use claudius_skills::types::IaScope;

    let mut app = app();
    let (fixture, shell, cx) = open(&mut app);
    let data = FixtureSkillsData::demo();
    shell.update(cx, |s, cx| s.set_skills_data(Arc::new(data.clone()), cx));
    cx.update(|window, cx| shell.update(cx, |s, cx| s.make_all_pages(window, cx)));
    let screen = cx.read(|cx| shell.read(cx).skills_screen()).unwrap();
    let side = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            screen
                .read(cx)
                .page()
                .map(|p| (p.cwd().to_owned(), p.ia_scope))
        })
    };
    go(cx, &shell, W3, WorkspacePage::Skills);
    click(cx, "skills-scope-account");
    data.clear_calls();

    let next = delete_docs_site(cx, &shell, &fixture, WorkspacePage::Skills);
    assert_eq!(side(cx), Some((next.root_path.clone(), IaScope::Account)));
    assert!(drawn(cx, "skills-header"));
    assert_eq!(
        data.calls(),
        [Call::List {
            cwd: next.root_path.clone()
        }]
    );
}

/// Permissions (permissions/page.tsx:53-91): the Account side stays; the
/// rules are read again with the active workspace's root as `?cwd=`
/// (`usePermissions(cwd)`, U13g2), and the session whose denials the page
/// shows is looked up for it. Auto mode carries no cwd and isn't read
/// again.
#[test]
fn permissions_read_the_active_workspace() {
    use claudius_permissions::fixture::{Call, FixturePermissionsData};
    use claudius_permissions::types::IaScope;

    let mut app = app();
    let (fixture, shell, cx) = open(&mut app);
    let data = FixturePermissionsData::demo();
    shell.update(cx, |s, cx| {
        s.set_permissions_data(Arc::new(data.clone()), cx)
    });
    cx.update(|window, cx| shell.update(cx, |s, cx| s.make_all_pages(window, cx)));
    let screen = cx.read(|cx| shell.read(cx).permissions_screen()).unwrap();
    let side = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            screen
                .read(cx)
                .page()
                .map(|p| (p.cwd().to_owned(), p.ia_scope))
        })
    };
    go(cx, &shell, W3, WorkspacePage::Permissions);
    click(cx, "permissions-scope-account");
    data.clear_calls();

    let next = delete_docs_site(cx, &shell, &fixture, WorkspacePage::Permissions);
    assert_eq!(side(cx), Some((next.root_path.clone(), IaScope::Account)));
    assert!(drawn(cx, "permissions-header"));
    // The active workspace has a live session: its denials are read.
    let calls = data.calls();
    assert_eq!(
        calls[..2],
        [
            Call::Rules {
                cwd: next.root_path.clone()
            },
            Call::Sessions {
                cwd: next.root_path.clone()
            }
        ],
        "{calls:?}"
    );
    assert!(matches!(&calls[2..], [Call::Denials { .. }]), "{calls:?}");
}

/// Git (git/page.tsx:116-123): the page reads the route's workspace
/// (`routeWorkspace`, U21p6b11), which the list no longer holds, so "No
/// active workspace." shows and no git request goes to the store's other
/// workspace: not its status, not its draft, and no poll. Natively the
/// page unmounts to that line; the TS's keeps its header and console
/// around it (U21p6b11's report).
#[test]
fn git_shows_no_active_workspace() {
    use claudius_git::data::GitData;
    use claudius_git::fixture::FixtureGitData;

    let mut app = app();
    let (fixture, shell, cx) = open(&mut app);
    let git = FixtureGitData::demo();
    let data: Arc<dyn GitData> = Arc::new(git.clone());
    shell.update(cx, |s, cx| s.set_git_data(data, cx));
    cx.update(|window, cx| shell.update(cx, |s, cx| s.make_all_pages(window, cx)));
    let screen = cx
        .read(|cx| shell.read(cx).git_screen().cloned())
        .expect("the Git screen");
    let scope = |cx: &mut VisualTestContext| {
        cx.read(|cx| screen.read(cx).page().map(|p| p.scope().id.clone()))
    };
    go(cx, &shell, W3, WorkspacePage::Git);
    assert_eq!(scope(cx), Some(W3.to_owned()));
    assert!(!drawn(cx, "git-empty"));
    git.clear_calls();

    delete_docs_site(cx, &shell, &fixture, WorkspacePage::Git);
    assert_eq!(scope(cx), None);
    assert!(drawn(cx, "git-empty"), "\"No active workspace.\"");
    cx.executor().advance_clock(Duration::from_secs(31));
    settle(cx);
    assert_eq!(git.calls(), [], "nothing read from the other workspace");
}

/// The user's switch from one workspace's Git page to another's, by its tile
/// and by its shortcut, shows an empty page (GF192): the TS loads a new
/// document (`select`, useWorkspaces.ts:157-181). Both repositories have the
/// ticked file changed.
#[test]
fn a_switch_between_git_pages_starts_empty() {
    use claudius_git::changes::{DiffMode, DiffSelection};
    use claudius_git::console::ConsoleStatus;
    use claudius_git::data::GitData;
    use claudius_git::fixture::FixtureGitData;
    const FILE: &str = "components/git/ChangesList.tsx";

    let mut app = app();
    let (_fixture, shell, cx) = open(&mut app);
    let data: Arc<dyn GitData> = Arc::new(FixtureGitData::demo());
    shell.update(cx, |s, cx| s.set_git_data(data, cx));
    cx.update(|window, cx| shell.update(cx, |s, cx| s.make_all_pages(window, cx)));
    let screen = cx
        .read(|cx| shell.read(cx).git_screen().cloned())
        .expect("the Git screen");
    go(cx, &shell, W2, WorkspacePage::Git);
    go(cx, &shell, W1, WorkspacePage::Git);
    let pick = |cx: &mut VisualTestContext| {
        screen.update(cx, |s, cx| {
            s.act(
                |p| {
                    p.toggle_check(FILE, true);
                    p.op_error = Some("previous error".into());
                    p.console.push("git log", ConsoleStatus::Ok, "first");
                    p.select_change(Some(DiffSelection::new(FILE, DiffMode::Worktree)))
                },
                cx,
            )
        });
        settle(cx);
        cx.read(|cx| {
            let p = screen.read(cx).page().unwrap();
            assert!(p.checked.contains(FILE) && p.selected.is_some());
        });
    };
    let assert_empty = |cx: &mut VisualTestContext, id: &str| {
        assert_eq!(route(cx, &shell), Route::page(id, WorkspacePage::Git));
        cx.read(|cx| {
            let p = screen.read(cx).page().unwrap();
            assert_eq!(p.scope().id, id);
            let files = &p.data.as_ref().unwrap().files;
            assert!(files.iter().any(|f| f.path == FILE), "changed here too");
            assert!(p.checked.is_empty(), "nothing ticked");
            assert_eq!(p.op_error, None);
            assert!(p.console.entries.is_empty());
            assert_eq!(p.selected, None);
        });
    };
    pick(cx);
    click(cx, "ws-1");
    assert_empty(cx, W2);
    pick(cx);
    cx.simulate_keystrokes("cmd-alt-1");
    settle(cx);
    assert_empty(cx, W1);
}

/// The Files page's requests, each with the workspace id it went to, over
/// the builtin fixture (which answers alike for every id).
struct ByWorkspace {
    inner: claudius_files::fixture::FixtureFilesData,
    log: Mutex<Vec<(String, &'static str)>>,
}

impl ByWorkspace {
    fn note(&self, ws: &str, what: &'static str) {
        self.log.lock().unwrap().push((ws.to_owned(), what));
    }
    fn log(&self) -> Vec<(String, &'static str)> {
        self.log.lock().unwrap().clone()
    }
}

mod by_workspace {
    use claudius_files::FilesData;
    use claudius_files::data::{
        ContentSearch, FileContent, FilesFuture, Listing, NewKind, SearchResult, WorkspaceRoot,
    };

    use super::ByWorkspace;

    impl FilesData for ByWorkspace {
        fn roots(&self, ws: &str) -> FilesFuture<Vec<WorkspaceRoot>> {
            self.note(ws, "roots");
            self.inner.roots(ws)
        }
        fn list(&self, ws: &str, root: Option<&str>, path: &str) -> FilesFuture<Listing> {
            self.note(ws, "list");
            self.inner.list(ws, root, path)
        }
        fn search(&self, ws: &str, root: Option<&str>, q: &str) -> FilesFuture<SearchResult> {
            self.note(ws, "search");
            self.inner.search(ws, root, q)
        }
        fn read(&self, ws: &str, root: &str, rel: &str) -> FilesFuture<FileContent> {
            self.note(ws, "read");
            self.inner.read(ws, root, rel)
        }
        fn save(&self, ws: &str, root: &str, rel: &str, text: &str) -> FilesFuture<()> {
            self.note(ws, "save");
            self.inner.save(ws, root, rel, text)
        }
        fn delete(&self, ws: &str, root: &str, rel: &str) -> FilesFuture<()> {
            self.note(ws, "delete");
            self.inner.delete(ws, root, rel)
        }
        fn rename(&self, ws: &str, root: &str, rel: &str, next: &str) -> FilesFuture<()> {
            self.note(ws, "rename");
            self.inner.rename(ws, root, rel, next)
        }
        fn create(&self, ws: &str, root: &str, path: &str, kind: NewKind) -> FilesFuture<()> {
            self.note(ws, "create");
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
            self.note(ws, "content_search");
            self.inner
                .content_search(ws, root, folder, q, case_sensitive)
        }
        fn reveal(&self, ws: &str, root: Option<&str>, rel: &str) -> FilesFuture<()> {
            self.note(ws, "reveal");
            self.inner.reveal(ws, root, rel)
        }
        fn image(&self, ws: &str, root: &str, rel: &str) -> FilesFuture<(Vec<u8>, String)> {
            self.note(ws, "image");
            self.inner.image(ws, root, rel)
        }
    }
}

/// Files (files/page.tsx:72, :114-127, :258-335): the page reads the
/// route's workspace (`routeWorkspace`, U21p6b11). Once the list drops it,
/// "No active workspace." shows under the route's pathname, the open file
/// and its unsaved draft go, and nothing is read from or written to the
/// store's other workspace: ⌘S has no file to save, so no workspace's
/// README changes. Back onto the page mounts a new one, as empty.
#[test]
fn files_drop_the_open_file_and_write_nothing_once_the_workspace_goes() {
    use claudius_files::FilesData;
    use claudius_files::fixture::FixtureFilesData;

    let mut app = app();
    let (fixture, shell, cx) = open(&mut app);
    let files = Arc::new(ByWorkspace {
        inner: FixtureFilesData::builtin(),
        log: Mutex::new(Vec::new()),
    });
    let data: Arc<dyn FilesData> = files.clone();
    shell.update(cx, |s, cx| s.set_files_data(data, cx));
    let page = WorkspacePage::Files {
        root: None,
        path: Some("README.md".into()),
        line: None,
    };
    go(cx, &shell, W3, page.clone());
    let screen = cx.read(|cx| shell.read(cx).files_screen()).unwrap();
    let shown = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            let p = screen.read(cx).page();
            (
                p.workspace.clone(),
                p.pathname.clone(),
                p.open.as_ref().map(|o| o.rel_path.clone()),
                p.draft.clone(),
                p.dirty,
            )
        })
    };
    let (ws, pathname, open, _, _) = shown(cx);
    assert_eq!(ws.map(|w| w.0), Some(W3.to_owned()));
    assert_eq!(pathname, format!("/{W3}/files"));
    assert_eq!(open.as_deref(), Some("README.md"));
    let readme = files.inner.text("primary", "README.md");
    screen.update(cx, |s, cx| s.act(cx, |p| p.edit("draft from docs-site\n")));
    settle(cx);
    assert!(drawn(cx, "files-save"));
    let before = files.log().len();

    delete_docs_site(cx, &shell, &fixture, page.clone());
    let empty = (None, format!("/{W3}/files"), None, String::new(), false);
    assert_eq!(shown(cx), empty);
    for s in ["files-header", "files-pick-a-file"] {
        assert!(drawn(cx, s), "{s}");
    }
    assert!(!drawn(cx, "files-save"));
    assert_eq!(files.log()[before..], [], "nothing read from the other one");

    // ── ⌘S / Save: no file, no request
    screen.update(cx, |s, cx| s.act(cx, |p| p.save()));
    settle(cx);
    assert_eq!(files.log()[before..], []);
    assert_eq!(files.inner.text("primary", "README.md"), readme);
    assert_eq!(route(cx, &shell), Route::page(W3, page.clone()));

    // ── another page of docs-site and Back: a new page, still empty,
    // under the route's pathname, its deep link not run anywhere
    go(cx, &shell, W3, WorkspacePage::Hooks);
    shell.update(cx, |s, cx| s.update_state(cx, |st| st.back()));
    settle(cx);
    assert_eq!(route(cx, &shell), Route::page(W3, page));
    assert_eq!(shown(cx), empty);
    assert_eq!(files.log()[before..], []);
}

/// Files when another client moves the root of the store's other workspace
/// while the kept page shows "No active workspace." (U21p6b10, U21p6b12):
/// the page doesn't read that workspace, so the move reads nothing.
#[test]
fn files_read_nothing_when_the_active_workspace_s_root_moves() {
    use claudius_files::FilesData;
    use claudius_files::fixture::FixtureFilesData;

    let mut app = app();
    let (fixture, shell, cx) = open(&mut app);
    let files = Arc::new(ByWorkspace {
        inner: FixtureFilesData::builtin(),
        log: Mutex::new(Vec::new()),
    });
    let data: Arc<dyn FilesData> = files.clone();
    shell.update(cx, |s, cx| s.set_files_data(data, cx));
    let page = WorkspacePage::Files {
        root: None,
        path: Some("README.md".into()),
        line: None,
    };
    go(cx, &shell, W3, page.clone());
    let screen = cx.read(|cx| shell.read(cx).files_screen()).unwrap();
    let shown = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            let p = screen.read(cx).page();
            (
                p.workspace.clone(),
                p.pathname.clone(),
                p.open.as_ref().map(|o| o.rel_path.clone()),
                p.trees.len(),
            )
        })
    };
    screen.update(cx, |s, cx| s.act(cx, |p| p.edit("draft from docs-site\n")));
    settle(cx);
    let next = delete_docs_site(cx, &shell, &fixture, page.clone());
    let empty = (None, format!("/{W3}/files"), None, 0);
    assert_eq!(shown(cx), empty);
    let before = files.log().len();

    let root = format!("{}-moved", next.root_path);
    let other = fixture.workspaces_data();
    assert!(
        other
            .update(&next.id, serde_json::json!({ "rootPath": root }))
            .now_or_never()
            .expect("answers at once")
    );
    settle(cx);
    assert_eq!(route(cx, &shell), Route::page(W3, page));
    assert_eq!(shown(cx), empty);
    assert_eq!(files.log()[before..], []);
}

/// The Workspace settings page (workspace/page.tsx, U21p6b8): `active` is
/// the route's entry, so once the list drops docs-site the page shows "No
/// active workspace." with no form, and its Save and Delete send nothing:
/// no page under docs-site's URL edits or deletes the store's other
/// workspace.
#[test]
fn the_workspace_page_shows_no_active_workspace_and_writes_nothing() {
    use claudius_workspace_page::WorkspacePageData;
    use claudius_workspace_page::fixture::FixtureWorkspacePageData;

    let mut app = app();
    let (fixture, shell, cx) = open(&mut app);
    let page: Arc<dyn WorkspacePageData> =
        Arc::new(FixtureWorkspacePageData::new(fixture.workspaces_data()));
    shell.update(cx, |s, cx| s.set_workspace_page_data(page, cx));
    go(cx, &shell, W3, WorkspacePage::Workspace);
    cx.update(|window, cx| shell.update(cx, |s, cx| s.make_all_pages(window, cx)));
    let screen = cx.read(|cx| shell.read(cx).workspace_screen()).unwrap();
    for s in ["ws-page-section-identity", "workspace-save"] {
        assert!(drawn(cx, s), "{s}");
    }
    assert!(!drawn(cx, "ws-page-empty"));

    let next = delete_docs_site(cx, &shell, &fixture, WorkspacePage::Workspace);
    let kept = fixture.workspace(&next.id).expect("listed");
    assert!(cx.read(|cx| screen.read(cx).page().active.is_none()));
    assert!(drawn(cx, "ws-page-empty"), "\"No active workspace.\"");
    for s in ["ws-page-section-identity", "workspace-save"] {
        assert!(!drawn(cx, s), "{s}");
    }

    // ── Save, then Delete and its confirm: nothing goes out
    screen.update(cx, |s, cx| {
        s.save(cx);
        s.delete(cx);
        s.delete_answered(true, cx);
    });
    settle(cx);
    assert_eq!(fixture.workspace(&next.id), Some(kept));
    let ids: Vec<String> = cx.read(|cx| {
        shell
            .read(cx)
            .state()
            .workspaces()
            .iter()
            .map(|w| w.id.clone())
            .collect()
    });
    assert_eq!(ids, [W1, W2]);
    assert_eq!(route(cx, &shell), Route::page(W3, WorkspacePage::Workspace));
}

/// The Files page reads nothing while the guard asks about the route's
/// workspace (WorkspaceRedirects.tsx:183), not the active workspace either:
/// Back onto a deleted workspace's Files page the guard hasn't kept (the
/// route left it) has no workspace and no pathname, and sends no request
/// until the 404 sends it to `/`.
#[test]
fn the_files_page_reads_nothing_while_the_guard_asks() {
    use claudius_files::FilesData;
    use claudius_files::fixture::FixtureFilesData;

    let mut app = app();
    let (fixture, shell, cx) = open(&mut app);
    let files = Arc::new(ByWorkspace {
        inner: FixtureFilesData::builtin(),
        log: Mutex::new(Vec::new()),
    });
    let data: Arc<dyn FilesData> = files.clone();
    shell.update(cx, |s, cx| s.set_files_data(data, cx));
    let page = WorkspacePage::Files {
        root: None,
        path: None,
        line: None,
    };
    go(cx, &shell, W3, page.clone());
    let home = Route::page(W1, WorkspacePage::Chat { session: None });
    go(cx, &shell, W1, WorkspacePage::Chat { session: None });
    assert_eq!(route(cx, &shell), home);
    delete_elsewhere(cx, &fixture, W3);
    let screen = cx.read(|cx| shell.read(cx).files_screen()).unwrap();
    let before = files.log().len();

    cx.update(|window, cx| {
        shell.update(cx, |s, cx| s.update_state(cx, |st| st.back()));
        window.refresh();
        window.draw(cx).clear(cx);
    });
    assert_eq!(route(cx, &shell), Route::page(W3, page));
    assert!(cx.read(|cx| shell.read(cx).state().is_checking_workspace()));
    let mounted = cx.read(|cx| {
        let p = screen.read(cx).page();
        (p.workspace.clone(), p.pathname.clone())
    });
    assert_eq!(mounted, (None, String::new()));
    settle(cx);
    assert_eq!(route(cx, &shell), home);
    assert_eq!(files.log().len(), before);
}

/// The Git file page reads the route's id, not `activeId`
/// (git/file/page.tsx:28): on docs-site deleted elsewhere it stays on
/// docs-site, and its status poll's failure shows the error banner over
/// the last status (GitFileWindow.tsx:72-77).
#[test]
fn the_git_file_page_stays_on_the_route_s_workspace() {
    use claudius_git::data::GitData;
    use claudius_git::fixture::{Call, FixtureGitData};

    let mut app = app();
    let (fixture, shell, cx) = open(&mut app);
    let git = FixtureGitData::demo();
    let data: Arc<dyn GitData> = Arc::new(git.clone());
    shell.update(cx, |s, cx| s.set_git_data(data, cx));
    let page = WorkspacePage::GitFile {
        path: "components/git/ChangesList.tsx".into(),
        mode: None,
    };
    go(cx, &shell, W3, page.clone());
    let screen = cx.read(|cx| shell.read(cx).git_file_screen()).unwrap();
    assert!(drawn(cx, "diff-pane"));
    assert!(!drawn(cx, "git-window-error"));

    delete_docs_site(cx, &shell, &fixture, page);
    git.fail("status", "Workspace not found");
    git.clear_calls();
    cx.executor().advance_clock(Duration::from_secs(5));
    settle(cx);
    assert!(git.calls().contains(&Call::Status));
    let kept = cx.read(|cx| shell.read(cx).git_file_screen());
    assert_eq!(kept.as_ref(), Some(&screen), "the same page");
    let scope = cx.read(|cx| screen.read(cx).page().map(|p| p.scope().id.clone()));
    assert_eq!(scope.as_deref(), Some(W3));
    for s in ["git-screen", "git-window-error", "diff-pane"] {
        assert!(drawn(cx, s), "{s}");
    }
    assert!(!drawn(cx, "git-file-waiting"));
}

/// The route memory (`setLastPath(activeId, pathname)`,
/// WorkspaceSwitcher.tsx:160-163): once the list drops docs-site, its page
/// is remembered under the active workspace, whose tile then opens that
/// page in it (`router.push(getLastPath(id))`, :433-441).
#[test]
fn the_route_memory_goes_under_the_active_workspace() {
    use claudius_schedule::fixture::FixtureScheduleData;

    let mut app = app();
    let (fixture, shell, cx) = open(&mut app);
    shell.update(cx, |s, cx| {
        s.set_schedule_data(Arc::new(FixtureScheduleData::demo()), cx)
    });
    go(cx, &shell, W3, WorkspacePage::SCHEDULE);
    let memory =
        |cx: &mut VisualTestContext, id: &str| cx.read(|cx| shell.read(cx).store().last_path(id));
    assert_eq!(memory(cx, W3), Some(format!("/{W3}/schedule")));

    let next = delete_docs_site(cx, &shell, &fixture, WorkspacePage::SCHEDULE);
    assert_eq!(memory(cx, &next.id), Some(format!("/{}/schedule", next.id)));
    assert!(drawn(cx, "schedule-header"));
    let tile = cx.read(|cx| {
        shell
            .read(cx)
            .state()
            .workspaces()
            .iter()
            .position(|w| w.id == next.id)
            .expect("listed")
    });
    click(cx, &format!("ws-{tile}"));
    assert_eq!(
        route(cx, &shell),
        Route::page(&next.id, WorkspacePage::SCHEDULE)
    );
}
