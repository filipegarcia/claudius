//! U22c4: the composer's control that asks for claudius-a11y's outer
//! focus ring (`Ring::outer()`), as it is drawn with the keyboard focus on
//! it: an attached image's thumbnail (`focus-visible:ring-2
//! focus-visible:ring-[var(--accent)]`, PromptInput.tsx:1980).
//!
//! The picture covers the button, so the toolkit's default inset ring
//! would not show on it. The frames are read pixel by pixel from gpui's
//! headless Metal renderer (no window on screen), in the manner of
//! `claudius-a11y/tests/ring_pixels.rs`: with the keyboard focus on the
//! thumbnail there are 2 px of the accent around the outside of its edge,
//! and everything inside the edge is what it was without the focus.
//!
//! Skipped without Metal.

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::{Ring, probe};
use claudius_chat::fixture::FixtureTranscripts;
use claudius_composer::fixture::FixtureComposer;
use claudius_composer::intake;
use claudius_composer::{ComposerTarget, ComposerView};
use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, ClipboardItem, Entity, HeadlessAppContext, Hsla,
    Image, ImageFormat, Keystroke, Pixels, WindowBounds, WindowOptions, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

const THEME: ThemeName = ThemeName::Dark;
const WINDOW: (f32, f32) = (900., 600.);

/// An 8x8 opaque PNG (a flat green: unlike the accent and the panel).
const PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEUlEQVR4nGPQWBWFFTEMLQkAQftLAQDjNIMAAAAASUVORK5CYII=";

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
    view: Entity<ComposerView>,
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
/// from that side's edge (negative: outside the box): half way down the
/// left and right edges, a quarter of the way along the top and bottom
/// ones (the chip's "#1" badge sits over the middle of its bottom edge,
/// PromptInput.tsx:1996-1998, and its X over the top right corner).
fn sides(b: Bounds<Pixels>, d: f32) -> [(&'static str, f32, f32); 4] {
    let (l, t) = (f32::from(b.origin.x), f32::from(b.origin.y));
    let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
    let (cx, cy) = ((l + w / 4.).floor(), (t + h / 2.).floor());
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
    fn open() -> Stage {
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
        let target: Arc<dyn ComposerTarget> =
            FixtureComposer::new(Arc::new(FixtureTranscripts::new()), None);
        let (handle, view): (AnyWindowHandle, Entity<ComposerView>) = cx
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
                    |window, cx| cx.new(|cx| ComposerView::new(target, THEME, window, cx)),
                )
            })
            .expect("the window");
        let mut stage = Stage { cx, handle, view };
        let view = stage.view.clone();
        stage
            .cx
            .update_window(stage.handle, |_, window, cx| {
                view.update(cx, |v, cx| v.set_session(Some("s1"), window, cx));
            })
            .expect("the window");
        stage.draw();
        stage
    }

    /// A clipboard image pasted into the box (the editor's paste hook).
    fn paste_image(&mut self) {
        let png = intake::base64_decode(PNG_B64).expect("the PNG decodes");
        let item = ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Png, png));
        let view = self.view.clone();
        let taken = self
            .cx
            .update_window(self.handle, |_, window, cx| {
                view.update(cx, |v, cx| v.paste(&item, window, cx))
            })
            .expect("the window");
        assert!(taken, "the image is attached");
        self.draw();
    }

    fn draw(&mut self) {
        for _ in 0..4 {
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

#[test]
fn the_focused_image_chip_is_ringed_around_its_picture() {
    if !metal() {
        return;
    }
    let mut stage = Stage::open();
    stage.paste_image();
    let view = stage.view.clone();
    assert_eq!(
        stage.cx.update(|cx| view.read(cx).model().images().len()),
        1
    );
    stage.focus_shows_the_outer_ring("composer-image-zoom-0");
}
