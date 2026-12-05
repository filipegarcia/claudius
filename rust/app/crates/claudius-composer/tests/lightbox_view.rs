//! One lightbox for the transcript and the composer (U05n), headless
//! (`TestAppContext`, CoreText): a prompt's thumbnail and the composer's
//! chip, holding the same picture, open the same element
//! (`ImageLightbox`, ImageLightbox.tsx:33, as `UserMessage.tsx:325` and
//! `PromptInput.tsx:2006` both mount it): same parts in the same places;
//! Escape, the X and a click outside the picture close either, a click on
//! the picture keeps it; the opening click takes the window's focus (the
//! TS's clicked `<button>`, inside the window's tree), so Escape doesn't
//! reach the box; the Escape that closes a lightbox goes no further, any
//! other goes on to the window; Escape closes only the lightbox of the
//! window it was pressed in. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_chat::TranscriptView;
use claudius_chat::fixture::{DEMO_START_MS, FixtureTranscripts};
use claudius_chat::script::{self, Script};
use claudius_composer::fixture::FixtureComposer;
use claudius_composer::intake;
use claudius_composer::{ComposerTarget, ComposerView};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Bounds, ClipboardItem, Context, Entity, FocusHandle, Focusable as _, Image,
    ImageFormat, InteractiveElement as _, IntoElement, KeyDownEvent, Modifiers, ParentElement as _,
    Pixels, Render, Styled as _, TestAppContext, TestDispatcher, VisualTestContext, Window, div,
    point, px, size,
};
use gpui_apple::AppleTextSystem;

const S: &str = "lightbox-s";

/// The transcript over the composer, as the chat route stacks them, in a
/// root that takes focus and counts the Escapes the window's key dispatch
/// brings it (the page's other listeners).
struct Chat {
    transcript: Entity<TranscriptView>,
    composer: Entity<ComposerView>,
    focus: FocusHandle,
    escapes: usize,
}

impl Render for Chat {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, _| {
                if ev.keystroke.key == "escape" {
                    this.escapes += 1;
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .child(self.transcript.clone()),
            )
            .child(self.composer.clone())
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

/// A session whose prompt holds the fixture's picture.
fn source(png_b64: &str) -> Arc<FixtureTranscripts> {
    let mut s = Script::new(S, DEMO_START_MS);
    s.ready().replay_done();
    s.user_with_image("See ", png_b64, " please.");
    s.text("msg_1", "Looking.");
    let src = FixtureTranscripts::new();
    src.insert(S, &s.lines());
    Arc::new(src)
}

/// The chat in a window of its own, the composer bound to the session
/// with the same picture pasted (its chip, `[Image #1]`).
fn open(app: &mut TestAppContext) -> (Entity<Chat>, VisualTestContext) {
    let png = intake::base64_decode(script::THUMB_PNG_B64).expect("the PNG decodes");
    open_with(app, png)
}

/// [`open`] with `png` as the picture.
fn open_with(app: &mut TestAppContext, png: Vec<u8>) -> (Entity<Chat>, VisualTestContext) {
    let src = source(&intake::base64_encode(&png));
    let target: Arc<dyn ComposerTarget> = FixtureComposer::new(src.clone(), None);
    let w = app.add_window(|window, cx| {
        let source: Arc<dyn claudius_chat::TranscriptSource> = src.clone();
        let transcript = cx.new(|cx| TranscriptView::new(source, S, ThemeName::Dark, cx));
        let composer = cx.new(|cx| ComposerView::new(target, ThemeName::Dark, window, cx));
        Chat {
            transcript,
            composer,
            focus: cx.focus_handle(),
            escapes: 0,
        }
    });
    let chat = w.entity(app).expect("the chat");
    let mut cx = VisualTestContext::from_window(w.into(), app);
    cx.simulate_resize(size(px(900.), px(700.)));
    let composer = cx.update(|_, cx| chat.read(cx).composer.clone());
    composer.update_in(&mut cx, |v, window, cx| v.set_session(Some(S), window, cx));
    settle(&mut cx);
    focus_box(&chat, &mut cx);
    cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(
        ImageFormat::Png,
        png,
    )));
    cx.simulate_keystrokes("cmd-v");
    settle(&mut cx);
    assert_eq!(box_text(&chat, &mut cx), "[Image #1] ");
    (chat, cx)
}

