//! Per-side border colours and dotted borders in the HTML preview (U08k),
//! dashed lines (U08k1), `double` and the 3-D styles (U08k3), read back as
//! drawn: the preview box alone, rendered by gpui's headless
//! Metal renderer at 2x and read pixel by pixel (as Chromium draws the
//! same fragments: `preview_border`'s rules), and the border layer's place
//! in the layout (headless, no Metal).
//!
//! - Each side lands in its own colour, the corners split on the diagonal,
//!   square or rounded; a longhand side colour is that side's alone.
//! - Dotted lines draw Chromium's dots: up to 3 px square dots at its
//!   spacing, whole dots at the ends; wider ones round, spread evenly.
//! - A rounded dotted or dashed box keeps Chromium's phase past each
//!   corner (U08k2). A side whose corners don't arc inside is drawn
//!   straight (U08k5); round a corner between different widths a dash
//!   fills the ring, and a dot is cut by the inner curve (U08k6).
//! - Round dots sit at Chromium's centres, not on device pixels, and are
//!   as round as its (U08k4).
//! - A mark keeps its antialiased end pixels, however little of them it
//!   covers (U08k11).
//! - A dotted collapsed table edge is dotted, and a dashed one beats it.
//! - Double lines are two stripes a third wide; the 3-D styles shade each
//!   side (and a groove's or ridge's halves) in Blink's dark and light
//!   shades, square or rounded; a collapsed double or 3-D edge draws on its
//!   own (even when a cell's four edges agree), `inset` as `ridge`.
//! - A collapsed table paints its cells' backgrounds, out to the middle of
//!   each line, then its edges, then the cells' content (U08k12, U08k14);
//!   a column only spans cross adds no line of its own (U08k15).
//! - Only boxes GPUI can't draw get the layer, and it covers the border
//!   box.
//!
//! The canvas's content starts at (33, 33): the host's 20 px margin, the
//! canvas's 1 px border and 12 px padding. Skipped without Metal.

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use claudius_prompts::view::preview::HtmlPreview;
use claudius_prompts::view::style::Colors;
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Context, HeadlessAppContext, IntoElement,
    ParentElement as _, Pixels, Render, Styled as _, TestAppContext, TestDispatcher,
    VisualTestContext, Window, WindowBounds, WindowOptions, div, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

/// The preview box's width (as the screenshots').
const WIDTH: f32 = 480.0;
/// Where the canvas's content starts.
const X0: f32 = 33.0;
const Y0: f32 = 33.0;

struct CanvasHost {
    raw: String,
    preview: Option<HtmlPreview>,
    colors: Colors,
}

impl Render for CanvasHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        HtmlPreview::sync(&mut self.preview, &self.raw, window, cx);
        let canvas = self
            .preview
            .as_ref()
            .map(|p| p.element(&self.colors, window))
            .unwrap_or_else(|| div().into_any_element());
        div()
            .size_full()
            .bg(gpui::rgb(0x808080))
            .p(px(20.))
            .child(div().w(px(WIDTH)).child(canvas))
    }
}

fn host(raw: &str) -> CanvasHost {
    CanvasHost {
        raw: raw.to_owned(),
        preview: None,
        colors: Colors::of(ThemeName::Light),
    }
}

/// A frame, read at window (CSS) positions.
struct Frame {
    raw: Vec<u8>,
    width: usize,
    scale: f32,
}

impl Frame {
    /// The device pixel at device position (x, y).
    fn device(&self, x: usize, y: usize) -> [u8; 3] {
        let i = (y * self.width + x) * 4;
        [self.raw[i], self.raw[i + 1], self.raw[i + 2]]
    }

    /// The middle of the device pixel at the window position.
    fn at(&self, x: f32, y: f32) -> [u8; 3] {
        let p = |v: f32| (v * self.scale) as usize;
        self.device(p(x), p(y))
    }

    /// The runs of ink (not white) along the device row through window `y`
    /// from window `x0` to `x1`, as `(start, length)` in device pixels.
    fn row_runs(&self, y: f32, x0: f32, x1: f32) -> Vec<(usize, usize)> {
        let p = |v: f32| (v * self.scale) as usize;
        let row = p(y);
        runs((p(x0)..p(x1)).map(|x| (x, self.device(x, row))), ink)
    }

    /// The device-pixel box `(x0, y0, x1, y1)`, inclusive, of the pixels
    /// `hue` picks between the window positions.
    fn extent(
        &self,
        hue: fn([u8; 3]) -> bool,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
    ) -> Option<(usize, usize, usize, usize)> {
        let p = |v: f32| (v * self.scale) as usize;
        let mut out: Option<(usize, usize, usize, usize)> = None;
        for y in p(y0)..p(y1) {
            for x in p(x0)..p(x1) {
                if hue(self.device(x, y)) {
                    out = Some(match out {
                        None => (x, y, x, y),
                        Some((a, b, c, d)) => (a.min(x), b.min(y), c.max(x), d.max(y)),
                    });
                }
            }
        }
        out
    }

    /// The same down the device column through window `x`.
    fn col_runs(&self, x: f32, y0: f32, y1: f32) -> Vec<(usize, usize)> {
        let p = |v: f32| (v * self.scale) as usize;
        let col = p(x);
        runs((p(y0)..p(y1)).map(|y| (y, self.device(col, y))), ink)
    }
}

/// The runs of `(index, pixel)` that `hue` picks, as `(start, length)`.
fn runs(
    pixels: impl Iterator<Item = (usize, [u8; 3])>,
    hue: fn([u8; 3]) -> bool,
) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut open = false;
    for (i, c) in pixels {
        let ink = hue(c);
        match out.last_mut() {
            Some((_, len)) if ink && open => *len += 1,
            _ if ink => out.push((i, 1)),
            _ => {}
        }
        open = ink;
    }
    out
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

fn draw(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) {
    for _ in 0..4 {
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .expect("the window");
    }
    cx.run_until_parked();
}

/// `raw` drawn as the preview box, captured.
fn frame(raw: &str) -> Frame {
    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(AppleTextSystem::new()),
        Arc::new(IconAssets),
        || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Light, cx);
    });
    let window = (WIDTH + 40.0, 400.0);
    let raw = raw.to_owned();
    let handle: AnyWindowHandle = cx
        .update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(window.0), px(window.1)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_, cx| cx.new(|_| host(&raw)),
            )
            .map(|(h, _)| h)
        })
        .expect("the window");
    draw(&mut cx, handle);
    let image = cx.capture_screenshot(handle).expect("a screenshot");
    let width = image.width() as usize;
    Frame {
        raw: image.into_raw(),
        width,
        scale: width as f32 / window.0,
    }
}

/// Equal within what the renderer's colour conversion rounds off.
#[track_caller]
fn assert_rgb(got: [u8; 3], want: u32, what: &str) {
    let want = [(want >> 16) as u8, (want >> 8) as u8, want as u8];
    let off = got
        .iter()
        .zip(want)
        .map(|(g, w)| g.abs_diff(w))
        .max()
        .unwrap_or(0);
    assert!(off <= 3, "{what}: drew {got:?}, not {want:02x?}");
}

const RED: u32 = 0xff0000;
const GREEN: u32 = 0x00ff00;
const BLUE: u32 = 0x0000ff;
const ORANGE: u32 = 0xff8800;
const BLACK: u32 = 0x000000;
const WHITE: u32 = 0xffffff;

/// `border-color`'s four values land on their sides, and each corner is
/// split on the diagonal from its outer to its inner corner (the top and
/// bottom paint first, the sides over them); a transparent side leaves
/// its half of the corners empty. Every point checked here has
/// Chromium's colour in its screenshot of the same fragment.
#[test]
fn each_side_draws_in_its_own_colour() {
    if !metal() {
        return;
    }
    let f = frame(concat!(
        r#"<div style="width:120px;height:40px;border-width:6px;border-style:solid;border-color:#f00 #0f0 #00f #f80"></div>"#,
        r#"<div style="margin-top:10px;width:120px;height:30px;border:2px solid #000;border-left-color:#f00"></div>"#,
        r#"<div style="margin-top:10px;width:120px;height:30px;border:4px solid #00f;border-left-color:transparent"></div>"#,
    ));
    // Box 1: (33, 33) to (153, 73).
    let (x1, y1) = (X0 + 120.0, Y0 + 40.0);
    assert_rgb(f.at(X0 + 60.0, Y0 + 3.0), RED, "top");
    assert_rgb(f.at(x1 - 3.0, Y0 + 20.0), GREEN, "right");
    assert_rgb(f.at(X0 + 60.0, y1 - 3.0), BLUE, "bottom");
    assert_rgb(f.at(X0 + 3.0, Y0 + 20.0), ORANGE, "left");
    assert_rgb(f.at(X0 + 60.0, Y0 + 20.0), WHITE, "inside");
    // The corners: a pixel either side of each diagonal.
    assert_rgb(f.at(X0 + 4.0, Y0 + 1.0), RED, "top-left, top's half");
    assert_rgb(f.at(X0 + 1.0, Y0 + 4.0), ORANGE, "top-left, left's half");
    assert_rgb(f.at(x1 - 5.0, Y0 + 1.0), RED, "top-right, top's half");
    assert_rgb(f.at(x1 - 2.0, Y0 + 4.0), GREEN, "top-right, right's half");
    assert_rgb(
        f.at(x1 - 5.0, y1 - 2.0),
        BLUE,
        "bottom-right, bottom's half",
    );
    assert_rgb(
        f.at(x1 - 2.0, y1 - 5.0),
        GREEN,
        "bottom-right, right's half",
    );
    assert_rgb(f.at(X0 + 4.0, y1 - 2.0), BLUE, "bottom-left, bottom's half");
    assert_rgb(f.at(X0 + 1.0, y1 - 5.0), ORANGE, "bottom-left, left's half");
    // Box 2: (33, 83) to (153, 113), black but a red left side.
    let y2 = y1 + 10.0;
    assert_rgb(f.at(X0 + 1.0, y2 + 15.0), RED, "a longhand left colour");
    assert_rgb(
        f.at(X0 + 60.0, y2 + 1.0),
        BLACK,
        "the top keeps the shorthand's",
    );
    assert_rgb(f.at(X0 + 119.0, y2 + 15.0), BLACK, "the right too");
    assert_rgb(f.at(X0 + 60.0, y2 + 29.0), BLACK, "the bottom too");
    // Box 3: (33, 123) to (153, 153), blue with a transparent left side
    // (which paints last): the top and bottom stop at the left corners'
    // diagonals, as a transparent side counts as painted already.
    let (y3, y4) = (y2 + 40.0, y2 + 70.0);
    assert_rgb(f.at(X0 + 60.0, y3 + 2.0), BLUE, "the top");
    assert_rgb(f.at(X0 + 60.0, y4 - 2.0), BLUE, "the bottom");
    assert_rgb(f.at(X0 + 2.0, y3 + 15.0), WHITE, "no left side");
    assert_rgb(f.at(X0 + 0.5, y3 + 3.0), WHITE, "top-left, left's half");
    assert_rgb(f.at(X0 + 3.0, y3 + 0.5), BLUE, "top-left, top's half");
    assert_rgb(f.at(X0 + 0.5, y4 - 3.0), WHITE, "bottom-left, left's half");
    assert_rgb(f.at(X0 + 3.0, y4 - 0.5), BLUE, "bottom-left, bottom's half");
}

/// A rounded box's ring is split between its colours on the corners'
/// diagonals; outside the curve the page shows.
#[test]
fn a_rounded_box_splits_its_ring_between_colours() {
    if !metal() {
        return;
    }
    let f = frame(
        r#"<div style="width:120px;height:40px;border:4px solid;border-color:#f00 #00f;border-radius:10px"></div>"#,
    );
    let (x1, y1) = (X0 + 120.0, Y0 + 40.0);
    assert_rgb(f.at(X0 + 60.0, Y0 + 2.0), RED, "top");
    assert_rgb(f.at(X0 + 60.0, y1 - 2.0), RED, "bottom");
    assert_rgb(f.at(X0 + 2.0, Y0 + 20.0), BLUE, "left");
    assert_rgb(f.at(x1 - 2.0, Y0 + 20.0), BLUE, "right");
    // Inside the top-left curve, either side of the diagonal (the ring
    // between radius 10 and the inner radius 6, around (43, 43)).
    assert_rgb(f.at(X0 + 5.0, Y0 + 2.5), RED, "top-left, top's half");
    assert_rgb(f.at(X0 + 2.5, Y0 + 5.0), BLUE, "top-left, left's half");
    assert_rgb(f.at(x1 - 5.0, y1 - 2.5), RED, "bottom-right, bottom's half");
    assert_rgb(f.at(x1 - 2.5, y1 - 5.0), BLUE, "bottom-right, right's half");
    // The corner itself is outside the curve: the canvas's white.
    assert_rgb(f.at(X0 + 0.5, Y0 + 0.5), WHITE, "outside the curve");
}

