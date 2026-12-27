//! U36c2r: GPUI's own text layout sets a tab at Chromium's `tab-size: 8`
//! stop (the vendored gpui-pre's `line_layout.rs`, `apply_tab_stops`), so
//! every `StyledText`, `TextView` code block and editor line gets Chromium's
//! stops, not CoreText's every 28 px. Laid out by `TestAppContext` with the
//! real CoreText text system and the bundled Geist / Geist Mono.
//!
//! The oracle is `clamp_text_golden.json`'s `tabs` (39 lines, Geist Mono
//! 10.5, 11 and 12px, Geist 10 and 13px; headless Chromium, every byte's x),
//! the same lines `clamp_rule.rs` checks `tab_stop` against: here GPUI shapes
//! each line itself and every byte lands where Chromium put it. macOS (the
//! CoreText text system; U21c2w2c: off macOS it builds to nothing).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::clamp::tab_stop;
use claudius_gpui_theme::{ThemeName, fonts};
use gpui::{
    AppContext as _, Context, IntoElement, Pixels, Render, ShapedLine, TestAppContext,
    TestDispatcher, TextRun, VisualTestContext, Window, WindowOptions, div, px,
};
use gpui_apple::AppleTextSystem;
use serde_json::Value;

const TEXT: &str = include_str!("fixtures/clamp_text_golden.json");

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

fn window() -> VisualTestContext {
    let app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Light, cx);
    });
    let (handle, _) = app
        .update(|cx| gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| Blank)))
        .expect("window opens");
    VisualTestContext::from_window(handle, &app)
}

fn run(window: &Window, family: &str, len: usize) -> TextRun {
    let mut style = window.text_style();
    style.font_family = family.to_owned().into();
    style.to_run(len)
}

fn shape(window: &Window, text: &str, font_px: f32, runs: &[TextRun]) -> ShapedLine {
    window
        .text_system()
        .shape_line(text.to_owned().into(), px(font_px), runs, None)
}

fn space(window: &Window, family: &str, font_px: f32) -> f32 {
    f32::from(shape(window, " ", font_px, &[run(window, family, 1)]).width)
}

fn f(p: Pixels) -> f32 {
    f32::from(p)
}

/// Every byte of every golden `tabs` line where Chromium set it: the text
/// before a tab within CoreText's and Chromium's own rounding of the same
/// advances (1/32 px), the text after it at Chromium's stop, half-space
/// skips included ("iiiiiill\tx" at 18.78 px goes to 40, "iiiiii|i\tx" at
/// 18.73 px to 20).
#[test]
fn every_golden_tab_line_lays_out_as_chromium() {
    let golden: Value = serde_json::from_str(TEXT).expect("the golden is JSON");
    let tabs = golden["tabs"].as_array().expect("tabs");
    assert_eq!(tabs.len(), 39);
    let mut cx = window();
    let mut checked = 0;
    cx.update(|window, _| {
        for t in tabs {
            let text = t["text"].as_str().unwrap();
            let family = t["family"].as_str().unwrap();
            let font_px = t["font_px"].as_f64().unwrap() as f32;
            let line = shape(window, text, font_px, &[run(window, family, text.len())]);
            for p in t["x"].as_array().unwrap() {
                let (i, want) = (
                    p[0].as_u64().unwrap() as usize,
                    p[1].as_f64().unwrap() as f32,
                );
                let got = f(line.x_for_index(i));
                assert!(
                    (got - want).abs() <= 1. / 32.,
                    "{family} {font_px}px {text:?} byte {i}: GPUI {got}, Chromium {want}"
                );
                checked += 1;
            }
        }
    });
    assert!(checked > 300, "{checked} bytes");
}