/// A `w` x `h` grey PNG: 8-bit greyscale rows in stored (uncompressed)
/// deflate blocks.
fn grey_png(w: u32, h: u32) -> Vec<u8> {
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &b in bytes {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend(data);
        out.extend(&body);
        out.extend(crc32(&body).to_be_bytes());
    }
    let mut raw = Vec::new();
    for _ in 0..h {
        raw.push(0); // no filter
        raw.extend(std::iter::repeat_n(0x80u8, w as usize));
    }
    let mut zlib = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65_535).collect();
    for (i, block) in blocks.iter().enumerate() {
        zlib.push(u8::from(i + 1 == blocks.len()));
        let len = block.len() as u16;
        zlib.extend(len.to_le_bytes());
        zlib.extend((!len).to_le_bytes());
        zlib.extend(*block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &raw {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    zlib.extend(((b << 16) | a).to_be_bytes());
    let mut ihdr = Vec::new();
    ihdr.extend(w.to_be_bytes());
    ihdr.extend(h.to_be_bytes());
    ihdr.extend([8, 0, 0, 0, 0]);
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut png, b"IHDR", &ihdr);
    chunk(&mut png, b"IDAT", &zlib);
    chunk(&mut png, b"IEND", &[]);
    png
}

fn composer(chat: &Entity<Chat>, cx: &mut VisualTestContext) -> Entity<ComposerView> {
    cx.update(|_, cx| chat.read(cx).composer.clone())
}

fn transcript(chat: &Entity<Chat>, cx: &mut VisualTestContext) -> Entity<TranscriptView> {
    cx.update(|_, cx| chat.read(cx).transcript.clone())
}

fn focus_box(chat: &Entity<Chat>, cx: &mut VisualTestContext) {
    let c = composer(chat, cx);
    cx.update(|window, cx| {
        let f = c.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    settle(cx);
}

fn box_focused(chat: &Entity<Chat>, cx: &mut VisualTestContext) -> bool {
    let c = composer(chat, cx);
    cx.update(|window, cx| c.read(cx).focus_handle(cx).is_focused(window))
}

fn box_text(chat: &Entity<Chat>, cx: &mut VisualTestContext) -> String {
    let c = composer(chat, cx);
    cx.update(|_, cx| c.read(cx).model().value().to_owned())
}

fn bounds(cx: &mut VisualTestContext, selector: String) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(Box::leak(selector.into_boxed_str()))
}

fn drawn(cx: &mut VisualTestContext, id: &str) -> bool {
    bounds(cx, id.to_owned()).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let b = bounds(cx, selector.to_owned()).unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

fn keys(cx: &mut VisualTestContext, k: &str) {
    cx.simulate_keystrokes(k);
    settle(cx);
}

/// The two lightboxes: their element's id and the click that opens it.
const BOTH: [(&str, &str); 2] = [
    ("transcript-lightbox", "user-thumb-button"),
    ("composer-lightbox", "composer-image-zoom-0"),
];

/// The element's parts, where they are drawn.
fn parts(cx: &mut VisualTestContext, id: &str) -> [Bounds<Pixels>; 4] {
    ["", "-label", "-close", "-image"].map(|part| {
        bounds(cx, format!("{id}{part}")).unwrap_or_else(|| panic!("{id}{part} is drawn"))
    })
}

#[test]
fn the_thumbnail_and_the_chip_open_the_same_lightbox() {
    let mut app = app();
    let (chat, mut cx) = open(&mut app);
    let cx = &mut cx;
    let (t, c) = (transcript(&chat, cx), composer(&chat, cx));

    click(cx, "user-thumb-button");
    assert_eq!(
        cx.update(|_, cx| t.read(cx).lightbox()).as_deref(),
        Some("Image #1")
    );
    let from_transcript = parts(cx, "transcript-lightbox");
    assert!(cx.update(|window, cx| t.read(cx).lightbox_focus().is_focused(window)));
    keys(cx, "escape");
    assert!(!drawn(cx, "transcript-lightbox"));

    focus_box(&chat, cx);
    click(cx, "composer-image-zoom-0");
    assert!(cx.update(|_, cx| c.read(cx).lightbox().is_some()));
    let from_composer = parts(cx, "composer-lightbox");
    // The same parts in the same places: the backdrop over the whole
    // window, the label and the X in its top corners, the same picture in
    // its middle.
    assert_eq!(from_transcript, from_composer);
    let [shade, label, close, image] = from_composer;
    assert_eq!(shade.size, size(px(900.), px(700.)), "{shade:?}");
    assert_eq!(label.origin, shade.origin + point(px(16.), px(16.)));
    // `text-xs` (a 16 px line) and `py-1`.
    assert_eq!(label.size.height, px(24.), "{label:?}");
    assert_eq!(close.top(), px(16.));
    assert_eq!(close.right(), shade.right() - px(16.));
    // A 20 px icon and `p-1.5`.
    assert_eq!(close.size, size(px(32.), px(32.)), "{close:?}");
    assert!(image.size.width > px(0.), "the PNG is drawn: {image:?}");
    let off = image.center() - shade.center();
    assert!(off.x.abs() < px(1.) && off.y.abs() < px(1.), "{image:?}");
    // The chip took the window's focus from the box, as its `<button>`.
    assert!(cx.update(|window, cx| c.read(cx).lightbox_focus().is_focused(window)));
    assert!(!box_focused(&chat, cx));
    keys(cx, "escape");
    assert!(!drawn(cx, "composer-lightbox"));
}

#[test]
fn the_picture_is_at_most_92_by_86_percent_of_the_window_in_either() {
    // `max-h-[86vh] max-w-[92vw] object-contain` (ImageLightbox.tsx:76)
    // in a 900 x 700 window: 828 x 602 at most, the aspect kept.
    for (w, h, want) in [
        (2000, 500, size(px(828.), px(207.))),
        (500, 2000, size(px(150.5), px(602.))),
    ] {
        let mut app = app();
        let (_chat, mut cx) = open_with(&mut app, grey_png(w, h));
        let cx = &mut cx;
        for (id, opener) in BOTH {
            click(cx, opener);
            let image = bounds(cx, format!("{id}-image")).expect("the picture");
            let (dw, dh) = (
                image.size.width - want.width,
                image.size.height - want.height,
            );
            assert!(
                dw.abs() <= px(1.) && dh.abs() <= px(1.),
                "{id}, a {w} x {h} picture: {image:?}"
            );
            keys(cx, "escape");
            assert!(!drawn(cx, id));
        }
    }
}

#[test]
fn escape_the_x_or_a_click_outside_close_either_and_a_click_on_the_picture_keeps_it() {
    let mut app = app();
    let (chat, mut cx) = open(&mut app);
    let cx = &mut cx;
    for (id, opener) in BOTH {
        let open_it = |cx: &mut VisualTestContext| {
            click(cx, opener);
            assert!(drawn(cx, id), "{opener} opens {id}");
        };
        open_it(cx);
        keys(cx, "escape");
        assert!(!drawn(cx, id), "Escape closes {id}");
        open_it(cx);
        click(cx, &format!("{id}-close"));
        assert!(!drawn(cx, id), "the X closes {id}");
        open_it(cx);
        click(cx, &format!("{id}-image"));
        assert!(drawn(cx, id), "a click on the picture keeps {id}");
        // On the label (`pointer-events-none`): the backdrop's click.
        click(cx, &format!("{id}-label"));
        assert!(!drawn(cx, id), "the label passes the click to the backdrop");
        open_it(cx);
        let shade = bounds(cx, id.to_owned()).unwrap();
        cx.simulate_click(
            shade.origin + point(px(40.), shade.size.height - px(40.)),
            Modifiers::default(),
        );
        settle(cx);
        assert!(!drawn(cx, id), "a click outside the picture closes {id}");
    }
    assert_eq!(box_text(&chat, cx), "[Image #1] ", "the box kept its text");
}

#[test]
fn escape_in_either_lightbox_does_not_reach_the_box() {
    // The opening click took the focus, so the box's double-Escape clock
    // (PromptInput.tsx:1451) never sees the Escape that closes it: the
    // next Escape in the box is its first, not a double (the test's clock
    // stands still, so a counted one would pair and clear the box).
    let mut app = app();
    let (chat, mut cx) = open(&mut app);
    let cx = &mut cx;
    for (id, opener) in BOTH {
        click(cx, opener);
        assert!(!box_focused(&chat, cx), "{opener} took the focus");
        keys(cx, "escape");
        assert!(!drawn(cx, id));
        focus_box(&chat, cx);
        keys(cx, "escape");
        assert_eq!(box_text(&chat, cx), "[Image #1] ", "after {id}");
        // A new pair starts after a beat.
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(600));
    }
    // The composer's own lightbox with the box focused again (a window
    // activation refocuses it): its Escape still goes no further.
    click(cx, "composer-image-zoom-0");
    focus_box(&chat, cx);
    assert!(drawn(cx, "composer-lightbox"));
    keys(cx, "escape");
    assert!(!drawn(cx, "composer-lightbox"));
    keys(cx, "escape");
    assert_eq!(box_text(&chat, cx), "[Image #1] ", "the box's first Escape");
    // The clock runs: the next one pairs.
    keys(cx, "escape");
    assert_eq!(box_text(&chat, cx), "");
}

#[test]
fn only_the_escape_that_closes_a_lightbox_stops_there() {
    // With no lightbox open an Escape goes on to the window's listeners;
    // the one that closes a lightbox goes no further (U05h). While one is
    // open its focus is in the window's tree (the root contains it), as
    // the TS's focused `<button>` is in the document.
    let mut app = app();
    let (chat, mut cx) = open(&mut app);
    let cx = &mut cx;
    let focus_root = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            let f = chat.read(cx).focus.clone();
            window.focus(&f, cx);
        });
        settle(cx);
    };
    let escapes = |cx: &mut VisualTestContext| cx.update(|_, cx| chat.read(cx).escapes);
    focus_root(cx);
    keys(cx, "escape");
    assert_eq!(escapes(cx), 1, "nothing open: the window has it");
    for (id, opener) in BOTH {
        click(cx, opener);
        assert!(
            cx.update(|window, cx| chat.read(cx).focus.contains_focused(window, cx)),
            "{id}'s focus is in the window's tree"
        );
        keys(cx, "escape");
        assert!(!drawn(cx, id));
        assert_eq!(escapes(cx), 1, "{id}'s Escape went no further");
        focus_root(cx);
        keys(cx, "escape");
        assert_eq!(escapes(cx), 2, "after {id}: the window has it again");
        cx.update(|_, cx| chat.update(cx, |c, _| c.escapes = 1));
    }
}

#[test]
fn escape_closes_only_the_composer_lightbox_of_the_window_it_was_pressed_in() {
    // The TS's listener is the window's (ImageLightbox.tsx:38): another
    // window's Escape leaves this one open.
    let mut app = app();
    let (one, mut cx1) = open(&mut app);
    let (two, mut cx2) = open(&mut app);
    let zoomed = |chat: &Entity<Chat>, cx: &mut VisualTestContext| {
        let c = composer(chat, cx);
        cx.update(|_, cx| c.read(cx).lightbox().is_some())
    };
    for cx in [&mut cx1, &mut cx2] {
        click(cx, "composer-image-zoom-0");
    }
    assert!(zoomed(&one, &mut cx1) && zoomed(&two, &mut cx2));
    keys(&mut cx2, "escape");
    settle(&mut cx1);
    assert!(!zoomed(&two, &mut cx2));
    assert!(zoomed(&one, &mut cx1), "the other window's stays");
    keys(&mut cx1, "escape");
    assert!(!zoomed(&one, &mut cx1));
}
