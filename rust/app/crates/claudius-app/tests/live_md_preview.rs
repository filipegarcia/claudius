//! The replies' image cards' loader over the live chat (U21p11f2b), in a
//! headless GPUI window over the engine in this process (a temporary HOME,
//! the fake CLI): the shown chat's transcript view fetches a card's preview
//! URL as the page's `<img src>` would, from the server over the chat's
//! transport: a workspace image through the files route's `serve=1`, an
//! image under the temp dir through `/api/local-image`. The cards
//! themselves are claudius-chat's `md_preview`. macOS (the CoreText text
//! system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_chat::view::{Fetched, ImageLoader};
use claudius_gpui_theme::ThemeName;
use futures::channel::oneshot;
use gpui::{Entity, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use world::world;

const LIMIT: Duration = Duration::from_secs(30);

/// A 1×1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0xF0,
    0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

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

/// Settles until `f` answers, the engine working on its own threads.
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

/// The shown chat view's image loader.
fn view_loader(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<ImageLoader> {
    cx.read(|cx| {
        let s = shell.read(cx);
        let view = s.chat_view(&s.chat_tab()?)?;
        view.read(cx).image_loader()
    })
}

/// What the loader answers for `url`.
fn load(loader: &ImageLoader, url: &str, cx: &mut VisualTestContext) -> Option<Fetched> {
    let mut rx = loader(url);
    wait(cx, url, |_| match rx.try_recv() {
        Ok(Some(answer)) => Some(answer),
        Ok(None) => None,
        Err(oneshot::Canceled) => panic!("{url}: the loader dropped its answer"),
    })
}

#[test]
fn the_shown_chat_fetches_the_cards_images_from_the_server() {
    let w = world(test_bins::fake_claude(), &["Alpha"]);
    let ws = &w.workspaces[0];
    let docs = std::path::Path::new(&ws.root_path).join("docs");
    std::fs::create_dir_all(&docs).unwrap();
    std::fs::write(docs.join("diagram.png"), PNG).unwrap();
    // The world's root is under the temp dir, the local-image route's root.
    let tmp = w.root.path().join("shot.png");
    std::fs::write(&tmp, PNG).unwrap();

    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    let store = LocalStore::open(w.root.path().join("local-storage.json"));
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(data, Appearance::Fixed(ThemeName::Dark), store, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(900.)));

    // ── the boot's chat hands its view a loader over its transport
    let loader = wait(cx, "the chat view's image loader", |cx| {
        view_loader(&shell, cx)
    });

    // ── a workspace image: the files route serves its bytes and type
    let workspace = format!(
        "/api/workspaces/{}/files?path=docs%2Fdiagram.png&serve=1",
        ws.id
    );
    let got = load(&loader, &workspace, cx).expect("the workspace image");
    assert_eq!(got.content_type.as_deref(), Some("image/png"));
    assert_eq!(got.body, PNG);

    // ── a temp image through the local-image route
    let path = tmp.to_string_lossy();
    let local = format!(
        "/api/local-image?path={}",
        claudius_core::js_string::encode_uri_component(&path).unwrap()
    );
    let got = load(&loader, &local, cx).expect("the temp image");
    assert_eq!(got.content_type.as_deref(), Some("image/png"));
    assert_eq!(got.body, PNG);

    // ── what the server refuses or doesn't have, and a page-relative
    // path, have no image (the card's alt text)
    let missing = format!(
        "/api/workspaces/{}/files?path=docs%2Fnone.png&serve=1",
        ws.id
    );
    for url in [
        missing.as_str(),
        "/api/local-image?path=%2Fetc%2Fhosts.png",
        "docs/diagram.png",
    ] {
        assert!(load(&loader, url, cx).is_none(), "{url}");
    }

    // ── an HTML preview's files: the workspace's own, not what a link in it
    // leads to outside (GF459)
    std::fs::write(docs.join("page.css"), "body{}").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&tmp, docs.join("out.png")).unwrap();
    let server = cx
        .read(|cx| {
            let s = shell.read(cx);
            let view = s.chat_view(&s.chat_tab()?)?;
            let spec = view
                .read(cx)
                .html_pane_spec(&ws.id, "docs/a.html", "a.html");
            spec.server
        })
        .expect("the preview server");
    for (file, status, body) in [
        ("page.css", 200, &b"body{}"[..]),
        ("out.png", 403, b"path escapes workspace root"),
        ("none.css", 404, b"not found"),
    ] {
        let route = format!("/api/workspaces/{}/files/preview/docs/{file}", ws.id);
        let mut rx = server(&route);
        let got = wait(cx, file, |_| rx.try_recv().unwrap()).expect("an answer");
        assert_eq!((got.status, got.body.as_slice()), (status, body), "{file}");
    }

    // ── the next sync hands the same loader: nothing refetches
    settle(cx);
    let again = view_loader(&shell, cx).unwrap();
    assert!(Arc::ptr_eq(&again, &loader));

    w.shutdown();
}
