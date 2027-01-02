//! U21c2ab2: the Usage page's rounded breakdown tables, read back pixel by
//! pixel from gpui's headless Metal renderer (no window on screen). Skipped
//! without Metal.
//!
//! Each breakdown table is `overflow_hidden().rounded(px(8.)).border_1()` with
//! a header row painting `bg(panel_2 / 60%)` flush against the top edge.
//! Without `rounded_t(inner_radius(px(8.), px(1.)))`, that header background
//! bleeds square corners outside the 8 px top curve.

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::{ThemeName, hsla, icons::IconAssets};
use claudius_theme::{Theme as Tokens, color};
use claudius_usage::data::UsageData;
use claudius_usage::fixture::FixtureUsageData;
use claudius_usage::view::UsageScreen;
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, HeadlessAppContext, Hsla, WindowBounds,
    WindowOptions, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

const NOW: f64 = 1_796_556_600_000.0;
const TABLE_RADIUS: f32 = 8.;

fn now() -> f64 {
    NOW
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

fn hsla_bytes(c: Hsla) -> [u8; 3] {
    let c = gpui::Rgba::from(c);
    let b = |v: f32| (v * 255.).round() as u8;
    [b(c.r), b(c.g), b(c.b)]
}

fn over(src: Hsla, dst: [u8; 3]) -> [u8; 3] {
    let s = gpui::Rgba::from(src);
    let mix = |c: f32, d: u8| (c * 255. * s.a + f32::from(d) * (1. - s.a)).round() as u8;
    [mix(s.r, dst[0]), mix(s.g, dst[1]), mix(s.b, dst[2])]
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

    /// Finds the first horizontal band (>= 250 window px wide) whose pixels
    /// match `target`, returning its `(left, top, right)` in window px.
    fn find_header_band(&self, target: [u8; 3]) -> (f32, f32, f32) {
        let s = self.scale;
        let min_run = (250. * s) as usize;
        for y in 0..self.height {
            let mut run = 0usize;
            let mut run_start = 0usize;
            for x in 0..self.width {
                if off(self.device(x, y), target) <= 2 {
                    if run == 0 {
                        run_start = x;
                    }
                    run += 1;
                } else {
                    if run >= min_run {
                        // Step down 6 window px (past the rounded top corners)
                        // to measure the header's full inner horizontal span.
                        let mid_y = (y + (6. * s) as usize).min(self.height - 1);
                        let mut l = run_start;
                        while l > 0 && off(self.device(l - 1, mid_y), target) <= 2 {
                            l -= 1;
                        }
                        let mut r = x;
                        while r < self.width && off(self.device(r, mid_y), target) <= 2 {
                            r += 1;
                        }
                        return (l as f32 / s, y as f32 / s, r as f32 / s);
                    }
                    run = 0;
                }
            }
        }
        panic!("could not locate breakdown table header band matching {target:?}");
    }

    fn outside_top_corners(&self, rect: (f32, f32, f32), r: f32) -> Vec<(f32, f32, [u8; 3])> {
        let (l, t, rt) = rect;
        let s = self.scale;
        let corners = [((l, t), (l + r, t + r)), ((rt - r, t), (rt - r, t + r))];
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

fn draw(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) {
    for _ in 0..5 {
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
fn spend_breakdown_table_header_stays_inside_rounded_top_corners() {
    if !metal() {
        return;
    }
    const WIN_W: f32 = 1100.;
    const WIN_H: f32 = 2400.;
    for theme in [ThemeName::Dark, ThemeName::Light] {
        let p = Tokens::of(theme).palette;
        let bg = hsla_bytes(hsla(p.background));
        let card_bg = over(hsla(color::with_opacity(p.panel, 40.)), bg);
        let head_bg = over(hsla(color::with_opacity(p.panel_2, 60.)), card_bg);
        assert!(
            off(card_bg, head_bg) > 3,
            "{theme:?}: header {head_bg:?} should differ from card {card_bg:?}"
        );

        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(theme, cx);
        });
        let usage: Arc<dyn UsageData> = Arc::new(FixtureUsageData::demo());
        let (handle, screen) = cx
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
                        cx.new(|cx| {
                            let mut s = UsageScreen::new(usage, cx);
                            s.set_clock(now);
                            s
                        })
                    },
                )
            })
            .expect("window");
        cx.update_window(handle, |_, _, cx| {
            screen.update(cx, |s, cx| s.sync(true, theme, cx));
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
        // Inner header band; the table's 1 px border sits 1 px outside it.
        let (hl, ht, hr) = frame.find_header_band(head_bg);
        let outer = (hl - 1., ht - 1., hr + 1.);
        let px_out = frame.outside_top_corners(outer, TABLE_RADIUS);
        assert!(
            px_out.len() > 16,
            "{theme:?}: expected corner pixels to check, got {}",
            px_out.len()
        );
        let stray: Vec<_> = px_out
            .iter()
            .filter(|(_, _, rgb)| off(*rgb, card_bg) > 2)
            .collect();
        assert!(
            stray.is_empty(),
            "{theme:?}: {} of {} pixels outside breakdown table's top 8px corners bled past the border (card_bg={card_bg:?}, outer={outer:?}): {:?}",
            stray.len(),
            px_out.len(),
            &stray[..stray.len().min(6)]
        );
    }
}
