//! U36c2q as drawn: the read-only diff (DiffViewer.tsx:105, `<td
//! className="whitespace-pre px-2">` in the table's `font-mono
//! text-[12px] leading-5`) sets a tab where Chromium does (`tab-size: 8`:
//! the next of eight 7.2 px spaces of Geist Mono 12px from the cell's
//! start, 57.6 px; CoreText's own stop is 28 px), and a selection over a
//! tab is lit to its stop, in the theme's `::selection`. The "x" after a
//! tab starts where the one after eight spaces does, a stop right of a
//! plain "x".
//!
//! Pixels from gpui's headless Metal renderer (no window on screen), as
//! `u12g_pixels.rs` reads them. Skipped without Metal.

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use claudius_theme::{Rgba, Theme};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Context, HeadlessAppContext, IntoElement, Modifiers,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels,
    PlatformInput, Point, Render, Styled as _, Window, WindowBounds, WindowOptions, div, point, px,
    size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
use image::RgbaImage;

const WIDTH: f32 = 900.;
/// Chromium's stop: eight of Geist Mono 12px's 7.2 px spaces.
const STOP: f32 = 57.6;
/// The rows (`leading-5`).
const ROW: f32 = 20.;

/// A hunk, then three context rows: "x", a tab and "x", eight spaces and
/// "x".
const DIFF: &str = "@@ -1,3 +1,3 @@\n x\n \tx\n         x\n";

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

struct Viewer(ThemeName);

impl Render for Viewer {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(claudius_git::view::diff_viewer(DIFF, false, self.0))
    }
}

struct Stage {
    cx: HeadlessAppContext,
    handle: AnyWindowHandle,
}

impl Stage {
    fn open(theme: ThemeName) -> Stage {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(theme, cx);
        });
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Default::default(),
                size: size(px(WIDTH), px(200.)),
            })),
            focus: false,
            show: false,
            ..Default::default()
        };
        let (handle, _) = cx
            .update(|cx| gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| Viewer(theme))))
            .expect("the window");
        let mut stage = Stage { cx, handle };
        stage.draw();
        stage
    }

    fn draw(&mut self) {
        for _ in 0..3 {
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

    fn shot(&mut self) -> RgbaImage {
        self.cx.capture_screenshot(self.handle).expect("a frame")
    }

    fn input(&mut self, event: PlatformInput) {
        self.cx
            .update_window(self.handle, |_, window, cx| {
                window.dispatch_event(event, cx);
            })
            .expect("the window");
        self.draw();
    }

    /// A drag from `from` to `to`, the left button held.
    fn drag(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        self.input(PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: from,
            modifiers: Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        }));
        for at in [point(from.x + px(3.), from.y), to] {
            self.input(PlatformInput::MouseMove(MouseMoveEvent {
                position: at,
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::none(),
            }));
        }
        self.input(PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: to,
            modifiers: Modifiers::none(),
            click_count: 1,
        }));
    }
}

fn rgb(frame: &RgbaImage, x: u32, y: u32) -> [u8; 3] {
    let p = frame.get_pixel(x, y).0;
    [p[0], p[1], p[2]]
}

fn diff(p: [u8; 3], q: [u8; 3]) -> u32 {
    p.iter().zip(q).map(|(a, b)| a.abs_diff(b) as u32).sum()
}

/// `top` (its alpha) over the opaque `under`, as the compositor blends.
fn over(top: Rgba, under: [u8; 3]) -> [u8; 3] {
    let mix = |t: f32, u: u8| {
        let v = t.clamp(0., 1.) * top.a + f32::from(u) / 255. * (1. - top.a);
        (v * 255.).round() as u8
    };
    [
        mix(top.r, under[0]),
        mix(top.g, under[1]),
        mix(top.b, under[2]),
    ]
}

/// Where the ink of row `row` starts right of `from` px: the first column
/// a third of the way from the background (read at the window's right
/// edge) to the row's strongest contrast.
fn ink_start(frame: &RgbaImage, row: usize, from: f32) -> Option<f32> {
    let scale = frame.width() as f32 / WIDTH;
    let dev = |v: f32| (v * scale).round() as u32;
    let ys = dev(row as f32 * ROW)..dev((row + 1) as f32 * ROW);
    let xs = dev(from)..dev(WIDTH - 20.);
    let bg = rgb(frame, dev(WIDTH - 4.), dev(row as f32 * ROW + 2.));
    let full = ys
        .clone()
        .flat_map(|y| xs.clone().map(move |x| (x, y)))
        .map(|(x, y)| diff(rgb(frame, x, y), bg))
        .max()?;
    if full < 60 {
        return None;
    }
    xs.clone()
        .find(|&x| ys.clone().any(|y| diff(rgb(frame, x, y), bg) > full / 3))
        .map(|x| x as f32 / scale)
}

