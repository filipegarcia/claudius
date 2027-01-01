//! A tool card's picture and its zoom (GF285), in a headless GPUI window
//! (CoreText): both come through the host's image loader, from the server's
//! files route, never from this computer's disk; an image edited again
//! shows its current picture on every card; one that can't be had shows the
//! file's name. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_chat::TranscriptView;
use claudius_chat::cards::FileLink;
use claudius_chat::fixture::{DEMO_START_MS, EventLine, FixtureTranscripts};
use claudius_chat::script::Script;
use claudius_chat::view::{Fetched, ImageLoader};
use claudius_gpui_theme::ThemeName;
use futures::channel::oneshot;
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

const URL: &str = "/api/workspaces/ws1/files?path=art%2Fa%20b%23.png&serve=1";
const NAME: &str = "a b#.png";

fn png(side: u32) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::GrayImage::new(side, side)
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..4 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

type Asked = Arc<Mutex<Vec<(String, Option<oneshot::Sender<Option<Fetched>>>)>>>;

/// A loader whose answers the test gives, in its own order.
fn loader() -> (ImageLoader, Asked) {
    let asked: Asked = Arc::default();
    let log = asked.clone();
    let loader: ImageLoader = Arc::new(move |url: &str| {
        let (tx, rx) = oneshot::channel();
        log.lock().unwrap().push((url.to_owned(), Some(tx)));
        rx
    });
    (loader, asked)
}

fn answer(asked: &Asked, at: usize, body: Option<Vec<u8>>, cx: &mut VisualTestContext) {
    let tx = asked.lock().unwrap()[at]
        .1
        .take()
        .expect("not answered yet");
    let _ = tx.send(body.map(|body| Fetched {
        content_type: Some("image/png".into()),
        body,
    }));
    settle(cx);
}

fn urls(asked: &Asked) -> Vec<String> {
    asked.lock().unwrap().iter().map(|a| a.0.clone()).collect()
}

/// A Write of the picture under `cwd`, and a second one held back.
fn lines(cwd: &str) -> (Vec<EventLine>, Vec<EventLine>) {
    let mut s = Script::new("one", DEMO_START_MS);
    s.ready().replay_done().user("Draw it.");
    let input = json!({"file_path": format!("{cwd}/art/{NAME}"), "content": ""});
    s.tool("msg_1", "toolu_1", "Write", input.clone());
    s.tool_result("toolu_1", "ok", false);
    let first = s.take();
    s.tool("msg_2", "toolu_2", "Write", input);
    s.tool_result("toolu_2", "ok", false);
    (first, s.lines())
}

struct Ui<'a> {
    src: Arc<FixtureTranscripts>,
    view: Entity<TranscriptView>,
    cx: &'a mut VisualTestContext,
}

fn open<'a>(app: &'a mut TestAppContext, cwd: &str, loader: ImageLoader) -> Ui<'a> {
    let (history, held) = lines(cwd);
    let src = FixtureTranscripts::new();
    src.insert_streaming("one", &history, held);
    let src = Arc::new(src);
    let mut view = None;
    let source: Arc<dyn claudius_chat::TranscriptSource> = src.clone();
    let (_, cx) = app.add_window_view(|window, cx| {
        let v = cx.new(|cx| {
            let mut v = TranscriptView::new(source, "one", ThemeName::Light, cx);
            v.set_file_link(
                Some(FileLink {
                    workspace_id: "ws1".into(),
                    cwd: cwd.into(),
                }),
                cx,
            );
            v.set_image_loader(Some(loader), cx);
            v
        });
        view = Some(v.clone());
        gpui_kit::base::Root::new(v, window, cx)
    });
    cx.simulate_resize(size(px(1000.), px(1600.)));
    settle(cx);
    Ui {
        src,
        view: view.unwrap(),
        cx,
    }
}

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Light, cx);
    });
    cx
}

/// The last card's picture's height.
fn height(cx: &mut VisualTestContext) -> f32 {
    cx.debug_bounds("file-preview-image")
        .map_or(0., |b| f32::from(b.size.height))
}

