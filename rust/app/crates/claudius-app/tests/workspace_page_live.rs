//! The Workspace settings page (U25) in the shell, over the engine in this
//! process (a temporary HOME and config dir, the fake CLI, the updater
//! off). `/<ws>/workspace` hydrates from the workspace list; Save writes
//! the name, the model and mode, the commit prefix and the notification
//! kinds to the store on disk and the rail follows; an image icon uploads
//! to disk; a new root with a session under the old one asks, and "Move"
//! carries the transcript to the new root's project folder while "Don't
//! move" leaves it; Delete removes the workspace and leaves the page.
//! macOS (the CoreText text system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_core::{paths, workspaces};
use claudius_gpui_theme::ThemeName;
use claudius_transport::CookieJar;
use claudius_workspace_page::page::Field;
use claudius_workspace_page::{TransportWorkspacePageData, WorkspacePageData};
use claudius_workspaces_ui::{TransportWorkspacesData, WorkspacesData};
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::Value;
use world::world;

const LIMIT: Duration = Duration::from_secs(30);
const SESSION: &str = "0b5e7c1a-2f4d-4c8e-9a6b-1d2e3f4a5b6c";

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

fn stored(id: &str) -> Option<Value> {
    workspaces::list_raw()
        .unwrap()
        .into_iter()
        .find(|w| w["id"] == id)
}

fn screen(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
) -> Entity<claudius_workspace_page::WorkspaceScreen> {
    cx.read(|cx| shell.read(cx).workspace_screen())
        .expect("the page's screen")
}

fn type_into(cx: &mut VisualTestContext, shell: &Entity<Shell>, field: Field, text: &str) {
    let s = screen(cx, shell);
    cx.update(|window, cx| s.update(cx, |s, cx| s.type_into(field, text, window, cx)));
    settle(cx);
}

fn page_error(cx: &mut VisualTestContext, shell: &Entity<Shell>) -> Option<String> {
    let s = screen(cx, shell);
    cx.read(|cx| s.read(cx).page().error.clone())
}

/// A transcript under `root`'s project folder (what the history lists).
fn transcript(root: &str) -> PathBuf {
    paths::home_dir()
        .join(".claude")
        .join("projects")
        .join(paths::encode_project_dir(root))
        .join(format!("{SESSION}.jsonl"))
}

fn write_transcript(root: &str) {
    let p = transcript(root);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(
        &p,
        format!(
            "{{\"type\":\"user\",\"sessionId\":\"{SESSION}\",\"cwd\":\"{root}\",\"message\":{{\"role\":\"user\",\"content\":\"hello\"}}}}\n"
        ),
    )
    .unwrap();
}

fn mkdir(base: &Path, name: &str) -> String {
    let d = base.join("projects").join(name);
    std::fs::create_dir_all(&d).unwrap();
    d.canonicalize().unwrap().display().to_string()
}

