//! U21h3: the side nav's drag to reorder (SideNav.tsx:356-404, the
//! draggable wrapper :531-575) in the headless shell over the bundled
//! fixture, its workspace writes on the fixture's own list as `main.rs`
//! wires them (`FixtureShellData::workspaces_data`), driven with real
//! pointer events:
//!
//! - a tile dropped on another takes its place (above it from below, under
//!   it from above), the rail redraws in that order, and `PATCH
//!   /api/workspaces/<id>` carries `{navOrder}`, every tile the rail shows
//!   plus the saved ids it doesn't show, in their slots;
//! - a new window over the same data draws the saved order;
//! - a press that doesn't move is still a click (the tile navigates);
//! - a drop on no tile, or on the dragged tile itself, changes nothing;
//! - a refused save leaves the rail as dropped (`setLocalOrder`; no
//!   re-read), and the next window draws what the store holds;
//! - mid-drag: the tile under the pointer, the dragged tile at 95 %, the
//!   ring on the tile the pointer was last over (kept when the pointer
//!   leaves it, as `overId`), and all of it gone after the release; a
//!   workspace tile's drag after it isn't the side nav's.
//!
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::nav::{self, NavDrag};
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_gpui_theme::ThemeName;
use claudius_ui_driver::Drive as _;
use claudius_workspaces_ui::WorkspacesData;
use claudius_workspaces_ui::fixture::FixtureWorkspacesData;
use claudius_workspaces_ui::form::{Reply, SubmitInput};
use claudius_workspaces_ui::move_sessions::PreviewCounts;
use claudius_workspaces_ui::types::{DirsReply, ModelOption, ProbeOption};
use claudius_workspaces_ui::welcome::OAuthFlow;
use futures::FutureExt as _;
use futures::future::{BoxFuture, ready};
use gpui::{Bounds, Entity, Pixels, TestAppContext, VisualTestContext, point, px, size};
use serde_json::{Value, json};

/// The bundled fixture's first (active) workspace.
const W1: &str = "wks_3f2a9c81d0e4";

/// The rail over the fixture: `SideNav`'s 14 ungated tiles, in their
/// default order (the fixture publishes no customization).
const DEFAULT: [&str; 14] = [
    "nav.chat",
    "nav.git",
    "nav.sessions",
    "nav.files",
    "nav.memory",
    "nav.assets",
    "nav.cost",
    "nav.agents",
    "nav.skills",
    "nav.mcp",
    "nav.hooks",
    "nav.schedule",
    "nav.permissions",
    "nav.workspace",
];

fn app() -> TestAppContext {
    let cx = claudius_ui_driver::app();
    cx.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    cx
}

/// A window on the fixture, its dialogs (and so the nav's saves) on `ws`.
fn open<'a>(
    app: &'a mut TestAppContext,
    fixture: &FixtureShellData,
    ws: &FixtureWorkspacesData,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    open_on(app, fixture, Arc::new(ws.clone()))
}

fn open_on<'a>(
    app: &'a mut TestAppContext,
    fixture: &FixtureShellData,
    dialogs: Arc<dyn WorkspacesData>,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    let data: Arc<dyn ShellData> = Arc::new(fixture.clone());
    let (shell, cx) = claudius_ui_driver::window(app, size(px(1440.), px(900.)), |window, cx| {
        Shell::new(data, Appearance::Fixed(ThemeName::Dark), window, cx)
    });
    shell.update(cx, |s, cx| s.set_workspaces_data(dialogs, cx));
    cx.settle();
    assert!(cx.drawn("nav-rail"));
    (shell, cx)
}

fn close(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.remove_window());
    cx.run_until_parked();
}

fn s(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|id| (*id).to_owned()).collect()
}

/// The tiles as drawn, top to bottom (`[data-testid^='sidenav-tile-']` in
/// document order).
fn drawn_order(cx: &mut VisualTestContext) -> Vec<String> {
    let mut drawn: Vec<(f32, String)> = nav::items()
        .iter()
        .filter_map(|it| {
            let b = cx.try_bounds(&format!("nav-{}", it.action_id))?;
            Some((f32::from(b.origin.y), it.action_id.to_owned()))
        })
        .collect();
    drawn.sort_by(|a, b| a.0.total_cmp(&b.0));
    drawn.into_iter().map(|(_, id)| id).collect()
}