#[test]
fn a_cards_picture_comes_from_the_server_not_this_disk() {
    // The same path exists on this computer, with another picture.
    let dir = std::env::temp_dir().join(format!("gf285-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("art")).unwrap();
    std::fs::write(dir.join("art").join(NAME), png(90)).unwrap();
    let (loader, asked) = loader();
    let mut app = app();
    let ui = open(&mut app, dir.to_str().unwrap(), loader);
    assert_eq!(urls(&asked), [URL]);
    answer(&asked, 0, Some(png(40)), ui.cx);
    assert_eq!(height(ui.cx), 40.);

    // The zoom shows the same bytes, and asks for nothing more.
    let zoom = ui.cx.debug_bounds("file-preview-zoom").unwrap().center();
    ui.cx.simulate_click(zoom, Modifiers::default());
    settle(ui.cx);
    let shown = ui.cx.debug_bounds("transcript-lightbox-image").unwrap();
    assert_eq!(f32::from(shown.size.height), 40.);
    assert_eq!(urls(&asked).len(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A 400 by 300 photo that its EXIF turns by a quarter (orientation 6).
fn turned_photo() -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(400, 300)
        .write_to(&mut out, image::ImageFormat::Jpeg)
        .unwrap();
    let mut photo = out.into_inner();
    let mut exif = b"\xff\xe1\0\x22Exif\0\0MM\0\x2a\0\0\0\x08".to_vec();
    exif.extend(b"\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0");
    photo.splice(2..2, exif);
    photo
}

/// GF906: a browser lays such a photo out upright.
#[test]
fn a_photo_turned_by_its_metadata_has_an_upright_box() {
    let (loader, asked) = loader();
    let mut app = app();
    let ui = open(&mut app, "/nowhere", loader);
    answer(&asked, 0, Some(turned_photo()), ui.cx);
    let upright = |b: gpui::Bounds<gpui::Pixels>| {
        let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
        assert!((w / h - 0.75).abs() < 0.01, "{w} by {h}");
    };
    upright(ui.cx.debug_bounds("file-preview-image").unwrap());
    let zoom = ui.cx.debug_bounds("file-preview-zoom").unwrap().center();
    ui.cx.simulate_click(zoom, Modifiers::default());
    settle(ui.cx);
    let shown = ui.cx.debug_bounds("transcript-lightbox-image").unwrap();
    upright(shown);
    assert_eq!(f32::from(shown.size.height), 400.);
}

#[test]
fn an_image_edited_again_shows_the_current_picture() {
    let (loader, asked) = loader();
    let mut app = app();
    let ui = open(&mut app, "/nowhere", loader);
    answer(&asked, 0, Some(png(40)), ui.cx);
    assert_eq!(height(ui.cx), 40.);
    while ui.src.advance("one") {}
    settle(ui.cx);
    // The second card asks again; the last picture stays until it lands.
    assert_eq!(urls(&asked), [URL, URL]);
    assert_eq!(height(ui.cx), 40.);
    answer(&asked, 1, Some(png(70)), ui.cx);
    assert_eq!(height(ui.cx), 70.);
    // Drawn again, nothing is asked for again.
    settle(ui.cx);
    assert_eq!(urls(&asked).len(), 2);
}

#[test]
fn a_late_answer_doesnt_replace_a_newer_picture() {
    let (loader, asked) = loader();
    let mut app = app();
    let ui = open(&mut app, "/nowhere", loader);
    while ui.src.advance("one") {}
    settle(ui.cx);
    assert_eq!(urls(&asked), [URL, URL]);
    answer(&asked, 1, Some(png(70)), ui.cx);
    answer(&asked, 0, Some(png(40)), ui.cx);
    assert_eq!(height(ui.cx), 70.);
}

#[test]
fn a_picture_that_cant_be_had_shows_the_files_name() {
    let (loader, asked) = loader();
    let mut app = app();
    let ui = open(&mut app, "/nowhere", loader);
    answer(&asked, 0, None, ui.cx);
    assert!(ui.cx.debug_bounds("file-preview-broken").is_some());
    let zoom = ui.cx.debug_bounds("file-preview-zoom").unwrap().center();
    ui.cx.simulate_click(zoom, Modifiers::default());
    settle(ui.cx);
    let label = ui.cx.update(|_, cx| ui.view.read(cx).lightbox());
    assert_eq!(label.as_deref(), Some(NAME));
}