fn png() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([46, 157, 143, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

#[test]
fn the_workspace_page_saves_moves_and_deletes_over_the_in_process_engine() {
    let w = world(test_bins::fake_claude(), &["Alpha", "Beta"]);
    let alpha = w.workspaces[0].id.clone();
    let alpha_root = w.workspaces[0].root_path.clone();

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
    cx.simulate_resize(size(px(1440.), px(2400.)));
    // As main.rs does: the live data over the engine's transport.
    let ws_data: Arc<dyn WorkspacesData> = Arc::new(TransportWorkspacesData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    let page_data: Arc<dyn WorkspacePageData> = Arc::new(TransportWorkspacePageData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    shell.update(cx, |s, cx| {
        s.set_workspaces_data(ws_data, cx);
        s.set_workspace_page_data(page_data, cx);
    });
    wait(cx, "the workspace list", |cx| {
        cx.read(|cx| (shell.read(cx).state().workspaces().len() == 2).then_some(()))
    });

    // ── /<alpha>/workspace hydrates from the list
    let route = Route::page(&alpha, WorkspacePage::Workspace);
    shell.update(cx, |s, cx| s.navigate(route, cx));
    wait(cx, "the page", |cx| {
        drawn(cx, "ws-page-section-identity").then_some(())
    });
    let s = screen(cx, &shell);
    assert_eq!(
        cx.read(|cx| s.read(cx).field_value(Field::Name, cx)),
        Some("Alpha".into())
    );
    assert_eq!(
        cx.read(|cx| s.read(cx).field_value(Field::Root, cx)),
        Some(alpha_root.clone())
    );
    assert!(cx.read(|cx| s.read(cx).page().save_disabled()));

    // ── Save: the store on disk, then the rail and "Saved."
    type_into(cx, &shell, Field::Name, "Alpha One");
    type_into(cx, &shell, Field::Model, " claude-haiku-4-5 ");
    click(cx, "ws-page-mode-plan");
    click(cx, "ws-page-prefix-enabled");
    type_into(cx, &shell, Field::Template, "[{id}] ");
    click(cx, "ws-page-kind-session_idle");
    click(cx, "ws-page-click-dismiss");
    click(cx, "workspace-save");
    let saved = wait(cx, "the save on disk", |_| {
        stored(&alpha).filter(|v| v["name"] == "Alpha One")
    });
    assert_eq!(saved["defaults"]["model"], "claude-haiku-4-5");
    assert_eq!(saved["defaults"]["permissionMode"], "plan");
    assert_eq!(saved["defaults"]["notifications"]["onClick"], "dismiss");
    assert_eq!(saved["defaults"]["notifications"]["enabled"], true);
    assert_eq!(
        saved["defaults"]["notifications"]["enabledKinds"],
        serde_json::json!([
            "permission_request",
            "ask_user_question",
            "plan_approval_request",
            "scheduled_run_finished"
        ])
    );
    assert_eq!(
        saved["commitPrefix"],
        serde_json::json!({"enabled": true, "branchPattern": "{type}/{id}-{rest}", "template": "[{id}] "})
    );
    assert_eq!(saved["rootPath"], alpha_root.as_str());
    wait(cx, "the rail's new name and Saved.", |cx| {
        let named = cx.read(|cx| {
            shell
                .read(cx)
                .state()
                .workspaces()
                .iter()
                .any(|w| w.name == "Alpha One")
        });
        (named && drawn(cx, "ws-page-saved")).then_some(())
    });
    assert_eq!(page_error(cx, &shell), None);

    // ── an image icon: saved, then uploaded to disk
    click(cx, "icon-kind-image");
    s.update(cx, |s, cx| s.pick_image(png(), "logo.png", cx));
    settle(cx);
    click(cx, "workspace-save");
    let saved = wait(cx, "the image icon on disk", |_| {
        stored(&alpha).filter(|v| v["icon"]["kind"] == "image")
    });
    assert_eq!(saved["icon"]["ext"], "png");
    wait(cx, "the upload settled", |cx| {
        cx.read(|cx| {
            let p = s.read(cx).page();
            (!p.saving && p.icon.pending.is_none()).then_some(())
        })
    });
    assert_eq!(page_error(cx, &shell), None);

    // ── a new root with a session under the old one: ask, then Move
    write_transcript(&alpha_root);
    let next = mkdir(w.root.path(), "alpha-next");
    type_into(cx, &shell, Field::Root, &next);
    click(cx, "workspace-save");
    wait(cx, "the move prompt", |cx| {
        drawn(cx, "move-sessions-prompt").then_some(())
    });
    click(cx, "move-sessions-confirm");
    wait(cx, "the moved root on disk", |_| {
        stored(&alpha).filter(|v| v["rootPath"] == next.as_str())
    });
    wait(cx, "the transcript moved", |_| {
        (transcript(&next).exists() && !transcript(&alpha_root).exists()).then_some(())
    });
    wait(cx, "the save settled", |cx| {
        cx.read(|cx| (!s.read(cx).page().saving).then_some(()))
    });
    assert_eq!(page_error(cx, &shell), None);

    // ── again: Don't move leaves the transcript behind
    let third = mkdir(w.root.path(), "alpha-third");
    type_into(cx, &shell, Field::Root, &third);
    click(cx, "workspace-save");
    wait(cx, "the move prompt again", |cx| {
        drawn(cx, "move-sessions-prompt").then_some(())
    });
    click(cx, "move-sessions-keep");
    wait(cx, "the third root on disk", |_| {
        stored(&alpha).filter(|v| v["rootPath"] == third.as_str())
    });
    assert!(transcript(&next).exists());
    assert!(!transcript(&third).exists());

    // ── a root that doesn't exist: the PATCH refuses, "Save failed."
    let gone = w.root.path().join("projects").join("nope");
    // An empty new root never asks (no sessions under alpha-third).
    type_into(cx, &shell, Field::Root, &gone.display().to_string());
    click(cx, "workspace-save");
    wait(cx, "the refused save", |cx| {
        (page_error(cx, &shell).as_deref() == Some("Save failed.")).then_some(())
    });
    assert_eq!(stored(&alpha).unwrap()["rootPath"], third.as_str());

    // ── Delete: confirm, gone from disk, off the page
    click(cx, "ws-page-delete");
    assert!(drawn(cx, "ws-page-confirm"));
    click(cx, "ws-page-confirm-ok");
    wait(cx, "the delete on disk", |_| {
        stored(&alpha).is_none().then_some(())
    });
    wait(cx, "the route off the deleted workspace", |cx| {
        let r = cx.read(|cx| shell.read(cx).state().route().clone());
        (!matches!(&r, Route::Workspace { id, .. } if *id == alpha)).then_some(())
    });
    assert!(stored(&w.workspaces[1].id).is_some());
}
