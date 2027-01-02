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

#[path = "support/big_copies.rs"]
mod big_copies;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use claudius_chat::source::TranscriptChange;
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::queue::SendOpts;
use claudius_client::state::ChatState;
use claudius_client::{AttachedImage, DisplayMessage, Role};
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
    assert_eq!(imgs[0].data.as_ref(), PNG_B64);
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

/// `cc-parity-2.1.326-cleared-draft-paste`: Up after Esc Esc brings back
/// the paste as pasted and the image without an ordinal clash.
#[test]
fn a_cleared_draft_comes_back_with_its_paste_and_image() {
    use claudius_a11y::probe;
    use claudius_composer::view::images_caption;
    probe::enable();
    let dir = Scratch::new("cleared");
    let t = Target::new(&dir.0);
    let mut app = app();
    let (view, cx) = open(&mut app, &t);
    let image = || ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Png, png()));
    // The X of chip `i`, by its accessible name (the spec's `getByTitle`).
    let remove = |cx: &mut VisualTestContext, i: usize| {
        cx.update(|window, _| probe::find(window, &format!("composer-image-remove-{i}")))
            .and_then(|n| n.name().map(str::to_owned))
    };
    let ordinals = |view: &Entity<ComposerView>, cx: &mut VisualTestContext| {
        images(view, cx)
            .iter()
            .map(|i| i.ordinal)
            .collect::<Vec<_>>()
    };

    cx.simulate_input("Review these logs: ");
    settle(cx);
    // More than two line breaks: a large paste, marked as `inline_pastes`.
    let pasted = [
        "2026-11-16T09:00:01Z INFO  worker started",
        "2026-11-16T09:00:02Z WARN  queue depth 412",
        "2026-11-16T09:00:03Z ERROR job 7731 timed out",
        "2026-11-16T09:00:04Z INFO  retrying job 7731",
    ]
    .join("\n");
    paste(cx, ClipboardItem::new_string(pasted.clone()));
    assert_eq!(box_text(&view, cx), format!("Review these logs: {pasted}"));
    paste(cx, image());
    let drafted = format!("Review these logs: {pasted}[Image #1] ");
    assert_eq!(box_text(&view, cx), drafted);
    assert_eq!(remove(cx, 0).as_deref(), Some("Remove [Image #1]"));

    // :132-136: Esc Esc wipes the box and the chip.
    cx.simulate_keystrokes("escape escape");
    settle(cx);
    assert_eq!(box_text(&view, cx), "");
    assert_eq!(editor_text(&view, cx), "");
    assert!(images(&view, cx).is_empty());
    assert!(cx.debug_bounds("composer-images").is_none());
    assert_eq!(remove(cx, 0), None);

    // :138-142: Up on the empty box restores the text and the image.
    cx.simulate_keystrokes("up");
    settle(cx);
    assert_eq!(box_text(&view, cx), drafted);
    assert_eq!(editor_text(&view, cx), drafted);
    assert_eq!(ordinals(&view, cx), [1.0]);
    assert!(cx.debug_bounds("composer-image-0").is_some());
    assert_eq!(remove(cx, 0).as_deref(), Some("Remove [Image #1]"));
    assert!(cx.debug_bounds("composer-images-count").is_some());
    assert_eq!(images_caption(1), "1 image attached");

    // :144-149: a new attach after the restore is #2, not a second #1.
    paste(cx, image());
    assert_eq!(box_text(&view, cx), format!("{drafted}[Image #2] "));
    assert_eq!(ordinals(&view, cx), [1.0, 2.0]);
    assert_eq!(remove(cx, 0).as_deref(), Some("Remove [Image #1]"));
    assert_eq!(remove(cx, 1).as_deref(), Some("Remove [Image #2]"));
    assert_eq!(remove(cx, 2), None);
    assert!(cx.debug_bounds("composer-images-count").is_some());
    assert_eq!(images_caption(2), "2 images attached");

    // :154-159: the restored paste still goes out marked as pasted, with
    // both images.
    cx.simulate_keystrokes("enter");
    settle(cx);
    let sends = t.sends();
    assert_eq!(sends.len(), 1);
    assert_eq!(sends[0].0, format!("{drafted}[Image #2]"), "trimmed");
    assert_eq!(sends[0].2.inline_pastes, vec![pasted]);
    assert_eq!(sends[0].1.len(), 2);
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
    assert_eq!(sends[0].1[0].data.as_ref(), PNG_B64);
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

