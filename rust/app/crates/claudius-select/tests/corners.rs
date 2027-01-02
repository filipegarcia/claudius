//! U21c2ab2: the `<select>` popup's rounded corners, read back pixel by pixel
//! from gpui's headless Metal renderer (no window on screen). Skipped without
//! Metal.
//!
//! `PageSelect`'s popup is `overflow_y_scroll().rounded(px(6.)).border_1()`.
//! GPUI's content mask has no radii, so an active option painting `bg(panel_2)`
//! flush against the scrolled top or bottom edge would bleed square corners
//! outside the 6 px curve without `clipped_fill`.

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use claudius_select::{Answer, Ids, PageSelect, Spec, sync};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Context, HeadlessAppContext, IntoElement,
    ParentElement as _, Render, Styled as _, Window, WindowBounds, WindowOptions, div, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

const BLACK: [u8; 3] = [0, 0, 0];
const LIST_RADIUS: f32 = 6.;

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

fn off(a: [u8; 3], b: [u8; 3]) -> u8 {
    a.iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(y))
        .max()
        .unwrap_or(0)
}

struct Frame {
    raw: Vec<u8>,
    width: usize,
    height: usize,
    scale: f32,
}

impl Frame {
    fn device(&self, x: usize, y: usize) -> [u8; 3] {
        let i = (y * self.width + x) * 4;
        [self.raw[i], self.raw[i + 1], self.raw[i + 2]]
    }

    fn at(&self, x: f32, y: f32) -> [u8; 3] {
        self.device((x * self.scale) as usize, (y * self.scale) as usize)
    }

    /// Bounding box (in window px) of every non-black pixel with `y >= min_y`.
    fn lit_box_below(&self, min_y: f32) -> (f32, f32, f32, f32) {
        let y_start = (min_y * self.scale) as usize;
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
        for y in y_start..self.height {
            for x in 0..self.width {
                if off(self.device(x, y), BLACK) > 2 {
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x + 1);
                    y1 = y1.max(y + 1);
                }
            }
        }
        assert!(x0 < x1 && y0 < y1, "popup is drawn below y={min_y}");
        let s = self.scale;
        (x0 as f32 / s, y0 as f32 / s, x1 as f32 / s, y1 as f32 / s)
    }

    /// Pixels in the four `r x r` corner squares of `rect` whose centre is
    /// more than 1 px outside the rounded curve.
    fn outside_corners(&self, rect: (f32, f32, f32, f32), r: f32) -> Vec<(f32, f32, [u8; 3])> {
        let (l, t, rt, b) = rect;
        let s = self.scale;
        let corners = [
            ((l, t), (l + r, t + r)),
            ((rt - r, t), (rt - r, t + r)),
            ((l, b - r), (l + r, b - r)),
            ((rt - r, b - r), (rt - r, b - r)),
        ];
        let mut out = Vec::new();
        for ((x0, y0), (cx, cy)) in corners {
            for dy in 0..(r * s) as usize {
                for dx in 0..(r * s) as usize {
                    let x = x0 + (dx as f32 + 0.5) / s;
                    let y = y0 + (dy as f32 + 0.5) / s;
                    if (x - cx).hypot(y - cy) > r + 1. {
                        out.push((x, y, self.at(x, y)));
                    }
                }
            }
        }
        out
    }
}

struct Host {
    theme: ThemeName,
    options: Vec<String>,
    selected: usize,
    select: Option<PageSelect>,
}

impl Render for Host {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let labels: Vec<&str> = self.options.iter().map(String::as_str).collect();
        let spec = Spec::new(Ids::new("sel"), labels, Some(self.selected)).open(true);
        sync(&mut self.select, Some(spec), cx);
        let el =
            self.select
                .as_ref()
                .expect("select")
                .render(self.theme, cx, |_, _: Answer, _, _| {});
        div()
            .size_full()
            .bg(gpui::black())
            .pt(px(20.))
            .pl(px(40.))
            .child(div().w(px(180.)).child(el))
    }
}

fn draw(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) {
    for _ in 0..4 {
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .expect("window");
    }
    cx.run_until_parked();
}

#[test]
fn select_popup_never_bleeds_outside_its_rounded_corners() {
    if !metal() {
        return;
    }
    let cases: &[(&str, usize, usize)] = &[
        ("short-first", 3, 0),
        ("short-last", 3, 2),
        ("scrolling-first", 20, 0),
        ("scrolling-last", 20, 19),
    ];
    const WIN_W: f32 = 360.;
    const WIN_H: f32 = 160.;
    for theme in [ThemeName::Dark, ThemeName::Light] {
        for &(name, count, selected) in cases {
            let mut cx = HeadlessAppContext::with_platform(
                Arc::new(AppleTextSystem::new()),
                Arc::new(IconAssets),
                || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
            );
            cx.update(|cx| {
                gpui_kit::init(cx);
                claudius_gpui_theme::init(theme, cx);
            });
            let options: Vec<String> = (0..count).map(|i| format!("Option {i}")).collect();
            let (handle, _host) = cx
                .update(|cx| {
                    gpui_kit::open_window(
                        WindowOptions {
                            window_bounds: Some(WindowBounds::Windowed(Bounds {
                                origin: Default::default(),
                                size: size(px(WIN_W), px(WIN_H)),
                            })),
                            focus: false,
                            show: false,
                            ..Default::default()
                        },
                        cx,
                        |_, cx| {
                            cx.new(|_| Host {
                                theme,
                                options,
                                selected,
                                select: None,
                            })
                        },
                    )
                })
                .expect("window");
            draw(&mut cx, handle);
            let image = cx.capture_screenshot(handle).expect("frame");
            let (width, height) = (image.width() as usize, image.height() as usize);
            let frame = Frame {
                raw: image.into_raw(),
                width,
                height,
                scale: width as f32 / WIN_W,
            };
            // Skip past the trigger (at y = 20..~50) by finding the first
            // all-black row below y = 30, then take the popup's bounding box
            // below that gap.
            let mut gap_y = 30.0f32;
            while ((gap_y * frame.scale) as usize) < frame.height {
                let row = (gap_y * frame.scale) as usize;
                let any_lit = (0..frame.width).any(|x| off(frame.device(x, row), BLACK) > 2);
                if !any_lit {
                    break;
                }
                gap_y += 0.5;
            }
            let rect = frame.lit_box_below(gap_y);
            assert!(
                rect.2 - rect.0 > 100. && rect.3 - rect.1 > 30.,
                "{theme:?} {name}: unexpected popup rect {rect:?}"
            );
            let px_out = frame.outside_corners(rect, LIST_RADIUS);
            assert!(
                px_out.len() > 12,
                "{theme:?} {name}: expected corner pixels to check, got {}",
                px_out.len()
            );
            let stray: Vec<_> = px_out
                .iter()
                .filter(|(_, _, rgb)| off(*rgb, BLACK) > 2)
                .collect();
            assert!(
                stray.is_empty(),
                "{theme:?} {name}: {} of {} pixels outside the 6px corners bled past the border: {:?}",
                stray.len(),
                px_out.len(),
                &stray[..stray.len().min(6)]
            );
        }
    }
}
