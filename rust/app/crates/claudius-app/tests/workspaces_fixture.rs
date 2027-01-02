//! U25b: over the fixture (no backend), U24's workspace dialogs and U25's
//! Workspace page write the shell's own fixture workspaces, as `main.rs`
//! wires them (`FixtureShellData::workspaces_data`):
//!
//! - one source of truth: the dialogs' data, the page's data and the
//!   shell's fixture read one list, and a write through any of them shows
//!   in the others, stamped as `workspaces-store.ts` stamps it;
//! - the move-sessions preview and the move answer from the fixture's
//!   sessions, as the route does (its 400, its 409, the sessions moved);
//! - in the headless shell: Save on the Workspace page succeeds and the
//!   rail follows, a new root moves the sessions, a delete the page's route
//!   left in flight still lands on the chat, a save it left stops at a
//!   switch (U21p6b3) or a document load (U21p6b4), create, rename,
//!   reorder and delete through the dialogs update the rail, two workspaces
//!   created over one root have a Permissions and a Hooks page each
//!   (U21p6i1) and an Agents, Skills, Memory, MCP and Assets page each
//!   (U21p6i4), a root another client moves keeps the workspace's
//!   Permissions and Hooks pages (U21p6i2), its Agents, Assets and
//!   Plugins pages (U21p6i4) and its Files page (U21p6b10), whose roots
//!   any other change to the list reads again (U21p6b12), Back onto a
//!   deleted workspace's page draws nothing, and mounts no page, until the
//!   guard's 404 replaces it with `/` (U21p6i3), and another client's
//!   delete of the open workspace keeps its page (U21p6i6) and its chat
//!   whole: its strip, status line and composer (U21p6i8), and, there or
//!   when another client's select moves the store's workspace under the
//!   chat (U21p6i10), the notification center reads the chat's session
//!   and strip (U21p6i12) and `/diff` the route's workspace (U21p6i13).
//!
//! macOS (the CoreText text system) for the shell half.

use std::sync::Arc;

use claudius_app::data::{ShellChange, ShellData};
use claudius_app::fixture::FixtureShellData;
use claudius_workspace_page::WorkspacePageData;
use claudius_workspace_page::fixture::FixtureWorkspacePageData;
use claudius_workspace_page::page::MoveReply;
use claudius_workspaces_ui::WorkspacesData;
use claudius_workspaces_ui::fixture::{FixtureWorkspacesData, busy_error};
use claudius_workspaces_ui::form::{Reply, SubmitInput};
use claudius_workspaces_ui::move_sessions::PreviewCounts;
use futures::FutureExt as _;
use serde_json::{Map, Value, json};

/// The bundled fixture's workspaces: claudius (4 sessions, one running,
/// one waiting), rust-port (2, one running), docs-site (1, idle).
const W1: &str = "wks_3f2a9c81d0e4";
const W2: &str = "wks_7b41e05c92aa";
const W3: &str = "wks_c09d4e7f1b36";
/// The fixture's clock (`FixtureShellData`'s `now_ms`).
const NOW: f64 = 1_795_723_200_000.;

fn now<T>(f: futures::future::BoxFuture<'static, T>) -> T {
    f.now_or_never().expect("the fixture answers at once")
}

fn names(list: &[Value]) -> Vec<String> {
    list.iter()
        .map(|w| w["name"].as_str().unwrap_or_default().to_owned())
        .collect()
}

fn shell_names(f: &FixtureShellData) -> Vec<String> {
    f.snapshot()
        .workspaces
        .workspaces
        .iter()
        .map(|w| w.name.clone())
        .collect()
}

fn entry(f: &FixtureShellData, id: &str) -> claudius_app::data::Workspace {
    f.snapshot()
        .workspaces
        .workspaces
        .into_iter()
        .find(|w| w.id == id)
        .unwrap_or_else(|| panic!("{id} isn't in the shell's fixture"))
}

/// What the subscriber got so far.
fn drained(rx: &mut futures::channel::mpsc::UnboundedReceiver<ShellChange>) -> Vec<ShellChange> {
    let mut out = Vec::new();
    while let Ok(c) = rx.try_recv() {
        out.push(c);
    }
    out
}

#[test]
fn the_dialogs_the_page_and_the_shell_share_one_list() {
    let shell = FixtureShellData::builtin();
    let ws = shell.workspaces_data();
    let page = FixtureWorkspacePageData::new(ws.clone());
    let mut rx = shell.subscribe();

    // Seeded from the shell's list, in its order, as the store holds them.
    let listed = ws.workspaces();
    assert_eq!(names(&listed), ["claudius", "rust-port", "docs-site"]);
    assert_eq!(names(&listed), shell_names(&shell));
    for w in shell.snapshot().workspaces.workspaces {
        assert_eq!(
            page.workspace(&w.id),
            Some(serde_json::to_value(&w).unwrap())
        );
    }
    // Each root is a folder the picker lists.
    let root = now(ws.list_dirs(Some("/Users/demo/src"), false)).unwrap();
    let claudius_workspaces_ui::types::DirsReply::Listing(l) = root else {
        panic!("a listing");
    };
    let entries: Vec<&str> = l.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(entries, ["claudius", "claudius-rust", "docs-site"]);
    assert!(drained(&mut rx).is_empty());

    // ── an edit through the page's data (the dialogs' own): the shell
    // holds it, a second later, and is told
    assert!(now(page.workspaces().update(
        W2,
        json!({"name": "rust", "commitPrefix": {"enabled": true}})
    )));
    let w2 = entry(&shell, W2);
    assert_eq!(w2.name, "rust");
    assert_eq!(w2.extra["commitPrefix"], json!({"enabled": true}));
    assert_eq!(w2.updated_at, NOW + 1000.);
    // Untouched entries keep their stamps.
    assert_eq!(entry(&shell, W1).updated_at, 1_795_722_000_000.);
    assert_eq!(drained(&mut rx), [ShellChange::Workspaces]);
    assert_eq!(page.workspace(W2).unwrap()["name"], "rust");
    // An unknown id: not ok, nothing changes, nobody's told.
    assert!(!now(ws.update("wks_nope", json!({"name": "x"}))));
    assert!(drained(&mut rx).is_empty());

    // ── a change at the shell's side shows in the dialogs' data
    shell.change(ShellChange::Workspaces, |f| {
        f.workspaces.workspaces[2].name = "docs".into();
    });
    assert_eq!(names(&ws.workspaces()), ["claudius", "rust", "docs"]);
    drained(&mut rx);

    // ── a reorder: the shell's order, no new stamps
    let ids: Vec<String> = [W3, W1, W2].map(String::from).to_vec();
    assert!(now(ws.reorder(&ids)));
    assert_eq!(shell_names(&shell), ["docs", "claudius", "rust"]);
    assert_eq!(entry(&shell, W2).updated_at, NOW + 1000.);
    assert_eq!(drained(&mut rx), [ShellChange::Workspaces]);

    // ── a create: listed, stamped as `createWorkspace`, selectable
    let input = SubmitInput {
        name: "Website".into(),
        root_path: "/Users/demo/projects/website".into(),
        icon: None,
        defaults: Map::new(),
    };
    let Reply::Ok(made) = now(ws.create(&input)) else {
        panic!("created");
    };
    let id = made["id"].as_str().unwrap().to_owned();
    let created = entry(&shell, &id);
    assert_eq!(created.root_path, "/Users/demo/projects/website");
    assert_eq!(created.letter(), "C");
    let stamp = NOW + 3000.;
    assert_eq!((created.created_at, created.updated_at), (stamp, stamp));
    assert_eq!(created.last_opened_at, Some(stamp));
    assert_eq!(shell_names(&shell), ["docs", "claudius", "rust", "Website"]);
    now(shell.select_workspace(&id)).unwrap();
    assert_eq!(
        shell.snapshot().workspaces.active_id.as_deref(),
        Some(id.as_str())
    );
    // A root that isn't a folder: refused, nothing listed.
    let bad = SubmitInput {
        root_path: "/Users/demo/nope".into(),
        ..input
    };
    assert!(matches!(now(ws.create(&bad)), Reply::Failed(e) if e == "rootPath does not exist"));
    assert_eq!(shell.snapshot().workspaces.workspaces.len(), 4);
    drained(&mut rx);

    // ── a delete of the active one: the first becomes active
    assert!(now(ws.remove(&id)));
    assert_eq!(shell_names(&shell), ["docs", "claudius", "rust"]);
    assert_eq!(shell.snapshot().workspaces.active_id.as_deref(), Some(W3));
    assert_eq!(drained(&mut rx), [ShellChange::Workspaces]);
    assert!(!now(ws.remove(&id)));
    // A delete of another keeps the active one.
    now(shell.select_workspace(W1)).unwrap();
    assert!(now(ws.remove(W2)));
    assert_eq!(shell.snapshot().workspaces.active_id.as_deref(), Some(W1));
    assert_eq!(ws.workspaces().len(), 2);
    // A patch the store's shape refuses leaves the entry as it was.
    assert!(now(ws.update(W1, json!({"name": 5}))));
    assert_eq!(entry(&shell, W1).name, "claudius");
    assert_eq!(shell_names(&shell), ["docs", "claudius"]);
}

#[test]
fn an_uploaded_icon_is_the_shells_to_draw() {
    let shell = FixtureShellData::builtin();
    let ws = shell.workspaces_data();
    let before = entry(&shell, W1).updated_at;
    // A letter icon serves no file.
    assert_eq!(now(shell.workspace_icon(W1)).unwrap(), None);
    assert!(now(ws.upload_icon(W1, vec![1, 2, 3])));
    let w1 = entry(&shell, W1);
    assert_eq!(w1.icon, json!({"kind": "image", "ext": "png"}));
    assert!(w1.updated_at > before);
    let icon = now(shell.workspace_icon(W1)).unwrap().unwrap();
    assert_eq!(
        (icon.bytes, icon.content_type.as_str()),
        (vec![1, 2, 3], "image/png")
    );
    // A second upload: the new bytes, and a new stamp (the tile redraws).
    let stamp = entry(&shell, W1).updated_at;
    assert!(now(ws.upload_icon(W1, vec![4, 5])));
    assert!(entry(&shell, W1).updated_at > stamp);
    assert_eq!(
        now(shell.workspace_icon(W1)).unwrap().unwrap().bytes,
        [4, 5]
    );
    // Another workspace has none.
    assert_eq!(now(shell.workspace_icon(W2)).unwrap(), None);
    // Back to a letter: the file isn't served.
    assert!(now(ws.update(
        W1,
        json!({"icon": {"kind": "letter", "letter": "C", "color": "#d97757"}})
    )));
    assert_eq!(now(shell.workspace_icon(W1)).unwrap(), None);
}

#[test]
fn the_move_answers_from_the_fixtures_sessions() {
    let shell = FixtureShellData::builtin();
    let ws = shell.workspaces_data();
    let page = FixtureWorkspacePageData::new(ws.clone());

    // The preview: the sessions under the root, the ones not idle.
    let preview = |id: &str| now(ws.move_preview(id));
    assert_eq!(
        preview(W1),
        Some(PreviewCounts {
            count: Some(4),
            busy: 2,
            shared_with: vec![],
        })
    );
    assert_eq!(
        preview(W3),
        Some(PreviewCounts {
            count: Some(1),
            busy: 0,
            shared_with: vec![],
        })
    );
    // No such workspace: the route's 404 (not ok).
    assert_eq!(preview("wks_nope"), None);
    // Another workspace on the same root shares it.
    now(ws.update(W2, json!({"rootPath": "/Users/demo/src/docs-site"})));
    assert_eq!(preview(W3).unwrap().shared_with, ["rust-port"]);
    now(ws.update(W2, json!({"rootPath": "/Users/demo/src/claudius-rust"})));
    // A preview set by hand still wins.
    ws.set_preview(Some(PreviewCounts {
        count: Some(9),
        busy: 0,
        shared_with: vec![],
    }));
    assert_eq!(preview(W3).unwrap().count, Some(9));
    ws.set_preview(None);

    let mv = |id: &str, to: &str| now(page.move_sessions(id, to));
    let answered = |status: u16, body: Value| MoveReply::Answered {
        ok: status == 200,
        status,
        body,
    };
    // Busy sessions refuse the move (route.ts:79-89).
    let busy = mv(W1, "/Users/demo/projects/website");
    assert_eq!(busy, answered(409, json!({"error": busy_error(2)})));
    assert_eq!(
        busy_error(2),
        "2 chats are still working in this workspace. Wait for them to finish (or stop them), \
         then save again."
    );
    assert_eq!(
        busy_error(1),
        "1 chat is still working in this workspace. Wait for it to finish (or stop it), then save \
         again."
    );
    assert_eq!(entry(&shell, W1).root_path, "/Users/demo/src/claudius");
    // A root that isn't a folder.
    assert_eq!(
        mv(W3, "/Users/demo/nope"),
        answered(400, json!({"error": "rootPath does not exist"}))
    );
    // The same root moves nothing.
    assert_eq!(
        mv(W3, "/Users/demo/src/docs-site"),
        answered(200, json!({"moved": 0, "failed": []}))
    );
    // A move: the sessions and the root, in the shell's data.
    let mut rx = shell.subscribe();
    assert_eq!(
        mv(W3, "/Users/demo/projects/website"),
        answered(200, json!({"moved": 1, "failed": []}))
    );
    assert_eq!(entry(&shell, W3).root_path, "/Users/demo/projects/website");
    let moved = now(shell.sessions(W3)).unwrap();
    assert_eq!(moved.len(), 1);
    assert_eq!(moved[0].cwd, "/Users/demo/projects/website");
    let changes = drained(&mut rx);
    assert!(changes.contains(&ShellChange::Sessions {
        workspace_id: W3.into()
    }));
    assert!(changes.contains(&ShellChange::Workspaces));
    assert_eq!(
        page.log().last().unwrap(),
        &(
            format!("POST /api/workspaces/{W3}/move-sessions"),
            json!({"to": "/Users/demo/projects/website"})
        )
    );
    // The new root holds it now.
    assert_eq!(preview(W3).unwrap().count, Some(1));
    assert_eq!(now(shell.sessions(W1)).unwrap().len(), 4);
}

