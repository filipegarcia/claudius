//! U21c2aa: the inline `AskUserQuestion` card draws a 1 px `--accent`/20 ring
//! outside its border alongside `shadow-lg`
//! (`border border-[var(--accent)]/50 ring-1 ring-[var(--accent)]/20 shadow-lg`,
//! `AskUserQuestionPrompt.tsx:351`). The resurrected modal card does not get
//! the inline ring (`border-[var(--border)] shadow-2xl`, :352).
//!
//! Rendered by GPUI's headless Metal renderer at 2x and read pixel by pixel.
//! Skipped without Metal.

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::{ThemeName, density, icons::IconAssets};
use claudius_prompts::ask::{AskMode, AskOption, AskQuestion};
use claudius_prompts::view::AskView;
use claudius_prompts::view::style::{Colors, h};
use claudius_theme::Rgba;
use claudius_theme::chat::ChatSize;
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, IntoElement,
    ParentElement as _, Render, Styled as _, Window, WindowBounds, WindowOptions, div, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

const WINDOW: (f32, f32) = (900.0, 600.0);
const INLINE_TOP_PAD: f32 = 24.0;

struct Host {
    ask: Entity<AskView>,
    colors: Colors,
    mode: AskMode,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let root = div().size_full().bg(h(self.colors.background));
        match self.mode {
            AskMode::Inline => root.pt(px(INLINE_TOP_PAD)).child(self.ask.clone()),
            AskMode::Modal => root.relative().child(self.ask.clone()),
        }
    }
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
        let p = |v: f32| (v * self.scale) as usize;
        self.device(p(x), p(y))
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

fn sample_questions() -> Vec<AskQuestion> {
    vec![AskQuestion {
        question: "Pick a target?".into(),
        header: "Target".into(),
        options: vec![
            AskOption {
                label: "Alpha".into(),
                description: "First choice".into(),
                preview: None,
            },
            AskOption {
                label: "Beta".into(),
                description: "Second choice".into(),
                preview: None,
            },
        ],
        multi_select: false,
    }]
}

fn render_ask(theme: ThemeName, mode: AskMode) -> Frame {
    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(AppleTextSystem::new()),
        Arc::new(IconAssets),
        || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(theme, cx);
    });
    let colors = Colors::of(theme);
    let handle: AnyWindowHandle = cx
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
                    let ask = cx.new(|cx| {
                        AskView::new(
                            "req-ring".into(),
                            sample_questions(),
                            mode,
                            None,
                            colors,
                            cx,
                        )
                    });
                    cx.new(|_| Host { ask, colors, mode })
                },
            )
            .map(|(h, _)| h)
        })
        .expect("the window");

    for _ in 0..4 {
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .expect("the window");
    }
    cx.run_until_parked();

    let image = cx.capture_screenshot(handle).expect("a screenshot");
    let width = image.width() as usize;
    let height = image.height() as usize;
    Frame {
        raw: image.into_raw(),
        width,
        height,
        scale: width as f32 / WINDOW.0,
    }
}

fn rgba_to_u8(c: Rgba) -> [u8; 3] {
    [
        (c.r * 255.0).round() as u8,
        (c.g * 255.0).round() as u8,
        (c.b * 255.0).round() as u8,
    ]
}

fn blend(fg: Rgba, alpha: f32, bg: [u8; 3]) -> [u8; 3] {
    let mix = |f: f32, b: u8| ((f * 255.0) * alpha + f32::from(b) * (1.0 - alpha)).round() as u8;
    [mix(fg.r, bg[0]), mix(fg.g, bg[1]), mix(fg.b, bg[2])]
}

fn max_diff(a: [u8; 3], b: [u8; 3]) -> u8 {
    a.iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(y))
        .max()
        .unwrap_or(0)
}

#[track_caller]
fn assert_near(got: [u8; 3], want: [u8; 3], tol: u8, what: &str) {
    let off = max_diff(got, want);
    assert!(
        off <= tol,
        "{what}: drew {got:?}, expected {want:?} (max channel diff {off} > {tol})"
    );
}

