//! U21c2r: the plan editor as drawn, read back pixel by pixel from gpui's
//! headless Metal renderer (no window on screen). Skipped without Metal.
//!
//! The TS textarea is the 55vh box itself (PlanOverlay.tsx:91): no border
//! and `outline-none`, so nothing is drawn around its text but its
//! `bg-[var(--panel)]`, which is `--panel-2` while it has the focus
//! (`focus:bg-[var(--panel-2)]`). Natively it was a bordered input, with
//! the accent's focus ring, inside a 16 px padded box: a band of the
//! panel's colour, then the input's border and ring, then its background.
//!
//! The box's place is Chromium's (1280 x 800, `plan_chat_size.rs` pins it
//! natively): the panel at (128, 64), the box 1 px in and 98 px down, 1022
//! x 440 px.

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use claudius_prompts::view::style::{a, h, step};
use claudius_prompts::{ChatPrompts, FixturePrompts, PromptTarget};
use claudius_theme::{Rgba, Theme as Tokens};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, Hsla,
    IntoElement, ParentElement as _, Render, Styled as _, Window, WindowBounds, WindowOptions, div,
    px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
use serde_json::json;

const WINDOW: (f32, f32) = (1280., 800.);
/// The editor box: left, top, right, bottom (window px).
const BOX: (f32, f32, f32, f32) = (129., 162., 1151., 602.);

struct Host {
    prompts: ChatPrompts,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .relative()
            .child(self.prompts.overlays.clone())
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
    host: Entity<Host>,
}

/// A captured frame, read at window positions.
struct Frame {
    raw: Vec<u8>,
    width: usize,
    scale: f32,
}

impl Frame {
    /// The device pixel through window (x, y).
    fn at(&self, x: f32, y: f32) -> [u8; 3] {
        let (x, y) = ((x * self.scale) as usize, (y * self.scale) as usize);
        let i = (y * self.width + x) * 4;
        [self.raw[i], self.raw[i + 1], self.raw[i + 2]]
    }

    /// Every device pixel along window row `y` from `x0` to `x1`.
    fn row(&self, y: f32, x0: f32, x1: f32) -> Vec<(f32, [u8; 3])> {
        let s = self.scale;
        ((x0 * s) as usize..(x1 * s) as usize)
            .map(|x| (x as f32 / s, self.at(x as f32 / s + 0.25 / s, y)))
            .collect()
    }

    /// Every device pixel down window column `x` from `y0` to `y1`.
    fn col(&self, x: f32, y0: f32, y1: f32) -> Vec<(f32, [u8; 3])> {
        let s = self.scale;
        ((y0 * s) as usize..(y1 * s) as usize)
            .map(|y| (y as f32 / s, self.at(x, y as f32 / s + 0.25 / s)))
            .collect()
    }
}

fn bytes(c: Rgba) -> [u8; 3] {
    let c = gpui::Rgba::from(claudius_gpui_theme::hsla(c));
    let byte = |v: f32| (v * 255.).round() as u8;
    [byte(c.r), byte(c.g), byte(c.b)]
}

fn off(a: [u8; 3], b: [u8; 3]) -> u8 {
    a.iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(y))
        .max()
        .unwrap_or(0)
}

/// The pixels that aren't `want` (within the renderer's rounding).
fn stray(px: &[(f32, [u8; 3])], want: [u8; 3]) -> Vec<(f32, [u8; 3])> {
    px.iter()
        .copied()
        .filter(|(_, c)| off(*c, want) > 3)
        .collect()
}

fn stage(theme: ThemeName) -> Stage {
    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(AppleTextSystem::new()),
        Arc::new(IconAssets),
        || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(theme, cx);
    });
    // `disableAutoMode: true` keeps the pre-CC-2.1.328 single-line note so
    // the hardcoded editor box coordinates (`BOX`) stay exact.
    let t = FixturePrompts::with("s1", true, None);
    t.update(|s| s.permission_mode = Some(json!("plan")));
    t.event(claudius_prompts::target::samples::plan("plan-1"));
    let target: Arc<dyn PromptTarget> = t;
    let (handle, host) = cx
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
                    cx.new(|cx| Host {
                        prompts: ChatPrompts::new(target, theme, cx),
                    })
                },
            )
        })
        .expect("the window");
    let mut s = Stage { cx, handle, host };
    s.draw();
    s
}

impl Stage {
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

    /// "Edit": the editor opens with the focus (`autoFocus`).
    fn edit(&mut self) {
        let host = self.host.clone();
        self.cx
            .update_window(self.handle, |_, window, cx| {
                let plan = host.read(cx).prompts.overlays.read(cx).plan().cloned();
                plan.expect("the plan")
                    .update(cx, |v, cx| v.edit(window, cx));
            })
            .expect("the window");
        self.draw();
    }

