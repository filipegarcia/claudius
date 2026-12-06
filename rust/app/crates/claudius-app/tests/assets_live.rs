//! The Assets page (U12d) in the shell, over the engine in this process (a
//! temporary HOME and config dir, the fake CLI, the updater off): a fresh
//! workspace lists nothing; a transcript with two images under
//! `<HOME>/.claude/projects/<encoded root>/` is picked up by Re-index
//! (`backfill=1`), which writes the blobs into the store and the rows into
//! the project's `.claudius.db`; the thumbnails come over the transport
//! and decode; the detail lists the image's uses; Delete and its confirm
//! remove the row and the blob; the Account scope lists the project by its
//! folder name, whose thumbnails the route refuses; and the routes'
//! refusals reach the page as the TS reads them. macOS (the CoreText text
//! system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_assets::fixture::png;
use claudius_assets::page::{AssetsPage, ListQuery};
use claudius_assets::types::{Scope, TypeFilter};
use claudius_assets::view::Thumb;
use claudius_assets::{AssetsData, TransportAssetsData};
use claudius_core::{asset_store, paths};
use claudius_gpui_theme::ThemeName;
use claudius_transport::CookieJar;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::json;
use world::world;

const LIMIT: Duration = Duration::from_secs(30);
const SESSION: &str = "5b1e7f40-2c1d-4e8a-9f00-0000000000a1";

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

