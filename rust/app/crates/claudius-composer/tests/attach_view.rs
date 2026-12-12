//! The composer's attachments (U07c) in a headless GPUI window: a
//! clipboard image pasted with Cmd+V becomes a chip and its `[Image #1] `
//! token, and the chip's X removes both; copied files paste as files; a
//! large text paste is marked and goes out as `inlinePastes`; a paste
//! holding hidden characters lands cleaned with the notice; files dropped
//! on the composer attach (images inline, others as `@path`, an oversized
//! image named in the toast); the paperclip opens the platform's open
//! dialog and attaches the pick (cancelling attaches nothing); the image
//! goes out with the send. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use claudius_chat::source::TranscriptChange;
use claudius_client::AttachedImage;
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::queue::SendOpts;
use claudius_client::state::ChatState;
use claudius_composer::intake::{self, PasteRange};
use claudius_composer::{ComposerTarget, ComposerView, SessionCall};
use claudius_gpui_theme::ThemeName;
use futures::channel::{mpsc, oneshot};
use gpui::{
    ClipboardItem, Entity, ExternalPaths, FileDropEvent, Image, ImageFormat, Modifiers,
    TestAppContext, TestDispatcher, VisualTestContext, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

const S1: &str = "attach-s1";

/// A 1x1 PNG.
pub const PNG_B64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";

fn png() -> Vec<u8> {
    intake::base64_decode(PNG_B64).expect("the PNG decodes")
}

struct Target {
    state: Mutex<ChatState>,
    calls: Mutex<Vec<SessionCall>>,
    feed: Mutex<Vec<mpsc::UnboundedSender<TranscriptChange>>>,
}

impl Target {
    fn new(cwd: &Path) -> Arc<Target> {
        let mut s = ChatState::new("tab");
        s.session_id = Some(S1.into());
        s.ready = true;
        s.cwd = json!(cwd.to_string_lossy());
        Arc::new(Target {
            state: Mutex::new(s),
            calls: Mutex::new(Vec::new()),
            feed: Mutex::new(Vec::new()),
        })
    }

    fn sends(&self) -> Vec<(String, Vec<AttachedImage>, SendOpts)> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter_map(|c| match c {
                SessionCall::Send { text, images, opts } => {
                    Some((text.clone(), images.clone(), opts.clone()))
                }
                _ => None,
            })
            .collect()
    }
}

impl ComposerTarget for Target {
    fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        let s = self.state.lock().unwrap();
        if s.session_id.as_deref() != Some(session_id) {
            return false;
        }
        f(&s);
        true
    }

    fn subscribe(&self) -> mpsc::UnboundedReceiver<TranscriptChange> {
        let (tx, rx) = mpsc::unbounded();
        self.feed.lock().unwrap().push(tx);
        rx
    }

    fn call(&self, _session_id: &str, call: SessionCall) -> oneshot::Receiver<Value> {
        self.calls.lock().unwrap().push(call.clone());
        let (tx, rx) = oneshot::channel();
        if matches!(call, SessionCall::Send { .. }) {
            let _ = tx.send(json!({"ok": true}));
        }
        rx
    }

    fn fetch(&self, req: FetchRequest) -> oneshot::Receiver<FetchOutcome> {
        let body = if req.url.ends_with("/prompt-color") {
            "{\"color\":null}"
        } else if req.url.ends_with("/commands") {
            "{\"commands\":[]}"
        } else {
            "{}"
        };
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(FetchOutcome::Response {
            status: 200,
            body: body.into(),
        });
        rx
    }
}

/// A scratch dir under the test's target dir (not /tmp), removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("attach-view-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let p = self.0.join(name);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&p, bytes).unwrap();
        p
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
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
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    cx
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

fn open<'a>(
    app: &'a mut TestAppContext,
    target: &Arc<Target>,
) -> (Entity<ComposerView>, &'a mut VisualTestContext) {
    let t: Arc<dyn ComposerTarget> = target.clone();
    let (view, cx) =
        app.add_window_view(|window, cx| ComposerView::new(t, ThemeName::Dark, window, cx));
    cx.simulate_resize(size(px(900.), px(600.)));
    view.update_in(cx, |v, window, cx| v.set_session(Some(S1), window, cx));
    settle(cx);
    (view, cx)
}

fn box_text(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| view.read(cx).model().value().to_owned())
}

fn editor_text(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| view.read(cx).editor().read(cx).value().to_string())
}