#[test]
fn the_demo_fixtures_keep_their_own_list() {
    // Without the shell's store, the page's demo and the dialogs' demo stay
    // as they were (the screenshots and the crates' own tests).
    let page = FixtureWorkspacePageData::demo();
    assert_eq!(names(&page.ws.workspaces()), ["Claudius"]);
    assert_eq!(
        now(page
            .ws
            .move_preview(claudius_workspace_page::fixture::DEMO_ID))
        .unwrap()
        .count,
        Some(3)
    );
    let mv = now(page.move_sessions(claudius_workspace_page::fixture::DEMO_ID, "/Users/demo"));
    assert_eq!(
        mv,
        MoveReply::Answered {
            ok: true,
            status: 200,
            body: json!({"moved": 3, "failed": []}),
        }
    );
    assert!(FixtureWorkspacesData::demo().workspaces().is_empty());
    assert_eq!(
        page.workspace(claudius_workspace_page::fixture::DEMO_ID)
            .unwrap()["rootPath"],
        "/Users/demo"
    );
}

#[cfg(target_os = "macos")]
mod shell {
    use super::*;

    use claudius_agents_page::fixture::{Call as AgentsCall, FixtureAgentsData};
    use claudius_app::route::{Route, WorkspacePage};
    use claudius_app::shell::{Appearance, Shell};
    use claudius_assets::fixture::{Call as AssetsCall, FixtureAssetsData};
    use claudius_assets::types::TypeFilter;
    use claudius_gpui_theme::ThemeName;
    use claudius_hooks::fixture::{Call as HooksCall, FixtureHooksData};
    use claudius_mcp::fixture::FixtureMcpData;
    use claudius_memory::fixture::FixtureMemoryData;
    use claudius_permissions::fixture::{Call as PermissionsCall, FixturePermissionsData};
    use claudius_permissions::types::IaScope;
    use claudius_plugins::fixture::{Call as PluginsCall, FixturePluginsData};
    use claudius_plugins::types::Scope as PluginsScope;
    use claudius_skills::fixture::FixtureSkillsData;
    use claudius_workspace_page::page::Field as PageField;
    use claudius_workspaces_ui::form::Field as FormField;
    use claudius_workspaces_ui::view::move_sessions::MoveAnswer;
    use gpui::{
        Context, Entity, Modifiers, MouseButton, TestAppContext, TestDispatcher, VisualTestContext,
        px, size,
    };
    use gpui_apple::AppleTextSystem;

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

    fn right_click(cx: &mut VisualTestContext, selector: &str) {
        let b = cx
            .debug_bounds(sel(selector))
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        cx.simulate_mouse_down(b.center(), MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(b.center(), MouseButton::Right, Modifiers::none());
        settle(cx);
    }

    fn drag(cx: &mut VisualTestContext, from: &str, to: &str) {
        let a = cx.debug_bounds(sel(from)).unwrap().center();
        let b = cx.debug_bounds(sel(to)).unwrap().center();
        cx.simulate_mouse_down(a, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(
            a + gpui::point(px(0.), px(6.)),
            MouseButton::Left,
            Modifiers::none(),
        );
        settle(cx);
        cx.simulate_mouse_move(b, MouseButton::Left, Modifiers::none());
        settle(cx);
        cx.simulate_mouse_up(b, MouseButton::Left, Modifiers::none());
        settle(cx);
    }

    fn rail(cx: &mut VisualTestContext, shell: &Entity<Shell>) -> Vec<String> {
        cx.read(|cx| {
            shell
                .read(cx)
                .state()
                .workspaces()
                .iter()
                .map(|w| w.name.clone())
                .collect()
        })
    }

    fn route(cx: &mut VisualTestContext, shell: &Entity<Shell>) -> Route {
        cx.read(|cx| shell.read(cx).state().route().clone())
    }

    fn screen(
        cx: &mut VisualTestContext,
        shell: &Entity<Shell>,
    ) -> Entity<claudius_workspace_page::WorkspaceScreen> {
        cx.read(|cx| shell.read(cx).workspace_screen())
            .expect("the page's screen")
    }

    fn page_type(cx: &mut VisualTestContext, shell: &Entity<Shell>, f: PageField, text: &str) {
        let s = screen(cx, shell);
        cx.update(|window, cx| s.update(cx, |s, cx| s.type_into(f, text, window, cx)));
        settle(cx);
    }

    fn form_type(cx: &mut VisualTestContext, shell: &Entity<Shell>, f: FormField, text: &str) {
        let form = cx
            .read(|cx| shell.read(cx).workspace_form())
            .expect("the form");
        cx.update(|window, cx| form.update(cx, |w, cx| w.type_into(f, text, window, cx)));
        settle(cx);
    }

    /// The shell over the bundled fixture, its dialogs and page as
    /// `main.rs` wires them over no backend.
    fn open(app: &mut TestAppContext) -> (FixtureShellData, Entity<Shell>, &mut VisualTestContext) {
        app.update(|cx| claudius_app::init(ThemeName::Light, cx));
        let fixture = FixtureShellData::builtin();
        let ws = fixture.workspaces_data();
        let page: Arc<dyn WorkspacePageData> = Arc::new(FixtureWorkspacePageData::new(ws.clone()));
        let dialogs: Arc<dyn WorkspacesData> = Arc::new(ws);
        let data: Arc<dyn ShellData> = Arc::new(fixture.clone());
        let (shell, cx) = app.add_window_view(|window, cx| {
            Shell::new(data, Appearance::Fixed(ThemeName::Light), window, cx)
        });
        cx.simulate_resize(size(px(1440.), px(2400.)));
        shell.update(cx, |s, cx| {
            s.set_workspaces_data(dialogs, cx);
            s.set_workspace_page_data(page, cx);
        });
        settle(cx);
        (fixture, shell, cx)
    }

    fn app() -> TestAppContext {
        TestAppContext::build_with_text_system(
            TestDispatcher::new(0),
            None,
            Arc::new(AppleTextSystem::new()),
        )
    }

    #[test]
    fn save_on_the_workspace_page_lands_in_the_rail() {
        let mut app = app();
        let (fixture, shell, cx) = open(&mut app);
        assert_eq!(rail(cx, &shell), ["claudius", "rust-port", "docs-site"]);

        // ── /<docs-site>/workspace hydrates from the shell's entry
        let r = Route::page(W3, WorkspacePage::Workspace);
        shell.update(cx, |s, cx| s.navigate(r, cx));
        settle(cx);
        assert!(drawn(cx, "ws-page-section-identity"));
        let s = screen(cx, &shell);
        assert_eq!(
            cx.read(|cx| s.read(cx).field_value(PageField::Name, cx)),
            Some("docs-site".into())
        );

        // ── Save: no error, "Saved.", the rail and the shell's data
        page_type(cx, &shell, PageField::Name, "Docs");
        click(cx, "ws-page-mode-plan");
        click(cx, "workspace-save");
        assert_eq!(cx.read(|cx| s.read(cx).page().error.clone()), None);
        assert!(drawn(cx, "ws-page-saved"));
        assert_eq!(rail(cx, &shell), ["claudius", "rust-port", "Docs"]);
        let saved = entry(&fixture, W3);
        assert_eq!(saved.name, "Docs");
        assert_eq!(saved.extra["defaults"]["permissionMode"], "plan");
        assert!(drawn(cx, "ws-2"));

        // ── a new root: the prompt counts the fixture's session; Move
        // carries it, and the chat's sessions follow
        page_type(cx, &shell, PageField::Root, "/Users/demo/projects/notes");
        click(cx, "workspace-save");
        assert!(drawn(cx, "move-sessions-prompt"));
        click(cx, "move-sessions-confirm");
        assert_eq!(cx.read(|cx| s.read(cx).page().error.clone()), None);
        assert_eq!(entry(&fixture, W3).root_path, "/Users/demo/projects/notes");
        let sessions = now(fixture.sessions(W3)).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].cwd, "/Users/demo/projects/notes");
        assert_eq!(
            cx.read(|cx| s.read(cx).field_value(PageField::Root, cx)),
            Some("/Users/demo/projects/notes".into())
        );

        // ── claudius's page is a new one (U21p6b1): docs-site's "Saved."
        // and its search aren't on it
        page_type(cx, &shell, PageField::Search, "root");
        assert!(drawn(cx, "ws-page-saved"));
        let r = Route::page(W1, WorkspacePage::Workspace);
        shell.update(cx, |s, cx| s.navigate(r, cx));
        settle(cx);
        assert!(!drawn(cx, "ws-page-saved"));
        assert_eq!(
            cx.read(|cx| s.read(cx).field_value(PageField::Search, cx)),
            Some(String::new())
        );

        // ── claudius has busy sessions: the route's 409 on the page
        page_type(cx, &shell, PageField::Root, "/Users/demo/projects/website");
        click(cx, "workspace-save");
        click(cx, "move-sessions-confirm");
        assert_eq!(
            cx.read(|cx| s.read(cx).page().error.clone()),
            Some(busy_error(2))
        );
        assert_eq!(entry(&fixture, W1).root_path, "/Users/demo/src/claudius");

        // ── Delete: gone from the rail and the shell's data, off the page
        click(cx, "ws-page-delete");
        click(cx, "ws-page-confirm-ok");
        assert_eq!(rail(cx, &shell), ["rust-port", "Docs"]);
        assert_eq!(shell_names(&fixture), ["rust-port", "Docs"]);
        assert!(!matches!(route(cx, &shell), Route::Workspace { id, .. } if id == W1));
    }

    /// A delete the Workspace page's route left in flight still lands on
    /// the chat (U21p6b2): the TS's `onDelete` runs on after the
    /// client-side leave, and its `router.push("/")` (page.tsx:331, the app
    /// router's module-level instance) navigates from wherever the user
    /// went. Here that is Settings, a page no list re-read moves.
    #[test]
    fn a_delete_the_page_left_still_goes_to_the_chat() {
        let mut app = app();
        let (fixture, shell, cx) = open(&mut app);
        let r = Route::page(W3, WorkspacePage::Workspace);
        shell.update(cx, |s, cx| s.navigate(r, cx));
        settle(cx);
        let s = screen(cx, &shell);

        // Delete confirmed, then Settings, and the shell's frame (it tells
        // the page the route left) before the reply.
        cx.update(|window, cx| {
            s.update(cx, |s, cx| {
                s.delete(cx);
                s.delete_answered(true, cx);
            });
            shell.update(cx, |sh, cx| sh.navigate(Route::Settings, cx));
            window.refresh();
            window.draw(cx).clear(cx);
            assert_eq!(s.read(cx).pages_running_off_screen(), 1);
        });
        assert_eq!(route(cx, &shell), Route::Settings);
        settle(cx);
        assert_eq!(rail(cx, &shell), ["claudius", "rust-port"]);
        assert_eq!(shell_names(&fixture), ["claudius", "rust-port"]);
        assert_eq!(route(cx, &shell).pathname(), format!("/{W1}"));
        assert!(cx.read(|cx| s.read(cx).page().error.is_none()));
    }

    /// A shell step run inside one update, before a frame.
    type Step = Box<dyn FnOnce(&mut Shell, &mut Context<Shell>)>;

    fn go(cx: &mut VisualTestContext, shell: &Entity<Shell>, id: &str, page: WorkspacePage) {
        shell.update(cx, |s, cx| s.navigate(Route::page(id, page), cx));
        settle(cx);
    }

    /// docs-site's Workspace page asks to move its session to `root`, with
    /// `name` typed. Then, in one update, Move is answered and each step
    /// runs with the shell's frame after it (the frame tells the page the
    /// route and the selected workspace), before the replies; returns the
    /// pages left running after the last frame.
    fn leave_mid_move(
        cx: &mut VisualTestContext,
        shell: &Entity<Shell>,
        name: &str,
        root: &str,
        steps: Vec<Step>,
    ) -> usize {
        go(cx, shell, W3, WorkspacePage::Workspace);
        page_type(cx, shell, PageField::Name, name);
        page_type(cx, shell, PageField::Root, root);
        click(cx, "workspace-save");
        assert!(drawn(cx, "move-sessions-prompt"));
        let s = screen(cx, shell);
        let left = cx.update(|window, cx| {
            s.update(cx, |s, cx| s.move_answer(MoveAnswer::Move, cx));
            for step in steps {
                shell.update(cx, |sh, cx| step(sh, cx));
                window.refresh();
                window.draw(cx).clear(cx);
            }
            s.read(cx).pages_running_off_screen()
        });
        settle(cx);
        assert_eq!(cx.read(|cx| s.read(cx).pages_running_off_screen()), 0);
        left
    }

    /// A save the Workspace page left in flight stops when the app selects
    /// another workspace (U21p6b3): the rail's tile while the page is off
    /// the route, or ⌘⌥1 straight from it. The TS's `select` loads a new
    /// document (useWorkspaces.ts:157-181) where the left `onSave` doesn't
    /// run on: the move went through, but the save's PATCH doesn't follow.
    /// A plain leave (the chat, then Settings) keeps the app on docs-site,
    /// and the save runs on off screen (U21p6b2).
    #[test]
    fn a_switch_stops_the_save_the_page_left() {
        let mut app = app();
        let (fixture, shell, cx) = open(&mut app);
        let chat = |id: &str| Route::page(id, WorkspacePage::Chat { session: None });

        // ── a plain leave: the PATCH goes out
        let w3_chat = chat(W3);
        let left = leave_mid_move(
            cx,
            &shell,
            "Docs",
            "/Users/demo/projects/notes",
            vec![
                Box::new(move |s: &mut Shell, cx: &mut Context<Shell>| s.navigate(w3_chat, cx)),
                Box::new(|s: &mut Shell, cx: &mut Context<Shell>| s.navigate(Route::Settings, cx)),
            ],
        );
        assert_eq!(left, 1);
        let saved = entry(&fixture, W3);
        assert_eq!(saved.root_path, "/Users/demo/projects/notes");
        assert_eq!(saved.name, "Docs");
        assert_eq!(route(cx, &shell), Route::Settings);

        // ── the rail's tile, off the page: the move only
        let w3_chat = chat(W3);
        let left = leave_mid_move(
            cx,
            &shell,
            "Docs 2",
            "/Users/demo/projects/website",
            vec![
                Box::new(move |s: &mut Shell, cx: &mut Context<Shell>| s.navigate(w3_chat, cx)),
                Box::new(|s: &mut Shell, cx: &mut Context<Shell>| {
                    s.update_state(cx, |st| st.select_workspace(W1))
                }),
            ],
        );
        assert_eq!(left, 0);
        let saved = entry(&fixture, W3);
        assert_eq!(saved.root_path, "/Users/demo/projects/website");
        assert_eq!(saved.name, "Docs", "the save's PATCH not sent");
        assert_eq!(route(cx, &shell), chat(W1));

        // ── ⌘⌥1 from the page: the leave and the switch in one frame
        let left = leave_mid_move(
            cx,
            &shell,
            "Docs 3",
            "/Users/demo/Documents/thesis",
            vec![Box::new(|s: &mut Shell, cx: &mut Context<Shell>| {
                s.update_state(cx, |st| st.go_workspace(1))
            })],
        );
        assert_eq!(left, 0);
        let saved = entry(&fixture, W3);
        assert_eq!(saved.root_path, "/Users/demo/Documents/thesis");
        assert_eq!(saved.name, "Docs");
        assert_eq!(route(cx, &shell), chat(W1));
    }