/// 1 and 2 px dotted lines are square dots one width apart, with whole
/// dots at both ends (Chromium's `EnforceDotsAtEndpoints`); 5 px ones are
/// round and spread evenly from end to end.
#[test]
fn dotted_lines_draw_chromiums_dots() {
    if !metal() {
        return;
    }
    let f = frame(concat!(
        r#"<div style="width:100px;height:20px;border:1px dotted #000"></div>"#,
        r#"<div style="margin-top:10px;width:100px;height:20px;border:2px dotted #000"></div>"#,
        r#"<div style="margin-top:10px;width:101px;height:37px;border:5px dotted #000"></div>"#,
    ));
    let s = f.scale as usize;
    let x0 = (X0 * f.scale) as usize;
    // 1 px over 100 (even): a 2 px dot, then a dot every other px from 3.
    let top = f.row_runs(Y0 + 0.5, X0, X0 + 100.0);
    assert_eq!(top.len(), 1 + 49, "{top:?}");
    assert_eq!(top[0], (x0, 2 * s));
    for (k, run) in top.iter().enumerate().skip(1) {
        assert_eq!(*run, (x0 + (1 + 2 * k) * s, s), "dot {k}");
    }
    // 2 px over 100 (a multiple of 4): whole dots at both ends, the gaps
    // beside them 1 px; 4 px apart in between.
    let y = Y0 + 30.0;
    let top = f.row_runs(y + 1.0, X0, X0 + 100.0);
    assert_eq!(top.len(), 26, "{top:?}");
    assert_eq!(top[0], (x0, 2 * s));
    assert_eq!(top[1], (x0 + 3 * s, 2 * s));
    assert_eq!(top[2], (x0 + 7 * s, 2 * s));
    assert_eq!(top[25], (x0 + 98 * s, 2 * s));
    assert_eq!(top[24], (x0 + 95 * s, 2 * s));
    // The left side: 20 px, the same rule (4 between).
    let left = f.col_runs(X0 + 1.0, y, y + 20.0);
    assert_eq!(left.len(), 6, "{left:?}");
    // 5 px over 101: 11 round dots, centres 9.59 apart from 2.5 to 98.5;
    // over 37: 4, 10.67 apart.
    let y = Y0 + 60.0;
    let top = f.row_runs(y + 2.5, X0, X0 + 101.0);
    assert_eq!(top.len(), 11, "{top:?}");
    for (k, (start, len)) in top.iter().enumerate() {
        let centre = (*start as f32 + *len as f32 / 2.0) / f.scale - X0;
        let want = 2.5 + k as f32 * 9.59;
        assert!((centre - want).abs() <= 0.5, "dot {k}: {centre} vs {want}");
        // Round: as wide as the line through its middle, about 5 px.
        assert!((*len as f32 / f.scale - 5.0).abs() <= 1.0, "dot {k}: {len}");
    }
    // Round, not square: the row half a px in from the top crosses each
    // dot narrower than its middle row does.
    let edge = f.row_runs(y + 0.5, X0, X0 + 101.0);
    assert_eq!(edge.len(), 11);
    assert!(
        edge.iter().zip(&top).all(|(e, m)| e.1 < m.1),
        "{edge:?} vs {top:?}"
    );
    let left = f.col_runs(X0 + 2.5, y, y + 37.0);
    assert_eq!(left.len(), 4, "{left:?}");
}

/// A dotted cell edge collapses into a dotted line in the table, as the
/// cell's own border (its only edge) or as a strip (its edges differ),
/// and a dashed edge of the same width beats it (CSS 2.1 §17.6.2.1).
#[test]
fn a_dotted_table_edge_is_dotted_and_loses_to_dashed() {
    if !metal() {
        return;
    }
    let f = frame(concat!(
        r#"<table><tr><td style="padding:10px 20px;border-right:3px dotted #f00">a</td><td style="padding:10px 20px">b</td></tr></table>"#,
        r#"<table style="margin-top:10px"><tr><td style="padding:10px 20px;border-right:3px dotted #f00">a</td>"#,
        r#"<td style="padding:10px 20px;border-left:3px dashed #00f">b</td></tr></table>"#,
        r#"<table style="margin-top:20px"><tr><td style="padding:10px 20px;border-right:3px dotted #f00;border-bottom:3px solid #00f">a</td>"#,
        r#"<td style="padding:10px 20px">b</td></tr></table>"#,
    ));
    let s = f.scale as usize;
    // The first table (a 40 px row) and the third (from 110): a red edge
    // 3 px wide and the row tall, of square 3 px dots 3 apart down its
    // middle (Chromium draws 7 in each), not one line.
    for (what, y) in [("the cell's own border", Y0), ("a strip", Y0 + 110.0)] {
        let (x0, y0, x1, y1) = f
            .extent(red, X0, y, X0 + 200.0, y + 45.0)
            .unwrap_or_else(|| panic!("{what}: a red edge"));
        assert_eq!(x1 + 1 - x0, 3 * s, "{what}: 3 px wide");
        assert!(
            (y1 + 1 - y0) as f32 / f.scale >= 38.0,
            "{what}: the row tall: {y0}..{y1}"
        );
        let col = (x0 + x1) / 2;
        let dots = runs((y0..=y1).map(|y| (y, f.device(col, y))), red);
        assert!(dots.len() >= 6, "{what}: dotted: {dots:?}");
        for (k, (start, len)) in dots.iter().enumerate() {
            assert!(len.abs_diff(3 * s) <= 1, "{what}: dot {k}: {dots:?}");
            if let Some((next, _)) = dots.get(k + 1) {
                assert!(
                    next - start >= 6 * s - 2,
                    "{what}: a gap after dot {k}: {dots:?}"
                );
            }
        }
    }
    // The third table's other edge, solid.
    let (x0, _, x1, _) = f
        .extent(blue, X0, Y0 + 110.0, X0 + 200.0, Y0 + 160.0)
        .expect("a blue bottom");
    assert!((x1 + 1 - x0) as f32 / f.scale >= 40.0, "the cell wide");
    // The second table: the same edge is the dashed blue one, and no red.
    let (y2, y3) = (Y0 + 46.0, Y0 + 100.0);
    assert!(f.extent(red, X0, y2, X0 + 200.0, y3).is_none(), "no red");
    let (x0, _, x1, _) = f.extent(blue, X0, y2, X0 + 200.0, y3).expect("a blue edge");
    assert_eq!(x1 + 1 - x0, 3 * s, "3 px wide");
}

/// Dashed lines are Chromium's (U08k1): dashes three widths long and two
/// apart under 3 px, two long and one apart from 3 px, the gap stretched so
/// a side starts and ends on a whole dash (`SelectBestDashGap`); in a box of
/// alike sides each side runs edge to edge; a dashed collapsed table edge
/// draws the same as the cell's own border and as a strip. The positions
/// are Chromium's in its shot of the same fragment (2x, preflight's
/// `border-box`).
#[test]
fn dashed_lines_draw_chromiums_dashes() {
    if !metal() {
        return;
    }
    let f = frame(concat!(
        r#"<div style="width:100px;height:20px;border:2px dashed #000"></div>"#,
        r#"<div style="margin-top:10px;width:101px;height:37px;border:6px dashed #000"></div>"#,
        r#"<table style="margin-top:10px;border-collapse:collapse"><tr><td style="padding:10px 20px;border-right:3px dashed #f00">a</td><td style="padding:10px 20px">b</td></tr></table>"#,
        r#"<table style="margin-top:10px;border-collapse:collapse"><tr><td style="padding:10px 20px;border-right:3px dashed #f00;border-bottom:3px solid #00f">a</td><td style="padding:10px 20px">b</td></tr></table>"#,
    ));
    let css = |runs: Vec<(usize, usize)>, origin: f32| -> Vec<(f32, f32)> {
        runs.iter()
            .map(|(a, l)| (*a as f32 / f.scale - origin, *l as f32 / f.scale))
            .collect()
    };
    // 2 px over 100: ten 6 px dashes 4.44 apart (Chromium: 0, 10.5, 20.5,
    // 31, …, 94); over the 20 px side, three 1 apart (0, 7, 14).
    let top = css(f.row_runs(Y0 + 1.0, X0, X0 + 100.0), X0);
    assert_dashes(&top, 10, 6.0, 10.0 + 4.0 / 9.0, "2 px top");
    let left = css(f.col_runs(X0 + 1.0, Y0, Y0 + 20.0), Y0);
    assert_dashes(&left, 3, 6.0, 7.0, "2 px left");
    // 6 px over 101: six 12 px dashes 5.8 apart (0, 17.5, 35.5, 53.5, 71,
    // 89); over 37, three 0.5 apart (0, 12.5, 25).
    let y = Y0 + 30.0;
    let top = css(f.row_runs(y + 3.0, X0, X0 + 101.0), X0);
    assert_dashes(&top, 6, 12.0, 17.8, "6 px top");
    let left = css(f.col_runs(X0 + 3.0, y, y + 37.0), y);
    assert_dashes(&left, 3, 12.0, 12.5, "6 px left");
    // A 3 px red edge the 40 px row tall: five 6 px dashes 2.5 apart (from
    // the edge's top: 0, 8.5, 17, 25.5, 34), as the cell's own border and
    // as a strip beside a solid edge.
    let s = f.scale as usize;
    for (what, y) in [("the cell's own border", y + 40.0), ("a strip", y + 90.0)] {
        let (x0, y0, x1, y1) = f
            .extent(red, X0, y, X0 + 200.0, y + 48.0)
            .unwrap_or_else(|| panic!("{what}: a red edge"));
        assert_eq!(x1 + 1 - x0, 3 * s, "{what}: 3 px wide");
        let col = (x0 + x1) / 2;
        let dashes = runs((y0..=y1).map(|y| (y, f.device(col, y))), red);
        let dashes = css(dashes, y0 as f32 / f.scale);
        assert_dashes(&dashes, 5, 6.0, 8.5, what);
    }
}

/// The colour runs (not white) down the window column `x` from `y0` to
/// `y1`, or along the row `y` from `x0` to `x1`, as `(start, length,
/// colour)` in CSS px from `y0` / `x0`.
impl Frame {
    fn col_shades(&self, x: f32, y0: f32, y1: f32) -> Vec<(f32, f32, [u8; 3])> {
        let p = |v: f32| (v * self.scale) as usize;
        let col = p(x);
        self.shades((p(y0)..p(y1)).map(|y| (y, self.device(col, y))), y0)
    }

    fn row_shades(&self, y: f32, x0: f32, x1: f32) -> Vec<(f32, f32, [u8; 3])> {
        let p = |v: f32| (v * self.scale) as usize;
        let row = p(y);
        self.shades((p(x0)..p(x1)).map(|x| (x, self.device(x, row))), x0)
    }

    fn shades(
        &self,
        pixels: impl Iterator<Item = (usize, [u8; 3])>,
        origin: f32,
    ) -> Vec<(f32, f32, [u8; 3])> {
        let mut out: Vec<(usize, usize, [u8; 3])> = Vec::new();
        for (i, c) in pixels {
            if !ink(c) {
                continue;
            }
            match out.last_mut() {
                Some((start, len, last)) if *start + *len == i && close(*last, c) => *len += 1,
                _ => out.push((i, 1, c)),
            }
        }
        out.into_iter()
            .map(|(a, n, c)| (a as f32 / self.scale - origin, n as f32 / self.scale, c))
            .collect()
    }
}

/// Within what the renderer's colour conversion rounds off.
fn close(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 3)
}

/// `got` is the runs `want` (start, length, colour), to the device pixel
/// and within the colour conversion's rounding.
#[track_caller]
fn assert_shades(got: &[(f32, f32, [u8; 3])], want: &[(f32, f32, u32)], what: &str) {
    let hex = |c: u32| [(c >> 16) as u8, (c >> 8) as u8, c as u8];
    let same = got.len() == want.len()
        && got.iter().zip(want).all(|((a, n, c), (wa, wn, wc))| {
            (a - wa).abs() < 0.26 && (n - wn).abs() < 0.26 && close(*c, hex(*wc))
        });
    assert!(same, "{what}: drew {got:?}, not {want:x?}");
}

/// The dark and light shades of #c96442 (Chromium's: its `Color::Dark()`
/// and the colour itself).
const ACCENT: u32 = 0xc96442;
const ACCENT_DARK: u32 = 0x753a26;

/// `double` draws two stripes a third of the width each, a third apart,
/// at 3 px and up (solid under it), round a square corner as two rings,
/// and a differently coloured side is cut on the corner's diagonal. Every
/// position and colour here is Chromium's in its shot of the same fragment
/// (`t1-double`).
#[test]
fn double_lines_draw_two_stripes_a_third_wide() {
    if !metal() {
        return;
    }
    let f = frame(concat!(
        r#"<div style="width:100px;height:30px;border:1px double #000"></div>"#,
        r#"<div style="margin-top:10px;width:100px;height:30px;border:2px double #000"></div>"#,
        r#"<div style="margin-top:10px;width:100px;height:30px;border:3px double #000"></div>"#,
        r#"<div style="margin-top:10px;width:100px;height:30px;border:6px double #000"></div>"#,
        r#"<div style="margin-top:10px;width:100px;height:30px;border:9px double #000"></div>"#,
        r#"<div style="margin-top:10px;width:100px;height:30px;border:9px double #00f;border-top-color:#f00"></div>"#,
    ));
    // Boxes 40 apart: each side's stripes across it, top and left.
    let stripes: [&[(f32, f32, u32)]; 5] = [
        &[(0.0, 1.0, BLACK)],
        &[(0.0, 2.0, BLACK)],
        &[(0.0, 1.0, BLACK), (2.0, 1.0, BLACK)],
        &[(0.0, 2.0, BLACK), (4.0, 2.0, BLACK)],
        &[(0.0, 3.0, BLACK), (6.0, 3.0, BLACK)],
    ];
    for (k, want) in stripes.iter().enumerate() {
        let y = Y0 + 40.0 * k as f32;
        let what = format!("{} px", [1, 2, 3, 6, 9][k]);
        assert_shades(
            &f.col_shades(X0 + 50.0, y, y + 10.0),
            want,
            &format!("{what} top"),
        );
        assert_shades(
            &f.row_shades(y + 15.0, X0, X0 + 10.0),
            want,
            &format!("{what} left"),
        );
    }
    // The 9 px box's top-left corner: the outer stripe, the gap and the
    // inner stripe go square round it.
    let y = Y0 + 160.0;
    for (dx, dy, want) in [
        (1.5, 1.5, BLACK),
        (4.5, 1.5, BLACK),
        (1.5, 4.5, BLACK),
        (4.5, 4.5, WHITE),
        (7.5, 4.5, WHITE),
        (4.5, 7.5, WHITE),
        (7.5, 7.5, BLACK),
        (7.5, 1.5, BLACK),
        (1.5, 7.5, BLACK),
    ] {
        assert_rgb(
            f.at(X0 + dx, y + dy),
            want,
            &format!("9 px corner at ({dx}, {dy})"),
        );
    }
    // A red top on a blue double box: each stripe cut on the diagonals.
    let y = Y0 + 200.0;
    for (dx, dy, want) in [
        (2.5, 0.5, RED),
        (0.5, 2.5, BLUE),
        (8.5, 6.5, RED),
        (6.5, 8.5, BLUE),
        (50.0, 1.5, RED),
        (50.0, 4.5, WHITE),
        (50.0, 7.5, RED),
        (97.5, 0.5, RED),
        (99.5, 2.5, BLUE),
        (1.5, 15.0, BLUE),
        (4.5, 15.0, WHITE),
        (7.5, 15.0, BLUE),
    ] {
        assert_rgb(
            f.at(X0 + dx, y + dy),
            want,
            &format!("red top at ({dx}, {dy})"),
        );
    }
}