fn images(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> Vec<AttachedImage> {
    cx.update(|_, cx| view.read(cx).model().images().to_vec())
}

fn toast(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, cx| view.read(cx).toast().map(str::to_owned))
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is on screen"));
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

fn paste(cx: &mut VisualTestContext, item: ClipboardItem) {
    cx.write_to_clipboard(item);
    cx.simulate_keystrokes("cmd-v");
    settle(cx);
}

fn drop_files(cx: &mut VisualTestContext, paths: Vec<PathBuf>) {
    let at = cx
        .debug_bounds("composer-frame")
        .expect("the frame is on screen")
        .center();
    cx.simulate_event(FileDropEvent::Entered {
        position: at,
        paths: ExternalPaths(paths.into()),
    });
    cx.simulate_event(FileDropEvent::Pending { position: at });
    cx.simulate_event(FileDropEvent::Submit { position: at });
    settle(cx);
}

#[test]
fn a_pasted_clipboard_image_becomes_a_chip_and_its_x_removes_it() {
    let dir = Scratch::new("clip");
    let t = Target::new(&dir.0);
    let mut app = app();
    let (view, cx) = open(&mut app, &t);
    cx.simulate_input("look ");
    settle(cx);
    paste(
        cx,
        ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Png, png())),
    );
    assert_eq!(box_text(&view, cx), "look [Image #1] ");
    assert_eq!(editor_text(&view, cx), "look [Image #1] ");
    let imgs = images(&view, cx);
    assert_eq!(imgs.len(), 1);
    assert_eq!(imgs[0].media_type, "image/png");
    assert_eq!(imgs[0].data, PNG_B64);
    assert!(cx.debug_bounds("composer-images").is_some());
    assert!(cx.debug_bounds("composer-image-0").is_some());
    assert!(cx.debug_bounds("composer-images-count").is_some());
    click(cx, "composer-image-remove-0");
    assert!(images(&view, cx).is_empty());
    assert_eq!(box_text(&view, cx), "look ");
    assert_eq!(editor_text(&view, cx), "look ");
    assert!(cx.debug_bounds("composer-images").is_none());
}

#[test]
fn copied_files_paste_as_files() {
    let dir = Scratch::new("copied");
    let shot = dir.file("shot.png", &png());
    let notes = dir.file("docs/notes.txt", b"hello");
    let t = Target::new(&dir.0);
    let mut app = app();
    let (view, cx) = open(&mut app, &t);
    paste(
        cx,
        ClipboardItem {
            entries: vec![gpui::ClipboardEntry::ExternalPaths(ExternalPaths(
                vec![shot, notes].into(),
            ))],
        },
    );
    assert_eq!(box_text(&view, cx), "[Image #1] @docs/notes.txt ");
    assert_eq!(images(&view, cx).len(), 1);
}

#[test]
fn a_large_text_paste_goes_out_as_an_inline_paste() {
    let dir = Scratch::new("large");
    let t = Target::new(&dir.0);
    let mut app = app();
    let (view, cx) = open(&mut app, &t);
    cx.simulate_input("fix: ");
    settle(cx);
    let big = "fn a() {}\nfn b() {}\nfn c() {}\nfn d() {}";
    paste(cx, ClipboardItem::new_string(big.into()));
    assert_eq!(box_text(&view, cx), format!("fix: {big}"));
    let ranges = cx.update(|_, cx| view.read(cx).model().paste_ranges().to_vec());
    assert_eq!(
        ranges,
        vec![PasteRange {
            start: 5,
            end: 5 + big.len()
        }]
    );
    cx.simulate_keystrokes("enter");
    settle(cx);
    let sends = t.sends();
    assert_eq!(sends.len(), 1);
    assert_eq!(sends[0].0, format!("fix: {big}"));
    assert_eq!(sends[0].2.inline_pastes, vec![big.to_owned()]);
}

#[test]
fn a_crlf_paste_with_hidden_characters_lands_cleaned() {
    let dir = Scratch::new("hidden");
    let t = Target::new(&dir.0);
    let mut app = app();
    let (view, cx) = open(&mut app, &t);
    paste(cx, ClipboardItem::new_string("a\u{200b}b\r\nc".into()));
    assert_eq!(editor_text(&view, cx), "ab\nc");
    assert_eq!(box_text(&view, cx), "ab\nc");
    let notice = cx.update(|_, cx| view.read(cx).model().invisible_notice().map(str::to_owned));
    assert_eq!(notice.as_deref(), Some("Removed 1 hidden character"));
}