/// The run of `want`-colored columns at `y` px, `(first, past the last)`.
fn lit(frame: &RgbaImage, y: f32, want: [u8; 3]) -> Option<(f32, f32)> {
    let scale = frame.width() as f32 / WIDTH;
    let y = (y * scale).round() as u32;
    let xs: Vec<u32> = (0..frame.width())
        .filter(|&x| diff(rgb(frame, x, y), want) <= 6)
        .collect();
    let (first, last) = (*xs.first()?, *xs.last()?);
    assert_eq!(
        xs.len() as u32,
        last - first + 1,
        "one run at {y}: {first}..={last}"
    );
    Some((first as f32 / scale, (last + 1) as f32 / scale))
}

fn near(got: f32, want: f32, by: f32) -> bool {
    (got - want).abs() <= by
}

fn tabs_stop_where_chromium_s_do(theme: ThemeName) {
    let mut stage = Stage::open(theme);
    let frame = stage.shot();
    // Right of the gutters (two 23 px number columns, then the `+` / `−`
    // column's `px-2` around a space GPUI rounds up to 8 px) and the cell's
    // `px-2`: the text starts at 78 px.
    let left = 78.;
    let from = 70.;
    let ink: Vec<Option<f32>> = (1..=3).map(|row| ink_start(&frame, row, from)).collect();
    eprintln!("{theme:?}: ink from {ink:?}");
    let [Some(plain), Some(tab), Some(spaces)] = ink[..] else {
        panic!("{theme:?}: ink on each row: {ink:?}");
    };
    assert!(
        near(plain, left + 0.5, 1.),
        "{theme:?}: the plain x at {plain}"
    );
    assert!(
        near(tab, spaces, 0.5),
        "{theme:?}: after the tab at {tab}, after 8 spaces at {spaces}"
    );
    assert!(
        near(tab - plain, STOP, 0.5),
        "{theme:?}: after the tab {} px right of the plain x, not {STOP}",
        tab - plain
    );

    // The tab's row selected by a drag on it from its start to `to` px
    // right: what is lit above the glyphs, in px from the text's start.
    let y = 2. * ROW + 10.;
    let mut select = |to: f32| {
        stage.drag(point(px(left + 1.), px(y)), point(px(left + to), px(y)));
        let frame = stage.shot();
        let scale = frame.width() as f32 / WIDTH;
        let bg = rgb(
            &frame,
            ((WIDTH - 4.) * scale) as u32,
            ((2. * ROW + 2.) * scale) as u32,
        );
        let want = over(Theme::of(theme).selection, bg);
        let (a, b) = lit(&frame, 2. * ROW + 2., want)
            .unwrap_or_else(|| panic!("{theme:?}: nothing lit in {want:?}"));
        eprintln!("{theme:?}: to {to}: lit {a}..{b}");
        (a - left, b - left)
    };
    // Past the "x": the tab lit to its stop, then the "x" (57.6 + 7.2 px).
    let (a, b) = select(STOP + 12.);
    assert!(near(a, 0., 0.6), "{theme:?}: lit from {a}");
    assert!(
        near(b, STOP + 7.2, 0.6),
        "{theme:?}: lit to {b}, not over the tab to its stop and the x"
    );
    // Past the tab's middle (as a caret, the stop is nearer): the tab
    // alone, lit to its stop, not to CoreText's 28 px.
    let (a, b) = select(40.);
    assert!(near(a, 0., 0.6), "{theme:?}: lit from {a}");
    assert!(near(b, STOP, 0.6), "{theme:?}: the tab lit to {b}");
}

#[test]
fn a_tab_in_the_diff_stops_where_chromium_s_does_dark() {
    if !metal() {
        return;
    }
    tabs_stop_where_chromium_s_do(ThemeName::Dark);
}

#[test]
fn a_tab_in_the_diff_stops_where_chromium_s_does_light() {
    if !metal() {
        return;
    }
    tabs_stop_where_chromium_s_do(ThemeName::Light);
}