    fn blur(&mut self) {
        self.cx
            .update_window(self.handle, |_, window, cx| window.blur(cx))
            .expect("the window");
        self.draw();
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
}

/// The box's empty area, edge to edge: the rows and columns no text and
/// no resizer reach.
fn empty_area(f: &Frame) -> Vec<(f32, [u8; 3])> {
    let (l, t, r, b) = BOX;
    let mut px = Vec::new();
    // Rows below the text, across the whole box (the resizer's 15 px
    // corner and the scrollbar's strip left out).
    for y in [t + 300., b - 20.] {
        px.extend(f.row(y, l, r - 16.));
    }
    // Columns from the box's top to its bottom inside the left inset, and
    // the right one past the text's end.
    for x in [l + 0.25, l + 8., l + 15.5, r - 40.] {
        px.extend(f.col(x, t, b - 16.));
    }
    // Rows in the top inset, edge to edge.
    for y in [t + 0.25, t + 8., t + 15.5] {
        px.extend(f.row(y, l, r - 16.));
    }
    px
}

/// The box is one colour wherever there's no text: `--panel-2` while the
/// textarea has the focus, `--panel` after, in both themes. Nothing marks
/// its edges (no border, no ring), and the text's first glyph starts 16 px
/// in from the left edge.
#[test]
fn the_plan_editor_draws_no_frame_and_takes_the_focus_colour() {
    if !metal() {
        return;
    }
    for theme in [ThemeName::Dark, ThemeName::Light] {
        let p = Tokens::of(theme).palette;
        let (panel, panel_2) = (bytes(p.panel), bytes(p.panel_2));
        assert!(off(panel, panel_2) > 3, "{theme:?}: the two colours differ");
        let mut s = stage(theme);
        s.edit();
        let f = s.frame();
        let area = empty_area(&f);
        assert!(area.len() > 4000);
        let wrong = stray(&area, panel_2);
        assert!(
            wrong.is_empty(),
            "{theme:?} focused: {} pixels aren't --panel-2, the first {:?}",
            wrong.len(),
            &wrong[..wrong.len().min(6)]
        );
        // The first text row: its ink starts 16 px in. The plan's `#` has
        // a 0.6 px side bearing in 12 px Geist Mono (50 of 1000 units), and
        // its edge pixel is faint: the first strong one is under 18 px in.
        let (l, t, ..) = BOX;
        let ink: Vec<f32> = f
            .row(t + 16. + 10., l, l + 40.)
            .into_iter()
            .filter(|(_, c)| off(*c, panel_2) > 40)
            .map(|(x, _)| x - l)
            .collect();
        let first = ink.first().copied().expect("the text's first glyph");
        assert!((16. ..18.).contains(&first), "{theme:?}: ink at {first}");

        s.blur();
        let f = s.frame();
        let area = empty_area(&f);
        let wrong = stray(&area, panel);
        assert!(
            wrong.is_empty(),
            "{theme:?} blurred: {} pixels aren't --panel, the first {:?}",
            wrong.len(),
            &wrong[..wrong.len().min(6)]
        );
    }
}

/// `src` over `dst` (straight alpha), as bytes.
fn over(src: Hsla, dst: [u8; 3]) -> [u8; 3] {
    let s = gpui::Rgba::from(src);
    let mix = |c: f32, d: u8| (c * 255. * s.a + f32::from(d) * (1. - s.a)).round() as u8;
    [mix(s.r, dst[0]), mix(s.g, dst[1]), mix(s.b, dst[2])]
}

/// The ink of a stretch of the note's line: the pixel farthest from the
/// note's background, where a glyph's stem covers it whole.
fn ink(f: &Frame, x0: f32, x1: f32, y0: f32, bg: [u8; 3]) -> [u8; 3] {
    (0..33)
        .flat_map(|i| f.row(y0 + i as f32 * 0.5, x0, x1))
        .map(|(_, c)| c)
        .max_by_key(|c| {
            c.iter()
                .zip(bg)
                .map(|(x, y)| u32::from(x.abs_diff(y)))
                .sum::<u32>()
        })
        .expect("pixels")
}

/// The note's editing span is `text-violet-100/80` (PlanOverlay.tsx:69)
/// where the sentence is `text-violet-200` (violet-700 in the light
/// palettes, the span at 80% of it): drawn, its fullest ink is that colour
/// over the note's `bg-violet-500/10`.
#[test]
fn the_plan_note_s_editing_span_is_violet_100_at_80() {
    if !metal() {
        return;
    }
    for theme in [ThemeName::Dark, ThemeName::Light] {
        let p = Tokens::of(theme).palette;
        let dark = theme == ThemeName::Dark;
        let bg = over(a(step("violet-500"), 10.), bytes(p.panel));
        let (sentence, span) = if dark {
            (h(step("violet-200")), a(step("violet-100"), 80.))
        } else {
            (h(step("violet-700")), a(step("violet-700"), 80.))
        };
        let mut s = stage(theme);
        s.edit();
        let host = s.host.clone();
        let layout =
            s.cx.update_window(s.handle, |_, _, cx| {
                let plan = host.read(cx).prompts.overlays.read(cx).plan().cloned();
                plan.expect("the plan").read(cx).note_layout()
            })
            .expect("the window")
            .expect("the note");
        let text = layout.wrapped_text();
        assert!(!text.contains('\n'), "one line at 1280 px: {text:?}");
        let dot = text.find('\u{00B7}').expect("the editing span");
        let start = layout.position_for_index(dot).expect("laid out");
        let (x, y) = (f32::from(start.x), f32::from(start.y));
        let f = s.frame();
        let tol = |got: [u8; 3], want: [u8; 3], what: &str| {
            assert!(
                off(got, want) <= 6,
                "{theme:?}: the {what}'s ink is {got:?}, not {want:?}"
            );
        };
        tol(
            ink(&f, x - 200., x - 30., y, bg),
            over(sentence, bg),
            "sentence",
        );
        tol(
            ink(&f, x + 10., x + 300., y, bg),
            over(span, bg),
            "editing span",
        );
    }
}