/// GF202: the dialog doesn't block the window.
#[test]
fn files_chosen_for_one_chat_dont_go_to_another() {
    let dir = Scratch::new("other-chat");
    let shot = dir.file("shot.png", &png());
    let t = Target::new(&dir.0);
    let mut app = app();
    let (view, cx) = open(&mut app, &t);
    click(cx, "composer-attach");
    cx.update(|window, cx| view.update(cx, |v, cx| v.set_session(Some("s2"), window, cx)));
    settle(cx);
    cx.simulate_path_prompt_response(move |_| Some(vec![shot]));
    settle(cx);
    assert!(images(&view, cx).is_empty());
    assert_eq!(box_text(&view, cx), "");
    assert!(toast(&view, cx).is_some_and(|t| t.contains("another chat")));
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
    // Another tab, or another page, closes it too (GF640).
    let here = cx.read(|cx| view.read(cx).model().session_id().map(str::to_owned));
    open_one(cx);
    cx.update(|window, cx| view.update(cx, |v, cx| v.set_session(Some("other"), window, cx)));
    settle(cx);
    assert!(cx.debug_bounds("composer-lightbox").is_none());
    cx.update(|window, cx| view.update(cx, |v, cx| v.set_session(here.as_deref(), window, cx)));
    settle(cx);
    assert!(cx.debug_bounds("composer-lightbox").is_none());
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

/// U22g2: the X sits over the thumbnail's corner (`-right-1.5 -top-1.5`,
/// PromptInput.tsx:1992), so its middle is inside the thumbnail. A click
/// there is the X's alone: the image goes, no lightbox opens, and the focus
/// stays in the box instead of going to the lightbox's handle.
#[test]
fn the_chips_x_does_not_click_the_thumbnail_under_it() {
    let dir = Scratch::new("xonly");
    let t = Target::new(&dir.0);
    let mut app = app();
    let (view, cx) = open(&mut app, &t);
    for _ in 0..2 {
        paste(
            cx,
            ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Png, png())),
        );
    }
    let kept = images(&view, cx)[1].id.clone();
    let in_box = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| gpui::Focusable::focus_handle(view.read(cx), cx).is_focused(window))
    };
    assert!(in_box(cx), "an attached image focuses the box");
    // The X's middle is over the thumbnail: the case the task is about.
    let x = cx.debug_bounds("composer-image-remove-0").expect("drawn");
    let thumb = cx.debug_bounds("composer-image-zoom-0").expect("drawn");
    assert!(thumb.contains(&x.center()), "{x:?} over {thumb:?}");
    // A press on it, before the release: nothing opened.
    cx.simulate_mouse_down(x.center(), gpui::MouseButton::Left, Modifiers::default());
    settle(cx);
    cx.simulate_mouse_up(x.center(), gpui::MouseButton::Left, Modifiers::default());
    settle(cx);
    assert_eq!(
        images(&view, cx)
            .iter()
            .map(|i| i.id.clone())
            .collect::<Vec<_>>(),
        [kept],
        "the X removed its image"
    );
    assert_eq!(
        cx.update(|_, cx| view.read(cx).lightbox().map(str::to_owned)),
        None,
        "no lightbox"
    );
    assert!(cx.debug_bounds("composer-lightbox").is_none());
    assert!(
        !cx.update(|window, cx| view.read(cx).lightbox_focus().is_focused(window)),
        "the lightbox's handle did not take the focus"
    );
    assert!(in_box(cx), "the focus stays in the box");
    // The thumbnail itself still opens the lightbox, clear of the X.
    let thumb = cx.debug_bounds("composer-image-zoom-0").expect("drawn");
    cx.simulate_click(
        gpui::point(thumb.left() + px(8.), thumb.bottom() - px(8.)),
        Modifiers::default(),
    );
    settle(cx);
    assert!(cx.debug_bounds("composer-lightbox").is_some());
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