/// The 3-D styles shade each side, and each half of a groove or ridge, in
/// Blink's dark and light shades: the outer and inner halves of the top
/// and left sides the other way round from the bottom and right; the
/// shade changes on the top-right and bottom-left diagonals; a colour too
/// dark to shade has its light side lightened; `currentColor` is light
/// grey; a 3 px groove splits 2 and 1 (the top / left band the larger);
/// a 1 px groove is solid, a 1 px inset still shaded. Every value is
/// Chromium's in its shot of the same fragment (`t2-3d`).
#[test]
fn the_3d_styles_shade_each_half_and_side() {
    if !metal() {
        return;
    }
    let f = frame(concat!(
        r#"<div style="display:flex;gap:10px">"#,
        r#"<div style="width:60px;height:40px;border:8px groove #c96442"></div>"#,
        r#"<div style="width:60px;height:40px;border:8px ridge #c96442"></div>"#,
        r#"<div style="width:60px;height:40px;border:8px inset #c96442"></div>"#,
        r#"<div style="width:60px;height:40px;border:8px outset #c96442"></div></div>"#,
        r#"<div style="margin-top:10px;display:flex;gap:10px">"#,
        r#"<div style="width:60px;height:40px;border:8px outset #1a1a1a"></div>"#,
        r#"<div style="width:60px;height:40px;border:8px inset"></div>"#,
        r#"<div style="width:60px;height:40px;border:3px groove #c96442"></div>"#,
        r#"<div style="width:60px;height:40px;border:1px groove #c96442"></div>"#,
        r#"<div style="width:60px;height:40px;border:1px inset #c96442"></div></div>"#,
    ));
    let (d, l) = (ACCENT_DARK, ACCENT);
    // (style, top outer, top inner, bottom outer, bottom inner): the left
    // side as the top, the right as the bottom.
    for (j, (style, t_out, t_in, b_out, b_in)) in [
        ("groove", d, l, l, d),
        ("ridge", l, d, d, l),
        ("inset", d, d, l, l),
        ("outset", l, l, d, d),
    ]
    .into_iter()
    .enumerate()
    {
        let x = X0 + 70.0 * j as f32;
        for (dx, dy, want, what) in [
            (30.0, 2.0, t_out, "top outer"),
            (30.0, 6.0, t_in, "top inner"),
            (2.0, 20.0, t_out, "left outer"),
            (6.0, 20.0, t_in, "left inner"),
            (30.0, 38.0, b_out, "bottom outer"),
            (30.0, 34.0, b_in, "bottom inner"),
            (58.0, 20.0, b_out, "right outer"),
            (54.0, 20.0, b_in, "right inner"),
            // The top-right corner, either side of its diagonal.
            (55.0, 1.5, t_out, "top-right, top's half"),
            (58.5, 5.0, b_out, "top-right, right's half"),
            // The bottom-left one.
            (1.5, 35.0, t_out, "bottom-left, left's half"),
            (5.0, 38.5, b_out, "bottom-left, bottom's half"),
        ] {
            assert_rgb(f.at(x + dx, Y0 + dy), want, &format!("{style} {what}"));
        }
    }
    let y = Y0 + 50.0;
    // #1a1a1a is too dark to shade: black and Light() of it.
    assert_rgb(f.at(X0 + 30.0, y + 2.0), 0x6e6e6e, "dark outset top");
    assert_rgb(f.at(X0 + 2.0, y + 20.0), 0x6e6e6e, "dark outset left");
    assert_rgb(f.at(X0 + 30.0, y + 38.0), BLACK, "dark outset bottom");
    assert_rgb(f.at(X0 + 58.0, y + 20.0), BLACK, "dark outset right");
    // `border: 8px inset`: rgb(238, 238, 238), darkened top and left.
    let x = X0 + 70.0;
    assert_rgb(f.at(x + 30.0, y + 2.0), 0x9a9a9a, "currentColor inset top");
    assert_rgb(f.at(x + 2.0, y + 20.0), 0x9a9a9a, "currentColor inset left");
    assert_rgb(
        f.at(x + 30.0, y + 38.0),
        0xeeeeee,
        "currentColor inset bottom",
    );
    assert_rgb(
        f.at(x + 58.0, y + 20.0),
        0xeeeeee,
        "currentColor inset right",
    );
    // 3 px groove: the top / left band 2 px, the other 1.
    let x = X0 + 140.0;
    assert_shades(
        &f.col_shades(x + 30.0, y, y + 4.0),
        &[(0.0, 2.0, d), (2.0, 1.0, l)],
        "3 px top",
    );
    assert_shades(
        &f.col_shades(x + 30.0, y + 36.0, y + 40.0),
        &[(1.0, 2.0, d), (3.0, 1.0, l)],
        "3 px bottom",
    );
    assert_shades(
        &f.row_shades(y + 20.0, x, x + 4.0),
        &[(0.0, 2.0, d), (2.0, 1.0, l)],
        "3 px left",
    );
    assert_shades(
        &f.row_shades(y + 20.0, x + 56.0, x + 60.0),
        &[(1.0, 2.0, d), (3.0, 1.0, l)],
        "3 px right",
    );
    // 1 px groove: the plain colour all round; 1 px inset: shaded.
    let x = X0 + 210.0;
    for (dx, dy) in [(30.0, 0.5), (30.0, 39.5), (0.5, 20.0), (59.5, 20.0)] {
        assert_rgb(
            f.at(x + dx, y + dy),
            ACCENT,
            &format!("1 px groove at ({dx}, {dy})"),
        );
    }
    let x = X0 + 280.0;
    for (dx, dy, want) in [
        (30.0, 0.5, d),
        (0.5, 20.0, d),
        (30.0, 39.5, l),
        (59.5, 20.0, l),
    ] {
        assert_rgb(
            f.at(x + dx, y + dy),
            want,
            &format!("1 px inset at ({dx}, {dy})"),
        );
    }
}

/// On a rounded box a double's stripes and a ridge's halves follow the
/// curve (rings between rounded rects), and the ridge's shade changes on
/// the top-right and bottom-left diagonals. Chromium's values in its shot
/// of the same fragment (`t3-rounded`).
#[test]
fn a_rounded_double_and_ridge_follow_the_curve() {
    if !metal() {
        return;
    }
    let f = frame(concat!(
        r#"<div style="display:flex;gap:10px">"#,
        r#"<div style="width:100px;height:50px;border:6px double #00f;border-radius:14px"></div>"#,
        r#"<div style="width:100px;height:50px;border:8px ridge #c96442;border-radius:14px"></div></div>"#,
    ));
    let stripes = [(0.0, 2.0, BLUE), (4.0, 2.0, BLUE)];
    assert_shades(
        &f.col_shades(X0 + 50.0, Y0, Y0 + 8.0),
        &stripes,
        "double top",
    );
    assert_shades(
        &f.row_shades(Y0 + 25.0, X0, X0 + 8.0),
        &stripes,
        "double left",
    );
    // Down the top-left corner's diagonal: the outer stripe (radius 14 to
    // 12 about (14, 14)), the gap, the inner stripe (10 to 8).
    for (d, want) in [
        (4.9, BLUE),
        (6.0, WHITE),
        (7.3, BLUE),
        (2.6, WHITE),
        (9.0, WHITE),
    ] {
        assert_rgb(f.at(X0 + d, Y0 + d), want, &format!("double corner at {d}"));
    }
    let x = X0 + 110.0;
    let (d, l) = (ACCENT_DARK, ACCENT);
    assert_shades(
        &f.col_shades(x + 50.0, Y0, Y0 + 10.0),
        &[(0.0, 4.0, l), (4.0, 4.0, d)],
        "ridge top",
    );
    assert_shades(
        &f.row_shades(Y0 + 25.0, x + 90.0, x + 100.0),
        &[(2.0, 4.0, l), (6.0, 4.0, d)],
        "ridge right",
    );
    for (dx, dy, want, what) in [
        (92.0, 2.0, l, "top-right, the top's outer half"),
        (86.0, 3.0, l, "the top's outer half before the corner"),
        (93.0, 9.0, l, "top-right, the right's inner half"),
        (7.0, 44.0, d, "bottom-left, the bottom's outer half"),
        (11.0, 49.0, d, "the bottom's outer half"),
        (3.0, 39.0, l, "bottom-left, the left's outer half"),
        (2.0, 47.0, WHITE, "outside the bottom-left curve"),
    ] {
        assert_rgb(f.at(x + dx, Y0 + dy), want, &format!("ridge {what}"));
    }
}

/// A collapsed double or 3-D edge is drawn on its own, as Chromium paints
/// collapsed edges: a 6 px double beats a 6 px solid edge and draws its two
/// stripes; an `inset` edge is drawn (and ranked) as `ridge`, so it beats
/// an `outset` one (drawn as `groove`); a groove edge beside a solid one
/// keeps its two shades. Chromium's in its shot of the same tables
/// (`t4-table`).
#[test]
fn a_collapsed_double_or_3d_edge_is_drawn_on_its_own() {
    if !metal() {
        return;
    }
    let f = frame(concat!(
        r#"<table style="border-collapse:collapse"><tr><td style="padding:10px 20px;border-right:6px double #f00">a</td>"#,
        r#"<td style="padding:10px 20px;border-left:6px solid #00f">b</td></tr></table>"#,
        r#"<table style="margin-top:20px;border-collapse:collapse"><tr><td style="padding:10px 20px;border-right:8px inset #c96442">a</td>"#,
        r#"<td style="padding:10px 20px;border-left:8px outset #00f">b</td></tr></table>"#,
        r#"<table style="margin-top:20px;border-collapse:collapse"><tr><td style="padding:10px 20px;border-right:8px groove #c96442;border-bottom:4px solid #00f">a</td>"#,
        r#"<td style="padding:10px 20px">b</td></tr></table>"#,
    ));
    let s = f.scale as usize;
    // The double: red, 6 px wide, about the row tall; two 2 px stripes
    // 2 apart; no blue.
    let (x0, y0, x1, y1) = f
        .extent(red, X0, Y0 - 2.0, X0 + 200.0, Y0 + 50.0)
        .expect("a red edge");
    assert_eq!(x1 + 1 - x0, 6 * s, "6 px wide");
    assert!(
        (y1 + 1 - y0) as f32 / f.scale >= 38.0,
        "the row tall: {y0}..{y1}"
    );
    let mid = (y0 + y1) as f32 / 2.0 / f.scale;
    let left = x0 as f32 / f.scale;
    assert_shades(
        &f.row_shades(mid, left, left + 6.0),
        &[(0.0, 2.0, RED), (4.0, 2.0, RED)],
        "the double's stripes",
    );
    assert!(
        f.extent(blue, X0, Y0 - 2.0, X0 + 200.0, Y0 + 50.0)
            .is_none(),
        "no blue"
    );
    // Inset against outset: the inset wins, drawn as a ridge (light, then
    // dark); no blue.
    let (top, bottom) = (Y0 + 55.0, Y0 + 110.0);
    let (x0, y0, x1, y1) = f
        .extent(accent_dark, X0, top, X0 + 200.0, bottom)
        .expect("the inset edge's dark half");
    let mid = (y0 + y1) as f32 / 2.0 / f.scale;
    let left = x0 as f32 / f.scale - 4.0;
    assert_eq!(x1 + 1 - x0, 4 * s, "a 4 px dark half");
    assert_shades(
        &f.row_shades(mid, left, left + 8.0),
        &[(0.0, 4.0, ACCENT), (4.0, 4.0, ACCENT_DARK)],
        "inset as ridge",
    );
    assert!(
        f.extent(blue, X0, top, X0 + 200.0, bottom).is_none(),
        "the outset edge lost"
    );
    // The groove: dark, then light, beside the cell's solid blue bottom.
    let (top, bottom) = (Y0 + 115.0, Y0 + 175.0);
    let (x0, y0, _, _) = f
        .extent(accent_dark, X0, top, X0 + 200.0, bottom)
        .expect("the groove's dark half");
    let left = x0 as f32 / f.scale;
    let mid = y0 as f32 / f.scale + 20.0;
    assert_shades(
        &f.row_shades(mid, left, left + 8.0),
        &[(0.0, 4.0, ACCENT_DARK), (4.0, 4.0, ACCENT)],
        "groove",
    );
    let (bx0, _, bx1, by1) = f
        .extent(blue, X0, top, X0 + 200.0, bottom)
        .expect("a blue bottom");
    assert!((bx1 + 1 - bx0) as f32 / f.scale >= 40.0, "the cell wide");
    assert!(by1 > y0, "under the cell");
}

/// A cell whose four collapsed edges are one 3-D line is still drawn edge
/// by edge, as Chromium paints collapsed edges, not as a mitered box: at
/// its top-left junction the top edge's two halves run out to the cell's
/// outer left, over the left edge. Chromium's in its shot of the same
/// table (`t5-cells`): 2 px in, light 0-4, dark 4-8, light 8-20; 6 px in,
/// light 0-4, dark 4-20.
#[test]
fn an_alike_3d_cell_border_is_drawn_edge_by_edge() {
    if !metal() {
        return;
    }
    let f = frame(
        r#"<table style="border-collapse:collapse"><tr><td style="padding:10px 20px;border:8px ridge #c96442">a</td></tr></table>"#,
    );
    let (x0, y0, _, _) = f
        .extent(accent, X0 - 10.0, Y0 - 10.0, X0 + 200.0, Y0 + 100.0)
        .expect("the ridge");
    let (left, top) = (x0 as f32 / f.scale, y0 as f32 / f.scale);
    assert_shades(
        &f.col_shades(left + 2.0, top, top + 20.0),
        &[
            (0.0, 4.0, ACCENT),
            (4.0, 4.0, ACCENT_DARK),
            (8.0, 12.0, ACCENT),
        ],
        "the top edge over the left at their junction",
    );
    assert_shades(
        &f.col_shades(left + 6.0, top, top + 20.0),
        &[(0.0, 4.0, ACCENT), (4.0, 16.0, ACCENT_DARK)],
        "the left edge's inner half under the top's",
    );
}

fn accent(c: [u8; 3]) -> bool {
    close(c, [0xc9, 0x64, 0x42])
}

