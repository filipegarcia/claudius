//! U21p6b7: the workspace pages on a kept, deleted workspace, in the
//! headless shell over the bundled fixture. The route is a page of
//! docs-site; another client deletes docs-site, the list re-read drops it
//! and the guard keeps the page (U21p6i6). The TS's pages read `activeId`
//! (`useActiveCwd`, `useWorkspaces`), which no longer resolves to the
//! route's workspace (`urlMatch` needs the list to hold it,
//! useWorkspaces.ts:72-75) but to the store's other one, so each page stays
//! mounted and its `[cwd]` / `[wsId]` code runs again over that workspace:
//!
//! - Agents, Assets, Hooks, MCP, Memory, Skills and Permissions keep their
//!   local state and read the active workspace's root;
//! - Cost reads it too, and its 30 s poll answers (no "refreshing…" left on);
//! - Git scopes to the active workspace (its status, not "No active
//!   workspace.");
//! - Files keeps the open file and its draft, reloads its roots and trees
//!   under the active workspace's id, keeps the route's pathname, and saves
//!   the draft there (page.tsx:201-208); it reads nothing while the guard
//!   asks, and keeps the page when another client moves the active
//!   workspace's root (U21p6b10);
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

    // ── another client deletes docs-site: the store's workspace
    data.change(ShellChange::Workspaces, |f| {
        f.workspaces.workspaces.retain(|w| w.id != W3);
    });
    st.workspaces_loaded(list(&data));
    let active = st.active_workspace().cloned().unwrap();
    assert_ne!(active.id, W3);
    let kept = Some((W3.into(), Some(active.id.clone()), active.root_path.clone()));
    assert_eq!(read(&st), kept);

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
    st.workspaces_load_failed();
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

/// Permissions (permissions/page.tsx:71-86): the rules and auto mode carry
/// no cwd and aren't read again; the Account side stays, and the session
/// whose denials the page shows is looked up for the active workspace's
/// root.
#[test]
fn permissions_look_the_active_workspace_s_session_up() {
    use claudius_permissions::fixture::{Call, FixturePermissionsData};
    use claudius_permissions::types::IaScope;

    let mut app = app();
    let (fixture, shell, cx) = open(&mut app);
    let data = FixturePermissionsData::demo();
    shell.update(cx, |s, cx| {
        s.set_permissions_data(Arc::new(data.clone()), cx)
    });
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
        calls[0],
        Call::Sessions {
            cwd: next.root_path.clone()
        }
    );
    assert!(matches!(&calls[1..], [Call::Denials { .. }]), "{calls:?}");
}

/// Git (git/page.tsx:115-120): the page scopes to `activeId`, so it reads
/// the active workspace's status and draft instead of showing "No active
/// workspace.". Natively that is a new page over it; the TS's page stays
/// and changes workspace in place (its selection, console and checked rows
/// kept: not mirrored).
#[test]
fn git_scopes_to_the_active_workspace() {
    use claudius_git::data::GitData;
    use claudius_git::fixture::{Call, FixtureGitData};

    let mut app = app();
    let (fixture, shell, cx) = open(&mut app);
    let git = FixtureGitData::demo();
    let data: Arc<dyn GitData> = Arc::new(git.clone());
    shell.update(cx, |s, cx| s.set_git_data(data, cx));
    let screen = cx
        .read(|cx| shell.read(cx).git_screen().cloned())
        .expect("the Git screen");
    let scope = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            screen
                .read(cx)
                .page()
                .map(|p| (p.scope().id.clone(), p.scope().root_path.clone()))
        })
    };
    go(cx, &shell, W3, WorkspacePage::Git);
    assert_eq!(scope(cx).map(|s| s.0), Some(W3.to_owned()));
    git.clear_calls();

    let next = delete_docs_site(cx, &shell, &fixture, WorkspacePage::Git);
    assert_eq!(scope(cx), Some((next.id.clone(), next.root_path.clone())));
    assert!(drawn(cx, "git-screen"));
    assert!(!drawn(cx, "git-empty"), "not \"No active workspace.\"");
    let calls = git.calls();
    assert!(calls.contains(&Call::Status), "{calls:?}");
    assert!(calls.contains(&Call::GetDraft), "{calls:?}");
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