fn click(cx: &mut VisualTestContext, selector: &str) {
    let b = cx
        .debug_bounds(sel(selector))
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

/// Settles until `f` answers over the shell's Assets page (the engine
/// works on its own threads).
fn wait<T>(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext, Option<&AssetsPage>) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        let screen = cx.read(|cx| shell.read(cx).assets_screen());
        let page = screen.and_then(|s| cx.read(|cx| s.read(cx).page().cloned()));
        if let Some(v) = f(cx, page.as_ref()) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn thumb(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    cwd: &str,
    hash: &str,
) -> Option<Thumb> {
    let screen = cx.read(|cx| shell.read(cx).assets_screen()).unwrap();
    cx.read(|cx| screen.read(cx).thumb(cwd, hash).cloned())
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(T[(n >> (18 - 6 * i)) as usize & 63]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn image_block(bytes: &[u8]) -> serde_json::Value {
    json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": base64(bytes)}})
}

#[test]
fn the_assets_page_runs_over_the_in_process_engine() {
    let w = world(test_bins::fake_claude(), &["Assets"]);
    let ws = w.workspaces[0].clone();
    let root = ws.root_path.clone();
    let home = paths::home_dir().to_string_lossy().into_owned();
    let project: PathBuf = [
        &home,
        ".claude",
        "projects",
        &paths::encode_project_dir(&root),
    ]
    .iter()
    .collect();
    std::fs::create_dir_all(&project).unwrap();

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
    cx.simulate_resize(size(px(1440.), px(1000.)));
    // As main.rs does: the live Assets data over the engine's transport.
    let assets = Arc::new(TransportAssetsData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    let assets_data: Arc<dyn AssetsData> = assets.clone();
    shell.update(cx, |s, cx| s.set_assets_data(assets_data, cx));
    let t0 = Instant::now();
    loop {
        settle(cx);
        if cx.read(|cx| shell.read(cx).state().active_workspace().is_some()) {
            break;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for the workspace");
        std::thread::sleep(Duration::from_millis(20));
    }
    shell.update(cx, |s, cx| {
        s.navigate(Route::page(&ws.id, WorkspacePage::Assets), cx)
    });

    // ── a fresh workspace: nothing indexed yet
    wait(cx, &shell, "the first list", |cx, p| {
        let p = p?;
        (!p.loading && cx.debug_bounds("assets-empty").is_some()).then_some(())
    });
    let p = wait(cx, &shell, "the page", |_, p| p.cloned());
    assert_eq!(p.cwd(), root);
    assert_eq!(p.error, None);

    // ── a transcript with two images: Re-index backfills them
    let red = png(8, 6, |_, _| [220, 38, 38]);
    let blue = png(4, 4, |_, _| [37, 99, 235]);
    let lines = [
        json!({"type": "user", "uuid": "m-1", "timestamp": "2026-11-20T10:00:00.000Z",
               "message": {"role": "user", "content": [image_block(&red)]}}),
        json!({"type": "user", "uuid": "m-2", "timestamp": "2026-11-21T10:00:00.000Z",
               "message": {"role": "user", "content": [image_block(&blue), image_block(&red)]}}),
    ];
    let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
    std::fs::write(project.join(format!("{SESSION}.jsonl")), text).unwrap();
    let (red_hash, blue_hash) = (
        asset_store::sha256_hex(&red),
        asset_store::sha256_hex(&blue),
    );

    click(cx, "assets-reindex");
    let p = wait(cx, &shell, "the backfill", |_, p| {
        let p = p?;
        (!p.loading && p.items.len() == 2).then(|| p.clone())
    });
    // Newest first: both were last seen on the 21st, the red one first on
    // the 20th.
    let hashes: Vec<&str> = p.items.iter().map(|r| r.hash.as_str()).collect();
    assert!(hashes.contains(&red_hash.as_str()) && hashes.contains(&blue_hash.as_str()));
    let red_row = p.items.iter().find(|r| r.hash == red_hash).unwrap();
    assert_eq!(red_row.uses, 2.0);
    assert_eq!((red_row.width, red_row.height), (Some(8.0), Some(6.0)));
    assert_eq!(red_row.size_bytes, red.len() as f64);
    assert_eq!(red_row.cwd.as_deref(), Some(root.as_str()));
    let red_blob = PathBuf::from(asset_store::asset_path(&root, &red_hash, "image/png").unwrap());
    assert_eq!(std::fs::read(&red_blob).unwrap(), red);
    assert!(project.join(".claudius.db").exists());

    // The thumbnails came over the transport and decoded.
    wait(cx, &shell, "the thumbnails", |cx, _| {
        let ready = |t: Option<Thumb>| matches!(t, Some(Thumb::Ready(_)));
        (ready(thumb(cx, &shell, &root, &red_hash)) && ready(thumb(cx, &shell, &root, &blue_hash)))
            .then_some(())
    });

    // ── the detail: the red image's two uses, newest first
    let red_index = p.items.iter().position(|r| r.hash == red_hash).unwrap();
    click(cx, &format!("assets-tile-{red_index}"));
    let uses = wait(cx, &shell, "the uses", |_, p| {
        p?.detail.as_ref()?.uses.clone()
    });
    assert_eq!(uses.len(), 2);
    assert_eq!(uses[0].session_id, SESSION);
    assert_eq!(uses[0].message_uuid, "m-2");
    assert_eq!(uses[0].ordinal, 2.0);
    assert_eq!(uses[1].message_uuid, "m-1");
    assert!(cx.debug_bounds("asset-uses").is_some());

    // ── delete: confirm, then the row and the blob are gone
    click(cx, "asset-delete");
    assert!(cx.debug_bounds("assets-confirm").is_some());
    click(cx, "assets-confirm-ok");
    wait(cx, &shell, "the removal", |_, p| {
        let p = p?;
        (!p.loading && p.detail.is_none() && p.items.len() == 1).then_some(())
    });
    assert!(!red_blob.exists());
    let p = wait(cx, &shell, "the page", |_, p| p.cloned());
    assert_eq!(p.items[0].hash, blue_hash);

    // ── the type filter and the search, against the route's SQL
    click(cx, "assets-type-file");
    wait(cx, &shell, "no files", |_, p| {
        p?.items.is_empty().then_some(())
    });
    click(cx, "assets-type-image");
    wait(cx, &shell, "the image", |_, p| {
        (p?.items.len() == 1).then_some(())
    });

    // ── Account: the project by its folder name; its thumbnails refused
    click(cx, "assets-scope-account");
    let p = wait(cx, &shell, "the account list", |_, p| {
        let p = p?;
        (p.scope == Scope::Account && !p.items.is_empty()).then(|| p.clone())
    });
    let encoded = paths::encode_project_dir(&root);
    assert_eq!(p.items[0].cwd.as_deref(), Some(encoded.as_str()));
    assert!(cx.debug_bounds("assets-account-note").is_some());
    wait(cx, &shell, "the refused thumbnail", |cx, _| {
        matches!(thumb(cx, &shell, &encoded, &blue_hash), Some(Thumb::Broken)).then_some(())
    });

    // ── the routes' refusals, as the page reads them
    let rt = w.backend.handle();
    let q = ListQuery {
        cwd: "/not/a/workspace".into(),
        scope: Scope::Project,
        type_filter: TypeFilter::All,
        q: String::new(),
        backfill: false,
        cursor: None,
    };
    assert_eq!(rt.block_on(assets.list(&q)), Err("HTTP 400".into()));
    assert_eq!(rt.block_on(assets.more(&q)), None);
    assert_eq!(
        rt.block_on(assets.uses("/not/a/workspace", &blue_hash)),
        Some(vec![])
    );
    assert!(
        !rt.block_on(assets.delete(&root, &red_hash)),
        "404: already gone"
    );
    assert!(rt.block_on(assets.image(&root, &red_hash)).is_none());
    let (bytes, ty) = rt.block_on(assets.image(&root, &blue_hash)).unwrap();
    assert_eq!((bytes, ty.as_str()), (blue, "image/png"));

    w.shutdown();
}