    /// Two workspaces over one root (the dialog's create allows it, as
    /// `createWorkspace` does, workspaces-store.ts:385-413) have a
    /// Permissions page and a Hooks page each (U21p6i1): the TS's switch
    /// between them loads a new document (`select`, useWorkspaces.ts:157-181).
    /// A workspace the list no longer holds (Back onto a deleted one's
    /// pages) shows neither page, as `WorkspaceIdGuard` renders nothing for
    /// it while it asks (components/nav/WorkspaceRedirects.tsx:183); its 404
    /// then sends the route to `/` (:174, U21p6i3).
    #[test]
    fn two_workspaces_over_one_root_have_a_permissions_and_a_hooks_page_each() {
        let mut app = app();
        let (fixture, shell, cx) = open(&mut app);
        shell.update(cx, |s, cx| {
            s.set_permissions_data(Arc::new(FixturePermissionsData::demo()), cx);
            s.set_hooks_data(Arc::new(FixtureHooksData::demo()), cx);
        });
        let root = entry(&fixture, W1).root_path;

        // ── "+": Twin, over claudius's own folder
        click(cx, "new-workspace");
        form_type(cx, &shell, FormField::Name, "Twin");
        form_type(cx, &shell, FormField::RootPath, &root);
        click(cx, "ws-form-save");
        assert_eq!(
            rail(cx, &shell),
            ["claudius", "rust-port", "docs-site", "Twin"]
        );
        let twin = fixture.snapshot().workspaces.workspaces[3].id.clone();
        assert_eq!(entry(&fixture, &twin).root_path, root);

        // ── Permissions: claudius's page on the Account scope, which the
        // shell's frames keep; Twin's is a new page, and so is claudius's
        // after it
        let perms = cx
            .read(|cx| shell.read(cx).permissions_screen())
            .expect("the Permissions screen");
        let shown = |cx: &mut VisualTestContext| {
            cx.read(|cx| {
                perms
                    .read(cx)
                    .page()
                    .map(|p| (p.cwd().to_owned(), p.ia_scope))
            })
        };
        go(cx, &shell, W1, WorkspacePage::Permissions);
        click(cx, "permissions-scope-account");
        settle(cx);
        assert_eq!(shown(cx), Some((root.clone(), IaScope::Account)));
        go(cx, &shell, &twin, WorkspacePage::Permissions);
        assert_eq!(shown(cx), Some((root.clone(), IaScope::Workspace)));
        click(cx, "permissions-scope-account");
        go(cx, &shell, W1, WorkspacePage::Permissions);
        assert_eq!(shown(cx), Some((root.clone(), IaScope::Workspace)));

        // ── Hooks: claudius's search, kept by the frames, isn't Twin's
        let hooks = cx
            .read(|cx| shell.read(cx).hooks_screen())
            .expect("the Hooks screen");
        let query = |cx: &mut VisualTestContext| {
            cx.read(|cx| {
                hooks
                    .read(cx)
                    .page()
                    .map(|p| (p.cwd().to_owned(), p.query.clone()))
            })
        };
        go(cx, &shell, W1, WorkspacePage::Hooks);
        cx.update(|window, cx| hooks.update(cx, |s, cx| s.search("session", window, cx)));
        settle(cx);
        assert_eq!(query(cx), Some((root.clone(), "session".into())));
        go(cx, &shell, &twin, WorkspacePage::Hooks);
        assert_eq!(query(cx), Some((root.clone(), String::new())));

        // ── docs-site's two pages, then claudius's chat; docs-site deleted
        // through its tile's menu, and Back onto its pages
        go(cx, &shell, W3, WorkspacePage::Permissions);
        go(cx, &shell, W3, WorkspacePage::Hooks);
        go(cx, &shell, W1, WorkspacePage::Chat { session: None });
        right_click(cx, "ws-2");
        click(cx, "ws-menu-delete");
        click(cx, "ws-menu-confirm-ok");
        assert_eq!(rail(cx, &shell), ["claudius", "rust-port", "Twin"]);
        // Each Back, with the shell's frame before the guard's answer
        // (U21p6i3); the answer, a 404, then sends the route to `/`.
        let back = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                shell.update(cx, |s, cx| s.update_state(cx, |st| st.back()));
                window.refresh();
                window.draw(cx).clear(cx);
            });
        };
        let home = Route::page(W1, WorkspacePage::Chat { session: None });
        back(cx);
        assert_eq!(route(cx, &shell), Route::page(W3, WorkspacePage::Hooks));
        assert_eq!(query(cx), None);
        assert!(!drawn(cx, "hooks-header"));
        settle(cx);
        assert_eq!(route(cx, &shell), home);
        back(cx);
        assert_eq!(
            route(cx, &shell),
            Route::page(W3, WorkspacePage::Permissions)
        );
        assert_eq!(shown(cx), None);
        assert!(!drawn(cx, "permissions-header"));
        settle(cx);
        assert_eq!(route(cx, &shell), home);
    }

    /// Back onto a page of a workspace deleted since (U21p6i3):
    /// `WorkspaceIdGuard` renders nothing while it asks
    /// `GET /api/workspaces/<id>` (components/nav/WorkspaceRedirects.tsx:183):
    /// no rails, no tabs, no page, and no route memory for it (each page's
    /// `SideNav` holds `WorkspaceSwitcher`'s `setLastPath`). The answer, a
    /// 404, replaces the entry with `/` (`router.replace`, :174), claudius's
    /// chat: Back and Forward don't land on the deleted workspace again.
    #[test]
    fn back_onto_a_deleted_workspace_s_page_lands_on_the_root() {
        let mut app = app();
        let (fixture, shell, cx) = open(&mut app);
        let home = Route::page(W1, WorkspacePage::Chat { session: None });
        // [claudius's chat, docs-site's chat, its Permissions, claudius's chat]
        go(cx, &shell, W3, WorkspacePage::Chat { session: None });
        go(cx, &shell, W3, WorkspacePage::Permissions);
        go(cx, &shell, W1, WorkspacePage::Chat { session: None });
        let memory =
            |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).store().last_path(W3));
        assert_eq!(memory(cx), Some(format!("/{W3}/permissions")));
        right_click(cx, "ws-2");
        click(cx, "ws-menu-delete");
        click(cx, "ws-menu-confirm-ok");
        assert!(fixture.workspace(W3).is_none());
        assert_eq!(route(cx, &shell), home);
        for sel in ["ws-0", "nav-nav.git", "tab-0"] {
            assert!(drawn(cx, sel), "{sel}");
        }
        // Back, with the shell's frame before the answer.
        let back = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                shell.update(cx, |s, cx| s.update_state(cx, |st| st.back()));
                window.refresh();
                window.draw(cx).clear(cx);
            });
        };

        // ── its Permissions page: nothing drawn, not even the placeholder
        back(cx);
        assert_eq!(
            route(cx, &shell),
            Route::page(W3, WorkspacePage::Permissions)
        );
        assert!(cx.read(|cx| shell.read(cx).state().is_checking_workspace()));
        assert!(drawn(cx, "screen"));
        for sel in ["ws-0", "nav-nav.git", "placeholder", "new-workspace"] {
            assert!(!drawn(cx, sel), "{sel}");
        }
        settle(cx);
        assert_eq!(route(cx, &shell), home);
        assert!(drawn(cx, "ws-0"));
        let forward = cx.read(|cx| shell.read(cx).state().can_go_forward());
        assert!(forward, "replaced: claudius's own entry is still ahead");

        // ── its chat: no strip either, and no route memory
        back(cx);
        assert_eq!(
            route(cx, &shell),
            Route::page(W3, WorkspacePage::Chat { session: None })
        );
        for sel in ["tab-0", "ws-0", "nav-nav.git"] {
            assert!(!drawn(cx, sel), "{sel}");
        }
        settle(cx);
        assert_eq!(route(cx, &shell), home);
        assert!(drawn(cx, "tab-0"));
        assert_eq!(memory(cx), Some(format!("/{W3}/permissions")));

        // ── nothing of docs-site is left: Back and Forward stay on claudius
        let step = |cx: &mut VisualTestContext, forward: bool| {
            shell.update(cx, |s, cx| {
                s.update_state(cx, |st| if forward { st.forward() } else { st.back() })
            });
            route(cx, &shell)
        };
        assert_eq!(step(cx, false), home);
        assert!(!cx.read(|cx| shell.read(cx).state().can_go_back()));
        for _ in 0..3 {
            assert_eq!(step(cx, true), home);
        }
        assert!(!cx.read(|cx| shell.read(cx).state().can_go_forward()));
    }

    /// No page of the route mounts while the guard asks (U21p6i3,
    /// WorkspaceRedirects.tsx:183): Schedule and Keybindings, which mount
    /// on the route's id alone, read nothing for a deleted workspace's page
    /// that Back lands on, then the 404 sends it to `/`.
    #[test]
    fn the_guard_mounts_no_page_while_it_asks() {
        use claudius_keybindings::fixture::{Call as KeyCall, FixtureKeybindingsData};
        use claudius_schedule::fixture::{Call as RunCall, FixtureScheduleData};

        let mut app = app();
        let (_, shell, cx) = open(&mut app);
        let schedule = FixtureScheduleData::demo();
        let keys = FixtureKeybindingsData::demo();
        shell.update(cx, |s, cx| {
            s.set_schedule_data(Arc::new(schedule.clone()), cx);
            s.set_keybindings_data(Arc::new(keys.clone()), cx);
        });
        let home = Route::page(W1, WorkspacePage::Chat { session: None });
        // [claudius's chat, docs-site's Schedule, its Keybindings, claudius's chat]
        go(cx, &shell, W3, WorkspacePage::SCHEDULE);
        go(cx, &shell, W3, WorkspacePage::Keybindings);
        go(cx, &shell, W1, WorkspacePage::Chat { session: None });
        assert!(schedule.calls().contains(&RunCall::Jobs));
        assert!(keys.calls().contains(&KeyCall::Read));
        right_click(cx, "ws-2");
        click(cx, "ws-menu-delete");
        click(cx, "ws-menu-confirm-ok");
        assert_eq!(route(cx, &shell), home);
        let (jobs, reads) = (schedule.calls().len(), keys.calls().len());

        for page in [WorkspacePage::Keybindings, WorkspacePage::SCHEDULE] {
            cx.update(|window, cx| {
                shell.update(cx, |s, cx| s.update_state(cx, |st| st.back()));
                window.refresh();
                window.draw(cx).clear(cx);
            });
            assert_eq!(route(cx, &shell), Route::page(W3, page.clone()));
            assert!(cx.read(|cx| shell.read(cx).state().is_checking_workspace()));
            assert_eq!(schedule.calls().len(), jobs, "{page:?}");
            assert_eq!(keys.calls().len(), reads, "{page:?}");
            settle(cx);
            assert_eq!(route(cx, &shell), home);
            assert_eq!(schedule.calls().len(), jobs, "{page:?}");
            assert_eq!(keys.calls().len(), reads, "{page:?}");
        }
    }

    /// docs-site's Workspace page asks to move its session to `root` with
    /// `name` typed; Move is answered and `leave` runs, with the shell's
    /// frame after it: the page is left with the move out. Then `arrive`
    /// runs in an update of its own, with a frame; returns the pages left
    /// running after it, before the replies.
    fn save_then(
        cx: &mut VisualTestContext,
        shell: &Entity<Shell>,
        name: &str,
        root: &str,
        leave: Step,
        arrive: Step,
    ) -> usize {
        go(cx, shell, W3, WorkspacePage::Workspace);
        page_type(cx, shell, PageField::Name, name);
        page_type(cx, shell, PageField::Root, root);
        click(cx, "workspace-save");
        assert!(drawn(cx, "move-sessions-prompt"));
        let s = screen(cx, shell);
        cx.update(|window, cx| {
            s.update(cx, |s, cx| s.move_answer(MoveAnswer::Move, cx));
            shell.update(cx, |sh, cx| leave(sh, cx));
            window.refresh();
            window.draw(cx).clear(cx);
        });
        assert_eq!(cx.read(|cx| s.read(cx).pages_running_off_screen()), 1);
        cx.update(|window, cx| {
            shell.update(cx, |sh, cx| arrive(sh, cx));
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let left = cx.read(|cx| s.read(cx).pages_running_off_screen());
        settle(cx);
        assert_eq!(cx.read(|cx| s.read(cx).pages_running_off_screen()), 0);
        left
    }

    /// A document load that keeps the workspace stops the save the
    /// Workspace page left (U21p6b4): in the TS each is a hard navigation,
    /// and none of the old document's code runs in the new one. Here: the
    /// long-context panel's Restart (`location.reload()`,
    /// LongContextCreditsPanel.tsx:64), a community toast's click
    /// (`location.href = "/community"`, use-community-notifications.ts:559)
    /// and a finished run's notification (`location.assign`,
    /// notification-jump.ts:73, NotificationsProvider.tsx:209-210). The
    /// move went through, but the save's PATCH doesn't follow. A
    /// client-side arrival at the same page (the rail's Community tile)
    /// keeps the save running (U21p6b2). Another workspace's row is a load
    /// too (notification-jump.ts:79, :81), which its selection change stops
    /// (U21p6b3).
    #[test]
    fn a_document_load_stops_the_save_the_page_left() {
        let mut app = app();
        let (fixture, shell, cx) = open(&mut app);
        let w3_chat = || Route::page(W3, WorkspacePage::Chat { session: None });
        let mut run = claudius_notifications::fixture::row(
            "n-run",
            W3,
            None,
            "scheduled_run_finished",
            "Scheduled run finished",
            None,
            NOW,
        );
        run.job_id = Some("job-1".into());
        run.run_id = Some("run-1".into());
        let other = claudius_notifications::fixture::row(
            "n-other",
            W1,
            None,
            "scheduled_run_finished",
            "Scheduled run finished",
            None,
            NOW,
        );
        let desk = claudius_os_notifications::fake::RecordingDesktop::new();
        let delivery = Arc::new(claudius_os_notifications::OsDelivery::new(
            Arc::new(desk),
            "run",
        ));
        let notifications = Arc::new(
            claudius_notifications::fixture::FixtureNotificationsData::new(vec![
                run.clone(),
                other.clone(),
            ]),
        );
        shell.update(cx, |s, cx| {
            s.set_os_delivery(delivery, cx);
            s.set_notifications_data(notifications, cx);
        });
        settle(cx);

        // ── the rail's Community tile: client side, the PATCH goes out
        let left = save_then(
            cx,
            &shell,
            "Docs",
            "/Users/demo/projects/notes",
            Box::new(move |s: &mut Shell, cx: &mut Context<Shell>| s.navigate(w3_chat(), cx)),
            Box::new(|s: &mut Shell, cx: &mut Context<Shell>| s.navigate(Route::Community, cx)),
        );
        assert_eq!(left, 1);
        let saved = entry(&fixture, W3);
        assert_eq!(saved.root_path, "/Users/demo/projects/notes");
        assert_eq!(saved.name, "Docs");

        // ── the long-context panel's Restart, on docs-site's chat
        let left = save_then(
            cx,
            &shell,
            "Docs 2",
            "/Users/demo/projects/website",
            Box::new(move |s: &mut Shell, cx: &mut Context<Shell>| s.navigate(w3_chat(), cx)),
            Box::new(|s: &mut Shell, cx: &mut Context<Shell>| s.restart_from_long_context(cx)),
        );
        assert_eq!(left, 0);
        let saved = entry(&fixture, W3);
        assert_eq!(saved.root_path, "/Users/demo/projects/website");
        assert_eq!(saved.name, "Docs", "the save's PATCH not sent");
        assert_eq!(route(cx, &shell), w3_chat());

        // ── a community toast's click, from Settings
        let left = save_then(
            cx,
            &shell,
            "Docs 3",
            "/Users/demo/Documents/thesis",
            Box::new(|s: &mut Shell, cx: &mut Context<Shell>| s.navigate(Route::Settings, cx)),
            Box::new(|s: &mut Shell, cx: &mut Context<Shell>| {
                s.os_notification_clicked("community:live-1", cx)
            }),
        );
        assert_eq!(left, 0);
        let saved = entry(&fixture, W3);
        assert_eq!(saved.root_path, "/Users/demo/Documents/thesis");
        assert_eq!(saved.name, "Docs");
        assert_eq!(route(cx, &shell), Route::Community);

        // ── a finished run's notification, from docs-site's chat: its
        // Schedule page
        let left = save_then(
            cx,
            &shell,
            "Docs 4",
            "/Users/demo/projects/notes",
            Box::new(move |s: &mut Shell, cx: &mut Context<Shell>| s.navigate(w3_chat(), cx)),
            Box::new(move |s: &mut Shell, cx: &mut Context<Shell>| {
                let center = s.notification_center().expect("the center");
                center.update(cx, |c, cx| c.jump(&run, cx));
            }),
        );
        assert_eq!(left, 0);
        let saved = entry(&fixture, W3);
        assert_eq!(saved.root_path, "/Users/demo/projects/notes");
        assert_eq!(saved.name, "Docs");
        // The Schedule page on that run (`?job=&run=`, U15a4).
        assert_eq!(
            route(cx, &shell),
            Route::page(
                W3,
                WorkspacePage::Schedule {
                    job: Some("job-1".into()),
                    run: Some("run-1".into()),
                }
            )
        );

        // ── another workspace's row (`location.assign` after the select,
        // notification-jump.ts:73, :79, :81): the selection moves (U21p6b3)
        let left = save_then(
            cx,
            &shell,
            "Docs 5",
            "/Users/demo/projects/website",
            Box::new(move |s: &mut Shell, cx: &mut Context<Shell>| s.navigate(w3_chat(), cx)),
            Box::new(move |s: &mut Shell, cx: &mut Context<Shell>| {
                let center = s.notification_center().expect("the center");
                center.update(cx, |c, cx| c.jump(&other, cx));
            }),
        );
        assert_eq!(left, 0);
        let saved = entry(&fixture, W3);
        assert_eq!(saved.root_path, "/Users/demo/projects/website");
        assert_eq!(saved.name, "Docs");
        assert_eq!(
            route(cx, &shell),
            Route::page(W1, WorkspacePage::Chat { session: None })
        );
    }

    /// Back or Forward across a document load or workspace switch stops the
    /// save the Workspace page left in flight, while same-document Back/Forward
    /// stays client-side and keeps the save running (U21p6i7).
    #[test]
    fn back_and_forward_across_documents_stop_the_save_the_page_left() {
        let mut app = app();
        let (fixture, shell, cx) = open(&mut app);
        let w3_chat = || Route::page(W3, WorkspacePage::Chat { session: None });
        let desk = claudius_os_notifications::fake::RecordingDesktop::new();
        let delivery = Arc::new(claudius_os_notifications::OsDelivery::new(
            Arc::new(desk),
            "run",
        ));
        shell.update(cx, |s, cx| s.set_os_delivery(delivery, cx));
        settle(cx);

        // ── 1. Same-document Back: W3 Workspace (doc 1) -> W3 Chat -> Settings
        // -> Back to W3 Chat (all doc 1). Client-side: the PATCH goes out.
        let left = leave_mid_move(
            cx,
            &shell,
            "Docs",
            "/Users/demo/projects/notes",
            vec![
                Box::new(move |s: &mut Shell, cx: &mut Context<Shell>| s.navigate(w3_chat(), cx)),
                Box::new(|s: &mut Shell, cx: &mut Context<Shell>| s.navigate(Route::Settings, cx)),
                Box::new(|s: &mut Shell, cx: &mut Context<Shell>| {
                    s.update_state(cx, |st| st.back())
                }),
            ],
        );
        assert_eq!(left, 1);
        let saved = entry(&fixture, W3);
        assert_eq!(saved.root_path, "/Users/demo/projects/notes");
        assert_eq!(saved.name, "Docs");
        assert_eq!(route(cx, &shell), w3_chat());

        // ── 2. Back across a document load (community toast):
        // W3 Chat (doc 1) -> community toast (Community, doc 2) -> W3 Workspace
        // (doc 2, start Move/Save) -> Back to Community (doc 2, still running)
        // -> Back to W3 Chat (doc 1, cross-document: stops!).
        shell.update(cx, |s, cx| {
            s.os_notification_clicked("community:live-1", cx);
        });
        settle(cx);
        assert_eq!(route(cx, &shell), Route::Community);
        let left = save_then(
            cx,
            &shell,
            "Docs 2",
            "/Users/demo/projects/website",
            Box::new(|s: &mut Shell, cx: &mut Context<Shell>| s.update_state(cx, |st| st.back())),
            Box::new(|s: &mut Shell, cx: &mut Context<Shell>| s.update_state(cx, |st| st.back())),
        );
        assert_eq!(left, 0);
        let saved = entry(&fixture, W3);
        assert_eq!(saved.root_path, "/Users/demo/projects/website");
        assert_eq!(saved.name, "Docs", "the save's PATCH not sent");
        assert_eq!(route(cx, &shell), w3_chat());

        // ── 3. Forward across a document load (community toast):
        // W3 Workspace (doc 1) -> W3 Chat (doc 1) -> community toast (Community,
        // doc 2) -> Back -> Back to W3 Workspace (doc 1, start Move/Save) ->
        // Forward to W3 Chat (doc 1, still running) -> Forward to Community
        // (doc 2, cross-document: stops!).
        go(cx, &shell, W3, WorkspacePage::Workspace);
        go(cx, &shell, W3, WorkspacePage::Chat { session: None });
        shell.update(cx, |s, cx| {
            s.os_notification_clicked("community:live-2", cx);
        });
        settle(cx);
        assert_eq!(route(cx, &shell), Route::Community);
        shell.update(cx, |s, cx| s.update_state(cx, |st| st.back()));
        shell.update(cx, |s, cx| s.update_state(cx, |st| st.back()));
        settle(cx);
        assert_eq!(route(cx, &shell), Route::page(W3, WorkspacePage::Workspace));
        page_type(cx, &shell, PageField::Name, "Docs 3");
        page_type(cx, &shell, PageField::Root, "/Users/demo/Documents/thesis");
        click(cx, "workspace-save");
        assert!(drawn(cx, "move-sessions-prompt"));
        let s = screen(cx, &shell);
        cx.update(|window, cx| {
            s.update(cx, |s, cx| s.move_answer(MoveAnswer::Move, cx));
            shell.update(cx, |sh, cx| sh.update_state(cx, |st| st.forward()));
            window.refresh();
            window.draw(cx).clear(cx);
        });
        assert_eq!(
            cx.read(|cx| s.read(cx).pages_running_off_screen()),
            1,
            "same-doc forward keeps save running"
        );
        cx.update(|window, cx| {
            shell.update(cx, |sh, cx| sh.update_state(cx, |st| st.forward()));
            window.refresh();
            window.draw(cx).clear(cx);
        });
        assert_eq!(
            cx.read(|cx| s.read(cx).pages_running_off_screen()),
            0,
            "cross-doc forward stops save"
        );
        settle(cx);
        let saved = entry(&fixture, W3);
        assert_eq!(saved.root_path, "/Users/demo/Documents/thesis");
        assert_eq!(saved.name, "Docs", "the save's PATCH not sent");
        assert_eq!(route(cx, &shell), Route::Community);

        // ── 4. Back across a workspace switch onto a global page (Settings):
        // W1 Chat -> Settings (doc A) -> select_workspace(W3) (W3 Chat, doc B)
        // -> W3 Workspace (doc B, start Move/Save) -> Back to W3 Chat (doc B,
        // still running) -> Back to Settings (doc A, cross-document even though
        // `selected` remains W3: stops!).
        go(cx, &shell, W1, WorkspacePage::Chat { session: None });
        shell.update(cx, |s, cx| s.navigate(Route::Settings, cx));
        settle(cx);
        shell.update(cx, |s, cx| s.update_state(cx, |st| st.select_workspace(W3)));
        settle(cx);
        let left = save_then(
            cx,
            &shell,
            "Docs 4",
            "/Users/demo/projects/notes",
            Box::new(|s: &mut Shell, cx: &mut Context<Shell>| s.update_state(cx, |st| st.back())),
            Box::new(|s: &mut Shell, cx: &mut Context<Shell>| s.update_state(cx, |st| st.back())),
        );
        assert_eq!(left, 0);
        let saved = entry(&fixture, W3);
        assert_eq!(saved.root_path, "/Users/demo/projects/notes");
        assert_eq!(saved.name, "Docs", "the save's PATCH not sent");
        assert_eq!(route(cx, &shell), Route::Settings);
    }

    /// A root another client moves keeps the workspace's Permissions and
    /// Hooks pages (U21p6i2): its `PATCH /api/workspaces/<id>` (another
    /// window's Save, or its move's) reaches the shell's list, and the TS's
    /// page stays mounted once `useWorkspaces`' re-read lands
    /// (useWorkspaces.ts:119-136; `WorkspaceIdGuard` keeps a known id's
    /// children, WorkspaceRedirects.tsx:150-152). Each re-runs only its
    /// `[cwd]` effects: Permissions reads its rules with the new root as
    /// `?cwd=` (`usePermissions(cwd)`, U13g2) and looks the session up for
    /// it (page.tsx:78-91), Hooks reads its hooks (page.tsx:61).
    #[test]
    fn a_root_another_client_moves_keeps_the_permissions_and_the_hooks_page() {
        let mut app = app();
        let (fixture, shell, cx) = open(&mut app);
        let permissions = FixturePermissionsData::demo();
        let hooks_data = FixtureHooksData::demo();
        shell.update(cx, |s, cx| {
            s.set_permissions_data(Arc::new(permissions.clone()), cx);
            s.set_hooks_data(Arc::new(hooks_data.clone()), cx);
        });
        // Another client's data over the same store.
        let other = fixture.workspaces_data();
        let move_root = |cx: &mut VisualTestContext, root: &str| {
            assert!(now(other.update(W1, json!({ "rootPath": root }))));
            settle(cx);
            assert_eq!(entry(&fixture, W1).root_path, root);
        };

        // ── Permissions on the Account side: kept, the rules read and the
        // session looked up for the new root, nothing else read
        let perms = cx
            .read(|cx| shell.read(cx).permissions_screen())
            .expect("the Permissions screen");
        let shown = |cx: &mut VisualTestContext| {
            cx.read(|cx| {
                perms
                    .read(cx)
                    .page()
                    .map(|p| (p.cwd().to_owned(), p.ia_scope))
            })
        };
        go(cx, &shell, W1, WorkspacePage::Permissions);
        click(cx, "permissions-scope-account");
        permissions.clear_calls();
        move_root(cx, "/Users/demo/projects/claudius");
        assert_eq!(
            route(cx, &shell),
            Route::page(W1, WorkspacePage::Permissions)
        );
        assert_eq!(
            shown(cx),
            Some(("/Users/demo/projects/claudius".into(), IaScope::Account))
        );
        assert_eq!(
            permissions.calls(),
            [
                PermissionsCall::Rules {
                    cwd: "/Users/demo/projects/claudius".into()
                },
                PermissionsCall::Sessions {
                    cwd: "/Users/demo/projects/claudius".into()
                }
            ]
        );

        // ── Hooks with a search: kept, the hooks read for the new root
        let hooks = cx
            .read(|cx| shell.read(cx).hooks_screen())
            .expect("the Hooks screen");
        let query = |cx: &mut VisualTestContext| {
            cx.read(|cx| {
                hooks
                    .read(cx)
                    .page()
                    .map(|p| (p.cwd().to_owned(), p.query.clone()))
            })
        };
        go(cx, &shell, W1, WorkspacePage::Hooks);
        cx.update(|window, cx| hooks.update(cx, |s, cx| s.search("session", window, cx)));
        settle(cx);
        hooks_data.clear_calls();
        move_root(cx, "/Users/demo/projects/claudius-2");
        assert_eq!(route(cx, &shell), Route::page(W1, WorkspacePage::Hooks));
        assert_eq!(
            query(cx),
            Some(("/Users/demo/projects/claudius-2".into(), "session".into()))
        );
        assert_eq!(
            hooks_data.calls(),
            [HooksCall::List {
                cwd: "/Users/demo/projects/claudius-2".into()
            }]
        );
        assert!(drawn(cx, "hooks-search-clear"));
    }

    /// Two workspaces over one root have an Agents, a Skills, a Memory, an
    /// MCP and an Assets page each (U21p6i4), as their Permissions and Hooks
    /// pages (U21p6i1): the TS's switch between them loads a new document
    /// (`select`, useWorkspaces.ts:157-181). Each page's state on claudius
    /// isn't Twin's, and coming back to claudius is a new page again.
    #[test]
    fn two_workspaces_over_one_root_have_their_own_workspace_pages() {
        let mut app = app();
        let (fixture, shell, cx) = open(&mut app);
        shell.update(cx, |s, cx| {
            s.set_agents_data(Arc::new(FixtureAgentsData::demo()), cx);
            s.set_skills_data(Arc::new(FixtureSkillsData::demo()), cx);
            s.set_memory_data(Arc::new(FixtureMemoryData::demo()), cx);
            s.set_mcp_data(Arc::new(FixtureMcpData::demo()), cx);
            s.set_assets_data(Arc::new(FixtureAssetsData::demo()), cx);
        });
        let root = entry(&fixture, W1).root_path;

        // ── "+": Twin, over claudius's own folder
        click(cx, "new-workspace");
        form_type(cx, &shell, FormField::Name, "Twin");
        form_type(cx, &shell, FormField::RootPath, &root);
        click(cx, "ws-form-save");
        let twin = fixture.snapshot().workspaces.workspaces[3].id.clone();
        assert_eq!(entry(&fixture, &twin).root_path, root);

        // ── Agents: claudius's Account side isn't Twin's
        let agents = cx
            .read(|cx| shell.read(cx).agents_screen())
            .expect("the Agents screen");
        let agents_side = |cx: &mut VisualTestContext| {
            cx.read(|cx| {
                agents
                    .read(cx)
                    .page()
                    .map(|p| (p.cwd().to_owned(), p.ia_scope))
            })
        };
        go(cx, &shell, W1, WorkspacePage::Agents);
        click(cx, "agents-scope-account");
        let account = Some((root.clone(), claudius_agents_page::types::IaScope::Account));
        let workspace = Some((
            root.clone(),
            claudius_agents_page::types::IaScope::Workspace,
        ));
        assert_eq!(agents_side(cx), account);
        go(cx, &shell, &twin, WorkspacePage::Agents);
        assert_eq!(agents_side(cx), workspace);
        click(cx, "agents-scope-account");
        go(cx, &shell, W1, WorkspacePage::Agents);
        assert_eq!(agents_side(cx), workspace);

        // ── Skills: the same, its own toggle
        let skills = cx
            .read(|cx| shell.read(cx).skills_screen())
            .expect("the Skills screen");
        let skills_side = |cx: &mut VisualTestContext| {
            cx.read(|cx| {
                skills
                    .read(cx)
                    .page()
                    .map(|p| (p.cwd().to_owned(), p.ia_scope))
            })
        };
        go(cx, &shell, W1, WorkspacePage::Skills);
        click(cx, "skills-scope-account");
        let account = Some((root.clone(), claudius_skills::types::IaScope::Account));
        assert_eq!(skills_side(cx), account);
        go(cx, &shell, &twin, WorkspacePage::Skills);
        assert_eq!(
            skills_side(cx),
            Some((root.clone(), claudius_skills::types::IaScope::Workspace))
        );

        // ── Memory: the same
        let memory = cx
            .read(|cx| shell.read(cx).memory_screen())
            .expect("the Memory screen");
        let memory_side = |cx: &mut VisualTestContext| {
            cx.read(|cx| {
                memory
                    .read(cx)
                    .page()
                    .map(|p| (p.cwd().to_owned(), p.ia_scope))
            })
        };
        go(cx, &shell, W1, WorkspacePage::Memory);
        click(cx, "memory-scope-account");
        let account = Some((root.clone(), claudius_memory::types::IaScope::Account));
        assert_eq!(memory_side(cx), account);
        go(cx, &shell, &twin, WorkspacePage::Memory);
        assert_eq!(
            memory_side(cx),
            Some((root.clone(), claudius_memory::types::IaScope::Workspace))
        );

        // ── MCP: claudius's open add form isn't Twin's
        let mcp = cx
            .read(|cx| shell.read(cx).mcp_screen())
            .expect("the MCP screen");
        let adding = |cx: &mut VisualTestContext| {
            cx.read(|cx| {
                mcp.read(cx)
                    .page()
                    .map(|p| (p.cwd().to_owned(), p.show_add))
            })
        };
        go(cx, &shell, W1, WorkspacePage::Mcp);
        click(cx, "mcp-add");
        assert_eq!(adding(cx), Some((root.clone(), true)));
        go(cx, &shell, &twin, WorkspacePage::Mcp);
        assert_eq!(adding(cx), Some((root.clone(), false)));

        // ── Assets: claudius's image filter isn't Twin's
        let assets = cx
            .read(|cx| shell.read(cx).assets_screen())
            .expect("the Assets screen");
        let filter = |cx: &mut VisualTestContext| {
            cx.read(|cx| {
                assets
                    .read(cx)
                    .page()
                    .map(|p| (p.cwd().to_owned(), p.type_filter))
            })
        };
        go(cx, &shell, W1, WorkspacePage::Assets);
        click(cx, "assets-type-image");
        assert_eq!(filter(cx), Some((root.clone(), TypeFilter::Image)));
        go(cx, &shell, &twin, WorkspacePage::Assets);
        assert_eq!(filter(cx), Some((root.clone(), TypeFilter::All)));
    }

    /// A root another client moves keeps the workspace's Agents and Assets
    /// pages, and the Plugins page while that workspace is the active one
    /// (U21p6i4), as it keeps Permissions and Hooks (U21p6i2). Each runs
    /// only its `[cwd]` code again: Agents reads its list and looks the
    /// session up (agents/page.tsx:80-138), Assets reads the list with its
    /// filter (useAssets.ts:33-63), Plugins looks the session up and reads
    /// the list, not the catalog (plugins/page.tsx:62-82, usePlugins.ts:44).
    /// `/plugins` is keyed by the route alone: the TS never loads it anew
    /// for another workspace, so the active workspace deleted elsewhere
    /// keeps the page too, over the next active one's root.
    #[test]
    fn a_root_another_client_moves_keeps_the_agents_the_assets_and_the_plugins_page() {
        let mut app = app();
        let (fixture, shell, cx) = open(&mut app);
        let agents_data = FixtureAgentsData::demo();
        let assets_data = FixtureAssetsData::demo();
        let plugins_data = FixturePluginsData::demo();
        shell.update(cx, |s, cx| {
            s.set_agents_data(Arc::new(agents_data.clone()), cx);
            s.set_assets_data(Arc::new(assets_data.clone()), cx);
            s.set_plugins_data(Arc::new(plugins_data.clone()), cx);
        });
        // Another client's data over the same store.
        let other = fixture.workspaces_data();
        let move_root = |cx: &mut VisualTestContext, root: &str| {
            assert!(now(other.update(W1, json!({ "rootPath": root }))));
            settle(cx);
            assert_eq!(entry(&fixture, W1).root_path, root);
        };

        // ── Agents on the Account side: kept, read for the new root
        let agents = cx
            .read(|cx| shell.read(cx).agents_screen())
            .expect("the Agents screen");
        let agents_side = |cx: &mut VisualTestContext| {
            cx.read(|cx| {
                agents
                    .read(cx)
                    .page()
                    .map(|p| (p.cwd().to_owned(), p.ia_scope))
            })
        };
        go(cx, &shell, W1, WorkspacePage::Agents);
        click(cx, "agents-scope-account");
        agents_data.clear_calls();
        move_root(cx, "/Users/demo/projects/claudius");
        assert_eq!(route(cx, &shell), Route::page(W1, WorkspacePage::Agents));
        assert_eq!(
            agents_side(cx),
            Some((
                "/Users/demo/projects/claudius".into(),
                claudius_agents_page::types::IaScope::Account
            ))
        );
        let calls = agents_data.calls();
        assert_eq!(
            calls[..2],
            [
                AgentsCall::List {
                    cwd: "/Users/demo/projects/claudius".into()
                },
                AgentsCall::Sessions
            ]
        );

        // ── Assets with the image filter: kept, read for the new root
        let assets = cx
            .read(|cx| shell.read(cx).assets_screen())
            .expect("the Assets screen");
        let filter = |cx: &mut VisualTestContext| {
            cx.read(|cx| {
                assets
                    .read(cx)
                    .page()
                    .map(|p| (p.cwd().to_owned(), p.type_filter))
            })
        };
        go(cx, &shell, W1, WorkspacePage::Assets);
        click(cx, "assets-type-image");
        let before = assets_data.calls().len();
        move_root(cx, "/Users/demo/projects/claudius-2");
        assert_eq!(route(cx, &shell), Route::page(W1, WorkspacePage::Assets));
        assert_eq!(
            filter(cx),
            Some(("/Users/demo/projects/claudius-2".into(), TypeFilter::Image))
        );
        let calls = assets_data.calls();
        assert_eq!(calls.len(), before + 1);
        let AssetsCall::List(q) = &calls[before] else {
            panic!("{:?}", calls[before]);
        };
        assert_eq!(
            (q.cwd.as_str(), q.type_filter),
            ("/Users/demo/projects/claudius-2", TypeFilter::Image)
        );

        // ── Plugins over the active workspace, on the Local tab: kept, the
        // session looked up and the list read for the new root
        let plugins = cx
            .read(|cx| shell.read(cx).plugins_screen())
            .expect("the Plugins screen");
        let tab = |cx: &mut VisualTestContext| {
            cx.read(|cx| {
                plugins
                    .read(cx)
                    .page()
                    .map(|p| (p.cwd().to_owned(), p.scope))
            })
        };
        shell.update(cx, |s, cx| s.navigate(Route::Plugins, cx));
        settle(cx);
        click(cx, "plugin-scope-tab-local");
        plugins_data.clear_calls();
        move_root(cx, "/Users/demo/projects/claudius-3");
        assert_eq!(route(cx, &shell), Route::Plugins);
        assert_eq!(
            tab(cx),
            Some((
                "/Users/demo/projects/claudius-3".into(),
                PluginsScope::Local
            ))
        );
        let calls = plugins_data.calls();
        assert_eq!(calls[0], PluginsCall::Sessions);
        assert!(calls.iter().any(|c| matches!(
            c,
            PluginsCall::List { cwd, .. } if cwd == "/Users/demo/projects/claudius-3"
        )));
        assert!(!calls.contains(&PluginsCall::Available));

        // ── the active workspace deleted by another client: the next one
        // is active, and the page follows its root
        plugins_data.clear_calls();
        assert!(now(other.remove(W1)));
        settle(cx);
        assert_eq!(route(cx, &shell), Route::Plugins);
        let next = cx
            .read(|cx| shell.read(cx).state().active_workspace().cloned())
            .expect("an active workspace");
        assert_ne!(next.id, W1);
        assert_eq!(tab(cx), Some((next.root_path.clone(), PluginsScope::Local)));
        let calls = plugins_data.calls();
        assert_eq!(calls[0], PluginsCall::Sessions);
        assert!(calls.iter().any(|c| matches!(
            c,
            PluginsCall::List { cwd, .. } if *cwd == next.root_path
        )));

        // ── U21p6i10: another client selects another workspace; on the next
        // list re-read `/plugins` stays on its route and Local tab, and its
        // cwd follows the new active workspace
        let target_id = if next.id == W2 { W3 } else { W2 };
        let target_root = entry(&fixture, target_id).root_path;
        plugins_data.clear_calls();
        now(fixture.select_workspace(target_id)).unwrap();
        settle(cx);
        assert_eq!(route(cx, &shell), Route::Plugins);
        assert_eq!(
            cx.read(|cx| shell
                .read(cx)
                .state()
                .active_workspace()
                .map(|w| w.id.clone())),
            Some(target_id.to_owned())
        );
        assert_eq!(tab(cx), Some((target_root.clone(), PluginsScope::Local)));
        let calls = plugins_data.calls();
        assert_eq!(calls[0], PluginsCall::Sessions);
        assert!(calls.iter().any(|c| matches!(
            c,
            PluginsCall::List { cwd, .. } if *cwd == target_root
        )));
    }

    /// A root another client moves keeps the workspace's Files page
    /// (U21p6b10), as the TS's stays mounted once `useWorkspaces`' re-read
    /// lands (useWorkspaces.ts:119-136). Only `active` changes under it
    /// (files/page.tsx:64-65): its roots effect runs again (:110-131) and
    /// its trees, keyed by the id (:433, :499), stay with the old root's
    /// rows. The open file and its unsaved draft stay, and Save writes the
    /// draft to the same relative path, which the server resolves under
    /// the new root.
    #[test]
    fn a_root_another_client_moves_keeps_the_files_page() {
        use claudius_files::FilesData;
        use claudius_files::fixture::FixtureFilesData;
        use claudius_files::model::Request as FilesRequest;

        let mut app = app();
        let (fixture, shell, cx) = open(&mut app);
        let files = Arc::new(FixtureFilesData::builtin());
        let data: Arc<dyn FilesData> = files.clone();
        shell.update(cx, |s, cx| s.set_files_data(data, cx));
        let other = fixture.workspaces_data();
        let page = WorkspacePage::Files {
            root: None,
            path: Some("src/main.rs".into()),
            line: None,
        };
        go(cx, &shell, W1, page.clone());
        let screen = cx
            .read(|cx| shell.read(cx).files_screen())
            .expect("the Files screen");
        let shown = |cx: &mut VisualTestContext| {
            cx.read(|cx| {
                let p = screen.read(cx).page();
                (
                    p.workspace.clone(),
                    p.open.as_ref().map(|o| o.rel_path.clone()),
                    p.draft.clone(),
                    p.dirty,
                    p.trees.iter().map(|t| t.id).collect::<Vec<_>>(),
                )
            })
        };
        let (_, open, _, _, trees) = shown(cx);
        assert_eq!(open.as_deref(), Some("src/main.rs"));
        screen.update(cx, |s, cx| s.act(cx, |p| p.edit("fn main() {}\n")));
        settle(cx);
        let before = files.requests().len();

        let root = "/Users/demo/projects/claudius-moved";
        assert!(now(other.update(W1, json!({ "rootPath": root }))));
        settle(cx);
        assert_eq!(entry(&fixture, W1).root_path, root);
        assert_eq!(route(cx, &shell), Route::page(W1, page.clone()));
        assert_eq!(
            shown(cx),
            (
                Some((W1.to_owned(), root.to_owned())),
                Some("src/main.rs".into()),
                "fn main() {}\n".into(),
                true,
                trees,
            )
        );
        assert_eq!(
            files.requests()[before..],
            [FilesRequest::Roots],
            "the roots read again, nothing else"
        );
        assert!(drawn(cx, "files-dirty"));
        assert!(drawn(cx, "files-row-src/main.rs"), "the old root's rows");

        // ── Save: the draft to the same path, under the new root
        let before = files.requests().len();
        screen.update(cx, |s, cx| s.act(cx, |p| p.save()));
        settle(cx);
        assert_eq!(
            files.requests()[before],
            FilesRequest::Save {
                root: "primary".into(),
                rel: "src/main.rs".into(),
                text: "fn main() {}\n".into(),
            }
        );
        assert_eq!(
            files.text("primary", "src/main.rs").as_deref(),
            Some("fn main() {}\n")
        );
        assert_eq!(route(cx, &shell), Route::page(W1, page));
        assert!(!cx.read(|cx| screen.read(cx).page().dirty));
    }

    /// Another client's edit of the workspace list reads the Files page's
    /// roots again (U21p6b12), the workspace's id and root unchanged:
    /// `useWorkspaces` swaps its `items` for the answer's new entries
    /// whenever it isn't byte-identical (useWorkspaces.ts:104-109), so
    /// `active` is a new object (files/page.tsx:64-65) and the roots effect
    /// runs again (:110-131). So extra roots another client adds to this
    /// workspace's `defaults.additionalDirectories` show, and so does a
    /// change to another workspace's entry read them. A byte-identical
    /// re-read (another window's select) and a rail reorder
    /// (`useWorkspaces.reorder` lists the same entries, :244-247) read
    /// nothing. The open file and its draft stay.
    #[test]
    fn a_list_change_reads_the_files_page_s_roots_again() {
        use claudius_files::FilesData;
        use claudius_files::fixture::FixtureFilesData;
        use claudius_files::model::Request as FilesRequest;

        let mut app = app();
        let (fixture, shell, cx) = open(&mut app);
        let files = Arc::new(FixtureFilesData::builtin());
        let data: Arc<dyn FilesData> = files.clone();
        shell.update(cx, |s, cx| s.set_files_data(data, cx));
        let other = fixture.workspaces_data();
        let page = WorkspacePage::Files {
            root: None,
            path: Some("src/main.rs".into()),
            line: None,
        };
        go(cx, &shell, W1, page.clone());
        let screen = cx
            .read(|cx| shell.read(cx).files_screen())
            .expect("the Files screen");
        screen.update(cx, |s, cx| s.act(cx, |p| p.edit("fn main() {}\n")));
        settle(cx);
        assert!(!drawn(cx, "files-group-extra:0"));

        // ── another client adds an extra root to claudius: its group shows
        let shared = "/Users/demo/projects/shared";
        files.add_root("extra:0", shared, "workspace");
        let before = files.requests().len();
        let dirs = json!({ "defaults": { "additionalDirectories": [shared] } });
        assert!(now(other.update(W1, dirs)));
        settle(cx);
        assert_eq!(
            entry(&fixture, W1).extra["defaults"]["additionalDirectories"][0],
            shared
        );
        assert_eq!(route(cx, &shell), Route::page(W1, page.clone()));
        assert_eq!(files.requests().get(before), Some(&FilesRequest::Roots));
        assert!(drawn(cx, "files-group-extra:0"), "the new extra root");
        assert!(drawn(cx, "files-dirty"));
        assert_eq!(
            cx.read(|cx| {
                let p = screen.read(cx).page();
                (
                    p.workspace.clone().map(|(id, _)| id),
                    p.open.as_ref().map(|o| o.rel_path.clone()),
                    p.draft.clone(),
                )
            }),
            (
                Some(W1.to_owned()),
                Some("src/main.rs".to_owned()),
                "fn main() {}\n".to_owned()
            )
        );

        // ── a byte-identical re-read (another window's select): nothing
        let before = files.requests().len();
        now(fixture.select_workspace(W2)).unwrap();
        settle(cx);
        assert_eq!(route(cx, &shell), Route::page(W1, page.clone()));
        assert!(files.requests()[before..].is_empty());

        // ── another workspace's entry: the roots again
        assert!(now(other.update(W3, json!({ "name": "Docs" }))));
        settle(cx);
        assert_eq!(files.requests()[before..], [FilesRequest::Roots]);

        // ── a rail reorder: nothing
        let before = files.requests().len();
        drag(cx, "ws-2", "ws-0");
        assert_eq!(rail(cx, &shell), ["Docs", "claudius", "rust-port"]);
        assert_eq!(shell_names(&fixture), ["Docs", "claudius", "rust-port"]);
        assert_eq!(route(cx, &shell), Route::page(W1, page));
        assert!(files.requests()[before..].is_empty());
        assert!(drawn(cx, "files-group-extra:0"));
    }

    /// A new workspace's form, filled in, with an image if `image`.
    fn new_workspace(cx: &mut VisualTestContext, shell: &Entity<Shell>, image: bool) {
        click(cx, "new-workspace");
        form_type(cx, shell, FormField::Name, "Website");
        form_type(
            cx,
            shell,
            FormField::RootPath,
            "/Users/demo/projects/website",
        );
        if image {
            let form = cx.read(|cx| shell.read(cx).workspace_form()).unwrap();
            form.update(cx, |f, cx| {
                f.pick_image(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec(), "logo.png", cx)
            });
        }
    }

    /// Save, then Escape before the answer.
    fn save_and_close(cx: &mut VisualTestContext, shell: &Entity<Shell>) {
        let form = cx.read(|cx| shell.read(cx).workspace_form()).unwrap();
        form.update(cx, |f, cx| {
            f.submit(cx);
            f.close(cx);
        });
        assert!(cx.read(|cx| shell.read(cx).workspace_form()).is_none());
        settle(cx);
    }

    /// GF180: closing the form or a tile's menu during its request hides it;
    /// what follows the answer still happens, and a failure brings the form
    /// back.
    #[test]
    fn a_closed_workspace_dialog_finishes_its_request() {
        let mut app = app();
        let (fixture, shell, cx) = open(&mut app);
        let data = fixture.workspaces_data();
        cx.update(|_, cx| {
            shell.update(cx, |s, cx| {
                s.set_workspaces_data(Arc::new(data.clone()), cx)
            })
        });
        settle(cx);

        data.fail_create(Some("disk full"));
        new_workspace(cx, &shell, true);
        save_and_close(cx, &shell);
        let form = cx.read(|cx| shell.read(cx).workspace_form());
        let form = form.expect("the form is back");
        assert_eq!(
            cx.read(|cx| form.read(cx).model().error.clone()).as_deref(),
            Some("disk full")
        );

        save_and_close(cx, &shell);
        assert!(cx.read(|cx| shell.read(cx).workspace_form()).is_none());
        let made = fixture.snapshot().workspaces.workspaces[3].clone();
        assert_eq!(made.icon["kind"], "image");
        assert_eq!(route(cx, &shell).pathname(), format!("/{}", made.id));

        // The open workspace's delete, then Escape.
        right_click(cx, "ws-3");
        let menu = cx.read(|cx| shell.read(cx).workspace_menu()).unwrap();
        menu.update(cx, |m, cx| {
            m.act(|m| m.delete_answered(true), cx);
            cx.emit(claudius_workspaces_ui::MenuEvent::Close);
        });
        assert!(cx.read(|cx| shell.read(cx).workspace_menu()).is_none());
        settle(cx);
        assert_eq!(rail(cx, &shell), ["claudius", "rust-port", "docs-site"]);
        assert_ne!(route(cx, &shell).workspace(), Some(made.id.as_str()));
    }

    /// GF201: a toast clicked under a question is followed after the answer.
    #[test]
    fn a_toast_clicked_under_a_question_waits_for_the_answer() {
        let mut app = app();
        let (_fixture, shell, cx) = open(&mut app);
        let delivery = Arc::new(claudius_os_notifications::OsDelivery::new(
            Arc::new(claudius_os_notifications::fake::RecordingDesktop::new()),
            "run",
        ));
        shell.update(cx, |s, cx| s.set_os_delivery(delivery, cx));
        settle(cx);
        let before = route(cx, &shell);
        click(cx, "tabs-close-all");
        shell.update(cx, |s, cx| {
            s.os_notification_clicked("community:live-1", cx)
        });
        settle(cx);
        assert_eq!(route(cx, &shell), before);
        click(cx, "confirm-no");
        assert_eq!(route(cx, &shell), Route::Community);
    }

    #[test]
    fn the_dialogs_create_edit_reorder_and_delete_in_the_rail() {
        let mut app = app();
        let (fixture, shell, cx) = open(&mut app);

        // ── "+": a new workspace on a demo folder, then its page
        click(cx, "new-workspace");
        assert!(drawn(cx, "ws-form"));
        form_type(cx, &shell, FormField::Name, "Website");
        form_type(
            cx,
            &shell,
            FormField::RootPath,
            "/Users/demo/projects/website",
        );
        click(cx, "ws-form-save");
        assert!(cx.read(|cx| shell.read(cx).workspace_form()).is_none());
        assert_eq!(
            rail(cx, &shell),
            ["claudius", "rust-port", "docs-site", "Website"]
        );
        assert_eq!(
            shell_names(&fixture),
            ["claudius", "rust-port", "docs-site", "Website"]
        );
        let id = fixture.snapshot().workspaces.workspaces[3].id.clone();
        assert_eq!(route(cx, &shell).pathname(), format!("/{id}"));
        assert!(drawn(cx, "ws-3"));

        // ── rename rust-port through the tile's menu
        right_click(cx, "ws-1");
        click(cx, "ws-menu-rename");
        let menu = cx.read(|cx| shell.read(cx).workspace_menu()).unwrap();
        cx.update(|window, cx| menu.update(cx, |m, cx| m.type_rename("Rust", window, cx)));
        settle(cx);
        click(cx, "ws-menu-rename-ok");
        assert_eq!(
            rail(cx, &shell),
            ["claudius", "Rust", "docs-site", "Website"]
        );
        assert_eq!(entry(&fixture, W2).name, "Rust");

        // ── a color
        right_click(cx, "ws-1");
        click(cx, "ws-menu-color-2e9d8f");
        assert_eq!(entry(&fixture, W2).icon["color"], "#2e9d8f");
        assert!(cx.read(|cx| shell.read(cx).workspace_menu()).is_none());

        // ── drag Website's tile onto claudius's: both reorder
        drag(cx, "ws-3", "ws-0");
        assert_eq!(
            rail(cx, &shell),
            ["Website", "claudius", "Rust", "docs-site"]
        );
        assert_eq!(
            shell_names(&fixture),
            ["Website", "claudius", "Rust", "docs-site"]
        );

        // ── delete docs-site through its menu
        right_click(cx, "ws-3");
        click(cx, "ws-menu-delete");
        click(cx, "ws-menu-confirm-ok");
        assert_eq!(rail(cx, &shell), ["Website", "claudius", "Rust"]);
        assert_eq!(shell_names(&fixture), ["Website", "claudius", "Rust"]);
        assert!(cx.read(|cx| shell.read(cx).workspace_menu()).is_none());
    }

    #[test]
    fn shift_f10_and_show_context_menu_open_workspace_tile_menu() {
        claudius_a11y::probe::enable();
        let mut app = app();
        let (_fixture, shell, cx) = open(&mut app);

        let tile_id = format!("ws-tile-{W2}");
        let node = cx
            .update(|window, _| claudius_a11y::probe::find(window, &tile_id))
            .expect("workspace tile node");
        assert!(
            node.node()
                .supports_action(gpui::accesskit::Action::ShowContextMenu),
            "workspace tile offers VoiceOver's ShowContextMenu action"
        );

        // Step focus to a workspace tile and press Shift-F10 to open its menu.
        let mut opened = false;
        for _ in 0..10 {
            cx.update(|window, cx| window.focus_next(cx));
            settle(cx);
            cx.simulate_keystrokes("shift-f10");
            settle(cx);
            if cx.read(|cx| shell.read(cx).workspace_menu()).is_some() {
                opened = true;
                break;
            }
        }
        assert!(
            opened,
            "Tab to workspace tile + Shift-F10 opens the workspace context menu"
        );
    }

    /// Another client's delete of the open workspace leaves its page on
    /// screen (U21p6i6): `WorkspaceIdGuard` keeps an id it has seen in the
    /// list mounted whatever the list does later (`seenId`,
    /// components/nav/WorkspaceRedirects.tsx:150-152, :162-163, :183). The
    /// re-read takes docs-site's tile off the rail, and its Schedule page
    /// stays without reading again (its jobs are global, `/api/schedule`).
    /// Once the user moves, Back onto it asks, and the 404 sends the route
    /// to `/` (U21p6i3). This window's own deletes, through a tile's menu
    /// (WorkspaceSwitcher.tsx:691-703): another workspace's leaves the
    /// route alone, the active one's loads `/` (`window.location.href`),
    /// here `/welcome` as no workspace is left.
    #[test]
    fn another_client_s_delete_leaves_the_open_page() {
        use claudius_schedule::fixture::{Call as RunCall, FixtureScheduleData};

        let mut app = app();
        let (fixture, shell, cx) = open(&mut app);
        let schedule = FixtureScheduleData::demo();
        shell.update(cx, |s, cx| {
            s.set_schedule_data(Arc::new(schedule.clone()), cx)
        });
        let page = Route::page(W3, WorkspacePage::SCHEDULE);
        go(cx, &shell, W3, WorkspacePage::SCHEDULE);
        assert!(drawn(cx, "schedule-header"));
        assert!(schedule.calls().contains(&RunCall::Jobs));
        let reads = schedule.calls().len();

        // ── another client deletes docs-site: the page stays
        let other = fixture.workspaces_data();
        assert!(now(other.remove(W3)));
        settle(cx);
        assert!(fixture.workspace(W3).is_none());
        assert_eq!(rail(cx, &shell), ["claudius", "rust-port"]);
        assert_eq!(route(cx, &shell), page);
        assert!(!cx.read(|cx| shell.read(cx).state().is_checking_workspace()));
        assert!(drawn(cx, "schedule-header"));
        assert_eq!(schedule.calls().len(), reads);
        for sel in ["ws-0", "ws-1", "nav-nav.git"] {
            assert!(drawn(cx, sel), "{sel}");
        }
        assert!(!drawn(cx, "ws-2"));

        // ── the user moves (claudius's tile: the page kept was remembered
        // under the active workspace, `setLastPath(activeId, …)`, U21p6b7),
        // then Back: the guard asks, and its 404 replaces the entry with `/`
        let home = Route::page(W1, WorkspacePage::Chat { session: None });
        click(cx, "ws-0");
        assert_eq!(route(cx, &shell), Route::page(W1, WorkspacePage::SCHEDULE));
        shell.update(cx, |s, cx| s.update_state(cx, |st| st.back()));
        settle(cx);
        assert_eq!(route(cx, &shell), home);
        assert!(cx.read(|cx| shell.read(cx).state().can_go_forward()));

        // ── this window deletes rust-port from claudius's Schedule: the
        // route stays; then claudius, the active workspace: `/`
        let mine = Route::page(W1, WorkspacePage::SCHEDULE);
        go(cx, &shell, W1, WorkspacePage::SCHEDULE);
        right_click(cx, "ws-1");
        click(cx, "ws-menu-delete");
        click(cx, "ws-menu-confirm-ok");
        assert_eq!(rail(cx, &shell), ["claudius"]);
        assert_eq!(route(cx, &shell), mine);
        right_click(cx, "ws-0");
        click(cx, "ws-menu-delete");
        click(cx, "ws-menu-confirm-ok");
        assert!(rail(cx, &shell).is_empty());
        assert_eq!(route(cx, &shell), Route::Welcome);
    }

    /// U21p6i9(d): a failed `GET /api/workspaces` read in `Shell::load_workspaces`
    /// keeps the existing workspace list intact instead of emptying it via
    /// `unwrap_or_default()`, matching `useWorkspaces.ts` keeping `items` and
    /// setting `error`.
    #[test]
    fn failed_workspaces_read_in_shell_keeps_existing_rail() {
        use std::sync::atomic::{AtomicBool, Ordering};

        use claudius_app::data::{
            DataFuture, OpenTabs, OpenTabsPut, SessionSummary, WorkspaceList,
        };
        use futures::channel::mpsc::UnboundedReceiver;

        struct FlakyWorkspaces {
            inner: FixtureShellData,
            fail: Arc<AtomicBool>,
        }

        impl ShellData for FlakyWorkspaces {
            fn workspaces(&self) -> DataFuture<WorkspaceList> {
                if self.fail.load(Ordering::SeqCst) {
                    return futures::future::ready(Err(anyhow::anyhow!("HTTP 503"))).boxed();
                }
                self.inner.workspaces()
            }
            fn select_workspace(&self, id: &str) -> DataFuture<()> {
                self.inner.select_workspace(id)
            }
            fn open_tabs(&self, workspace_id: &str) -> DataFuture<OpenTabs> {
                self.inner.open_tabs(workspace_id)
            }
            fn put_open_tabs(&self, workspace_id: &str, body: OpenTabsPut) -> DataFuture<()> {
                self.inner.put_open_tabs(workspace_id, body)
            }
            fn sessions(&self, workspace_id: &str) -> DataFuture<Vec<SessionSummary>> {
                self.inner.sessions(workspace_id)
            }
            fn create_session(&self, workspace_id: &str) -> DataFuture<String> {
                self.inner.create_session(workspace_id)
            }
            fn subscribe(&self) -> UnboundedReceiver<ShellChange> {
                self.inner.subscribe()
            }
        }

        let mut app = app();
        app.update(|cx| claudius_app::init(ThemeName::Light, cx));
        let fixture = FixtureShellData::builtin();
        let fail = Arc::new(AtomicBool::new(false));
        let data: Arc<dyn ShellData> = Arc::new(FlakyWorkspaces {
            inner: fixture.clone(),
            fail: fail.clone(),
        });
        let (shell, cx) = app.add_window_view(|window, cx| {
            Shell::new(data, Appearance::Fixed(ThemeName::Light), window, cx)
        });
        cx.simulate_resize(size(px(1440.), px(2400.)));
        settle(cx);

        assert_eq!(rail(cx, &shell), ["claudius", "rust-port", "docs-site"]);
        assert!(!cx.read(|cx| shell.read(cx).state().has_workspaces_error()));

        // Trigger a re-read that fails: the rail stays intact and error is recorded.
        fail.store(true, Ordering::SeqCst);
        fixture.change(ShellChange::Workspaces, |_| {});
        settle(cx);
        assert_eq!(rail(cx, &shell), ["claudius", "rust-port", "docs-site"]);
        assert!(cx.read(|cx| shell.read(cx).state().has_workspaces_error()));

        // Subsequent successful re-read clears the error and applies updates.
        fail.store(false, Ordering::SeqCst);
        fixture.change(ShellChange::Workspaces, |f| {
            f.workspaces.workspaces[0].name = "claudius-ok".into();
        });
        settle(cx);
        assert_eq!(rail(cx, &shell), ["claudius-ok", "rust-port", "docs-site"]);
        assert!(!cx.read(|cx| shell.read(cx).state().has_workspaces_error()));
    }

    /// [`open`] over `fixture`, with what the chat route draws over it: the
    /// fixture transcripts, the status line's target (U09e), the
    /// composer's (U07e) and the prompt cards' (U08c).
    fn open_chat_on(
        app: &mut TestAppContext,
        fixture: FixtureShellData,
        prompts: Arc<dyn claudius_prompts::PromptSource>,
    ) -> (Entity<Shell>, &mut VisualTestContext) {
        app.update(|cx| claudius_app::init(ThemeName::Light, cx));
        let status = claudius_app::status::FixtureShellStatus::new(fixture.clone());
        let src = claudius_chat::fixture::FixtureTranscripts::builtin();
        let composer = claudius_composer::fixture::FixtureComposer::builtin(src.clone(), None);
        let data: Arc<dyn ShellData> = Arc::new(fixture);
        let transcripts: Arc<dyn claudius_chat::TranscriptSource> = src;
        let (shell, cx) = app.add_window_view(|window, cx| {
            let mut s = Shell::with_transcripts(
                data,
                transcripts,
                Appearance::Fixed(ThemeName::Light),
                window,
                cx,
            );
            s.set_status_target(status, cx);
            s.set_prompt_source(prompts, cx);
            s
        });
        cx.simulate_resize(size(px(1440.), px(900.)));
        shell.update(cx, |s, cx| s.set_composer_target(composer, cx));
        settle(cx);
        (shell, cx)
    }

    /// What the chat route shows: the strip's ids, the active tab's dot,
    /// the chat's tab, the status line's session, the composer's session,
    /// the labels' width and the nav glyph's `running`.
    #[derive(Debug, PartialEq)]
    struct ChatRoute {
        strip: Vec<String>,
        active_dot: Option<claudius_app::data::TabStatus>,
        tab: Option<String>,
        status_line: Option<String>,
        composer: Option<String>,
        label_width: f32,
        running: bool,
    }

    fn chat_route(cx: &mut VisualTestContext, shell: &Entity<Shell>) -> ChatRoute {
        cx.read(|cx| {
            let s = shell.read(cx);
            let views = s.tab_views();
            ChatRoute {
                strip: views.iter().map(|t| t.id.clone()).collect(),
                active_dot: views.iter().find(|t| t.active).map(|t| t.status),
                tab: s.chat_tab(),
                status_line: s
                    .status_view()
                    .and_then(|v| v.read(cx).props()?.session_id.clone()),
                composer: s
                    .composer()
                    .and_then(|c| c.read(cx).model().session_id().map(str::to_owned)),
                label_width: s.label_width(),
                running: s.glyph().1,
            }
        })
    }

    /// Another client's delete of the open workspace while its chat is up
    /// (U21p6i8): the chat stays whole on it. `ChatSurface` reads the
    /// route's id (ChatSurface.tsx:390-392), so its strip (its `openTabs`
    /// as loaded), its status line (with no workspace chip: `activeWorkspace`
    /// is `null`, :2429) and its composer stay on the deleted workspace's
    /// sessions, while the rails follow the store's workspace (`activeId`):
    /// here claudius, whose chat never loaded (it used to show "Loading
    /// session…" for good, then bind claudius's tabs into rust-port's
    /// strip). Its strip still works: a click opens its session, a drag
    /// reorders it, ⌘⌥T asks for the rename editor, a narrow window hides
    /// its tabs, and each `PUT` keeps every tab, the one of another root
    /// too (`contextRoot` is `null`, :775-783), the cwd left to the server
    /// (rust-port's page); its tab's prompt cards come up over it. Before
    /// the delete, the same reads on the listed workspace. Once no
    /// workspace is left, the chat and its strip are still drawn.
    #[test]
    fn another_client_s_delete_keeps_the_open_chat_whole() {
        use claudius_app::data::TabStatus;

        const ACTIVE: &str = "a4c3e2f1-8b7a-4d6c-9e5f-3a2b1c0d9e8f";
        const CLIPPY: &str = "c6e5d4f3-2a1b-4c0d-8e9f-7a6b5c4d3e2f";
        const NO_ROW: &str = "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e";
        /// claudius's pinned session (claudius's root).
        const FOREIGN: &str = "8c1f0b2e-5d4a-4f7e-9a61-2b3c4d5e6f70";
        let ids = |l: &[&str]| -> Vec<String> { l.iter().map(|s| (*s).to_owned()).collect() };
        let mut app = app();
        // The window opens on rust-port (the store's choice), its chat
        // working: claudius's chat never loads.
        let fixture = FixtureShellData::builtin();
        fixture.change(ShellChange::Workspaces, |f| {
            f.workspaces.active_id = Some(W2.into());
            f.active_session.get_mut(W2).unwrap().pending = true;
        });
        // A permission card up in its session without a row.
        let prompts = claudius_prompts::FixturePromptSource::new();
        let seeded =
            claudius_prompts::target::samples::seed(&prompts.session(NO_ROW), "permission");
        assert!(seeded.is_empty());
        let (shell, cx) = open_chat_on(&mut app, fixture.clone(), prompts);
        assert_eq!(route(cx, &shell), Route::chat(W2));
        let nonce = |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).title_edit_nonce());

        // ── listed: rust-port's chat, its status line with its chip; the
        // bound tab's dot reads its transcript (T07b2f: the recorded
        // stream, at rest), over the fixture's bound-session map (an
        // error, working). The nav glyph reads the same session (T07b2f1:
        // `running={session.pending}`, the transcript's), so it rests too:
        // the map's `pending` no longer makes it step, which left it
        // working beside an idle dot.
        let listed = ChatRoute {
            strip: ids(&[ACTIVE, CLIPPY, NO_ROW]),
            active_dot: Some(TabStatus::Idle),
            tab: Some(ACTIVE.into()),
            status_line: Some(ACTIVE.into()),
            composer: Some(ACTIVE.into()),
            label_width: 160.,
            running: false,
        };
        assert_eq!(chat_route(cx, &shell), listed);
        for sel in ["session-tabs", "tab-2", "chat-session", "status-line"] {
            assert!(drawn(cx, sel), "{sel}");
        }
        assert!(drawn(cx, "status-line-workspace"));
        assert!(!drawn(cx, "chat-empty"));
        let n = nonce(cx);
        cx.simulate_keystrokes("cmd-alt-t");
        settle(cx);
        assert_eq!(nonce(cx), n + 1);
        // claudius's session opened in it (`?session=`): the strip takes
        // it. (Over the fixture, a listed workspace's rows are its own, so
        // no row puts it in another root: the state test has the PUT
        // leave it out.)
        let foreign = Route::page(
            W2,
            WorkspacePage::Chat {
                session: Some(FOREIGN.into()),
            },
        );
        shell.update(cx, |s, cx| {
            s.update_state(cx, |st| st.navigate(foreign.clone()))
        });
        settle(cx);
        let opened = chat_route(cx, &shell);
        assert_eq!(opened.strip, ids(&[ACTIVE, CLIPPY, NO_ROW, FOREIGN]));
        assert_eq!(opened.tab.as_deref(), Some(FOREIGN));

        // ── another client deletes rust-port: claudius becomes the store's
        let other = fixture.workspaces_data();
        assert!(now(other.remove(W2)));
        settle(cx);
        assert_eq!(rail(cx, &shell), ["claudius", "docs-site"]);
        assert_eq!(route(cx, &shell), foreign);
        cx.read(|cx| {
            let st = shell.read(cx).state();
            assert!(!st.is_checking_workspace());
            assert_eq!(st.active_workspace().unwrap().id, W1, "the store's");
            assert!(!st.is_loaded(W1), "never loaded");
            assert_eq!(st.chat_workspace().unwrap().name, "rust-port");
        });
        // The chat stays rust-port's, its status line without a chip (the
        // bound tab's dot its transcript's: the compaction recording's
        // failed turns; the glyph steps, as its last turn status is
        // `running`).
        let kept = ChatRoute {
            strip: ids(&[ACTIVE, CLIPPY, NO_ROW, FOREIGN]),
            active_dot: Some(TabStatus::Error),
            tab: Some(FOREIGN.into()),
            status_line: Some(FOREIGN.into()),
            composer: Some(FOREIGN.into()),
            running: true,
            ..listed
        };
        assert_eq!(chat_route(cx, &shell), kept);
        for sel in ["session-tabs", "tab-3", "chat-session", "status-line"] {
            assert!(drawn(cx, sel), "{sel}");
        }
        assert!(!drawn(cx, "status-line-workspace"));
        assert!(!drawn(cx, "chat-empty"));
        // The rails are claudius's (the store's).
        for sel in ["ws-0", "ws-1", "nav-nav.git"] {
            assert!(drawn(cx, sel), "{sel}");
        }
        let n = nonce(cx);
        cx.simulate_keystrokes("cmd-alt-t");
        settle(cx);
        assert_eq!(nonce(cx), n + 1);

        // ── a strip click opens its session; the PUT keeps every tab
        // (`?workspaceId=` of a deleted workspace lists every session, so
        // each tab has its row)
        fixture.change(
            ShellChange::Sessions {
                workspace_id: W2.into(),
            },
            |_| {},
        );
        settle(cx);
        click(cx, "tab-1");
        // (Its dot and the glyph: the tools recording's, finished.)
        let clicked = ChatRoute {
            active_dot: Some(TabStatus::Idle),
            tab: Some(CLIPPY.into()),
            status_line: Some(CLIPPY.into()),
            composer: Some(CLIPPY.into()),
            running: false,
            ..kept
        };
        assert_eq!(chat_route(cx, &shell), clicked);
        let saved = fixture.snapshot().open_tabs[W2].clone();
        assert_eq!(saved.tabs, [ACTIVE, CLIPPY, NO_ROW, FOREIGN]);
        assert_eq!(saved.active_id.as_deref(), Some(CLIPPY));

        // ── a narrow window hides some of its tabs, never the active one
        cx.simulate_resize(size(px(700.), px(900.)));
        settle(cx);
        let hidden = cx.read(|cx| shell.read(cx).hidden_tabs().to_vec());
        assert!(!hidden.is_empty());
        assert!(!hidden.contains(&CLIPPY.to_owned()));
        cx.simulate_resize(size(px(1440.), px(900.)));
        settle(cx);
        assert!(cx.read(|cx| shell.read(cx).hidden_tabs().is_empty()));

        // ── a drag reorders it: its first tab past the third's middle
        let from = cx.debug_bounds("tab-0").unwrap().center();
        let t2 = cx.debug_bounds("tab-2").unwrap();
        let over = gpui::point(t2.origin.x + t2.size.width * 0.75, t2.center().y);
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(
            from + gpui::point(px(6.), px(0.)),
            MouseButton::Left,
            Modifiers::none(),
        );
        settle(cx);
        cx.simulate_mouse_move(over, MouseButton::Left, Modifiers::none());
        settle(cx);
        cx.simulate_mouse_up(over, MouseButton::Left, Modifiers::none());
        settle(cx);
        let order = ids(&[CLIPPY, NO_ROW, ACTIVE, FOREIGN]);
        assert_eq!(chat_route(cx, &shell).strip, order);
        let saved = fixture.snapshot().open_tabs[W2].clone();
        assert_eq!(saved.tabs, order);
        assert_eq!(saved.active_id.as_deref(), Some(CLIPPY));

        // ── its tab without a row: that session's permission card, the
        // window's layer (U21c2q)
        assert!(!drawn(cx, "prompt-overlays"));
        click(cx, "tab-1");
        assert_eq!(chat_route(cx, &shell).tab.as_deref(), Some(NO_ROW));
        assert!(drawn(cx, "prompt-overlays"));
        assert!(cx.read(|cx| shell.read(cx).permission_up(cx)));

        // ── no workspace left: the chat, its strip and its card stay
        assert!(now(other.remove(W1)));
        assert!(now(other.remove(W3)));
        settle(cx);
        assert!(rail(cx, &shell).is_empty());
        assert_eq!(route(cx, &shell), foreign);
        assert_eq!(chat_route(cx, &shell).strip, order);
        for sel in [
            "session-tabs",
            "tab-3",
            "chat-session",
            "status-line",
            "prompt-overlays",
        ] {
            assert!(drawn(cx, sel), "{sel}");
        }
    }

    /// The notification center's session on screen while the store's
    /// workspace (`activeId`) is another one than the chat route's
    /// (U21p6i12). The TS reads the URL's `?session=`, which the route's
    /// chat binds (NotificationsProvider.tsx:106, :323-324, :551), and
    /// `ChatSurface` marks its own session and strip's tabs read
    /// (ChatSurface.tsx:1132-1136, :2366-2389), so here rust-port's, not
    /// the store's claudius's, whose strip is loaded with its own tab
    /// active: its rows stay unread while rust-port's chat is on screen,
    /// on arrival, at the attention's regain and when `activeId` moves,
    /// and rust-port's tab click, re-click and close read rust-port's
    /// sessions. `markSessionRead` reads `activeId` (:463-465), so they
    /// are read in claudius (two workspaces over one root share their
    /// rows' database, notification-bus.ts:593-600), and rust-port's own
    /// rows aren't (the TS's cheap exit). Going to claudius's chat closes
    /// no tab of rust-port's. `/diff` asks the route's workspace too
    /// (`workspaceId={activeWorkspaceId}`, ChatSurface.tsx:3039, U21p6i13).
    #[test]
    fn the_center_reads_the_chat_another_client_s_delete_keeps() {
        use claudius_notifications::fixture::{Call, FixtureNotificationsData, row};

        /// claudius's tab on screen in its own chat.
        const SHOWN: &str = "3e9a7c41-0b2d-4e8f-8c6a-1d2e3f405162";
        /// rust-port's tabs.
        const ACTIVE: &str = "a4c3e2f1-8b7a-4d6c-9e5f-3a2b1c0d9e8f";
        const CLIPPY: &str = "c6e5d4f3-2a1b-4c0d-8e9f-7a6b5c4d3e2f";
        const NO_ROW: &str = "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e";
        let idle = |id: &str, ws: &str, session: &str| {
            row(
                id,
                ws,
                Some(session),
                "session_idle",
                "Claude finished a turn",
                None,
                NOW,
            )
        };
        let mut app = app();
        let (fixture, shell, cx) = open(&mut app);
        cx.update(|window, _| window.activate_window());
        // claudius's chat loads its strip, then rust-port's tile.
        assert_eq!(route(cx, &shell), Route::chat(W1));
        click(cx, "ws-1");
        assert_eq!(route(cx, &shell), Route::chat(W2));
        cx.read(|cx| {
            let st = shell.read(cx).state();
            assert_eq!(st.strip(W1).and_then(|s| s.active()), Some(SHOWN));
            assert_eq!(st.strip(W2).and_then(|s| s.active()), Some(ACTIVE));
        });
        let data = FixtureNotificationsData::new(vec![
            idle("y", W1, SHOWN),
            idle("x-shown", W1, ACTIVE),
            idle("x-click", W1, CLIPPY),
            idle("x-close", W1, NO_ROW),
            idle("x-own", W2, CLIPPY),
        ]);
        shell.update(cx, |s, cx| {
            s.set_notifications_data(Arc::new(data.clone()), cx)
        });
        settle(cx);
        let unread = |id: &str| data.rows().iter().any(|r| r.id == id && r.unread());
        let marks = |session: &str| {
            data.calls()
                .iter()
                .filter(|c| {
                    matches!(c, Call::MarkSession { workspace, session: s }
                        if workspace == W1 && s == session)
                })
                .count()
        };
        let tab = |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).chat_tab());
        assert!(unread("x-shown") && unread("y"));

        // ── the store leaves rust-port: its chat stays on screen, and
        // `markSessionRead`'s new `activeId` runs the chat's effect again
        // (its deps, :1136), on rust-port's session
        assert!(now(fixture.workspaces_data().remove(W2)));
        settle(cx);
        assert_eq!(route(cx, &shell), Route::chat(W2));
        let center = cx
            .read(|cx| shell.read(cx).notification_center())
            .expect("the center");
        cx.read(|cx| {
            let st = shell.read(cx).state();
            assert_eq!(st.active_workspace().unwrap().id, W1, "the store's");
            assert_eq!(st.chat_workspace().unwrap().id, W2, "the route's");
            let host = center.read(cx).host();
            assert_eq!(host.active_workspace.as_deref(), Some(W1));
            assert_eq!(host.active_session.as_deref(), Some(ACTIVE));
        });
        assert!(!unread("x-shown"));
        assert!(unread("y"));

        // ── a click on its tab reads its new session
        click(cx, "tab-1");
        assert_eq!(tab(cx).as_deref(), Some(CLIPPY));
        assert!(!unread("x-click"));
        assert!(unread("x-own"), "`activeId`'s rows, not the route's");

        // ── a click on the tab on screen reads it again (`onSelect`,
        // :2366-2373): away from the window, a row the user isn't
        // attending, then the re-click
        cx.deactivate_window();
        settle(cx);
        data.push(idle("x-reclick", W1, CLIPPY));
        settle(cx);
        assert!(unread("x-reclick"), "not attending");
        click(cx, "tab-1");
        assert!(!cx.update(|window, _| window.is_window_active()));
        assert_eq!(tab(cx).as_deref(), Some(CLIPPY));
        assert!(!unread("x-reclick"));

        // ── claudius's tab isn't read: not at the attention's regain
        // (:535), nor on a row's arrival (:307-308), where the session on
        // screen's row is
        data.push(idle("y-away", W1, SHOWN));
        cx.update(|window, _| window.activate_window());
        settle(cx);
        assert!(unread("y") && unread("y-away"));
        data.push(idle("y-live", W1, SHOWN));
        data.push(idle("x-live", W1, CLIPPY));
        settle(cx);
        assert!(unread("y-live"), "not the session on screen");
        assert!(!unread("x-live"), "the session on screen's");
        assert_eq!(marks(SHOWN), 0);

        // ── `/diff` asks the route's workspace (U21p6i13)
        cx.update(|window, cx| {
            shell.update(cx, |s, cx| {
                assert!(s.open_named_overlay("diff", window, cx))
            })
        });
        settle(cx);
        let asked = cx.read(|cx| {
            let v = shell.read(cx).diff_overlay().expect("the diff overlay");
            v.read(cx).model().workspace_id.clone()
        });
        assert_eq!(asked.as_deref(), Some(W2));
        cx.update(|window, cx| shell.update(cx, |s, cx| s.close_overlay(window, cx)));
        settle(cx);

        // ── closing its tab reads its session
        click(cx, "tab-close-2");
        let strip = cx.read(|cx| shell.read(cx).state().strip(W2).unwrap().tabs().to_vec());
        assert_eq!(strip, [ACTIVE, CLIPPY]);
        assert!(!unread("x-close"));

        // ── claudius's chat (its tile): its session on screen is read,
        // and rust-port's tabs it left aren't closed tabs
        data.push(idle("x-left", W1, ACTIVE));
        settle(cx);
        assert!(unread("x-left"), "not the session on screen");
        click(cx, "ws-0");
        assert_eq!(route(cx, &shell), Route::chat(W1));
        assert_eq!(tab(cx).as_deref(), Some(SHOWN));
        assert!(marks(SHOWN) > 0);
        for id in ["y", "y-away", "y-live"] {
            assert!(!unread(id), "{id}");
        }
        assert!(unread("x-left"));
        assert!(unread("x-own"));
    }

    /// Another client selects another workspace under a listed one's chat:
    /// the URL wins, so the rails stay on it too (GF195).
    #[test]
    fn another_client_s_select_leaves_the_rails_on_the_page_s_workspace() {
        let mut app = app();
        let (fixture, shell, cx) = open(&mut app);
        click(cx, "ws-1");
        assert_eq!(route(cx, &shell), Route::chat(W2));
        now(fixture.select_workspace(W1)).unwrap();
        settle(cx);
        assert_eq!(route(cx, &shell), Route::chat(W2));
        let active = cx.read(|cx| {
            let s = shell.read(cx).state();
            s.active_workspace().map(|w| w.id.clone())
        });
        assert_eq!(active.as_deref(), Some(W2));
    }

    /// GF319: New workspace and its folder picker take the keys as they
    /// open, whoever opened the form, and give the caret back.
    #[test]
    fn new_workspace_and_its_picker_take_the_keyboard_as_they_open() {
        let mut app = app();
        let fixture = FixtureShellData::builtin();
        let dialogs: Arc<dyn WorkspacesData> = Arc::new(fixture.workspaces_data());
        let (shell, cx) = open_chat_on(
            &mut app,
            fixture,
            claudius_prompts::FixturePromptSource::new(),
        );
        shell.update(cx, |s, cx| s.set_workspaces_data(dialogs, cx));
        settle(cx);
        let composer = cx.read(|cx| shell.read(cx).composer()).unwrap();
        let caret = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                gpui::Focusable::focus_handle(composer.read(cx), cx).is_focused(window)
            })
        };
        let form_up =
            |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).workspace_form().is_some());
        cx.update(|window, cx| {
            let f = gpui::Focusable::focus_handle(composer.read(cx), cx);
            window.focus(&f, cx);
        });
        cx.simulate_input("half a thought");
        settle(cx);

        // The menu bar's and the welcome page's way, with the caret in the
        // message box.
        shell.update(cx, |s, cx| s.open_new_workspace(cx));
        settle(cx);
        assert!(form_up(cx) && !caret(cx));
        // Browse, then Escape: only the picker closes.
        click(cx, "ws-form-browse");
        assert!(drawn(cx, "dir-picker"));
        cx.simulate_keystrokes("escape");
        settle(cx);
        assert!(!drawn(cx, "dir-picker") && form_up(cx));
        cx.simulate_keystrokes("escape");
        settle(cx);
        assert!(!form_up(cx));
        assert!(caret(cx), "the caret is back");
        let text = cx.read(|cx| composer.read(cx).model().value().to_owned());
        assert_eq!(text, "half a thought");

        // The rail's tile.
        click(cx, "new-workspace");
        assert!(form_up(cx));
        cx.simulate_keystrokes("escape");
        settle(cx);
        assert!(!form_up(cx));
    }
}