fn accent_dark(c: [u8; 3]) -> bool {
    close(c, [0x75, 0x3a, 0x26])
}

/// `n` dashes `len` long, starting `step` apart from 0, within what the
/// device pixels and their antialiasing round off.
#[track_caller]
fn assert_dashes(runs: &[(f32, f32)], n: usize, len: f32, step: f32, what: &str) {
    assert_eq!(runs.len(), n, "{what}: {runs:?}");
    for (k, (start, l)) in runs.iter().enumerate() {
        let want = k as f32 * step;
        assert!(
            (start - want).abs() <= 0.75,
            "{what}: dash {k} at {start}, not {want}: {runs:?}"
        );
        assert!(
            (l - len).abs() <= 1.0,
            "{what}: dash {k} {l} long, not {len}: {runs:?}"
        );
    }
}

/// Rounded dotted and dashed boxes, 104 x 80, four to a row 12 apart:
/// (style, width, radius).
const ROUNDED: [(&str, f32, f32); 6] = [
    ("dotted", 3.0, 12.0),
    ("dotted", 5.0, 24.0),
    ("dashed", 2.0, 24.0),
    ("dashed", 3.0, 24.0),
    ("dotted", 1.0, 6.0),
    ("dotted", 6.0, 24.0),
];

/// Where Chromium's 2x shot of [`ROUNDED`] has each box's dots and dashes
/// down its right edge, along its bottom and up its left edge (the
/// straight parts: past the first, second and third corners), px from
/// the box's corner ([`mark_centres`] over Chromium's shot:
/// `par/cl-U08k2/scratch/py/pixexpect.py`).
const ROUNDED_IN_CHROMIUM: [[&[f32]; 3]; 6] = [
    [
        &[
            18.375, 24.375, 30.375, 36.375, 42.375, 48.375, 54.375, 60.375,
        ],
        &[
            14.833, 20.833, 26.833, 32.833, 38.833, 44.833, 50.833, 56.833, 62.833, 68.833, 74.833,
            80.833, 86.833,
        ],
        &[16.0, 22.0, 28.0, 34.0, 40.0, 46.0, 52.0, 58.0, 64.0],
    ],
    [
        &[34.364, 44.487],
        &[35.263, 45.351, 55.449, 65.522, 75.605],
        &[31.072, 41.197, 51.344],
    ],
    [
        &[34.625, 44.625],
        &[27.794, 37.763, 47.731, 57.700, 67.669],
        &[36.0, 46.0],
    ],
    [
        &[35.125, 44.250],
        &[27.5, 36.624, 45.738, 54.854, 63.985, 73.081],
        &[31.75, 40.875, 50.0],
    ],
    [
        &[
            7.125, 9.125, 11.125, 13.125, 15.125, 17.125, 19.125, 21.125, 23.125, 25.125, 27.125,
            29.125, 31.125, 33.125, 35.125, 37.125, 39.125, 41.125, 43.125, 45.125, 47.125, 49.125,
            51.125, 53.125, 55.125, 57.125, 59.125, 61.125, 63.125, 65.125, 67.125, 69.125, 71.125,
        ],
        &[
            8.227, 10.227, 12.227, 14.227, 16.227, 18.227, 20.227, 22.227, 24.227, 26.227, 28.227,
            30.227, 32.227, 34.227, 36.227, 38.227, 40.227, 42.227, 44.227, 46.227, 48.227, 50.227,
            52.227, 54.227, 56.227, 58.227, 60.227, 62.227, 64.227, 66.227, 68.227, 70.227, 72.227,
            74.227, 76.227, 78.227, 80.227, 82.227, 84.227, 86.227, 88.227, 90.227, 92.227, 94.227,
            96.227,
        ],
        &[
            7.625, 9.625, 11.625, 13.625, 15.625, 17.625, 19.625, 21.625, 23.625, 25.625, 27.625,
            29.625, 31.625, 33.625, 35.625, 37.625, 39.625, 41.625, 43.625, 45.625, 47.625, 49.625,
            51.625, 53.625, 55.625, 57.625, 59.625, 61.625, 63.625, 65.625, 67.625, 69.625, 71.625,
        ],
    ],
    [
        &[29.499, 41.249],
        &[33.305, 45.099, 56.929, 68.695],
        &[27.499, 39.249, 50.999],
    ],
];

/// The marks along the device row (or column) through window `fixed`
/// from `a` to `b`: runs of more than 10% ink, each one's centre its
/// ink-weighted mean (so antialiasing places it finer than a device px),
/// those touching the ends left out; window px.
fn mark_centres(f: &Frame, fixed: f32, a: f32, b: f32, vertical: bool) -> Vec<f32> {
    let p = |v: f32| (v * f.scale) as usize;
    let (lo, hi) = (p(a), p(b));
    let mut out = Vec::new();
    let mut run: Vec<(usize, f32)> = Vec::new();
    for i in lo..hi {
        let c = if vertical {
            f.device(p(fixed), i)
        } else {
            f.device(i, p(fixed))
        };
        let v = 1.0 - c.iter().map(|v| f32::from(*v)).sum::<f32>() / (3.0 * 255.0);
        if v > 0.1 {
            run.push((i, v));
            continue;
        }
        if run.first().is_some_and(|(j, _)| *j > lo) {
            let m: f32 = run.iter().map(|(_, v)| v).sum();
            let c: f32 = run.iter().map(|(j, v)| (*j as f32 + 0.5) * v).sum();
            out.push(c / m / f.scale);
        }
        run.clear();
    }
    out
}