/// cc-parity-2.1.280-invisible-unicode-paste :51-97: the spec's paste (a
/// zero-width space and an RTL override in visible text) lands cleaned,
/// the footer notice counts both, and it clears on its own.
#[test]
fn cc_2_1_280_the_spec_s_paste_lands_cleaned_with_a_transient_notice() {
    let dir = Scratch::new("hidden-2-1-280");
    let t = Target::new(&dir.0);
    let mut app = app();
    let (view, cx) = open(&mut app, &t);
    let notice = |view: &Entity<ComposerView>, cx: &mut VisualTestContext| {
        cx.update(|_, cx| view.read(cx).model().invisible_notice().map(str::to_owned))
    };
    assert!(cx.debug_bounds("composer-invisible-notice").is_none());
    paste(
        cx,
        ClipboardItem::new_string("hidden\u{200b}message\u{202e}test".into()),
    );
    // :84-87.
    assert!(cx.debug_bounds("composer-invisible-notice").is_some());
    assert_eq!(
        notice(&view, cx).as_deref(),
        Some("Removed 2 hidden characters")
    );
    assert_eq!(editor_text(&view, cx), "hiddenmessagetest");
    assert_eq!(box_text(&view, cx), "hiddenmessagetest");
    // :95-97: transient (`NOTICE_MS`), then gone.
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(3_900));
    settle(cx);
    assert!(cx.debug_bounds("composer-invisible-notice").is_some());
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    settle(cx);
    assert!(cx.debug_bounds("composer-invisible-notice").is_none());
    assert_eq!(notice(&view, cx), None);
    assert_eq!(editor_text(&view, cx), "hiddenmessagetest");
}

/// GP36: a reply's snapshots leave the sent prompts and their pictures where
/// they are; only a recall copies them.
#[test]
fn a_replys_snapshots_dont_copy_the_sent_pictures() {
    let dir = Scratch::new("sent");
    let t = Target::new(&dir.0);
    let mut app = app();
    let (view, cx) = open(&mut app, &t);
    for i in 0..40 {
        let text = json!({"kind": "text", "text": format!("look {i} [Image #1]")});
        let text = serde_json::from_value(text).unwrap();
        let mut m = DisplayMessage::new(format!("u{i}"), Role::User, vec![text]);
        m.images = Some(vec![AttachedImage {
            id: format!("img{i}"),
            ordinal: 1.,
            data: PNG_B64.repeat(20_000).into(),
            media_type: "image/png".into(),
        }]);
        t.state.lock().unwrap().messages.push(Arc::new(m));
    }
    let begun = std::time::Instant::now();
    for _ in 0..100 {
        for feed in t.feed.lock().unwrap().iter() {
            let session_id = S1.into();
            feed.unbounded_send(TranscriptChange { session_id })
                .unwrap();
        }
        cx.run_until_parked();
        let held = cx.update(|_, cx| view.read(cx).session().sent.len());
        assert_eq!(held, 0, "the box holds a copy of the prompts");
    }
    eprintln!("100 snapshots: {:?}", begun.elapsed());
    cx.simulate_keystrokes("cmd-up");
    settle(cx);
    assert_eq!(box_text(&view, cx), "look 39 [Image #1]");
    assert_eq!(images(&view, cx)[0].data.len(), PNG_B64.len() * 20_000);
}

/// GF916: ten draws and ten letters with five pictures of 10 MB attached copy
/// none of them.
#[test]
fn drawing_and_typing_dont_copy_the_attached_pictures() {
    const SIZE: usize = 10 * 1024 * 1024;
    let dir = Scratch::new("big");
    let t = Target::new(&dir.0);
    let mut app = app();
    let (view, cx) = open(&mut app, &t);
    let mut bytes = png();
    bytes.resize(SIZE, 0);
    let files = (0..5)
        .map(|i| dir.file(&format!("{i}.png"), &bytes))
        .collect();
    drop_files(cx, files);
    assert_eq!(images(&view, cx).len(), 5);
    let draws = big_copies::of_at_least(SIZE, || {
        for _ in 0..10 {
            cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
    });
    let letters = big_copies::of_at_least(SIZE, || {
        for _ in 0..10 {
            cx.simulate_keystrokes("a");
        }
    });
    assert!(box_text(&view, cx).contains("aaaaaaaaaa"));
    assert_eq!((draws, letters), (0, 0), "copies of a picture");
}

/// GF75: the `!` branch of `ingestFiles` puts the focus in the box.
#[test]
fn a_file_dropped_into_a_bash_command_focuses_the_box() {
    let dir = Scratch::new("bash-drop");
    let notes = dir.file("notes.txt", b"hello");
    let t = Target::new(&dir.0);
    let mut app = app();
    let (view, cx) = open(&mut app, &t);
    cx.simulate_keystrokes("! c a t");
    settle(cx);
    cx.update(|window, cx| window.blur(cx));
    // The pointer comes back from the Finder: after a key, GPUI takes a drop
    // only once the pointer has moved.
    cx.simulate_mouse_move(gpui::point(px(1.), px(1.)), None, Modifiers::default());
    drop_files(cx, vec![notes]);
    assert_eq!(box_text(&view, cx), "!cat notes.txt ");
    cx.simulate_keystrokes("x");
    settle(cx);
    assert_eq!(box_text(&view, cx), "!cat notes.txt x");
}