/// The order the shell's model holds for the rail.
fn model_order(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.read(|cx| {
        shell
            .read(cx)
            .state()
            .nav_items()
            .iter()
            .map(|it| it.action_id.to_owned())
            .collect()
    })
}

/// W1's `navOrder` as the fixture's list holds it (what a reload reads).
fn saved(fixture: &FixtureShellData) -> Option<Vec<String>> {
    fixture.workspace(W1).and_then(|w| w.nav_order)
}

/// The bodies of the `PATCH /api/workspaces/<W1>` requests so far.
fn patches(ws: &FixtureWorkspacesData) -> Vec<Value> {
    ws.log()
        .into_iter()
        .filter(|l| l.request == format!("PATCH /api/workspaces/{W1}"))
        .map(|l| l.body)
        .collect()
}

fn in_flight(cx: &mut VisualTestContext) -> Option<NavDrag> {
    cx.read(nav::in_flight)
}

fn route(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Route {
    cx.read(|cx| shell.read(cx).state().route().clone())
}

fn near(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    let close = |x: Pixels, y: Pixels| (f32::from(x) - f32::from(y)).abs() < 0.01;
    close(a.origin.x, b.origin.x)
        && close(a.origin.y, b.origin.y)
        && close(a.size.width, b.size.width)
        && close(a.size.height, b.size.height)
}

/// `b` grown by `by` on every side.
fn grown(b: Bounds<Pixels>, by: f32) -> Bounds<Pixels> {
    Bounds {
        origin: point(b.origin.x - px(by), b.origin.y - px(by)),
        size: size(b.size.width + px(2. * by), b.size.height + px(2. * by)),
    }
}

/// A point in the main column, right of both rails.
fn in_the_page() -> gpui::Point<Pixels> {
    point(px(800.), px(500.))
}

#[test]
fn a_dropped_tile_takes_the_targets_place_and_is_saved() {
    let mut app = app();
    let fixture = FixtureShellData::builtin();
    let ws = fixture.workspaces_data();
    let (shell, cx) = open(&mut app, &fixture, &ws);
    assert_eq!(drawn_order(cx), DEFAULT);
    assert_eq!(saved(&fixture), None);
    let start = route(&shell, cx);

    // ── Files dropped on Git, from below: Files takes Git's slot, above it
    cx.drag("nav-nav.files", "nav-nav.git");
    let up = [
        "nav.chat",
        "nav.files",
        "nav.git",
        "nav.sessions",
        "nav.memory",
        "nav.assets",
        "nav.cost",
        "nav.agents",
        "nav.skills",
        "nav.mcp",
        "nav.hooks",
        "nav.schedule",
        "nav.permissions",
        "nav.workspace",
    ];
    assert_eq!(drawn_order(cx), up);
    assert_eq!(model_order(&shell, cx), up);
    // Saved as the TS saves it: `{navOrder: [...]}` on the workspace, every
    // tile the rail shows (none was saved before).
    assert_eq!(patches(&ws), [json!({ "navOrder": up })]);
    assert_eq!(saved(&fixture), Some(s(&up)));
    assert_eq!(in_flight(cx), None);
    assert!(cx.hidden("nav-drop-ring"));
    // The drop navigates nowhere.
    assert_eq!(route(&shell, cx), start);

    // ── Chat dropped on Sessions, from above: Chat lands under Sessions
    cx.drag("nav-nav.chat", "nav-nav.sessions");
    let down = [
        "nav.files",
        "nav.git",
        "nav.sessions",
        "nav.chat",
        "nav.memory",
        "nav.assets",
        "nav.cost",
        "nav.agents",
        "nav.skills",
        "nav.mcp",
        "nav.hooks",
        "nav.schedule",
        "nav.permissions",
        "nav.workspace",
    ];
    assert_eq!(drawn_order(cx), down);
    assert_eq!(patches(&ws).len(), 2);
    assert_eq!(patches(&ws)[1], json!({ "navOrder": down }));
    assert_eq!(saved(&fixture), Some(s(&down)));

    // ── a press that doesn't move is a click: Git navigates, nothing saved
    cx.click("nav-nav.git");
    assert_eq!(route(&shell, cx), Route::page(W1, WorkspacePage::Git));
    assert_eq!(patches(&ws).len(), 2);
    assert_eq!(drawn_order(cx), down);
    close(cx);

    // ── a new window over the same data draws the saved order
    let (shell, cx) = open(&mut app, &fixture, &ws);
    assert_eq!(drawn_order(cx), down);
    assert_eq!(model_order(&shell, cx), down);
    close(cx);
}

#[test]
fn a_drop_on_no_tile_or_on_itself_changes_nothing() {
    let mut app = app();
    let fixture = FixtureShellData::builtin();
    let ws = fixture.workspaces_data();
    let (shell, cx) = open(&mut app, &fixture, &ws);
    let start = route(&shell, cx);

    // ── out in the page (`onDragEnd` only)
    cx.drag("nav-nav.files", in_the_page());
    assert_eq!(in_flight(cx), None);
    // ── on the rail between two tiles (`gap-1`: the aside takes no drop)
    let git = cx.bounds("nav-nav.git");
    let gap = point(git.center().x, git.bottom() + px(2.));
    cx.drag("nav-nav.files", gap);
    assert_eq!(in_flight(cx), None);
    // ── on the dragged tile itself, moved past the threshold inside it
    let files = cx.bounds("nav-nav.files");
    cx.drag(
        point(files.center().x, files.top() + px(6.)),
        point(files.center().x, files.bottom() - px(6.)),
    );
    assert_eq!(in_flight(cx), None);

    assert_eq!(drawn_order(cx), DEFAULT);
    assert_eq!(model_order(&shell, cx), DEFAULT);
    assert!(patches(&ws).is_empty());
    assert_eq!(saved(&fixture), None);
    // None of those presses was a click either.
    assert_eq!(route(&shell, cx), start);
    close(cx);
}

/// The fixture's dialogs, but a `PATCH /api/workspaces/<id>` is refused
/// (`res.ok` false) and changes nothing; its bodies are kept.
struct Refusing {
    ws: FixtureWorkspacesData,
    refused: Mutex<Vec<(String, Value)>>,
}

impl WorkspacesData for Refusing {
    fn create(&self, input: &SubmitInput) -> BoxFuture<'static, Reply<Value>> {
        self.ws.create(input)
    }
    fn update(&self, id: &str, patch: Value) -> BoxFuture<'static, bool> {
        self.refused.lock().unwrap().push((id.to_owned(), patch));
        ready(false).boxed()
    }
    fn remove(&self, id: &str) -> BoxFuture<'static, bool> {
        self.ws.remove(id)
    }
    fn reorder(&self, ids: &[String]) -> BoxFuture<'static, bool> {
        self.ws.reorder(ids)
    }
    fn upload_icon(&self, id: &str, bytes: Vec<u8>) -> BoxFuture<'static, bool> {
        self.ws.upload_icon(id, bytes)
    }
    fn list_dirs(
        &self,
        path: Option<&str>,
        ack: bool,
    ) -> BoxFuture<'static, Result<DirsReply, String>> {
        self.ws.list_dirs(path, ack)
    }
    fn create_dir(&self, parent: &str, name: &str) -> BoxFuture<'static, Result<String, String>> {
        self.ws.create_dir(parent, name)
    }
    fn agent_names(&self, cwd: &str) -> BoxFuture<'static, Option<Vec<String>>> {
        self.ws.agent_names(cwd)
    }
    fn models(&self) -> BoxFuture<'static, Result<Vec<ModelOption>, String>> {
        self.ws.models()
    }
    fn probe_models(&self) -> BoxFuture<'static, Result<Vec<ProbeOption>, String>> {
        self.ws.probe_models()
    }
    fn has_accounts(&self) -> BoxFuture<'static, bool> {
        self.ws.has_accounts()
    }
    fn move_preview(&self, id: &str) -> BoxFuture<'static, Option<PreviewCounts>> {
        self.ws.move_preview(id)
    }
    fn oauth_start(&self) -> BoxFuture<'static, Result<OAuthFlow, String>> {
        self.ws.oauth_start()
    }
    fn oauth_complete(
        &self,
        flow_id: &str,
        code: &str,
        label: &str,
    ) -> BoxFuture<'static, Result<(), claudius_workspaces_ui::welcome::OAuthError>> {
        self.ws.oauth_complete(flow_id, code, label)
    }
}

