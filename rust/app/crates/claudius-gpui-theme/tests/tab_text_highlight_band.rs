//! U36c2v: `TabText` paints highlight backgrounds over the inline text's
//! content area (`ascent + descent`, centered vertically in `line_height`),
//! matching Chromium's `::highlight()` rather than filling the full line box.
//!
//! Pixels from gpui's headless Metal renderer (no window on screen). Skipped
//! without Metal.

#![cfg(target_os = "macos")]

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use claudius_gpui_theme::tab_text::{TabTextLayout, highlight_band, tab_text};
use claudius_gpui_theme::{ThemeName, fonts, icons::IconAssets};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Context, HeadlessAppContext, HighlightStyle,
    IntoElement, ParentElement as _, Render, Styled as _, Window, WindowBounds, WindowOptions, div,
    px, rgb, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

const WINDOW: (f32, f32) = (400., 200.);
const FONT_PX: f32 = 14.;
const LINE_HEIGHT: f32 = 28.;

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

struct Harness {
    text: String,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    layout: Rc<RefCell<Option<TabTextLayout>>>,
}

impl Render for Harness {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let el = tab_text(self.text.clone()).with_highlights(self.highlights.clone());
        *self.layout.borrow_mut() = Some(el.layout().clone());
        div()
            .size_full()
            .bg(rgb(0xffffff))
            .text_color(rgb(0x111111))
            .p(px(16.))
            .font_family(fonts::SANS)
            .text_size(px(FONT_PX))
            .line_height(px(LINE_HEIGHT))
            .flex()
            .flex_col()
            .items_start()
            .child(el)
    }
}

struct Frame {
    raw: Vec<u8>,
    width: usize,
    scale: usize,
}

impl Frame {
    fn pixel(&self, x: usize, y: usize) -> [u8; 3] {
        let i = (y * self.width + x) * 4;
        [self.raw[i], self.raw[i + 1], self.raw[i + 2]]
    }
}

fn diff(p: [u8; 3], q: [u8; 3]) -> u32 {
    p.iter().zip(q).map(|(a, b)| a.abs_diff(b) as u32).sum()
}

fn is_yellow(p: [u8; 3]) -> bool {
    diff(p, [0xff, 0xe1, 0x4d]) <= 40
}

fn is_white(p: [u8; 3]) -> bool {
    diff(p, [0xff, 0xff, 0xff]) <= 12
}

/// Scans `y` within `[line_top, line_top + LINE_HEIGHT)` over the horizontal
/// span `[x_start, x_end)` and returns `(first_yellow_y, past_last_yellow_y)`
/// in logical px relative to `line_top`.
fn yellow_y_band(frame: &Frame, line_top: f32, x_start: f32, x_end: f32) -> Option<(f32, f32)> {
    let scale = frame.scale as f32;
    let dev = |v: f32| (v * scale).round() as usize;
    let xs = dev(x_start + 1.)..dev(x_end - 1.);
    assert!(!xs.is_empty(), "empty x span: {x_start}..{x_end}");
    let ys = dev(line_top)..dev(line_top + LINE_HEIGHT);

    let mut first = None;
    let mut last = None;
    for y in ys {
        if xs.clone().any(|x| is_yellow(frame.pixel(x, y))) {
            first.get_or_insert(y);
            last = Some(y + 1);
        }
    }
    Some((
        first? as f32 / scale - line_top,
        last? as f32 / scale - line_top,
    ))
}