/// A tab is a stop away from its pen whatever came before it, CoreText's
/// 28 px never shows through, and a trailing tab counts in the width (a
/// `pre` line keeps it).
#[test]
fn a_mono_line_s_tabs_and_width() {
    let mut cx = window();
    cx.update(|window, _| {
        let mono = |text: &str| shape(window, text, 12., &[run(window, fonts::MONO, text.len())]);
        let s = space(window, fonts::MONO, 12.);
        assert!((s - 7.2).abs() < 0.01, "Geist Mono 12px's space: {s}");

        let line = mono("ab\tc");
        assert!((f(line.x_for_index(3)) - 57.6).abs() < 0.01);
        assert!((f(line.width) - 57.6 - s).abs() < 0.01);

        let line = mono("a\t\tb");
        assert!((f(line.x_for_index(2)) - 57.6).abs() < 0.01);
        assert!((f(line.x_for_index(3)) - 115.2).abs() < 0.01);

        let line = mono("x\t");
        assert!((f(line.width) - 57.6).abs() < 0.01, "{:?}", line.width);

        // Eight columns of text end exactly on a stop: the tab goes a
        // whole stop on, as Chromium's (no zero-width tab).
        let line = mono("abcdefgh\tx");
        assert!((f(line.x_for_index(9)) - 115.2).abs() < 0.01);

        // No tab: the platform's layout as it was.
        let line = mono("abc");
        assert!((f(line.width) - 3. * s).abs() < 0.01);
    });
}

/// The stop counts the tab's own font's spaces (Blink's primary font of
/// the tab's text): "ab" in Geist Mono, then "\tx" in Geist, whose 12px
/// space is 3 px, so the stop is 24 px, not Geist Mono's 57.6.
#[test]
fn a_tab_counts_its_own_font_s_spaces() {
    let mut cx = window();
    cx.update(|window, _| {
        let sans = space(window, fonts::SANS, 12.);
        let line = shape(
            window,
            "ab\tx",
            12.,
            &[run(window, fonts::MONO, 2), run(window, fonts::SANS, 2)],
        );
        let pen = f(line.x_for_index(2));
        let want = tab_stop(pen, sans);
        assert!((want - 24.).abs() < 0.01, "pen {pen}, space {sans}");
        assert!((f(line.x_for_index(3)) - want).abs() < 0.01);
    });
}

/// Hit-testing follows the moved glyphs: a point inside the tab's blank
/// span is the tab, a point on the "c" is the "c", and the closest index
/// to the stop is the "c".
#[test]
fn hit_testing_follows_the_stop() {
    let mut cx = window();
    cx.update(|window, _| {
        let line = shape(window, "ab\tc", 12., &[run(window, fonts::MONO, 4)]);
        assert_eq!(line.index_for_x(px(40.)), Some(2));
        assert_eq!(line.index_for_x(px(60.)), Some(3));
        assert_eq!(line.closest_index_for_x(px(57.)), 3);
        assert_eq!(line.closest_index_for_x(px(20.)), 3 - 1);
    });
}

/// Wrapping reads the same positions: at 64 px, "abcdefg\tx" fit with
/// CoreText's stop (the "x" at 56, 63.2 px wide) and doesn't with
/// Chromium's (the "x" at 57.6, 64.8 px wide), so it breaks after the tab.
#[test]
fn wrapping_uses_the_stop() {
    let mut cx = window();
    cx.update(|window, _| {
        let text = "abcdefg\tx";
        let lines = window
            .text_system()
            .shape_text(
                text.into(),
                px(12.),
                &[run(window, fonts::MONO, text.len())],
                Some(px(64.)),
                None,
            )
            .expect("shaped");
        assert_eq!(lines.len(), 1);
        let breaks: Vec<_> = lines[0]
            .wrap_boundaries()
            .iter()
            .map(|b| b.glyph_ix)
            .collect();
        assert_eq!(breaks.len(), 1, "one soft break: {breaks:?}");
        assert!((f(lines[0].unwrapped_layout.width) - 64.8).abs() < 0.01);
    });
}

/// A forced cell width (a terminal grid) keeps its own placement: every
/// glyph, the tab's too, takes one cell.
#[test]
fn a_forced_width_keeps_its_cells() {
    let mut cx = window();
    cx.update(|window, _| {
        let line = window.text_system().shape_line(
            "a\tb".into(),
            px(12.),
            &[run(window, fonts::MONO, 3)],
            Some(px(10.)),
        );
        assert!(
            (f(line.x_for_index(2)) - 20.).abs() < 0.01,
            "{:?}",
            line.x_for_index(2)
        );
    });
}