/// A rounded dotted or dashed border keeps Chromium's phase all the way
/// round (U08k2): the pattern is laid along Blink's centre path (half
/// each width in, in whole px), its gap picked from that path's length in
/// whole px, and placed by Skia's measure of its corners at the canvas's
/// scale. Each dot and dash past the first, second and third corners sits
/// within half a px of Chromium's, in its 2x shot of the same boxes.
#[test]
fn rounded_dots_and_dashes_keep_chromiums_phase_past_each_corner() {
    if !metal() {
        return;
    }
    let raw: String = std::iter::once(r#"<div style="display:flex;flex-wrap:wrap;gap:12px">"#.to_owned())
        .chain(ROUNDED.iter().map(|(line, w, r)| {
            format!(
                r#"<div style="flex:none;width:104px;height:80px;border-style:{line};border-color:#000;border-width:{w}px;border-radius:{r}px"></div>"#
            )
        }))
        .chain(std::iter::once("</div>".to_owned()))
        .collect();
    let f = frame(&raw);
    let (bw, bh) = (104.0, 80.0);
    for (k, ((line, w, r), want)) in ROUNDED.iter().zip(ROUNDED_IN_CHROMIUM).enumerate() {
        let x = X0 + (k % 4) as f32 * (bw + 12.0);
        let y = Y0 + (k / 4) as f32 * (bh + 12.0);
        let got = [
            mark_centres(&f, x + bw - w / 2.0, y + r, y + bh - r, true)
                .iter()
                .map(|c| c - y)
                .collect::<Vec<_>>(),
            mark_centres(&f, y + bh - w / 2.0, x + r, x + bw - r, false)
                .iter()
                .map(|c| c - x)
                .collect(),
            mark_centres(&f, x + w / 2.0, y + r, y + bh - r, true)
                .iter()
                .map(|c| c - y)
                .collect(),
        ];
        let lens = [bh, bw, bh];
        for (edge, ((got, want), len)) in ["right", "bottom", "left"]
            .iter()
            .zip(got.iter().zip(want).zip(lens))
        {
            let what = format!("{w}px {line} radius {r}, {edge} edge");
            // A mark across a scan's end may count on one side only: each
            // of Chromium's clear of the ends has one of ours within half a
            // px, and each of ours a bit further in one of Chromium's.
            let inside = |c: f32, m: f32| c >= r + m && c <= len - r - m;
            let near = |c: f32, of: &[f32]| of.iter().any(|g| (g - c).abs() <= 0.5);
            assert!(want.iter().any(|c| inside(*c, 1.5)), "{what}: {want:?}");
            for c in want.iter().filter(|c| inside(**c, 1.5)) {
                assert!(
                    near(*c, got),
                    "{what}: Chromium's {c} ({got:?} vs {want:?})"
                );
            }
            for g in got.iter().filter(|g| inside(**g, 2.0)) {
                assert!(near(*g, want), "{what}: our {g} ({got:?} vs {want:?})");
            }
        }
    }
}

/// A pixel's colour family, as the junction tests read them: `r`ed, `g`reen
/// (#0a0), `b`lue, `o`range (#f80), blac`k`, white (`.`), or `?`.
fn family(c: [u8; 3]) -> char {
    let [r, g, b] = c;
    match () {
        _ if c == [255, 255, 255] => '.',
        _ if r > 200 && g < 60 && b < 60 => 'r',
        _ if g > 140 && r < 60 && b < 60 => 'g',
        _ if b > 200 && r < 60 => 'b',
        _ if r > 200 && (100..170).contains(&g) && b < 60 => 'o',
        _ if r.max(g).max(b) < 40 => 'k',
        _ => '?',
    }
}

/// Any colour but black, white and grey (a border, not text).
fn vivid(c: [u8; 3]) -> bool {
    !matches!(family(c), '.' | 'k' | '?')
}

/// Red or Blink's dark shade of it (#ab0000).
fn reddish(c: [u8; 3]) -> bool {
    c[0] > 150 && c[1] < 60 && c[2] < 60
}

impl Frame {
    /// The runs of colour families along device row `fixed` (down device
    /// column `fixed` when `vertical`) from device `a` to `b`, as `(start,
    /// length, family)` in device px, only those `keep` holds.
    fn families(
        &self,
        vertical: bool,
        fixed: usize,
        a: usize,
        b: usize,
        keep: &str,
    ) -> Vec<(usize, usize, char)> {
        let mut out: Vec<(usize, usize, char)> = Vec::new();
        for i in a..b {
            let c = family(if vertical {
                self.device(fixed, i)
            } else {
                self.device(i, fixed)
            });
            match out.last_mut() {
                Some((start, len, last)) if *start + *len == i && *last == c => *len += 1,
                _ => out.push((i, 1, c)),
            }
        }
        out.retain(|r| keep.contains(r.2));
        out
    }
}

/// Collapsed-table junctions as Chromium paints them (U08k8): each edge
/// whole, in its order, reaching into the junctions it wins. Every run here
/// is Chromium's, in device px, in its 2x shot of the same tables
/// (`pt1-junctions`).
#[test]
fn collapsed_junctions_paint_as_chromium_paints_them() {
    if !metal() {
        return;
    }
    let f = frame(concat!(
        r#"<table><tr><td style="padding:10px 20px;border:8px solid;border-color:#f00 #0a0 #00f #f80">a</td></tr></table>"#,
        r#"<table style="margin-top:10px"><tr><td style="padding:10px 20px;border:9px double #f00">a</td>"#,
        r#"<td style="padding:10px 20px;border:9px double #0a0">b</td></tr><tr><td style="padding:10px 20px;border:9px double #00f">c</td>"#,
        r#"<td style="padding:10px 20px;border:9px double #f80">d</td></tr></table>"#,
        r#"<table style="margin-top:10px;border:8px solid #f00"><tr><td style="padding:10px 20px;border:2px solid #00f">a</td>"#,
        r#"<td style="padding:10px 20px;border:2px solid #00f">b</td></tr></table>"#,
        r#"<table style="margin-top:10px"><tr><td style="padding:6px 10px;border-right:6px double #f00">double</td>"#,
        r#"<td style="padding:6px 10px;border-bottom:8px solid #00f">solid</td></tr></table>"#,
        r#"<table style="margin-top:10px"><tr><td style="padding:6px 10px;border-right:6px double #f00">double</td>"#,
        r#"<td style="padding:6px 10px">none</td><td style="padding:6px 10px;border-bottom:8px solid #00f">solid</td></tr></table>"#,
    ));
    let s = f.scale as usize;
    let table = |y0: f32, y1: f32| {
        f.extent(vivid, X0 - 4.0, Y0 + y0, X0 + 300.0, Y0 + y1)
            .unwrap_or_else(|| panic!("a table in {y0}..{y1}"))
    };
    // A lone cell, a colour per 8 px side. Chromium: along the top, red,
    // then green for 16 (the right edge over the top's end); down the
    // left, red 16 (the top over the left), orange, blue 16 (the bottom
    // over the left's end); down the right, green, then blue 16.
    let (x0, y0, x1, y1) = table(-4.0, 61.0);
    let (w, h) = (x1 + 1 - x0, y1 + 1 - y0);
    let edge = 8 * s;
    assert_eq!(
        f.families(false, y0 + 4 * s, x0, x1 + 1, "rgbo"),
        [(x0, w - edge, 'r'), (x1 + 1 - edge, edge, 'g')],
        "the top"
    );
    assert_eq!(
        f.families(true, x0 + 4 * s, y0, y1 + 1, "rgbo"),
        [
            (y0, edge, 'r'),
            (y0 + edge, h - 2 * edge, 'o'),
            (y1 + 1 - edge, edge, 'b')
        ],
        "the left"
    );
    assert_eq!(
        f.families(true, x1 - 4 * s, y0, y1 + 1, "rgbo"),
        [(y0, h - edge, 'g'), (y1 + 1 - edge, edge, 'b')],
        "the right"
    );
    // Four 9 px double cells: the top-left cell's bottom and right edges
    // both run through the middle junction (a "#": red stripes 6 device px
    // wide and 6 apart crossing, white only in the middle), the top-right
    // cell's bottom starts after it, the bottom-left's right below it.
    let (x0, y0, x1, _) = table(61.0, 178.0);
    let across = f.families(false, y0 + 30 * s, x0, x1 + 1, "rgbo");
    let down = f.families(true, x0 + 30 * s, y0, y0 + 120 * s, "rgbo");
    let stripe = 3 * s;
    for (what, runs) in [("across row 0", &across), ("down column 0", &down)] {
        let lens: Vec<_> = runs.iter().map(|r| (r.1, r.2)).collect();
        assert_eq!(
            lens[..4],
            [(stripe, 'r'); 4],
            "{what}: two red doubles: {runs:?}"
        );
        assert_eq!(runs[3].0 - runs[2].0, 2 * stripe, "{what}: {runs:?}");
    }
    let (jx, jy) = (across[2].0, down[2].0);
    for dy in 0..9 * s {
        for dx in 0..9 * s {
            let line = |d: usize| d < stripe || d >= 2 * stripe;
            let want = if line(dx) || line(dy) { 'r' } else { '.' };
            let got = family(f.device(jx + dx, jy + dy));
            assert_eq!(got, want, "the middle junction at +({dx}, {dy})");
        }
    }
    for d in [0, 2 * stripe] {
        assert_eq!(family(f.device(jx + 9 * s, jy + d)), 'g', "after it, +{d}");
        assert_eq!(family(f.device(jx + d, jy + 9 * s)), 'b', "below it, +{d}");
    }
    // The table's 8 px red border, the cells' 2 px blue: the blue edge
    // between the cells stops at the red on both ends (red 16, blue 80, red
    // 16).
    let (_, ty0, _, ty1) = table(178.0, 244.0);
    let (bx0, _, bx1, _) = f
        .extent(blue, X0, Y0 + 178.0, X0 + 300.0, Y0 + 244.0)
        .expect("the blue edge");
    assert_eq!(bx1 + 1 - bx0, 2 * s, "2 px wide");
    assert_eq!(
        f.families(true, bx0 + 1, ty0, ty1 + 1, "rgbo"),
        [
            (ty0, edge, 'r'),
            (ty0 + edge, ty1 + 1 - ty0 - 2 * edge, 'b'),
            (ty1 + 1 - edge, edge, 'r')
        ],
        "the blue edge between the red"
    );
    // A 6 px double beside an 8 px solid bottom: the bottom wins their
    // junction and starts at the double's left (half the double's 6 px
    // before the column line); the double stops on it (red 64, blue 16).
    let (rx0, _, _, _) = f
        .extent(red, X0, Y0 + 244.0, X0 + 300.0, Y0 + 294.0)
        .expect("the double");
    let (bx0, _, _, by1) = f
        .extent(blue, X0, Y0 + 244.0, X0 + 300.0, Y0 + 294.0)
        .expect("the bottom");
    assert_eq!(bx0, rx0, "the bottom starts under the double's left");
    let col = f.families(true, rx0 + 1, by1 - 40 * s, by1 + 1, "rgbo");
    assert_eq!(col.len(), 2, "{col:?}");
    assert_eq!((col[0].2, col[1].2), ('r', 'b'), "{col:?}");
    assert_eq!(
        col[0].0 + col[0].1,
        col[1].0,
        "the double stops on the bottom"
    );
    assert_eq!(col[1].1, edge, "{col:?}");
    // The same double with no row line at its junction
    // (`ask-preview-double-3d`): it ends on the bottom line's centre, 4 px
    // above the table's bottom (red 624 .. 696, blue 688 .. 704).
    let (rx0, _, rx1, ry1) = f
        .extent(red, X0, Y0 + 294.0, X0 + 300.0, Y0 + 350.0)
        .expect("the double");
    let (bx0, _, _, by1) = f
        .extent(blue, X0, Y0 + 294.0, X0 + 300.0, Y0 + 350.0)
        .expect("the bottom");
    assert_eq!(by1 - ry1, 4 * s, "the double's end: {rx0}..{rx1}");
    assert!(bx0 > rx1, "no bottom under the double");
}

/// `border-style: hidden` wins a collapsed edge and hides it (U08k9), in
/// Chromium's 2x shot of the same tables (`pt2-hidden`): against an 8 px
/// solid side, the edge between the cells is gone and the black 2 px top
/// ends where the red top starts, centred on the red's 8 px line; a hidden
/// table border leaves only the edge between its cells; and an 8 px side
/// of each style beside a hidden one draws no edge there.
#[test]
fn a_hidden_side_hides_its_collapsed_edge() {
    if !metal() {
        return;
    }
    let cell = |style: &str| {
        format!(
            r#"<table><tr><td style="padding:10px 20px;border:8px {style} #f00">a</td><td style="padding:10px 20px;border-left:hidden">b</td></tr></table>"#
        )
    };
    let row = |styles: [&str; 4]| {
        format!(
            r#"<div style="display:flex;gap:12px;margin-top:10px;align-items:flex-start">{}</div>"#,
            styles.map(cell).concat()
        )
    };
    let f = frame(&format!(
        "{}{}{}{}",
        concat!(
            r#"<table><tr><td style="padding:10px 20px;border:2px solid #000;border-right:hidden">a</td>"#,
            r#"<td style="padding:10px 20px;border:8px solid #f00">b</td></tr></table>"#,
        ),
        concat!(
            r#"<table style="margin-top:10px;border:2px hidden"><tr><td style="padding:10px 20px;border:6px solid #f00">a</td>"#,
            r#"<td style="padding:10px 20px;border:6px solid #00f">b</td></tr></table>"#,
        ),
        row(["solid", "dashed", "dotted", "double"]),
        row(["ridge", "groove", "inset", "outset"]),
    ));
    let s = f.scale as usize;
    // Chromium: one red run across the middle, the right edge (222 .. 238);
    // along the red top's centre, black 26 .. 126, then red to 238; the
    // black top 32 .. 36, 6 below the red's top.
    let (rx0, ry0, rx1, ry1) = f
        .extent(red, X0 - 4.0, Y0 - 4.0, X0 + 300.0, Y0 + 61.0)
        .expect("the red cell");
    let mid = f.families(false, (ry0 + ry1) / 2, X0 as usize * s, rx1 + 1, "rk");
    let reds: Vec<_> = mid.iter().filter(|r| r.2 == 'r').collect();
    assert_eq!(reds, [&(rx1 + 1 - 8 * s, 8 * s, 'r')], "{mid:?}");
    let top = f.families(false, ry0 + 4 * s, X0 as usize * s, rx1 + 1, "rk");
    assert_eq!(top.len(), 2, "{top:?}");
    assert_eq!((top[0].2, top[1].2), ('k', 'r'), "{top:?}");
    assert_eq!(top[0].0 + top[0].1, top[1].0, "{top:?}");
    assert_eq!(top[1].0, rx0, "{top:?}");
    let left = f.families(true, top[0].0 + 10 * s, ry0, ry0 + 20 * s, "k");
    assert_eq!(left, [(ry0 + 3 * s, 2 * s, 'k')], "the black top");
    // The hidden table: one red edge 6 px wide, the row tall (40 px); no
    // blue.
    let (x0, y0, x1, y1) = f
        .extent(red, X0 - 4.0, Y0 + 61.0, X0 + 300.0, Y0 + 113.0)
        .expect("the edge between the cells");
    assert_eq!((x1 + 1 - x0, y1 + 1 - y0), (6 * s, 40 * s));
    assert!(
        f.extent(blue, X0 - 4.0, Y0 + 61.0, X0 + 300.0, Y0 + 113.0)
            .is_none(),
        "no blue"
    );
    // Each style: no red where the cell's right edge would be.
    for (k, style) in [
        "solid", "dashed", "dotted", "double", "ridge", "groove", "inset", "outset",
    ]
    .iter()
    .enumerate()
    {
        let x = X0 - 4.0 + 116.0 * (k % 4) as f32;
        let y = Y0 + 111.0 + 66.0 * (k / 4) as f32;
        let (x0, y0, x1, y1) = f
            .extent(reddish, x, y, x + 112.0, y + 66.0)
            .unwrap_or_else(|| panic!("{style}: the cell"));
        assert!(y1 + 1 - y0 >= 40 * s, "{style}: {y0}..{y1}");
        assert!(x1 > x0 + 40 * s, "{style}: {x0}..{x1}");
        let right = (y0 + 10 * s..y1 - 10 * s).find(|&y| reddish(f.device(x1 - 4 * s, y)));
        assert_eq!(right, None, "{style}: a right edge");
    }
}

/// Rounded dotted and dashed boxes whose corners Blink draws its own way,
/// 104 x 56, four to a row 12 apart: (style, widths, radii, top width,
/// left width). The first three's corners don't arc inside (radius <= the
/// width: U08k5), the last three's join sides of different widths
/// (U08k6).
const CORNERS: [(&str, &str, &str, f32, f32); 6] = [
    ("dotted", "6px", "6px", 6.0, 6.0),
    ("dashed", "6px", "6px", 6.0, 6.0),
    ("dotted", "6px", "4px 4px 20px 20px", 6.0, 6.0),
    ("dashed", "6px 2px", "12px", 6.0, 2.0),
    ("dotted", "8px 3px", "16px", 8.0, 3.0),
    ("dotted", "3px 1px", "10px", 3.0, 1.0),
];

/// [`CORNERS`] drawn on the canvas.
fn corners_frame() -> Frame {
    let raw: String = std::iter::once(r#"<div style="display:flex;flex-wrap:wrap;gap:12px">"#.to_owned())
        .chain(CORNERS.iter().map(|(line, w, r, _, _)| {
            format!(
                r#"<div style="flex:none;width:104px;height:56px;border-style:{line};border-color:#000;border-width:{w};border-radius:{r}"></div>"#
            )
        }))
        .chain(std::iter::once("</div>".to_owned()))
        .collect();
    frame(&raw)
}

/// Box `k`'s corner in [`corners_frame`].
fn corner_box(k: usize) -> (f32, f32) {
    (
        X0 + (k % 4) as f32 * (104.0 + 12.0),
        Y0 + (k / 4) as f32 * (56.0 + 12.0),
    )
}

/// The ink (0 white, 1 black) at a window position, bilinear between the
/// device pixels' centres.
fn ink_at(f: &Frame, x: f32, y: f32) -> f32 {
    let (fx, fy) = (x * f.scale - 0.5, y * f.scale - 0.5);
    let (ix, iy) = (fx.floor(), fy.floor());
    let (ax, ay) = (fx - ix, fy - iy);
    let g = |i: f32, j: f32| {
        let c = f.device(i as usize, j as usize);
        1.0 - c.iter().map(|v| f32::from(*v)).sum::<f32>() / (3.0 * 255.0)
    };
    g(ix, iy) * (1.0 - ax) * (1.0 - ay)
        + g(ix + 1.0, iy) * ax * (1.0 - ay)
        + g(ix, iy + 1.0) * (1.0 - ax) * ay
        + g(ix + 1.0, iy + 1.0) * ax * ay
}

/// The runs of over half ink along the arc of radius `rho` about window
/// `(cx, cy)` from quarter turn `q0` to `q1` (0 along +x, 1 along +y), as
/// `(start, end)` arc lengths, every 0.05 px and placed between samples,
/// those touching the scan's ends left out.
fn arc_runs(f: &Frame, (cx, cy): (f32, f32), rho: f32, q0: f32, q1: f32) -> Vec<(f32, f32)> {
    let step = 0.05;
    let a0 = q0 * std::f32::consts::FRAC_PI_2;
    let n = ((q1 - q0) * std::f32::consts::FRAC_PI_2 * rho / step) as usize;
    let mut out = Vec::new();
    let (mut prev, mut start) = (None::<f32>, None);
    for k in 0..=n {
        let s = k as f32 * step;
        let a = a0 + s / rho;
        let v = ink_at(f, cx + rho * a.cos(), cy + rho * a.sin());
        match prev {
            Some(p) if p <= 0.5 && v > 0.5 => start = Some(s - step * (v - 0.5) / (v - p)),
            Some(p) if p > 0.5 && v <= 0.5 => {
                if let Some(a) = start.take() {
                    out.push((a, s - step * (0.5 - v) / (p - v)));
                }
            }
            _ => {}
        }
        prev = Some(v);
    }
    out
}

/// Where Chromium's 2x shot of [`CORNERS`]' first three boxes has the
/// marks along the top row and down the left column through the middle of
/// the border, from 2 px before the box to 2 px past it, px from the box's
/// corner ([`mark_centres`] over the shot:
/// `par/cl-U08k5/scratch/py/pixexpect2.py`).
const STRAIGHT_IN_CHROMIUM: [[&[f32]; 2]; 3] = [
    [
        &[
            3.270, 15.237, 27.475, 39.717, 51.957, 64.197, 76.448, 88.677, 100.728,
        ],
        &[3.291, 15.499, 27.999, 40.499, 52.732],
    ],
    [
        &[6.273, 24.399, 42.799, 61.199, 79.599, 97.727],
        &[6.294, 20.625, 35.375, 49.729],
    ],
    [
        &[
            3.006, 15.237, 27.475, 39.717, 51.957, 64.197, 76.448, 88.677, 100.948,
        ],
        &[3.551, 16.121, 28.249, 40.250],
    ],
];

/// A dotted or dashed side whose rounded corners don't arc inside (a
/// radius no wider than the border) is drawn as a square box's side,
/// cut by the outer curve, as Blink's `PaintSide` does (U08k5): its
/// corner dots and dashes sit where Chromium's do, within half a px, in
/// its 2x shot of the same boxes, the pattern laid along the straight
/// side rather than round the corner's curve.
#[test]
fn a_side_whose_corners_dont_arc_inside_is_drawn_straight() {
    if !metal() {
        return;
    }
    let f = corners_frame();
    for (k, want) in STRAIGHT_IN_CHROMIUM.iter().enumerate() {
        let (line, w, r, top, left) = CORNERS[k];
        let (x, y) = corner_box(k);
        let got = [
            mark_centres(&f, y + top / 2.0, x - 2.0, x + 106.0, false)
                .iter()
                .map(|c| c - x)
                .collect::<Vec<_>>(),
            mark_centres(&f, x + left / 2.0, y - 2.0, y + 58.0, true)
                .iter()
                .map(|c| c - y)
                .collect(),
        ];
        for (edge, (got, want)) in ["top", "left"].iter().zip(got.iter().zip(want)) {
            let what = format!("{w} {line} radius {r}, {edge} edge");
            assert_eq!(got.len(), want.len(), "{what}: {got:?} vs {want:?}");
            for (g, c) in got.iter().zip(want.iter()) {
                assert!(
                    (g - c).abs() <= 0.5,
                    "{what}: our {g}, Chromium's {c} ({got:?} vs {want:?})"
                );
            }
        }
    }
}

/// Arcs about [`CORNERS`]' last three boxes' corners, and the runs of ink
/// Chromium's 2x shot has along them ([`arc_runs`] over the shot:
/// `par/cl-U08k5/scratch/py/pixexpect2.py`): (box, centre from the box's
/// corner, radius, from and to quarter turn, runs).
#[allow(clippy::type_complexity)]
const ARCS_IN_CHROMIUM: [(usize, (f32, f32), f32, f32, f32, &[(f32, f32)]); 11] = [
    (3, (12.0, 12.0), 11.4, 2.0, 3.0, &[(5.576, 10.277)]),
    (3, (12.0, 12.0), 9.5, 2.0, 3.0, &[(3.280, 8.279)]),
    (3, (92.0, 12.0), 11.4, 3.0, 4.0, &[(11.080, 16.939)]),
    (3, (92.0, 12.0), 9.5, 3.0, 4.0, &[(9.559, 12.663)]),
    (
        4,
        (88.0, 16.0),
        15.3,
        3.0,
        4.0,
        &[(7.551, 14.737), (15.535, 17.506), (20.716, 23.820)],
    ),
    (4, (88.0, 16.0), 11.0, 3.0, 4.0, &[(5.040, 11.050)]),
    (4, (88.0, 16.0), 8.5, 3.0, 4.0, &[]),
    (4, (16.0, 16.0), 15.3, 2.0, 3.0, &[(2.519, 5.668)]),
    (
        4,
        (16.0, 16.0),
        13.0,
        2.0,
        3.0,
        &[(1.990, 4.460), (5.132, 6.859)],
    ),
    (
        5,
        (10.0, 10.0),
        9.4,
        2.0,
        3.0,
        &[
            (1.422, 2.217),
            (3.292, 4.172),
            (4.693, 6.166),
            (9.243, 12.323),
        ],
    ),
    (
        5,
        (10.0, 10.0),
        8.5,
        2.0,
        3.0,
        &[(3.735, 5.410), (8.225, 11.174)],
    ),
];

/// Round a corner between sides of different widths Blink strokes its
/// dashes and small dots more than twice the wider width and clips them to
/// the side's share of the ring (U08k6): a dash fills the ring between two
/// cuts square to the path, and a round dot that reaches past the inner
/// curve is cut by it. Along arcs through the ring, at the outer and inner
/// parts of the corner, the ink starts and ends where Chromium's does,
/// within half a px, in its 2x shot of the same boxes.
#[test]
fn a_corner_between_widths_fills_the_ring_as_chromium_s() {
    if !metal() {
        return;
    }
    let f = corners_frame();
    for (k, (cx, cy), rho, q0, q1, want) in ARCS_IN_CHROMIUM {
        let (line, w, r, _, _) = CORNERS[k];
        let (x, y) = corner_box(k);
        let got = arc_runs(&f, (x + cx, y + cy), rho, q0, q1);
        let what = format!("{w} {line} radius {r}, arc {rho} about ({cx}, {cy})");
        assert_eq!(got.len(), want.len(), "{what}: {got:?} vs {want:?}");
        for (g, c) in got.iter().zip(want.iter()) {
            assert!(
                (g.0 - c.0).abs() <= 0.5 && (g.1 - c.1).abs() <= 0.5,
                "{what}: our {g:?}, Chromium's {c:?} ({got:?} vs {want:?})"
            );
        }
    }
}

/// Chromium's 2x shot of a fragment is cropped to the canvas, which starts
/// 20 px into the window here: its device px `v` is this frame's
/// `v + 40`.
const SHOT: usize = 40;

/// The collapsed borders paint over the cells' backgrounds and under their
/// content (U08k14), as Chromium paints them (`box_fragment_painter.cc`:873:
/// the descendants' backgrounds, the collapsed borders, then their
/// foreground), each cell's background over its box, out to the middle of
/// each line (U08k12). Every value is Chromium's, in device px of its 2x
/// shot of the same tables (`k14-under-text`): a 12 px double's gap shows
/// the cell before it for 4 px and the one after it for 4; a 9 px dashed
/// bottom's gaps show the cell down to the line's middle (snapped to 58
/// px, as Chromium's shot snaps it), the canvas below; text that overflows
/// its cell draws over the 10 and 12 px lines beside it.
#[test]
fn collapsed_borders_paint_between_the_cells_backgrounds_and_text() {
    if !metal() {
        return;
    }
    let f = frame(concat!(
        r#"<table><tr><td style="padding:10px 15px;background:#fc0;border-right:12px double #22d">a</td>"#,
        r#"<td style="padding:10px 15px;background:#0cf;border-bottom:9px dashed #e11">b</td></tr></table>"#,
        r#"<table style="margin-top:10px"><tr><td style="padding:4px;border:10px solid #22d">"#,
        r#"<div style="width:30px;white-space:nowrap;color:#e11">overflowing text</div></td>"#,
        r#"<td style="padding:4px 4px 4px 60px;border:10px solid #22d">b</td></tr></table>"#,
        r#"<table style="margin-top:10px"><tr><td style="padding:4px;border:12px solid #22d">"#,
        r#"<div style="margin-left:-14px;font-size:20px;color:#e11">overflow</div></td>"#,
        r#"<td style="padding:4px;border:12px solid #22d"><div style="margin-top:-12px;color:#e11">up</div></td></tr></table>"#,
    ));
    assert_eq!(f.scale, 2.0);
    // The double between the cells, along device row 40: its stripes
    // (102 .. 110, 118 .. 126), the yellow cell's half of the gap, the
    // cyan one's.
    for (x0, x1, want) in [
        (102, 110, 0x2222dd),
        (110, 114, 0xffcc00),
        (114, 118, 0x00ccff),
        (118, 126, 0x2222dd),
    ] {
        for x in x0..x1 {
            assert_rgb(
                f.device(SHOT + x, SHOT + 40),
                want,
                &format!("the double's gap at {x}"),
            );
        }
    }
    // The dashed bottom (106 .. 124): a gap down column 165 is cyan to 116,
    // white after; a dash down column 140 red all the way.
    for y in 100..124 {
        let want = if y < 116 { 0x00ccff } else { WHITE };
        assert_rgb(
            f.device(SHOT + 165, SHOT + y),
            want,
            &format!("the dashes' gap at {y}"),
        );
        if y >= 106 {
            assert_rgb(
                f.device(SHOT + 140, SHOT + y),
                0xee1111,
                &format!("a dash at {y}"),
            );
        }
    }
    // The 10 px line between the nowrap cells (124 .. 144) along row 190:
    // blue broken by the red text's strokes (Chromium: red from 128, 137
    // and 143).
    let runs = f.families(false, SHOT + 190, SHOT + 124, SHOT + 144, "rb");
    let reds: Vec<usize> = runs
        .iter()
        .filter(|r| r.2 == 'r')
        .map(|r| r.0 - SHOT)
        .collect();
    assert_eq!(runs.first().map(|r| r.2), Some('b'), "{runs:?}");
    assert_eq!(reds.len(), 3, "the text over the line: {runs:?}");
    for (got, want) in reds.iter().zip([128, 137, 143]) {
        assert!(
            got.abs_diff(want) <= 1,
            "a stroke at {got}, not {want}: {runs:?}"
        );
    }
    // The 12 px table line (26 .. 50) left of the `o` that overflows into
    // it, along row 318: the glyph's two strokes over it (Chromium: red
    // from 33 and 47).
    let runs = f.families(false, SHOT + 318, SHOT + 26, SHOT + 50, "rb");
    let reds: Vec<usize> = runs
        .iter()
        .filter(|r| r.2 == 'r')
        .map(|r| r.0 - SHOT)
        .collect();
    assert_eq!(reds.len(), 2, "the `o` over the line: {runs:?}");
    for (got, want) in reds.iter().zip([33, 47]) {
        assert!(
            got.abs_diff(want) <= 1,
            "a stroke at {got}, not {want}: {runs:?}"
        );
    }
}

/// A column no cell starts in is as narrow as it can be, so the line
/// before it lies on the next one, and a table ends at its last column a
/// cell starts in (U08k15, Blink's mergeable columns): a dashed line under
/// a two-column span runs as one side, its dashes from end to end, not
/// two halves that start over; a span past the last column ends there, no
/// zero-wide sides doubling its dots at the corner. Chromium's 2x shot of
/// the same tables (`k15-spans`).
#[test]
fn a_column_only_spans_cross_draws_no_line_of_its_own() {
    if !metal() {
        return;
    }
    let f = frame(concat!(
        r#"<table><tr><td colspan="2" style="padding:6px 10px;border:4px dashed #e11"><div>xxxxxxxxxxxxxxxxxxxxxxxxxxxxx</div></td>"#,
        r#"<td style="padding:6px 10px;border:4px dashed #e11"><div>yy</div></td></tr>"#,
        r#"<tr><td colspan="2" style="padding:6px 10px;border:4px dashed #22d"><div>z</div></td>"#,
        r#"<td style="padding:6px 10px;border:4px dashed #22d"><div>w</div></td></tr></table>"#,
        r#"<table style="margin-top:10px"><tr><td style="padding:6px 10px;border:4px dotted #e11">a</td>"#,
        r#"<td colspan="3" style="padding:6px 10px;border:4px dotted #22d">bbbbbbbbbbbb</td></tr>"#,
        r#"<tr><td colspan="4" style="padding:6px 10px;border:4px dotted #0a0">c</td></tr></table>"#,
    ));
    assert_eq!(f.scale, 2.0);
    // Along the span's top (row 30) and the table's bottom (row 174): 20
    // dashes 16 long, 24 apart from 26, then the 36 that runs through the
    // junction at 506.
    let mut want: Vec<(usize, usize)> = (0..20).map(|k| (26 + 24 * k, 16)).collect();
    want.push((506, 36));
    for (row, keep) in [(30, "r"), (174, "b")] {
        let got: Vec<(usize, usize)> = f
            .families(false, SHOT + row, SHOT + 26, SHOT + 542, keep)
            .iter()
            .map(|r| (r.0 - SHOT, r.1))
            .collect();
        assert_eq!(got, want, "the dashes along row {row}");
    }
    // The span past the last column: 16 dots along its top (row 202, from
    // 98), 20 along the bottom (row 346), as many as Chromium's, none
    // doubled at the right corner.
    for (row, from, keep, n) in [(202, 98, "b", 16), (346, 26, "g", 20)] {
        let dots = f.families(false, SHOT + row, SHOT + from, SHOT + 360, keep);
        assert_eq!(dots.len(), n, "the dots along row {row}: {dots:?}");
        let last = dots.last().expect("a dot");
        assert!(last.1 <= 8, "a doubled dot at the corner: {dots:?}");
    }
}

/// Descendant block-level boxes inside a collapsed-border table cell paint
/// their background and border before the table's collapsed edges, while
/// their text still paints over them (`kDescendantBlockBackgroundsOnly`,
/// `box_fragment_painter.cc`:873, U08k16): both a uniform solid border and
/// a styled/rounded (`marks_at`) border stay under the collapsed edge where
/// the block overflows into it, while still painting outside it.
#[test]
fn descendant_block_backgrounds_and_borders_paint_under_collapsed_edges() {
    if !metal() {
        return;
    }
    let f = frame(concat!(
        r#"<table><tr><td style="padding:4px;border:12px solid #22d">"#,
        r#"<div style="margin-left:-24px;padding:6px 4px;background:#fc0;border:3px solid #0a0;color:#e11;font-size:20px;line-height:20px">overflow</div>"#,
        r#"</td><td style="padding:4px;border:12px solid #22d">b</td></tr></table>"#,
        r#"<table style="margin-top:16px"><tr><td style="padding:4px;border:12px solid #22d">"#,
        r#"<div style="margin-left:-24px;width:90px;height:28px;background:#fc0;border:4px dashed #0a0;border-radius:6px"></div>"#,
        r#"</td><td style="padding:4px;border:12px solid #22d">b</td></tr></table>"#,
    ));
    assert_eq!(f.scale, 2.0);
    // Table 1: left 12 px collapsed border spans X0 .. X0 + 12; block starts
    // at X0 - 8, Y0 + 16 (3 px green border, 6 px top padding, 20 px text).
    // Outside the table to the left (X0 - 8 .. X0): block's green border and
    // yellow background are visible on the white canvas.
    assert_rgb(
        f.at(X0 - 6.5, Y0 + 26.0),
        0x00aa00,
        "solid block left border outside table",
    );
    assert_rgb(
        f.at(X0 - 2.0, Y0 + 21.0),
        0xffcc00,
        "solid block bg outside table",
    );
    assert_rgb(
        f.at(X0 - 2.0, Y0 + 17.5),
        0x00aa00,
        "solid block top border outside table",
    );
    // On the 12 px blue collapsed border where the block's green top border
    // and yellow top padding cross it: pure blue, under the collapsed edge.
    for x in [X0 + 2.0, X0 + 6.0, X0 + 10.0] {
        assert_rgb(
            f.at(x, Y0 + 17.5),
            0x2222dd,
            "solid block top border under collapsed edge",
        );
        assert_rgb(
            f.at(x, Y0 + 21.0),
            0x2222dd,
            "solid block bg under collapsed edge",
        );
    }
    // Inside the cell (right of the collapsed border): green top border and
    // yellow background paint normally.
    assert_rgb(
        f.at(X0 + 22.0, Y0 + 17.5),
        0x00aa00,
        "solid block top border inside cell",
    );
    assert_rgb(
        f.at(X0 + 22.0, Y0 + 21.0),
        0xffcc00,
        "solid block bg inside cell",
    );
    // Text inside the block still paints OVER the collapsed blue border:
    // scan the 12 px collapsed border across the text band for red strokes.
    let mut saw_red_over_blue = false;
    let x0 = (X0 * f.scale) as usize;
    let x1 = ((X0 + 12.0) * f.scale) as usize;
    for y in ((Y0 + 25.0) * f.scale) as usize..((Y0 + 44.0) * f.scale) as usize {
        for x in x0..x1 {
            if red(f.device(x, y)) {
                saw_red_over_blue = true;
            }
        }
    }
    assert!(
        saw_red_over_blue,
        "block text should paint over the collapsed border"
    );

    // Table 2: starts after Table 1 (12 + 4 + 38 + 4 + 12 = 70 px) + 16 px
    // margin = Y0 + 86. Dashed/rounded block starts at X0 - 8, Y0 + 86 + 16.
    let y2 = Y0 + 86.0;
    // Block's yellow interior is visible outside the table to the left.
    assert_rgb(
        f.at(X0 - 2.0, y2 + 30.0),
        0xffcc00,
        "dashed/rounded block bg outside table",
    );
    // On the 12 px blue collapsed border across the entire block height
    // (including its dashed green top/bottom border and yellow fill): pure
    // blue, never painted over by the block's background or dashed border.
    for dy in [17.0, 18.0, 24.0, 30.0, 42.0, 43.0] {
        for dx in [2.0, 6.0, 10.0] {
            assert_rgb(
                f.at(X0 + dx, y2 + dy),
                0x2222dd,
                &format!("dashed/rounded block under collapsed edge at ({dx}, {dy})"),
            );
        }
    }
}

/// Inline and `inline-block` boxes inside a collapsed-border table cell
/// paint in the foreground phase, OVER the collapsed borders (U08k16).
#[test]
fn inline_and_inline_block_overflow_paints_over_collapsed_edges() {
    if !metal() {
        return;
    }
    let f = frame(concat!(
        r#"<table><tr><td style="padding:4px;border:12px solid #22d">"#,
        r#"<div style="width:20px;white-space:nowrap">"#,
        r#"<span style="display:inline-block;width:60px;height:16px;background:#fc0;border:2px solid #0a0"></span>"#,
        r#"</div></td><td style="padding:4px 4px 4px 60px;border:12px solid #22d">b</td></tr></table>"#,
        r#"<table style="margin-top:16px"><tr><td style="padding:4px;border:12px solid #22d">"#,
        r#"<div style="width:20px;white-space:nowrap;line-height:20px">"#,
        r#"<span style="background:#fc0;color:#e11">overflowing inline</span>"#,
        r#"</div></td><td style="padding:4px 4px 4px 60px;border:12px solid #22d">b</td></tr></table>"#,
    ));
    assert_eq!(f.scale, 2.0);
    // Table 1: cell 0 content is 20 px wide + 4 px padding each side + 12 px
    // left border => the middle 12 px collapsed border starts at
    // X0 + 12 + 4 + 20 + 4 = X0 + 40 and runs to X0 + 52.
    let mid_x = X0 + 46.0;
    // Above the inline-block (on the top collapsed border): pure blue.
    assert_rgb(
        f.at(mid_x, Y0 + 6.0),
        0x2222dd,
        "top collapsed border above inline-block",
    );
    // Across the middle collapsed border where the inline-block overflows:
    // yellow background and green border paint OVER the blue collapsed edge.
    let (mut saw_yellow, mut saw_green) = (false, false);
    let col = (mid_x * f.scale) as usize;
    for y in ((Y0 + 12.0) * f.scale) as usize..((Y0 + 44.0) * f.scale) as usize {
        let px = f.device(col, y);
        if close(px, [0xff, 0xcc, 0x00]) {
            saw_yellow = true;
        }
        if close(px, [0x00, 0xaa, 0x00]) {
            saw_green = true;
        }
    }
    assert!(
        saw_yellow,
        "inline-block bg should paint over collapsed edge"
    );
    assert!(
        saw_green,
        "inline-block border should paint over collapsed edge"
    );

    // Table 2: inline `<span style="background:#fc0;color:#e11">` overflowing
    // across the middle 12 px collapsed border at X0 + 40 .. X0 + 52.
    let (mut saw_inline_yellow, mut saw_inline_red) = (false, false);
    for y in ((Y0 + 60.0) * f.scale) as usize..((Y0 + 120.0) * f.scale) as usize {
        for x in ((X0 + 41.0) * f.scale) as usize..((X0 + 51.0) * f.scale) as usize {
            let px = f.device(x, y);
            if close(px, [0xff, 0xcc, 0x00]) {
                saw_inline_yellow = true;
            }
            if red(px) {
                saw_inline_red = true;
            }
        }
    }
    assert!(
        saw_inline_yellow,
        "inline span bg should paint over collapsed edge"
    );
    assert!(
        saw_inline_red,
        "inline span text should paint over collapsed edge"
    );
}

/// Delegated descendant block backgrounds inside a collapsed-border table
/// cell respect ancestor `overflow: hidden` clipping and block `opacity`
/// (U08k16).
#[test]
fn descendant_block_clipping_and_opacity_inside_collapsed_table() {
    if !metal() {
        return;
    }
    let f = frame(concat!(
        r#"<table><tr><td style="padding:4px;border:12px solid #22d;overflow:hidden">"#,
        r#"<div style="margin-left:-24px;width:60px;height:20px;background:#fc0"></div>"#,
        r#"</td></tr></table>"#,
        r#"<table style="margin-top:16px"><tr><td style="padding:4px;border:12px solid #22d">"#,
        r#"<div style="margin-left:-24px;width:60px;height:20px;background:#fc0;opacity:0.5"></div>"#,
        r#"</td></tr></table>"#,
        r#"<div style="margin-top:16px;width:40px;height:20px;background:#fc0;opacity:0.5"></div>"#,
    ));
    assert_eq!(f.scale, 2.0);
    // Table 1: cell has `overflow: hidden`, so the overflowing block's yellow
    // background is clipped to the cell's padding box (does not leak left of
    // the table onto the white canvas), while still visible inside the cell.
    assert_rgb(
        f.at(X0 - 4.0, Y0 + 26.0),
        WHITE,
        "overflow:hidden cell clips block bg outside table",
    );
    assert_rgb(
        f.at(X0 + 6.0, Y0 + 26.0),
        0x2222dd,
        "collapsed border stays blue",
    );
    assert_rgb(
        f.at(X0 + 24.0, Y0 + 26.0),
        0xffcc00,
        "block bg visible inside clipped cell",
    );

    // Table 2: starts at Y0 + (12 + 4 + 20 + 4 + 12) + 16 = Y0 + 68.
    // Reference div starts at Y0 + 68 + 52 + 16 = Y0 + 136.
    // Block has `opacity: 0.5`: outside the table on the white canvas, it
    // matches a native `opacity: 0.5` block (neither opaque #fc0 nor white),
    // while on the collapsed border pure blue still paints over it.
    let y2 = Y0 + 68.0;
    let y3 = Y0 + 136.0;
    let native_half = f.at(X0 + 10.0, y3 + 10.0);
    let delegated_half = f.at(X0 - 4.0, y2 + 26.0);
    assert!(
        close(delegated_half, native_half),
        "half-opacity delegated block {delegated_half:?} should match native {native_half:?}"
    );
    assert!(
        !close(delegated_half, [0xff, 0xcc, 0x00]) && !close(delegated_half, [0xff, 0xff, 0xff]),
        "half-opacity block should be blended, got {delegated_half:?}"
    );
    assert_rgb(
        f.at(X0 + 6.0, y2 + 26.0),
        0x2222dd,
        "collapsed border paints over half-opacity block bg",
    );
}

/// Not (near) white.
fn ink(c: [u8; 3]) -> bool {
    c.iter().any(|v| *v < 200)
}

fn red(c: [u8; 3]) -> bool {
    c[0] > 200 && c[1] < 60 && c[2] < 60
}

fn blue(c: [u8; 3]) -> bool {
    c[2] > 200 && c[0] < 60
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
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

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

/// Only a box GPUI's one-colour border can't draw as Chromium does gets the
/// border layer (sides that differ, dotted, or dashed: U08k1), and the layer
/// covers the box's border box exactly; a box whose drawn sides are solid
/// and agree keeps GPUI's border.
#[test]
fn the_border_layer_covers_the_border_box_only_when_needed() {
    let mut app = app();
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Light, cx);
    });
    let raw = concat!(
        r#"<div style="width:100px;height:20px;border:2px solid #000"></div>"#,
        r#"<div style="width:100px;height:20px;border:2px solid #000;border-top-color:#f00;padding:3px"></div>"#,
        r#"<div style="width:100px;height:20px;border:3px dotted #000;border-radius:6px"></div>"#,
        r#"<div style="width:100px;height:20px;border-left:4px solid #f00"></div>"#,
        r#"<div style="width:100px;height:20px;border:1px dashed #000"></div>"#,
        r#"<div style="width:100px;height:20px;border:6px double #000"></div>"#,
        r#"<div style="width:100px;height:20px;border:4px inset #000;border-radius:6px"></div>"#,
    );
    let (_, cx) = app.add_window_view(|_, _| host(raw));
    cx.simulate_resize(size(px(WIDTH + 40.0), px(400.0)));
    settle(cx);
    // Uniform solid, a single solid side: GPUI's border.
    for n in ["ask-preview-box-0-border", "ask-preview-box-3-border"] {
        assert!(cx.debug_bounds(n).is_none(), "{n}");
    }
    for (layer, own) in [
        ("ask-preview-box-1-border", "ask-preview-box-1"),
        ("ask-preview-box-2-border", "ask-preview-box-2"),
        ("ask-preview-box-4-border", "ask-preview-box-4"),
        // Double and 3-D (U08k3).
        ("ask-preview-box-5-border", "ask-preview-box-5"),
        ("ask-preview-box-6-border", "ask-preview-box-6"),
    ] {
        assert_eq!(bounds(cx, layer), bounds(cx, own), "{layer}");
    }
}

