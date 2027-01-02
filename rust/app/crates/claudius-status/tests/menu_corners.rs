//! U21c2ab2: the status line's rounded popover menus, read back pixel by pixel
//! from gpui's headless Metal renderer (no window on screen). Skipped without
//! Metal.
//!
//! `mode-selector-menu` is `rounded(px(8.)).border_1().overflow_hidden()`.
//! When its last row (`bypassPermissions`) is active, it paints `bg(panel_2)`
//! flush against the menu's bottom edge; without `rounded_b(inner_radius(..))`,
//! that background bleeds square corners outside the 8 px curve.

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use claudius_status::view::Popup;
use claudius_status::{FixtureStatus, StatusLineView, StatusTarget};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, IntoElement,
    ParentElement as _, Render, Styled as _, Window, WindowBounds, WindowOptions, div, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
use serde_json::json;

const BLACK: [u8; 3] = [0, 0, 0];
const MODE_MENU_RADIUS: f32 = 8.;
const T0: f64 = 1_795_683_600_000.0;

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
        assert!(x0 < x1 && y0 < y1, "menu is drawn below y={min_y}");
        let s = self.scale;
        (x0 as f32 / s, y0 as f32 / s, x1 as f32 / s, y1 as f32 / s)
    }

    fn outside_bottom_corners(
        &self,
        rect: (f32, f32, f32, f32),
        r: f32,
    ) -> Vec<(f32, f32, [u8; 3])> {
        let (l, _, rt, b) = rect;
        let s = self.scale;
        let corners = [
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
    bar: Entity<StatusLineView>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(gpui::black())
            .flex()
            .flex_col()
            .child(self.bar.clone())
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
fn mode_menu_active_last_row_stays_inside_rounded_corners() {
    if !metal() {
        return;
    }
    const WIN_W: f32 = 1200.;
    const WIN_H: f32 = 600.;
    for theme in [ThemeName::Dark, ThemeName::Light] {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(theme, cx);
        });
        let chat = FixtureStatus::new("s1");
        chat.event(json!({ "type": "mode_changed", "mode": "bypassPermissions" }));
        let target: Arc<dyn StatusTarget> = chat.clone();
        let (handle, host) = cx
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
                        let bar = cx.new(|cx| {
                            let mut v = StatusLineView::new(target, theme, cx);
                            v.set_now(T0, cx);
                            v
                        });
                        cx.new(|_| Host { bar })
                    },
                )
            })
            .expect("window");
        draw(&mut cx, handle);
        let h2 = host.clone();
        cx.update_window(handle, |_, _, cx| {
            let bar = h2.read(cx).bar.clone();
            bar.update(cx, |v, cx| v.toggle(Popup::Mode, cx));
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
        // Status line is 36 px tall; the mode menu extends below it onto the
        // black host, with the active `bypassPermissions` row at its bottom.
        let rect = frame.lit_box_below(40.);
        assert!(
            rect.2 - rect.0 > 200. && rect.3 - rect.1 > 100.,
            "{theme:?}: unexpected mode-selector-menu rect {rect:?}"
        );
        let px_out = frame.outside_bottom_corners(rect, MODE_MENU_RADIUS);
        assert!(
            px_out.len() > 16,
            "{theme:?}: expected corner pixels to check, got {}",
            px_out.len()
        );
        let stray: Vec<_> = px_out
            .iter()
            .filter(|(_, _, rgb)| off(*rgb, BLACK) > 2)
            .collect();
        assert!(
            stray.is_empty(),
            "{theme:?}: {} of {} pixels outside mode-selector-menu's 8px corners bled past the border: {:?}",
            stray.len(),
            px_out.len(),
            &stray[..stray.len().min(6)]
        );
    }
}
