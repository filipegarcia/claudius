//! U22c4: the transcript's two controls that ask for claudius-a11y's
//! outer focus ring (`Ring::outer()`), as they are drawn with the keyboard
//! focus on them: a prompt's image thumbnail (`focus-visible:ring-2
//! focus-visible:ring-[var(--accent)]`, UserMessage.tsx:280) and "Jump to
//! latest" (MessageList.tsx:761-765).
//!
//! Both are covered by their own content (the picture; the pill's accent
//! fill), so the toolkit's default inset ring would not show on them: the
//! picture paints over it, and an accent ring on an accent fill is the
//! fill. The frames are read pixel by pixel from gpui's headless Metal
//! renderer (no window on screen), in the manner of
//! `claudius-a11y/tests/ring_pixels.rs`: with the keyboard focus on the
//! control there are 2 px of the accent around the outside of its edge,
//! and everything inside the edge is what it was without the focus.
//!
//! Skipped without Metal.

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::{Ring, probe};
use claudius_chat::fixture::{self, DEMO_START_MS, EventLine};
use claudius_chat::script::{Script, THUMB_PNG_B64};
use claudius_chat::{TranscriptChange, TranscriptSource, TranscriptView};
use claudius_client::state::ChatState;
use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, FollowMode, HeadlessAppContext, Hsla,
    Keystroke, ListOffset, Pixels, WindowBounds, WindowOptions, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

const THEME: ThemeName = ThemeName::Dark;
const WINDOW: (f32, f32) = (900., 600.);

struct Source(Mutex<ChatState>);

impl TranscriptSource for Source {
    fn read(&self, _: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        f(&self.0.lock().unwrap());
        true
    }

    fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
        unbounded().1
    }
}

fn metal() -> bool {
    match MetalHeadlessRenderer::new() {
        Ok(_) => true,
        Err(e) => {
            // GF817: CI can ask for the pixels.
            let required = std::env::var_os("CLAUDIUS_REQUIRE_METAL").is_some();
            assert!(!required, "no Metal renderer: {e}");
            eprintln!("no Metal renderer ({e}): skipped");
            false
        }
    }
}

struct Stage {
    cx: HeadlessAppContext,
    handle: AnyWindowHandle,
    view: Entity<TranscriptView>,
}

/// One frame: RGBA, row by row.
struct Frame {
    raw: Vec<u8>,
    width: usize,
    scale: f32,
}

impl Frame {
    /// The pixel at a window position (the middle of that window pixel).
    fn at(&self, x: f32, y: f32) -> [u8; 3] {
        let p = |v: f32| ((v + 0.5) * self.scale) as usize;
        let i = (p(y) * self.width + p(x)) * 4;
        [self.raw[i], self.raw[i + 1], self.raw[i + 2]]
    }
}

/// The four sides of a box, each as the window position `d` px inwards
/// from the middle of that side's edge (negative: outside the box).
fn sides(b: Bounds<Pixels>, d: f32) -> [(&'static str, f32, f32); 4] {
    let (l, t) = (f32::from(b.origin.x), f32::from(b.origin.y));
    let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
    let (cx, cy) = ((l + w / 2.).floor(), (t + h / 2.).floor());
    [
        ("left", l + d, cy),
        ("top", cx, t + d),
        ("right", l + w - 1. - d, cy),
        ("bottom", cx, t + h - 1. - d),
    ]
}

fn rgb(c: Hsla) -> [u8; 3] {
    let c = gpui::Rgba::from(c);
    let byte = |v: f32| (v * 255.).round() as u8;
    [byte(c.r), byte(c.g), byte(c.b)]
}

/// Equal within what the renderer's colour conversion rounds off.
fn same(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 3)
}

fn accent() -> [u8; 3] {
    rgb(Ring::of(THEME).color)
}

/// Whether `focused` shows the outer ring around `b`, and what is wrong
/// when it doesn't: 2 px of accent just outside each edge, and from the
/// third pixel out, the first pixel in and the middle, what `plain` (the
/// frame without the focus) has there.
fn outer_ring(focused: &Frame, plain: &Frame, b: Bounds<Pixels>) -> Result<(), String> {
    for d in [-1., -2.] {
        for (side, x, y) in sides(b, d) {
            let got = focused.at(x, y);
            if !same(got, accent()) {
                return Err(format!(
                    "{side}, {} px out: drew {got:?}, not the accent {:?}",
                    -d,
                    accent()
                ));
            }
        }
    }
    for (d, what) in [(-3., "third pixel out"), (0., "first pixel in")] {
        for (side, x, y) in sides(b, d) {
            let (got, was) = (focused.at(x, y), plain.at(x, y));
            if !same(got, was) {
                return Err(format!("{side}, {what}: drew {got:?}, was {was:?}"));
            }
        }
    }
    let c = b.center();
    let (got, was) = (
        focused.at(f32::from(c.x), f32::from(c.y)),
        plain.at(f32::from(c.x), f32::from(c.y)),
    );
    if !same(got, was) {
        return Err(format!("the middle: drew {got:?}, was {was:?}"));
    }
    Ok(())
}