/// The `ask-preview-dot-sizes` scene (U08k4): round dots at 4, 5, 6 and
/// 8 px, square boxes on the first row, rounded ones below, four to a row
/// 12 px apart.
const DOT_SIZES: &str = concat!(
    r#"<div style="display:flex;flex-wrap:wrap;gap:12px">"#,
    r#"<div style="flex:none;width:97px;height:45px;border:4px dotted #000"></div>"#,
    r#"<div style="flex:none;width:103px;height:47px;border:5px dotted #000"></div>"#,
    r#"<div style="flex:none;width:107px;height:49px;border:6px dotted #000"></div>"#,
    r#"<div style="flex:none;width:109px;height:53px;border:8px dotted #000"></div>"#,
    r#"<div style="flex:none;width:104px;height:56px;border:4px dotted #000;border-radius:12px"></div>"#,
    r#"<div style="flex:none;width:104px;height:56px;border:5px dotted #000;border-radius:12px"></div>"#,
    r#"<div style="flex:none;width:104px;height:56px;border:6px dotted #000;border-radius:12px"></div>"#,
    r#"<div style="flex:none;width:104px;height:56px;border:8px dotted #000;border-radius:16px"></div>"#,
    r#"<div style="flex:none;width:104px;height:56px;border:4px dotted #000;border-radius:6px"></div>"#,
    r#"<div style="flex:none;width:104px;height:56px;border:6px dotted #000;border-radius:20px"></div>"#,
    r#"<div style="flex:none;width:104px;height:56px;border:8px dotted #000;border-radius:24px"></div>"#,
    r#"<div style="flex:none;width:104px;height:56px;border:8px dotted #000;border-radius:12px"></div>"#,
    r#"</div>"#,
);