#[test]
fn a_refused_save_leaves_the_rail_as_dropped() {
    let mut app = app();
    let fixture = FixtureShellData::builtin();
    let refusing = Arc::new(Refusing {
        ws: fixture.workspaces_data(),
        refused: Mutex::default(),
    });
    let (shell, cx) = open_on(&mut app, &fixture, refusing.clone());

    // Files onto Git: the rail takes it at once (`setLocalOrder`), the PATCH
    // goes out and is refused, and nothing re-reads the list over it.
    cx.drag("nav-nav.files", "nav-nav.git");
    let up = [
        "nav.chat",
        "nav.files",
        "nav.git",
        "nav.sessions",
        "nav.memory",
        "nav.assets",
        "nav.cost",
        "nav.agents",
        "nav.skills",
        "nav.mcp",
        "nav.hooks",
        "nav.schedule",
        "nav.permissions",
        "nav.workspace",
    ];
    assert_eq!(
        *refusing.refused.lock().unwrap(),
        [(W1.to_owned(), json!({ "navOrder": up }))]
    );
    assert_eq!(drawn_order(cx), up);
    assert_eq!(model_order(&shell, cx), up);
    assert_eq!(saved(&fixture), None);
    close(cx);

    // The next window reads the store: the default order.
    let (_shell, cx) = open_on(&mut app, &fixture, refusing.clone());
    assert_eq!(drawn_order(cx), DEFAULT);
    close(cx);
}