/// Files (files/page.tsx:64-65, :100-123, :201-208): the page keeps the
/// open file and its unsaved draft, drops its roots and trees and reads
/// them again under the active workspace's id, and keeps the route's
/// pathname (its URL writes stay on docs-site's page); Save then PUTs the
/// docs-site file's draft to the active workspace (a TS behaviour that
/// writes a file of a workspace the URL doesn't name, mirrored).
#[test]
fn files_keep_the_draft_and_save_it_under_the_active_workspace() {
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
    screen.update(cx, |s, cx| s.act(cx, |p| p.edit("draft from docs-site\n")));
    settle(cx);
    let before = files.log().len();

    let next = delete_docs_site(cx, &shell, &fixture, page.clone());
    assert_eq!(
        shown(cx),
        (
            Some((next.id.clone(), next.root_path.clone())),
            format!("/{W3}/files"),
            Some("README.md".into()),
            "draft from docs-site\n".into(),
            true,
        )
    );
    assert!(drawn(cx, "files-header"));
    let log = files.log()[before..].to_vec();
    assert_eq!(
        log,
        [(next.id.clone(), "roots"), (next.id.clone(), "list")],
        "the roots read again, the tree remounted, nothing opened again"
    );

    // ── Save: the draft goes to the active workspace's file
    let before = files.log().len();
    screen.update(cx, |s, cx| s.act(cx, |p| p.save()));
    settle(cx);
    assert_eq!(files.log()[before], (next.id.clone(), "save"));
    assert_eq!(
        files.inner.text("primary", "README.md").as_deref(),
        Some("draft from docs-site\n")
    );
    assert_eq!(route(cx, &shell), Route::page(W3, page.clone()));
    assert!(!cx.read(|cx| screen.read(cx).page().dirty));

    // ── another page of docs-site and Back: a new page, still under the
    // route's pathname, its deep link read from the active workspace and
    // its URL write kept on docs-site's page
    go(cx, &shell, W3, WorkspacePage::Hooks);
    let before = files.log().len();
    shell.update(cx, |s, cx| s.update_state(cx, |st| st.back()));
    settle(cx);
    assert_eq!(route(cx, &shell), Route::page(W3, page));
    let (ws, pathname, open, _, dirty) = shown(cx);
    assert_eq!(ws, Some((next.id.clone(), next.root_path.clone())));
    assert_eq!(pathname, format!("/{W3}/files"));
    assert_eq!(open.as_deref(), Some("README.md"));
    assert!(!dirty);
    assert!(files.log()[before..].contains(&(next.id.clone(), "read")));
}

/// Files when another client moves the root of the workspace the kept page
/// reads (U21p6b10): only `active` changes (files/page.tsx:64-65), as on a
/// listed route (workspaces_fixture.rs), so the page stays under the
/// route's pathname with its open file, draft and trees, and reads its
/// roots again, nothing else (:110-131).
#[test]
fn files_keep_the_draft_when_the_active_workspace_s_root_moves() {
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
                p.trees.iter().map(|t| t.id).collect::<Vec<_>>(),
            )
        })
    };
    screen.update(cx, |s, cx| s.act(cx, |p| p.edit("draft from docs-site\n")));
    settle(cx);
    let next = delete_docs_site(cx, &shell, &fixture, page.clone());
    let trees = shown(cx).5;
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
    assert_eq!(
        shown(cx),
        (
            Some((next.id.clone(), root)),
            format!("/{W3}/files"),
            Some("README.md".into()),
            "draft from docs-site\n".into(),
            true,
            trees,
        )
    );
    assert_eq!(files.log()[before..], [(next.id.clone(), "roots")]);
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
    go(cx, &shell, W3, WorkspacePage::Schedule);
    let memory =
        |cx: &mut VisualTestContext, id: &str| cx.read(|cx| shell.read(cx).store().last_path(id));
    assert_eq!(memory(cx, W3), Some(format!("/{W3}/schedule")));

    let next = delete_docs_site(cx, &shell, &fixture, WorkspacePage::Schedule);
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
        Route::page(&next.id, WorkspacePage::Schedule)
    );
}