/// Ten of [`DOT_SIZES`]'s dots in Chromium's 2x shot of it: (diameter,
/// centre), px from the canvas's content, each centre the ink-weighted
/// mean over [`dot_square`] (`par/cl-U08k4/scratch/py/table.py`). Each
/// sits 0.42 to 0.62 device px from a device px corner, where a quad's
/// snapped bounds put its dot (the 4, 5, 6 and 8 px boxes' top and left
/// sides; the r6, r12, r16, r20 and r24 boxes' curves and sides).
const DOTS_IN_CHROMIUM: [(f32, f32, f32); 10] = [
    (4.0, 9.739, 2.001),
    (4.0, 1.998, 34.750),
    (5.0, 121.286, 2.474),
    (6.0, 226.995, 13.755),
    (8.0, 414.290, 3.996),
    (4.0, 101.316, 136.751),
    (6.0, 120.245, 175.373),
    (8.0, 318.812, 138.222),
    (8.0, 440.225, 137.006),
    (8.0, 395.271, 68.996),
];

/// The device px square around a dot `d` across at window (x, y): its
/// diameter and a px a side (clear of its neighbours' ink).
fn dot_square(f: &Frame, d: f32, x: f32, y: f32) -> [usize; 4] {
    let lo = |v: f32| ((v - d / 2.0 - 1.0) * f.scale).floor() as usize;
    let hi = |v: f32| ((v + d / 2.0 + 1.0) * f.scale).ceil() as usize;
    [lo(x), lo(y), hi(x), hi(y)]
}

/// How much of a device px's ink (0 white, 1 black).
fn ink_of(c: [u8; 3]) -> f32 {
    1.0 - c.iter().map(|v| f32::from(*v)).sum::<f32>() / (3.0 * 255.0)
}

/// How much of the device px (i, j) a disc of radius `r` device px at
/// device (cx, cy) covers, 16 x 16 samples to the px.
fn disc_cover(cx: f32, cy: f32, r: f32, i: usize, j: usize) -> f32 {
    let mut n = 0;
    for a in 0..16 {
        for b in 0..16 {
            let x = i as f32 + (a as f32 + 0.5) / 16.0;
            let y = j as f32 + (b as f32 + 0.5) / 16.0;
            if (x - cx).powi(2) + (y - cy).powi(2) <= r * r {
                n += 1;
            }
        }
    }
    n as f32 / 256.0
}

/// A round dot (4 px and up) sits where Chromium puts it, not on device
/// pixels (U08k4): Skia draws each one antialiased at its exact centre,
/// and GPUI's quads round their bounds to device pixels, so the dots are
/// paths whose rim GPUI's path shader antialiases
/// (`preview_border::dot_wedges`). Ten dots that Chromium centres 0.42
/// to 0.62 device px from where a quad's would land: each one's
/// ink-weighted centre is within a quarter of a device px of Chromium's,
/// and it is round, its pixels within 0.02 on average of an exact disc's
/// at Chromium's centre (Chromium's own dots: at most 0.015; a quad's or
/// an octagon's: 0.026 and up).
#[test]
fn round_dots_sit_where_chromium_puts_them() {
    if !metal() {
        return;
    }
    let f = frame(DOT_SIZES);
    for (d, x, y) in DOTS_IN_CHROMIUM {
        let (x, y) = (X0 + x, Y0 + y);
        let [i0, j0, i1, j1] = dot_square(&f, d, x, y);
        let (mut m, mut sx, mut sy) = (0.0, 0.0, 0.0);
        for j in j0..j1 {
            for i in i0..i1 {
                let v = ink_of(f.device(i, j));
                m += v;
                sx += (i as f32 + 0.5) * v;
                sy += (j as f32 + 0.5) * v;
            }
        }
        let what = format!("the {d} px dot at ({x}, {y})");
        assert!(m > 0.0, "{what}: no ink");
        let (gx, gy) = (sx / m, sy / m);
        let off = (gx - x * f.scale).hypot(gy - y * f.scale);
        assert!(
            off <= 0.25,
            "{what}: centred at ({}, {}), {off} device px off",
            gx / f.scale,
            gy / f.scale
        );
        let r = d / 2.0 * f.scale;
        let (mut t, mut n) = (0.0, 0.0);
        for j in j0..j1 {
            for i in i0..i1 {
                let want = disc_cover(x * f.scale, y * f.scale, r, i, j);
                t += (ink_of(f.device(i, j)) - want).abs();
                n += 1.0;
            }
        }
        assert!(t / n <= 0.02, "{what}: {} off an exact disc", t / n);
    }
}