/// No ring: nothing around `b` is the accent.
fn no_ring(f: &Frame, b: Bounds<Pixels>) -> bool {
    [-1., -2.]
        .into_iter()
        .flat_map(|d| sides(b, d))
        .all(|(_, x, y)| !same(f.at(x, y), accent()))
}

impl Stage {
    fn open(lines: &[EventLine]) -> Stage {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(THEME, cx);
        });
        probe::enable();
        let state = fixture::replay("s", lines);
        let source: Arc<dyn TranscriptSource> = Arc::new(Source(Mutex::new(state)));
        let (handle, view): (AnyWindowHandle, Entity<TranscriptView>) = cx
            .update(|cx| {
                gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds {
                            origin: Default::default(),
                            size: size(px(WINDOW.0), px(WINDOW.1)),
                        })),
                        focus: false,
                        show: false,
                        ..Default::default()
                    },
                    cx,
                    |_, cx| {
                        cx.new(|cx| {
                            let mut v = TranscriptView::new(source, "s", THEME, cx);
                            v.set_now(DEMO_START_MS + 3_600_000.0, cx);
                            v
                        })
                    },
                )
            })
            .expect("the window");
        let mut stage = Stage { cx, handle, view };
        stage.draw();
        stage
    }

    fn draw(&mut self) {
        // Markdown parses (some in the background) and the list measures.
        for _ in 0..6 {
            self.cx.run_until_parked();
            self.cx
                .update_window(self.handle, |_, window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                })
                .expect("the window");
        }
        self.cx.run_until_parked();
    }

    fn frame(&mut self) -> Frame {
        let image = self.cx.capture_screenshot(self.handle).expect("a frame");
        let width = image.width() as usize;
        Frame {
            raw: image.into_raw(),
            width,
            scale: width as f32 / WINDOW.0,
        }
    }

    /// Where the drawn control whose element id starts with `id` is.
    fn bounds(&mut self, id: &str) -> Bounds<Pixels> {
        let found = self
            .cx
            .update_window(self.handle, |_, window, _| {
                probe::all(window)
                    .into_iter()
                    .filter(|s| s.path.last().is_some_and(|last| last.starts_with(id)))
                    .filter_map(|s| s.bounds)
                    .collect::<Vec<_>>()
            })
            .expect("the window");
        assert_eq!(found.len(), 1, "one control {id:?} is drawn: {found:?}");
        found[0]
    }

    /// Shift-Tab, as the keyboard: the focus it moves is a keyboard focus,
    /// so `focus_visible` (the ring) applies.
    fn shift_tab(&mut self) {
        self.cx
            .update_window(self.handle, |_, window, cx| {
                window.focus_prev(cx);
                // A key no one binds: the keyboard is the last input.
                window.dispatch_keystroke(Keystroke::parse("f19").expect("a key"), cx);
            })
            .expect("the window");
        self.draw();
    }

    /// Walks the tab stops backwards until the control `id` shows the
    /// outer ring; panics with the closest miss when none of them does.
    fn focus_shows_the_outer_ring(&mut self, id: &str) {
        let plain = self.frame();
        let at = self.bounds(id);
        assert!(no_ring(&plain, at), "no ring before the keyboard focus");
        let mut misses = Vec::new();
        for _ in 0..40 {
            self.shift_tab();
            let at = self.bounds(id);
            match outer_ring(&self.frame(), &plain, at) {
                Ok(()) => return,
                Err(e) => misses.push(e),
            }
        }
        misses.sort();
        misses.dedup();
        panic!("{id:?} never showed the outer ring at {at:?}: {misses:#?}");
    }
}

/// A prompt with an attached image and a short reply: everything fits the
/// window, so the thumbnail is drawn once (no sticky copy).
fn thumbnail_turn() -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user_with_image(
        "Here is the screenshot ",
        THUMB_PNG_B64,
        " - why is the pill cut off?",
    );
    s.text("msg_1", "The pill's box is clipped by its row.");
    s.result();
    s.lines()
}

/// Replies enough to fill several windows, and no control in them.
fn long_talk() -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    for i in 0..30 {
        s.text(
            &format!("msg_{i}"),
            &format!("Row {i} measures its height before paint, so the list can place the next."),
        );
    }
    s.result();
    s.lines()
}

#[test]
fn the_focused_thumbnail_is_ringed_around_its_picture() {
    if !metal() {
        return;
    }
    let mut stage = Stage::open(&thumbnail_turn());
    let at = stage.bounds("thumb-");
    assert_eq!(at.size, size(px(48.), px(48.)), "h-12 w-12");
    stage.focus_shows_the_outer_ring("thumb-");
}

#[test]
fn the_focused_jump_to_latest_is_ringed_around_its_pill() {
    if !metal() {
        return;
    }
    let mut stage = Stage::open(&long_talk());
    // A reader who scrolled up: the pill shows.
    let view = stage.view.clone();
    stage.cx.update(|cx| {
        view.update(cx, |v, cx| {
            v.list_state().set_follow_mode(FollowMode::Normal);
            v.list_state().scroll_to(ListOffset {
                item_ix: 0,
                offset_in_item: px(0.),
            });
            cx.notify();
        })
    });
    stage.draw();
    stage.focus_shows_the_outer_ring("jump-to-latest");
}