#[test]
fn saved_ids_the_rail_does_not_show_keep_their_slots() {
    let mut app = app();
    let fixture = FixtureShellData::builtin();
    let ws = fixture.workspaces_data();
    // A saved order with a gated tile (Docker: its customization isn't
    // published) and an id no tile has.
    let order = ["nav.docker", "nav.git", "nav.bogus", "nav.chat"];
    assert!(
        ws.update(W1, json!({ "navOrder": order }))
            .now_or_never()
            .unwrap()
    );
    let before = patches(&ws).len();
    let (_shell, cx) = open(&mut app, &fixture, &ws);
    let first = s(&["nav.git", "nav.chat"]);
    let rest = s(&DEFAULT).into_iter().filter(|id| !first.contains(id));
    let shown: Vec<String> = first.iter().cloned().chain(rest).collect();
    assert_eq!(drawn_order(cx), shown);

    // Files onto Git (the top tile).
    cx.drag("nav-nav.files", "nav-nav.git");
    let next = [
        "nav.docker",
        "nav.files",
        "nav.bogus",
        "nav.git",
        "nav.chat",
        "nav.sessions",
        "nav.memory",
        "nav.assets",
        "nav.cost",
        "nav.agents",
        "nav.skills",
        "nav.mcp",
        "nav.hooks",
        "nav.schedule",
        "nav.permissions",
        "nav.workspace",
    ];
    assert_eq!(patches(&ws)[before..], [json!({ "navOrder": next })]);
    assert_eq!(saved(&fixture), Some(s(&next)));
    let drawn: Vec<&str> = next
        .iter()
        .copied()
        .filter(|id| *id != "nav.docker" && *id != "nav.bogus")
        .collect();
    assert_eq!(drawn_order(cx), drawn);
    close(cx);
}