/// Two full-width rounded boxes (U08k11): 3 px dashed and 3 px dotted,
/// r12, as on the `ask-preview-dashed` and `ask-preview-dotted` scenes,
/// whose dashes and square dots are path triangles ending part way into
/// a device px.
const EDGES: &str = concat!(
    r#"<div style="border:3px dashed #000;border-radius:12px;padding:8px">3px dashed, radius 12px</div>"#,
    r#"<div style="margin-top:8px;border:3px dotted #000;border-radius:12px;padding:8px">3px dotted, radius 12px</div>"#,
);

/// Marks' end pixels in Chromium's 2x shot of [`EDGES`]
/// (`par/cl-U08k11/scratch/py/edgetable.py`): the device px centred at
/// (x, y) px from the canvas's content, its ink (0.15 to 0.45: the dash
/// or dot covers that much of it), and the step out past the mark's end
/// to the next device px, which Chromium leaves blank. Along the dashed
/// box's top (the pattern drifts a fiftieth of a device px a dash, so the
/// ends cover all of 0.15 to 0.45; right ends, then left ones), and down
/// the dotted box's right side (dots starting a quarter px in).
const ENDS_IN_CHROMIUM: [(f32, f32, f32, (i32, i32)); 21] = [
    (99.25, 1.75, 0.165, (1, 0)),
    (117.25, 1.75, 0.200, (1, 0)),
    (135.25, 1.75, 0.239, (1, 0)),
    (153.25, 1.75, 0.275, (1, 0)),
    (171.25, 1.75, 0.314, (1, 0)),
    (189.25, 1.75, 0.349, (1, 0)),
    (207.25, 1.75, 0.388, (1, 0)),
    (225.25, 1.75, 0.427, (1, 0)),
    (282.25, 1.75, 0.439, (-1, 0)),
    (300.25, 1.75, 0.400, (-1, 0)),
    (318.25, 1.75, 0.365, (-1, 0)),
    (336.25, 1.75, 0.325, (-1, 0)),
    (354.25, 1.75, 0.290, (-1, 0)),
    (372.25, 1.75, 0.251, (-1, 0)),
    (390.25, 1.75, 0.216, (-1, 0)),
    (408.25, 1.75, 0.176, (-1, 0)),
    (452.75, 58.75, 0.255, (0, -1)),
    (452.75, 64.75, 0.251, (0, -1)),
    (452.75, 70.75, 0.251, (0, -1)),
    (452.75, 76.75, 0.251, (0, -1)),
    (452.75, 82.75, 0.369, (0, -1)),
];

/// A dash or square dot keeps the device px at its end that it covers
/// less than half of (U08k11). GPUI copies each path out of the texture it
/// rasterizes paths into over its bounds, only the device px whose centres
/// lie inside them, so those pixels, antialiased in the texture, were
/// left there (blank on screen); the border layer rounds each path's
/// bounds out to whole device px. Each of Chromium's end pixels in
/// [`ENDS_IN_CHROMIUM`] has ink and the next pixel stays blank. U08k20a
/// brings the straight dashes within 0.012 of Chromium. The vertical
/// square dots include the transitions onto the corner arcs.
#[test]
fn a_mark_keeps_the_edge_pixels_it_partly_covers() {
    if !metal() {
        return;
    }
    let f = frame(EDGES);
    for (x, y, want, (dx, dy)) in ENDS_IN_CHROMIUM {
        let (i, j) = ((X0 + x) * f.scale, (Y0 + y) * f.scale);
        let (i, j) = (i as usize, j as usize);
        let what = format!("the end at ({x}, {y})");
        let got = ink_of(f.device(i, j));
        assert!(got > 0.1, "{what}: {got} ink, Chromium's {want}");
        assert!(
            (got - want).abs() <= if dx != 0 { 0.012 } else { 0.14 },
            "{what}: {got} ink, Chromium's {want}"
        );
        let past = f.device((i as i32 + dx) as usize, (j as i32 + dy) as usize);
        assert!(ink_of(past) < 0.02, "{what}: {past:?} past it");
    }
}

/// The top dots between the corners of [`DOT_SIZES`]' 5 px r12 box (at
/// (116, 65) from the canvas's content), in Chromium's 2x shot: each
/// one's centre along the edge, px from the content (the ink-weighted
/// mean, which a cut along the edge doesn't move;
/// `par/cl-U08k11/scratch/py/cutcentres.py`). Blink centres them 2 px
/// below the top (its path runs whole px in), so each reaches half a px
/// past the outer edge, which cuts it.
const CUT_DOTS_IN_CHROMIUM: [f32; 7] = [
    137.853, 147.699, 157.549, 167.406, 177.256, 187.107, 196.961,
];

/// How far below the box's top Chromium's cut dots' ink is centred (the
/// same for all seven: 2.098 to 2.099).
const CUT_DOT_DEPTH_IN_CHROMIUM: f32 = 2.099;

/// How much of the device px (i, j) a disc of radius `r` device px at
/// device (cx, cy) covers below device row `top`, 16 x 16 samples to the
/// px.
fn cut_disc_cover(cx: f32, cy: f32, r: f32, top: f32, i: usize, j: usize) -> f32 {
    let mut n = 0;
    for a in 0..16 {
        for b in 0..16 {
            let x = i as f32 + (a as f32 + 0.5) / 16.0;
            let y = j as f32 + (b as f32 + 0.5) / 16.0;
            if y >= top && (x - cx).powi(2) + (y - cy).powi(2) <= r * r {
                n += 1;
            }
        }
    }
    n as f32 / 256.0
}

/// A round dot that the outer edge cuts keeps an antialiased rim where
/// it isn't cut (U08k13): the cut dot is what the cut leaves of its
/// wedges (`preview_border::dot_wedges`), whose rim GPUI's path shader
/// antialiases as on a whole dot, not a 24-gon with 4x multisampled
/// edges. Seven of them: each one's ink is centred within a quarter of a
/// device px of Chromium's, and its pixels are within 0.005 on average of
/// the exact disc's, cut at the edge, at Chromium's centre (the 24-gon's:
/// 0.0086 to 0.0116; Chromium's own: 0.0076 to 0.0084, its rim being
/// Skia's coverage rather than a one-device-px ramp); nothing is drawn
/// past the edge.
#[test]
fn a_cut_dot_keeps_an_antialiased_rim() {
    if !metal() {
        return;
    }
    let f = frame(DOT_SIZES);
    let top = Y0 + 65.0;
    for x in CUT_DOTS_IN_CHROMIUM {
        let (x, y) = (X0 + x, top + 2.0);
        let [i0, j0, i1, j1] = dot_square(&f, 5.0, x, y);
        let (mut m, mut sx, mut sy) = (0.0, 0.0, 0.0);
        for j in j0..j1 {
            for i in i0..i1 {
                let v = ink_of(f.device(i, j));
                m += v;
                sx += (i as f32 + 0.5) * v;
                sy += (j as f32 + 0.5) * v;
            }
        }
        let what = format!("the cut dot at ({x}, {y})");
        assert!(m > 0.0, "{what}: no ink");
        let (gx, gy) = (sx / m, sy / m);
        let want = (x * f.scale, (top + CUT_DOT_DEPTH_IN_CHROMIUM) * f.scale);
        let off = (gx - want.0).hypot(gy - want.1);
        assert!(off <= 0.25, "{what}: centred {off} device px off");
        let (cx, cy, r, edge) = (x * f.scale, y * f.scale, 2.5 * f.scale, top * f.scale);
        let (mut t, mut n) = (0.0, 0.0);
        for j in j0..j1 {
            for i in i0..i1 {
                let v = ink_of(f.device(i, j));
                t += (v - cut_disc_cover(cx, cy, r, edge, i, j)).abs();
                n += 1.0;
                if (j as f32) < edge {
                    assert!(v < 0.02, "{what}: {v} ink at ({i}, {j}), past the edge");
                }
            }
        }
        assert!(t / n <= 0.005, "{what}: {} off the cut disc", t / n);
    }
}

/// U08k20b1. Both slanting ends of the top-left dash, measured on the
/// same 90 x 40 border box in Chromium at 2x (black on white).
#[test]
fn arc_dash_ends_keep_fractional_ink() {
    if !metal() {
        return;
    }
    let f = frame(
        r#"<div style="width:90px;height:40px;box-sizing:border-box;border:3px dashed black;border-radius:12px"></div>"#,
    );
    for (x, y, want) in [
        (16, 2, 181),
        (17, 3, 13),
        (17, 4, 96),
        (17, 5, 181),
        (6, 9, 124),
        (7, 10, 74),
        (8, 11, 44),
    ] {
        let got = ink_of(f.device((X0 * f.scale) as usize + x, (Y0 * f.scale) as usize + y)) * 255.;
        assert!((got - want as f32).abs() < 15., "{x},{y}: {got} vs {want}");
    }
}

/// U08k20b2. The 4:6 diagonal covers 2/3, 1/12, 11/12 and 1/3 of
/// these pixels. Chromium's solid edge at 2x reads 168, 18, 237, 88.
/// Its dashed and dotted clips shift the edge slightly (207, 48, 252,
/// 136). U08k20b3: at (3,5) the 4:6 cut reads 112, 136 and 160
/// at 1x, 2x and 3x (dashed). At 2x a 0.2 device px translation
/// adds 51/255 there. Keep the exact area check for both geometries.
#[test]
fn miter_coverage() {
    if !metal() {
        return;
    }
    for style in ["solid", "dotted", "dashed"] {
        let f = frame(&format!(
            r#"<div style="width:36px;height:40px;box-sizing:border-box;border:6px {style} black;border-left:4px solid transparent"></div>"#
        ));
        for (x, y, solid, stroke) in [
            (2, 3, 170., 213.),
            (2, 4, 21., 54.),
            (3, 4, 234., 252.),
            (3, 5, 85., 136.),
        ] {
            let want = if style == "solid" { solid } else { stroke };
            let got =
                ink_of(f.device((X0 * f.scale) as usize + x, (Y0 * f.scale) as usize + y)) * 255.;
            assert!((got - want).abs() < 2., "{style} {x},{y}: {got} vs {want}");
        }
    }
}

/// U08k20b3. Chromium 147 at 2x, raw RGB on white, on the same 36 x 40
/// boxes: a side is cut 0.1 px past its diagonal only where Blink clips
/// it at two kinds of miter (`ClipBorderSidePolygon`'s
/// `kExtensionLength`). Between two transparent sides the cut stays on
/// the diagonal (the solid edge's 168, 18, 237, 88); along a left side
/// the push rounds to a quarter device px (223, 64, 254, 149, not 0.2
/// px's 213, 54, 252, 136); a differently coloured dashed neighbour at
/// one end pushes the cut under it. (A rounded box's curved sides are
/// pushed too, `preview_border`'s unit tests; their ring pieces are
/// larger than `mark_pixels` accumulates, so GPUI's 4x MSAA draws their
/// cuts in quarter steps.)
#[test]
fn pushed_miters_match_chromium() {
    if !metal() {
        return;
    }
    // Device pixels from the box's corner, and Chromium's colours there.
    type Probes = Vec<((usize, usize), [u8; 3])>;
    let corner = [(2, 3), (2, 4), (3, 4), (3, 5)];
    let left = [(3, 2), (4, 2), (4, 3), (5, 3)];
    let at = |px: [(usize, usize); 4], rgb: [[u8; 3]; 4]| -> Probes {
        px.into_iter().zip(rgb).collect()
    };
    let gray = |v: [u8; 4]| v.map(|g| [g; 3]);
    let cases: [(&str, Probes); 6] = [
        (
            "border:6px dashed black;border-left:4px solid transparent;border-right:4px solid transparent",
            at(corner, gray([87, 237, 18, 167])),
        ),
        (
            "border:6px dotted black;border-left:4px solid transparent;border-right:4px solid transparent",
            at(corner, gray([87, 237, 18, 167])),
        ),
        (
            "border:6px dashed black;border-top:4px solid transparent",
            at(left, gray([32, 191, 1, 106])),
        ),
        (
            "border:6px dashed black;border-top:4px solid transparent;border-bottom:4px solid transparent",
            at(left, gray([84, 234, 21, 171])),
        ),
        (
            "border:6px dashed black;border-left:4px dashed rgb(0,0,255)",
            at(
                corner,
                [[23, 23, 111], [14, 14, 251], [2, 2, 20], [40, 40, 208]],
            ),
        ),
        (
            "border:6px dashed black;border-left:4px dashed rgb(0,0,255);border-right-color:rgb(0,0,255)",
            at(
                corner,
                [[57, 57, 145], [17, 17, 254], [16, 16, 34], [57, 57, 225]],
            ),
        ),
    ];
    for (css, probes) in cases {
        let f = frame(&format!(
            r#"<div style="width:36px;height:40px;box-sizing:border-box;{css}"></div>"#
        ));
        assert_eq!(f.scale, 2.0, "Chromium's pixels are at 2x");
        for ((x, y), want) in probes {
            let got = f.device((X0 * f.scale) as usize + x, (Y0 * f.scale) as usize + y);
            let off = got.iter().zip(want).map(|(g, w)| g.abs_diff(w)).max();
            assert!(off <= Some(8), "{css} ({x},{y}): {got:?} vs {want:?}");
        }
    }
}