#[test]
fn highlight_band_covers_centered_ascent_plus_descent_not_leading_strips() {
    if !metal() {
        return;
    }

    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(AppleTextSystem::new()),
        Arc::new(IconAssets),
        || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Light, cx);
    });

    // Line 0: plain text span (no tab).
    // Line 1: highlighted span crossing a tab ("ab\tcd").
    let text = "hello\nab\tcd".to_owned();
    let hl = HighlightStyle {
        color: Some(rgb(0x111111).into()),
        background_color: Some(rgb(0xffe14d).into()),
        ..Default::default()
    };
    let highlights = vec![(0..5, hl), (6..11, hl)];
    let layout_slot = Rc::new(RefCell::new(None));
    let slot_clone = layout_slot.clone();

    let (handle, _view): (AnyWindowHandle, _) = cx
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
                    cx.new(|_| Harness {
                        text: text.clone(),
                        highlights: highlights.clone(),
                        layout: slot_clone,
                    })
                },
            )
        })
        .expect("window opens");

    for _ in 0..4 {
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .expect("window draws");
    }
    cx.run_until_parked();

    // Measure the font's exact ascent and descent for Geist 14px.
    let (expected_top, expected_height) = cx
        .update_window(handle, |_, window, _| {
            let mut style = window.text_style();
            style.font_family = fonts::SANS.into();
            let shaped = window.text_system().shape_line(
                "hello".into(),
                px(FONT_PX),
                &[style.to_run(5)],
                None,
            );
            let (top, height) = highlight_band(px(LINE_HEIGHT), shaped.ascent, shaped.descent);
            (f32::from(top), f32::from(height))
        })
        .expect("font metrics");

    // On a 28 px line with 14px Geist, content height is ~18.2 px (~4.9 px inset).
    assert!(
        (3.5..=6.5).contains(&expected_top),
        "expected ~4.9 px inset on 28 px line, got {expected_top} (height {expected_height})"
    );

    let layout = layout_slot.borrow().clone().expect("laid out");
    let origin = layout.origin().expect("painted");
    let (x0, y0) = (f32::from(origin.x), f32::from(origin.y));

    let image = cx.capture_screenshot(handle).expect("screenshot");
    let width = image.width() as usize;
    let scale = width / WINDOW.0 as usize;
    assert_eq!(scale * WINDOW.0 as usize, width, "integer scale");
    let frame = Frame {
        raw: image.into_raw(),
        width,
        scale,
    };

    let dev = |v: f32| (v * scale as f32).round() as usize;

    // 1. Plain text span on line 0 ("hello").
    let hello_end = layout.x_for(0, 5).expect("line 0 end");
    let (got_top, got_bottom) =
        yellow_y_band(&frame, y0, x0, x0 + hello_end).expect("yellow on line 0");
    assert!(
        (got_top - expected_top).abs() <= 1.0,
        "line 0 top: got {got_top}, expected {expected_top}"
    );
    assert!(
        (got_bottom - (expected_top + expected_height)).abs() <= 1.0,
        "line 0 bottom: got {got_bottom}, expected {}",
        expected_top + expected_height
    );
    // Top and bottom leading strips (1..2 px inside line_top and line_bottom) remain white.
    for dy in [1.0f32, 2.0, LINE_HEIGHT - 2.0, LINE_HEIGHT - 1.0] {
        let p = frame.pixel(dev(x0 + hello_end / 2.), dev(y0 + dy));
        assert!(
            is_white(p),
            "line 0 leading strip at dy={dy} should be white, got {p:?}"
        );
    }

    // 2. Highlighted span crossing a tab on line 1 ("ab\tcd").
    let line1_y = y0 + LINE_HEIGHT;
    let ab_end = layout.x_for(1, 2).expect("line 1 'ab' end");
    let cd_start = layout.x_for(1, 3).expect("line 1 'cd' start");
    let cd_end = layout.x_for(1, 5).expect("line 1 'cd' end");
    assert!(
        cd_start - ab_end > 6.0,
        "tab gap should be wide enough to probe: ab_end={ab_end}, cd_start={cd_start}"
    );

    for (label, xs, xe) in [
        ("piece before tab ('ab')", x0, x0 + ab_end),
        ("piece after tab ('cd')", x0 + cd_start, x0 + cd_end),
    ] {
        let (top, bottom) =
            yellow_y_band(&frame, line1_y, xs, xe).unwrap_or_else(|| panic!("yellow on {label}"));
        assert!(
            (top - expected_top).abs() <= 1.0,
            "{label} top: got {top}, expected {expected_top}"
        );
        assert!(
            (bottom - (expected_top + expected_height)).abs() <= 1.0,
            "{label} bottom: got {bottom}, expected {}",
            expected_top + expected_height
        );
        for dy in [1.0f32, 2.0, LINE_HEIGHT - 2.0, LINE_HEIGHT - 1.0] {
            let p = frame.pixel(dev((xs + xe) / 2.), dev(line1_y + dy));
            assert!(
                is_white(p),
                "{label} leading strip at dy={dy} should be white, got {p:?}"
            );
        }
    }

    // The tab gap itself has no highlight background at any y.
    assert!(
        yellow_y_band(&frame, line1_y, x0 + ab_end + 1., x0 + cd_start - 1.).is_none(),
        "tab gap between 'ab' and 'cd' should not be highlighted"
    );
}