#[test]
fn dropped_files_attach_images_inline_and_others_as_mentions() {
    let dir = Scratch::new("drop");
    let shot = dir.file("shot.png", &png());
    let notes = dir.file("notes.txt", b"hello");
    let t = Target::new(&dir.0);
    let mut app = app();
    let (view, cx) = open(&mut app, &t);
    drop_files(cx, vec![shot, notes]);
    assert_eq!(box_text(&view, cx), "[Image #1] @notes.txt ");
    assert_eq!(editor_text(&view, cx), "[Image #1] @notes.txt ");
    assert_eq!(images(&view, cx).len(), 1);
    cx.simulate_keystrokes("enter");
    settle(cx);
    let sends = t.sends();
    assert_eq!(sends.len(), 1);
    assert_eq!(sends[0].0, "[Image #1] @notes.txt");
    assert_eq!(sends[0].1.len(), 1);
    assert_eq!(sends[0].1[0].data, PNG_B64);
    assert_eq!(sends[0].1[0].ordinal, 1.0);
    assert!(images(&view, cx).is_empty());
}

#[test]
fn an_oversized_dropped_image_is_named_in_the_toast() {
    let dir = Scratch::new("huge");
    let huge = dir.0.join("huge.png");
    let f = std::fs::File::create(&huge).unwrap();
    f.set_len(intake::MAX_IMAGE_BYTES + 1).unwrap();
    drop(f);
    let t = Target::new(&dir.0);
    let mut app = app();
    let (view, cx) = open(&mut app, &t);
    drop_files(cx, vec![huge]);
    assert!(images(&view, cx).is_empty());
    assert_eq!(box_text(&view, cx), "");
    assert_eq!(
        toast(&view, cx).as_deref(),
        Some("\u{201c}huge.png\u{201d} is too large to attach (max 20 MB).")
    );
}

#[test]
fn the_paperclip_opens_the_dialog_and_attaches_the_pick() {
    let dir = Scratch::new("pick");
    let shot = dir.file("shot.png", &png());
    let t = Target::new(&dir.0);
    let mut app = app();
    let (view, cx) = open(&mut app, &t);
    click(cx, "composer-attach");
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|opts| {
        assert!(opts.files && opts.multiple && !opts.directories);
        None
    });
    settle(cx);
    assert!(
        images(&view, cx).is_empty(),
        "a cancelled pick attaches nothing"
    );
    click(cx, "composer-attach");
    cx.simulate_path_prompt_response(move |_| Some(vec![shot]));
    settle(cx);
    assert_eq!(images(&view, cx).len(), 1);
    assert_eq!(box_text(&view, cx), "[Image #1] ");
}

#[test]
fn only_the_wide_drop_target_shows_the_drop_overlay() {
    // `wideDropTarget` (U07c4): without it the composer is its own drop
    // target and the chat's overlay never shows; with it a file drag the
    // container found shows "Drop files to attach" while the drag lasts.
    let dir = Scratch::new("wide");
    let t = Target::new(&dir.0);
    let mut app = app();
    let (view, cx) = open(&mut app, &t);
    let drag = |view: &Entity<ComposerView>, cx: &mut VisualTestContext| {
        view.update(cx, |v, _| {
            v.wide_drag_moved();
            v.wide_drag_over_container();
            v.wide_drag_settle();
        });
        cx.update(|_, cx| {
            let v = view.read(cx);
            (v.wide_drag_over(), v.drop_overlay(true).is_some())
        })
    };
    assert_eq!(drag(&view, cx), (false, false));
    view.update(cx, |v, _| v.set_wide_drop_target(true));
    assert_eq!(drag(&view, cx), (true, true));
    // No drag in flight (a drop ended it): no overlay.
    assert!(cx.update(|_, cx| view.read(cx).drop_overlay(false).is_none()));
}

#[test]
fn no_mic_button_until_voice_lands() {
    let dir = Scratch::new("mic");
    let t = Target::new(&dir.0);
    let mut app = app();
    let (_view, cx) = open(&mut app, &t);
    assert!(cx.debug_bounds("composer-mic").is_none());
    assert!(cx.debug_bounds("composer-attach").is_some());
}

#[test]
fn a_paste_into_a_disabled_box_attaches_nothing() {
    let dir = Scratch::new("disabled");
    let t = Target::new(&dir.0);
    t.state.lock().unwrap().ready = false;
    let mut app = app();
    let (view, cx) = open(&mut app, &t);
    let item = ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Png, png()));
    paste(cx, item.clone());
    // Nor a paste the hook is handed (a menu's Paste).
    let taken = view.update_in(cx, |v, window, cx| v.paste(&item, window, cx));
    settle(cx);
    assert!(!taken);
    assert!(images(&view, cx).is_empty());
    assert_eq!(box_text(&view, cx), "");
}