#[test]
fn mid_drag_the_rail_shows_the_drag_and_the_drop_target() {
    let mut app = app();
    let fixture = FixtureShellData::builtin();
    let ws = fixture.workspaces_data();
    let (_shell, cx) = open(&mut app, &fixture, &ws);
    let files = cx.bounds("nav-nav.files");
    let git = cx.bounds("nav-nav.git");
    let chat = cx.bounds("nav-nav.chat");
    let memory = cx.bounds("nav-nav.memory");

    // ── pressed: no drag yet; 6 px up (past GPUI's 2 px): Files lifts
    cx.pointer_down(files.center());
    assert_eq!(in_flight(cx), None);
    let grab = point(files.center().x, files.center().y - px(6.));
    cx.pointer_move(grab);
    assert_eq!(
        in_flight(cx),
        Some(NavDrag {
            dragging: "nav.files",
            over: None,
        })
    );
    // The dragged tile at 95 % about its centre, in the same slot: 34.2 px,
    // which GPUI's layout rounds to whole pixels (34, 1 px in). The tiles
    // round it don't move.
    let lifted = cx.bounds("nav-nav.files");
    assert!(near(lifted, grown(files, -1.)), "{lifted:?} in {files:?}");
    assert!(near(cx.bounds("nav-nav.git"), git));
    assert!(near(cx.bounds("nav-nav.memory"), memory));
    // The tile under the pointer, where it was grabbed.
    let offset = grab - files.origin;
    assert!(near(
        cx.bounds("nav-drag-preview"),
        Bounds {
            origin: grab - offset,
            size: files.size,
        }
    ));

    // ── over Files itself: no ring
    cx.pointer_move(point(files.center().x, files.center().y - px(4.)));
    assert_eq!(in_flight(cx).and_then(|d| d.over), Some("nav.files"));
    assert!(cx.hidden("nav-drop-ring"));

    // ── over Git: the ring, 2 px out from Git's edge; the preview follows
    cx.pointer_move(git.center());
    assert_eq!(in_flight(cx).and_then(|d| d.over), Some("nav.git"));
    assert!(near(cx.bounds("nav-drop-ring"), grown(git, 2.)));
    assert!(near(
        cx.bounds("nav-drag-preview"),
        Bounds {
            origin: git.center() - offset,
            size: files.size,
        }
    ));

    // ── out into the page: Git keeps the ring (`overId` holds)
    cx.pointer_move(in_the_page());
    assert_eq!(in_flight(cx).and_then(|d| d.over), Some("nav.git"));
    assert!(near(cx.bounds("nav-drop-ring"), grown(git, 2.)));

    // ── over Chat, then back over Files: the ring moves, then goes
    cx.pointer_move(chat.center());
    assert!(near(cx.bounds("nav-drop-ring"), grown(chat, 2.)));
    cx.pointer_move(files.center());
    assert_eq!(in_flight(cx).and_then(|d| d.over), Some("nav.files"));
    assert!(cx.hidden("nav-drop-ring"));

    // ── released in the page: all of it gone, nothing moved or saved
    cx.pointer_up(in_the_page());
    assert_eq!(in_flight(cx), None);
    assert!(cx.hidden("nav-drop-ring"));
    assert!(cx.hidden("nav-drag-preview"));
    assert!(near(cx.bounds("nav-nav.files"), files));
    assert_eq!(drawn_order(cx), DEFAULT);
    assert!(patches(&ws).is_empty());

    // ── a workspace tile's drag next: not the side nav's (no dim, no ring)
    let tile = cx.bounds("ws-1");
    cx.pointer_down(tile.center());
    cx.pointer_move(point(tile.center().x, tile.center().y + px(6.)));
    cx.pointer_move(git.center());
    assert!(cx.read(|cx| cx.has_active_drag()));
    assert_eq!(in_flight(cx), None);
    assert!(cx.hidden("nav-drop-ring"));
    assert!(cx.hidden("nav-drag-preview"));
    assert!(near(cx.bounds("nav-nav.files"), files));
    cx.pointer_up(in_the_page());
    close(cx);
}
