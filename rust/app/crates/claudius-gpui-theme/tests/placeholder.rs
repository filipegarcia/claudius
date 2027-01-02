//! U43a2: an input's placeholder colour. Tailwind v4's preflight paints
//! every `::placeholder` in `color-mix(in oklab, currentcolor 50%,
//! transparent)`, the input's own text colour at half its alpha, unless a
//! `placeholder:` class gives it another (`placeholder:text-[var(--muted)]`,
//! `/70`). gpui-base painted every placeholder in the editor style's
//! `muted_foreground` (`--muted`). [`claudius_gpui_theme::init`] makes
//! [`PLACEHOLDER`] every input's colour, and an input takes the TS's
//! override with `placeholder_color(placeholder_muted(..))`.
//!
//! Read back from gpui's headless Metal renderer (no window on screen;
//! skipped without Metal): each field on black, its text white, and the
//! placeholder's pixel farthest from black, a glyph's fully covered one,
//! which is the ink's own colour.

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::icons::IconAssets;
use claudius_gpui_theme::{PLACEHOLDER, ThemeName, hsla, placeholder_muted};
use claudius_theme::Theme as Tokens;
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, IntoElement,
    ParentElement as _, Render, Styled as _, TestAppContext, TestDispatcher, Window, WindowBounds,
    WindowOptions, div, px, rgb, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
use gpui_kit::base::input::{PlaceholderColor, default_placeholder_color};
use gpui_kit::component::input::{Input, InputState};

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

/// gpui-kit's own default until the theme's `init`, preflight's after.
#[test]
fn init_makes_preflight_s_placeholder_every_input_s() {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        assert_eq!(default_placeholder_color(cx), PlaceholderColor::Muted(1.));
        claudius_gpui_theme::init(ThemeName::Dark, cx);
        assert_eq!(default_placeholder_color(cx), PlaceholderColor::Text(0.5));
    });
    assert_eq!(PLACEHOLDER, PlaceholderColor::Text(0.5));
    assert_eq!(placeholder_muted(70.), PlaceholderColor::Muted(0.7));
}

const WINDOW: (f32, f32) = (480., 200.);
/// Each field's row: 40 px of black.
const ROW: f32 = 40.;
/// Tall stems, so a 16 px glyph covers whole device pixels.
const HINT: &str = "HHHH IIII llll";

/// The four fields, one per row, top to bottom.
struct Page {
    fields: [Entity<InputState>; 4],
}

impl Page {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Page {
        let field =
            |color: Option<PlaceholderColor>, window: &mut Window, cx: &mut Context<Self>| {
                cx.new(|cx| {
                    let state = InputState::new(window, cx).placeholder(HINT);
                    match color {
                        Some(color) => state.placeholder_color(color),
                        None => state,
                    }
                })
            };
        Page {
            fields: [
                field(None, window, cx),
                field(Some(placeholder_muted(100.)), window, cx),
                field(Some(placeholder_muted(70.)), window, cx),
                field(None, window, cx),
            ],
        }
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x000000))
            .children(self.fields.iter().enumerate().map(|(i, f)| {
                div().h(px(ROW)).w_full().flex().items_center().child(
                    Input::new(f)
                        .appearance(false)
                        .text_size(px(16.))
                        .text_color(rgb(0xffffff))
                        // The last row's field is disabled.
                        .disabled(i == 3),
                )
            }))
    }
}

/// Each row's pixel farthest from black, drawn in `theme`.
fn inks(theme: ThemeName) -> [[u8; 3]; 4] {
    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(AppleTextSystem::new()),
        Arc::new(IconAssets),
        || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(theme, cx);
    });
    let (handle, _page): (AnyWindowHandle, Entity<Page>) = cx
        .update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Default::default(),
                    size: size(px(WINDOW.0), px(WINDOW.1)),
                })),
                focus: false,
                show: false,
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Page::new(window, cx)))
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
    let image = cx.capture_screenshot(handle).expect("a frame");
    let width = image.width() as usize;
    let scale = width as f32 / WINDOW.0;
    let raw = image.into_raw();
    std::array::from_fn(|row| {
        let top = (row as f32 * ROW * scale) as usize;
        let bottom = ((row as f32 + 1.) * ROW * scale) as usize;
        let mut far = (0, [0, 0, 0]);
        for y in top..bottom {
            for x in 0..width {
                let i = (y * width + x) * 4;
                let p = [raw[i], raw[i + 1], raw[i + 2]];
                let d: u32 = p.iter().map(|&v| u32::from(v)).sum();
                if d > far.0 {
                    far = (d, p);
                }
            }
        }
        far.1
    })
}

/// `alpha` of `c` over black, as bytes.
fn on_black(c: gpui::Hsla, alpha: f32) -> [u8; 3] {
    let c = gpui::Rgba::from(c);
    let byte = |v: f32| (v * c.a * alpha * 255.).round() as u8;
    [byte(c.r), byte(c.g), byte(c.b)]
}

fn off(a: [u8; 3], b: [u8; 3]) -> u8 {
    a.iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(y))
        .max()
        .unwrap_or(0)
}

/// A field with no colour of its own paints its placeholder in its text
/// colour at 50% (white: 128); `placeholder_muted(100.)` and `(70.)` paint
/// the palette's `--muted` at 100% and 70%; disabled, the default is dimmed
/// by half as the field's text is (25%). (gpui-base painted all four in
/// `--muted`, the disabled one at 50%.)
#[test]
fn each_field_paints_its_placeholder_colour() {
    if !metal() {
        return;
    }
    let white = gpui::Hsla::from(rgb(0xffffff));
    for theme in [ThemeName::Dark, ThemeName::Light] {
        let muted = hsla(Tokens::of(theme).palette.muted);
        let want = [
            on_black(white, 0.5),
            on_black(muted, 1.),
            on_black(muted, 0.7),
            on_black(white, 0.25),
        ];
        let got = inks(theme);
        for (row, (got, want)) in got.iter().zip(want).enumerate() {
            assert!(
                off(*got, want) <= 2,
                "{theme:?} row {row}: the placeholder's ink {got:?}, not {want:?}"
            );
        }
    }
}