#[test]
fn a_chip_click_opens_the_lightbox_and_escape_the_x_or_outside_closes_it() {
    let dir = Scratch::new("zoom");
    let t = Target::new(&dir.0);
    let mut app = app();
    let (view, cx) = open(&mut app, &t);
    paste(
        cx,
        ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Png, png())),
    );
    let id = images(&view, cx)[0].id.clone();
    let open_one = |cx: &mut VisualTestContext| {
        click(cx, "composer-image-zoom-0");
        assert!(cx.debug_bounds("composer-lightbox").is_some());
    };
    open_one(cx);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).lightbox().map(str::to_owned)),
        Some(id)
    );
    // Escape closes it, and leaves the box alone.
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert!(cx.debug_bounds("composer-lightbox").is_none());
    assert_eq!(box_text(&view, cx), "[Image #1] ");
    // The X.
    open_one(cx);
    click(cx, "composer-lightbox-close");
    assert!(cx.debug_bounds("composer-lightbox").is_none());
    // A click on the picture keeps it; one outside it closes it.
    open_one(cx);
    click(cx, "composer-lightbox-image");
    assert!(cx.debug_bounds("composer-lightbox").is_some());
    let b = cx.debug_bounds("composer-lightbox").unwrap();
    cx.simulate_click(
        gpui::point(b.origin.x + px(40.), b.origin.y + b.size.height - px(40.)),
        Modifiers::default(),
    );
    settle(cx);
    assert!(cx.debug_bounds("composer-lightbox").is_none());
    assert_eq!(images(&view, cx).len(), 1, "closing removes nothing");
}

#[test]
fn removing_the_zoomed_image_closes_the_lightbox() {
    let dir = Scratch::new("zoomgone");
    let t = Target::new(&dir.0);
    let mut app = app();
    let (view, cx) = open(&mut app, &t);
    paste(
        cx,
        ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Png, png())),
    );
    click(cx, "composer-image-zoom-0");
    let id = images(&view, cx)[0].id.clone();
    view.update_in(cx, |v, window, cx| v.remove_image(&id, window, cx));
    settle(cx);
    assert!(cx.debug_bounds("composer-lightbox").is_none());
    assert_eq!(
        cx.update(|_, cx| view.read(cx).lightbox().map(str::to_owned)),
        None
    );
}

#[test]
fn an_image_chips_buttons_are_named_by_their_titles() {
    // U22g: the thumbnail and its X are image / icon buttons named by
    // their `title`s (PromptInput.tsx:1979, :1992).
    use claudius_a11y::{Role, probe};
    probe::enable();
    let dir = Scratch::new("a11y");
    let t = Target::new(&dir.0);
    let mut app = app();
    let (view, cx) = open(&mut app, &t);
    paste(
        cx,
        ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Png, png())),
    );
    paste(
        cx,
        ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Png, png())),
    );
    assert_eq!(images(&view, cx).len(), 2);
    for (i, ordinal) in [(0, 1), (1, 2)] {
        let zoom = cx
            .update(|window, _| probe::find(window, &format!("composer-image-zoom-{i}")))
            .expect("the thumbnail is probed");
        assert_eq!(zoom.role(), Some(Role::Button));
        assert_eq!(
            zoom.name(),
            Some(format!("Click to zoom \u{b7} [Image #{ordinal}]").as_str())
        );
        assert!(zoom.focusable() && zoom.clickable() && zoom.in_tree());
        let remove = cx
            .update(|window, _| probe::find(window, &format!("composer-image-remove-{i}")))
            .expect("the X is probed");
        assert_eq!(remove.role(), Some(Role::Button));
        assert_eq!(
            remove.name(),
            Some(format!("Remove [Image #{ordinal}]").as_str())
        );
        assert!(remove.focusable() && remove.clickable() && remove.in_tree());
    }
    // A press on a thumbnail leaves the focus in the box (released
    // elsewhere: no zoom).
    let at = cx.debug_bounds("composer-image-zoom-1").expect("drawn");
    cx.simulate_mouse_down(
        gpui::point(at.left() + gpui::px(3.), at.bottom() - gpui::px(3.)),
        gpui::MouseButton::Left,
        Modifiers::default(),
    );
    settle(cx);
    assert!(
        cx.update(|window, cx| {
            gpui::Focusable::focus_handle(view.read(cx), cx).is_focused(window)
        }),
        "the box keeps the focus"
    );
    cx.simulate_mouse_up(
        gpui::point(gpui::px(1.), gpui::px(1.)),
        gpui::MouseButton::Left,
        Modifiers::default(),
    );
    settle(cx);
    click(cx, "composer-image-remove-0");
    assert_eq!(images(&view, cx).len(), 1);
}
