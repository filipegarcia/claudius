//! Per-side border colours and dotted borders in the HTML preview (U08k),
//! read back as drawn: the preview box alone, rendered by gpui's headless
//! Metal renderer at 2x and read pixel by pixel (as Chromium draws the
//! same fragments: `preview_border`'s rules), and the border layer's place
//! in the layout (headless, no Metal).
//!
//! - Each side lands in its own colour, the corners split on the diagonal,
//!   square or rounded; a longhand side colour is that side's alone.
//! - Dotted lines draw Chromium's dots: up to 3 px square dots at its
//!   spacing, whole dots at the ends; wider ones round, spread evenly.
//! - A dotted collapsed table edge is dotted, and a dashed one beats it.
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
    ] {
        assert_eq!(bounds(cx, layer), bounds(cx, own), "{layer}");
    }
}