#[test]
fn inline_card_draws_accent_20_ring_in_light_and_dark_themes() {
    if !metal() {
        return;
    }
    let (col, _) = density::chat_column(px(WINDOW.0), ChatSize::default());
    let avail = WINDOW.0 - 32.0;
    let card_w = f32::from(col).min(avail);
    let left = 16.0 + (avail - card_w) / 2.0;
    let right = left + card_w;
    // Host `pt(24.)` + inline wrapper `pt(8.)`.
    let top = INLINE_TOP_PAD + 8.0;
    let mid_x = (left + right) * 0.5;
    // Well below the 16 px top rounded corners so left/right edges are straight.
    let mid_y = top + 60.0;

    for theme in [ThemeName::Light, ThemeName::Dark] {
        let colors = Colors::of(theme);
        let f = render_ask(theme, AskMode::Inline);
        let bg = f.at(8.0, 8.0);
        assert_near(bg, rgba_to_u8(colors.background), 3, "canvas background");

        let sides = [
            ("top", (mid_x, top - 0.5), (mid_x, top - 1.5)),
            ("left", (left - 0.5, mid_y), (left - 1.5, mid_y)),
            ("right", (right + 0.5, mid_y), (right + 1.5, mid_y)),
        ];
        for (side, (rx, ry), (ox, oy)) in sides {
            let ring_px = f.at(rx, ry);
            let out2_px = f.at(ox, oy);
            // The 1 px ring paints on top of `shadow-lg`, so it blends
            // `--accent` at 20% opacity over the immediately adjacent outer
            // shadow/canvas color.
            let expected_ring = blend(colors.accent, 0.20, out2_px);
            assert_near(
                ring_px,
                expected_ring,
                4,
                &format!("{theme:?} inline {side} 1px ring"),
            );
            assert!(
                max_diff(ring_px, out2_px) >= 12,
                "{theme:?} inline {side}: 1px ring {ring_px:?} must differ from 2px-out {out2_px:?}"
            );
            assert!(
                max_diff(ring_px, bg) >= 12,
                "{theme:?} inline {side}: 1px ring {ring_px:?} must differ from canvas {bg:?}"
            );
        }
    }
}

#[test]
fn modal_card_has_no_inline_accent_ring() {
    if !metal() {
        return;
    }
    for theme in [ThemeName::Light, ThemeName::Dark] {
        let colors = Colors::of(theme);
        let f = render_ask(theme, AskMode::Modal);
        let border_rgb = rgba_to_u8(colors.border);

        let mid_x_dev = ((WINDOW.0 * 0.5) * f.scale) as usize;
        let mid_y_dev = ((WINDOW.1 * 0.5) * f.scale) as usize;

        // Scan inward from the dimmed backdrop to find the modal card's 1 px
        // `colors.border` edges (top, left, right).
        let top_dev = (0..f.height)
            .find(|&y| max_diff(f.device(mid_x_dev, y), border_rgb) <= 4)
            .unwrap_or_else(|| panic!("{theme:?}: modal top border not found"));
        let left_dev = (0..f.width)
            .find(|&x| max_diff(f.device(x, mid_y_dev), border_rgb) <= 4)
            .unwrap_or_else(|| panic!("{theme:?}: modal left border not found"));
        let right_dev = (0..f.width)
            .rev()
            .find(|&x| max_diff(f.device(x, mid_y_dev), border_rgb) <= 4)
            .unwrap_or_else(|| panic!("{theme:?}: modal right border not found"));

        let top = top_dev as f32 / f.scale;
        let left = left_dev as f32 / f.scale;
        let right = (right_dev + 1) as f32 / f.scale;
        let mid_x = WINDOW.0 * 0.5;
        let mid_y = WINDOW.1 * 0.5;

        let sides = [
            ("top", (mid_x, top - 0.5), (mid_x, top - 1.5)),
            ("left", (left - 0.5, mid_y), (left - 1.5, mid_y)),
            ("right", (right + 0.5, mid_y), (right + 1.5, mid_y)),
        ];
        for (side, (rx, ry), (ox, oy)) in sides {
            let out1 = f.at(rx, ry);
            let out2 = f.at(ox, oy);
            let would_be_ring = blend(colors.accent, 0.20, out2);
            assert!(
                max_diff(out1, out2) <= 3,
                "{theme:?} modal {side}: 1px out {out1:?} should match smooth shadow/backdrop {out2:?} (no 1px ring)"
            );
            assert!(
                max_diff(out1, would_be_ring) >= 10,
                "{theme:?} modal {side}: 1px out {out1:?} unexpectedly matches accent ring {would_be_ring:?}"
            );
        }
    }
}
