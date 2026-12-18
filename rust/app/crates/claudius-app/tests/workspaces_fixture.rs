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
//!   switch (U21p6b3), create, rename, reorder and delete through the
//!   dialogs update the rail, two workspaces created over one root have a
//!   Permissions and a Hooks page each (U21p6i1), and a root another client
//!   moves keeps the workspace's Permissions and Hooks pages (U21p6i2).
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

    use claudius_app::route::{Route, WorkspacePage};
    use claudius_app::shell::{Appearance, Shell};
    use claudius_gpui_theme::ThemeName;
    use claudius_hooks::fixture::{Call as HooksCall, FixtureHooksData};
    use claudius_permissions::fixture::{Call as PermissionsCall, FixturePermissionsData};
    use claudius_permissions::types::IaScope;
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
    /// it (components/nav/WorkspaceRedirects.tsx:183).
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
        let back = |cx: &mut VisualTestContext| {
            shell.update(cx, |s, cx| s.update_state(cx, |st| st.back()));
            settle(cx);
        };
        back(cx);
        assert_eq!(route(cx, &shell), Route::page(W3, WorkspacePage::Hooks));
        assert_eq!(query(cx), None);
        assert!(!drawn(cx, "hooks-header"));
        back(cx);
        assert_eq!(
            route(cx, &shell),
            Route::page(W3, WorkspacePage::Permissions)
        );
        assert_eq!(shown(cx), None);
        assert!(!drawn(cx, "permissions-header"));
    }

    /// A root another client moves keeps the workspace's Permissions and
    /// Hooks pages (U21p6i2): its `PATCH /api/workspaces/<id>` (another
    /// window's Save, or its move's) reaches the shell's list, and the TS's
    /// page stays mounted once `useWorkspaces`' re-read lands
    /// (useWorkspaces.ts:119-136; `WorkspaceIdGuard` keeps a known id's
    /// children, WorkspaceRedirects.tsx:150-152). Each re-runs only its
    /// `[cwd]` effect: Permissions looks the session up for the new root
    /// (page.tsx:64-79), Hooks reads its hooks (page.tsx:61).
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

        // ── Permissions on the Account side: kept, the session looked up
        // for the new root, nothing else read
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
            [PermissionsCall::Sessions {
                cwd: "/Users/demo/projects/claudius".into()
            }]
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
}
