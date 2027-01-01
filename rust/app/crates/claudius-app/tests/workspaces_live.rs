//! Workspace management (U24) in the shell, over the engine in this
//! process (a temporary HOME and config dir, the fake CLI, the updater
//! off). First run: no workspace, so `/welcome`; its "Open a workspace"
//! opens the form; Browse… lists the temporary HOME (and nothing above
//! it), a macOS-protected folder asks first and the answer is stored, New
//! folder makes the folder on disk, Pick fills the root, Save creates the
//! workspace in the store on disk and opens it. Then the rail's "+" makes a
//! second one with an image icon (uploaded to disk), and a right-click
//! menu renames, recolors and deletes them, back to `/welcome`. macOS (the
//! CoreText text system). One test: one world per process.
//!
//! It never lists a real folder: the picker's root is the engine's HOME,
//! the temporary one `world` pins (and `CLAUDIUS_FS_ROOT` must be unset).

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::route::Route;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_core::workspaces;
use claudius_gpui_theme::ThemeName;
use claudius_transport::CookieJar;
use claudius_workspaces_ui::form::Field;
use claudius_workspaces_ui::{DirectoryPicker, TransportWorkspacesData, WorkspacesData};
use gpui::{
    Entity, Modifiers, MouseButton, TestAppContext, TestDispatcher, VisualTestContext, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::Value;
use world::world;

const LIMIT: Duration = Duration::from_secs(30);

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

/// Drags `from`'s element onto `to`'s (press, two moves, release).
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

fn rail_names(cx: &mut VisualTestContext, shell: &Entity<Shell>) -> Vec<String> {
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

fn stored_names() -> Vec<String> {
    stored()
        .iter()
        .map(|w| w["name"].as_str().unwrap_or_default().to_owned())
        .collect()
}

fn right_click(cx: &mut VisualTestContext, selector: &str) {
    let b = cx
        .debug_bounds(sel(selector))
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_mouse_down(b.center(), MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(b.center(), MouseButton::Right, Modifiers::none());
    settle(cx);
}

/// Settles until `f` answers (the engine works on its own threads).
fn wait<T>(
    cx: &mut VisualTestContext,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        if let Some(v) = f(cx) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn picker(cx: &mut VisualTestContext, shell: &Entity<Shell>) -> Option<Entity<DirectoryPicker>> {
    let form = cx.read(|cx| shell.read(cx).workspace_form())?;
    cx.read(|cx| form.read(cx).picker())
}

/// The picker's listing once it settled: its path and entry names.
fn listing(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    want: &str,
) -> (String, String, Vec<String>) {
    wait(cx, &format!("the listing of {want}"), |cx| {
        let p = picker(cx, shell)?;
        cx.read(|cx| {
            let m = p.read(cx).model();
            let d = m.data.as_ref()?;
            (!m.loading && m.error.is_none() && d.path == want).then(|| {
                (
                    d.path.clone(),
                    d.home.clone(),
                    d.entries.iter().map(|e| e.name.clone()).collect(),
                )
            })
        })
    })
}

fn entry_index(cx: &mut VisualTestContext, shell: &Entity<Shell>, name: &str) -> usize {
    let p = picker(cx, shell).expect("the picker");
    cx.read(|cx| {
        p.read(cx)
            .model()
            .data
            .as_ref()
            .and_then(|d| d.entries.iter().position(|e| e.name == name))
            .unwrap_or_else(|| panic!("no {name} in the listing"))
    })
}

fn route(cx: &mut VisualTestContext, shell: &Entity<Shell>) -> Route {
    cx.read(|cx| shell.read(cx).state().route().clone())
}

fn stored() -> Vec<Value> {
    workspaces::list_raw().unwrap()
}

fn type_into(cx: &mut VisualTestContext, shell: &Entity<Shell>, field: Field, text: &str) {
    let form = cx
        .read(|cx| shell.read(cx).workspace_form())
        .expect("the form");
    cx.update(|window, cx| form.update(cx, |f, cx| f.type_into(field, text, window, cx)));
    settle(cx);
}

fn png() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([46, 157, 143, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

#[test]
fn workspaces_are_created_edited_and_removed_over_the_in_process_engine() {
    // The picker's root would be this, not the temporary HOME.
    assert!(
        std::env::var_os("CLAUDIUS_FS_ROOT").is_none(),
        "CLAUDIUS_FS_ROOT is set: the picker would list it"
    );
    let w = world(test_bins::fake_claude(), &[]);
    let home = w.root.path().join("home");
    let home_s = home.display().to_string();
    for d in ["projects/alpha", "Desktop/beta", "Documents"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    assert!(stored().is_empty());

    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Light, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    let store_path = w.root.path().join("local-storage.json");
    let store = LocalStore::open(&store_path);
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(data, Appearance::Fixed(ThemeName::Light), store, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(1400.)));
    // As main.rs does: the live data over the engine's transport.
    let live = Arc::new(TransportWorkspacesData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    let ws_data: Arc<dyn WorkspacesData> = live.clone();
    shell.update(cx, |s, cx| s.set_workspaces_data(ws_data, cx));

    // ── first run: /welcome, its create opens the form
    wait(cx, "the welcome page", |cx| {
        (route(cx, &shell) == Route::Welcome && drawn(cx, "welcome-splash")).then_some(())
    });
    // No account in the temporary config: the sign-in step comes first.
    wait(cx, "the accounts read", |cx| {
        drawn(cx, "welcome-step-3").then_some(())
    });
    assert!(drawn(cx, "welcome-sign-in"));
    click(cx, "welcome-create-workspace");
    assert!(drawn(cx, "ws-form"));
    type_into(cx, &shell, Field::Name, "Alpha");

    // ── Browse…: the temporary HOME, nothing above it
    click(cx, "ws-form-browse");
    let (path, root, names) = listing(cx, &shell, &home_s);
    assert_eq!(
        (path.as_str(), root.as_str()),
        (home_s.as_str(), home_s.as_str())
    );
    assert_eq!(names, ["Desktop", "Documents", "projects"]);
    let p = picker(cx, &shell).unwrap();
    assert!(
        cx.read(|cx| !p.read(cx).model().can_go_up()),
        "no way above the root"
    );

    // ── a macOS-protected folder: the heads-up, then the stored answer
    let i = entry_index(cx, &shell, "Desktop");
    click(cx, &format!("directory-picker-protected-entry-{i}"));
    assert!(drawn(cx, "tcc-heads-up-modal"));
    click(cx, "tcc-heads-up-continue");
    let (_, _, names) = listing(cx, &shell, &format!("{home_s}/Desktop"));
    assert_eq!(names, ["beta"]);
    claudius_app::store::flush(std::time::Duration::from_secs(5));
    let saved = std::fs::read_to_string(&store_path).unwrap();
    let saved: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(saved["claudius.tcc.ack.v1"], "{\"Desktop\":true}");

    // ── New folder under projects: made on disk, then entered
    click(cx, "dir-picker-home");
    listing(cx, &shell, &home_s);
    let i = entry_index(cx, &shell, "projects");
    click(cx, &format!("dir-picker-entry-{i}"));
    listing(cx, &shell, &format!("{home_s}/projects"));
    click(cx, "directory-picker-new-folder");
    let p = picker(cx, &shell).unwrap();
    cx.update(|window, cx| p.update(cx, |p, cx| p.type_new_name("gamma", window, cx)));
    settle(cx);
    click(cx, "dir-picker-create");
    let gamma = format!("{home_s}/projects/gamma");
    let (_, _, names) = listing(cx, &shell, &gamma);
    assert!(names.is_empty());
    assert!(home.join("projects/gamma").is_dir());
    // An existing name: the route's refusal under the row.
    click(cx, "dir-picker-up");
    listing(cx, &shell, &format!("{home_s}/projects"));
    click(cx, "directory-picker-new-folder");
    cx.update(|window, cx| p.update(cx, |p, cx| p.type_new_name("alpha", window, cx)));
    settle(cx);
    click(cx, "dir-picker-create");
    let err = wait(cx, "the create refusal", |cx| {
        cx.read(|cx| p.read(cx).model().create_error.clone())
    });
    assert_eq!(err, "folder already exists");
    click(cx, "dir-picker-create-cancel");
    let i = entry_index(cx, &shell, "gamma");
    click(cx, &format!("dir-picker-entry-{i}"));
    listing(cx, &shell, &gamma);
    click(cx, "dir-picker-pick");
    let form = cx.read(|cx| shell.read(cx).workspace_form()).unwrap();
    assert_eq!(cx.read(|cx| form.read(cx).model().root_path.clone()), gamma);
    assert!(picker(cx, &shell).is_none());

    // ── Save: in the store on disk, and opened
    click(cx, "ws-form-save");
    let first = wait(cx, "the first workspace", |cx| {
        let id = stored().first()?.get("id")?.as_str()?.to_owned();
        let shown = cx.read(|cx| shell.read(cx).workspace_form()).is_none()
            && cx.read(|cx| {
                shell
                    .read(cx)
                    .state()
                    .active_workspace()
                    .is_some_and(|a| a.id == id)
            })
            && route(cx, &shell).pathname() == format!("/{id}");
        shown.then_some(id)
    });
    let raw = &stored()[0];
    assert_eq!(raw["name"], "Alpha");
    assert_eq!(raw["rootPath"], gamma.as_str());
    assert_eq!(raw["icon"]["kind"], "letter");
    assert_eq!(raw["icon"]["letter"], "A");
    assert_eq!(raw["defaults"]["permissionMode"], "bypassPermissions");
    assert!(drawn(cx, "ws-0"));

    // ── the rail's "+": a second workspace with an image icon
    click(cx, "new-workspace");
    assert!(drawn(cx, "ws-form"));
    type_into(cx, &shell, Field::Name, "Beta");
    type_into(
        cx,
        &shell,
        Field::RootPath,
        &format!("{home_s}/Desktop/beta"),
    );
    click(cx, "icon-kind-image");
    let form = cx.read(|cx| shell.read(cx).workspace_form()).unwrap();
    let bytes = png();
    form.update(cx, |f, cx| f.pick_image(bytes.clone(), "beta.png", cx));
    settle(cx);
    click(cx, "ws-form-save");
    let second = wait(cx, "the second workspace", |cx| {
        let all = stored();
        let b = all.iter().find(|w| w["name"] == "Beta")?;
        let id = b["id"].as_str()?.to_owned();
        (b["icon"]["kind"] == "image"
            && cx.read(|cx| shell.read(cx).workspace_form()).is_none()
            && route(cx, &shell).pathname() == format!("/{id}"))
        .then_some(id)
    });
    assert_eq!(workspaces::icon_ext(&second).as_deref(), Some("png"));
    assert_eq!(workspaces::read_icon(&second).unwrap().0, bytes);
    wait(cx, "the second tile", |cx| drawn(cx, "ws-1").then_some(()));
    assert_eq!(rail_names(cx, &shell), ["Alpha", "Beta"]);

    // ── drag Beta's tile onto Alpha's: the rail and the store reorder
    drag(cx, "ws-1", "ws-0");
    wait(cx, "the reorder", |cx| {
        (rail_names(cx, &shell) == ["Beta", "Alpha"] && stored_names() == ["Beta", "Alpha"])
            .then_some(())
    });
    // A drop on itself changes nothing.
    drag(cx, "ws-0", "ws-0");
    assert_eq!(stored_names(), ["Beta", "Alpha"]);
    assert_eq!(route(cx, &shell).pathname(), format!("/{second}"));

    // ── the context menu (Alpha is the second tile now): rename
    right_click(cx, "ws-1");
    assert!(drawn(cx, &format!("workspace-context-menu-{first}")));
    click(cx, "ws-menu-rename");
    let menu = cx.read(|cx| shell.read(cx).workspace_menu()).unwrap();
    cx.update(|window, cx| menu.update(cx, |m, cx| m.type_rename("Alpha prime", window, cx)));
    settle(cx);
    click(cx, "ws-menu-rename-ok");
    wait(cx, "the rename", |cx| {
        let listed = cx.read(|cx| {
            shell
                .read(cx)
                .state()
                .workspaces()
                .iter()
                .any(|w| w.id == first && w.name == "Alpha prime")
        });
        (listed && cx.read(|cx| shell.read(cx).workspace_menu()).is_none()).then_some(())
    });
    assert_eq!(
        workspaces::get_raw(&first).unwrap().unwrap()["name"],
        "Alpha prime"
    );

    // ── a color
    right_click(cx, "ws-1");
    click(cx, "ws-menu-color-5588dd");
    wait(cx, "the color", |_| {
        let raw = workspaces::get_raw(&first).unwrap()?;
        (raw["icon"]["color"] == "#5588dd").then_some(())
    });
    let raw = workspaces::get_raw(&first).unwrap().unwrap();
    assert_eq!(raw["icon"]["letter"], "A");
    wait(cx, "the menu to close", |cx| {
        cx.read(|cx| shell.read(cx).workspace_menu())
            .is_none()
            .then_some(())
    });

    // ── delete the active one (Beta, the first tile): Alpha stays
    right_click(cx, "ws-0");
    click(cx, "ws-menu-delete");
    assert!(drawn(cx, "ws-menu-confirm"));
    click(cx, "ws-menu-confirm-ok");
    wait(cx, "the delete", |cx| {
        let gone = !stored().iter().any(|w| w["id"] == second.as_str());
        let listed = cx.read(|cx| shell.read(cx).state().workspaces().len());
        (gone && listed == 1 && !route(cx, &shell).pathname().contains(&second)).then_some(())
    });
    // Its folder stays on disk ("Sessions and files on disk are untouched").
    assert!(home.join("Desktop/beta").is_dir());

    // ── delete the last: back to /welcome
    right_click(cx, "ws-0");
    click(cx, "ws-menu-delete");
    click(cx, "ws-menu-confirm-ok");
    wait(cx, "the welcome page again", |cx| {
        (stored().is_empty() && route(cx, &shell) == Route::Welcome && drawn(cx, "welcome-splash"))
            .then_some(())
    });
    assert!(Path::new(&gamma).is_dir());

    w.shutdown();
}
