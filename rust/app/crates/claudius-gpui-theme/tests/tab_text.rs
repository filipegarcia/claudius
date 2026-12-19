//! U36c2j, U36c2n: [`tab_text`] / [`TabText`] in a headless window
//! (`TestAppContext`, CoreText, the bundled Geist Mono and Geist), laid out
//! as Chromium lays out a `white-space: pre` / `pre-wrap` box:
//! - `tab-size: 8` stops (not CoreText's 28 px): leading, mid-line and
//!   consecutive tabs, a trailing one, highlights crossing them;
//! - text with no tab takes the same path: broken where Blink breaks it
//!   (no break after a `/`), never broken in `pre` (`whitespace_nowrap`);
//! - no line after the text's last `\n`, in `pre` and `pre-wrap`;
//! - a run that can't break overflows whole and the element reports its
//!   widest line (`overflow-wrap: normal`, so an `overflow-x: auto` box
//!   scrolls it); with [`TabText::break_words`] it breaks at the edge;
//! - every site's font against `pre_wrap_text_golden.json`
//!   (rust/scripts/clamp-text-golden.mjs, headless Chromium): the memory
//!   page's `<pre>` (Geist Mono 11px pre-wrap: the cards' cases), the files
//!   viewer's and the Ask preview's `<pre>` (Geist Mono 12px `pre`: a tool
//!   call's cases), the chat's PlainMarkdownFallback and community's
//!   MessageBody (Geist 14px `pre-wrap` + `break-words`): every visual line,
//!   every char's x, the height.
//!
//! What is painted (highlights under characters, none under tabs) is read
//! from pixels in claudius-chat's `tests/tab_text_pixels.rs` (Metal).

#![cfg(target_os = "macos")]

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use claudius_gpui_theme::clamp::{TAB_SIZE, tab_stop};
use claudius_gpui_theme::fonts;
use claudius_gpui_theme::tab_text::{TabTextLayout, tab_text};
use gpui::{
    AppContext as _, Context, Entity, HighlightStyle, Hsla, IntoElement, ParentElement as _,
    Render, Styled as _, TestAppContext, TestDispatcher, VisualTestContext, Window, WindowOptions,
    div, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::Value;

const GOLDEN: &str = include_str!("fixtures/pre_wrap_text_golden.json");

/// How the box sets its text.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// `white-space: pre` (`whitespace_nowrap`).
    Pre,
    /// `pre-wrap` (GPUI's `whitespace_normal`).
    PreWrap,
    /// `pre-wrap` + `overflow-wrap: break-word`.
    BreakWords,
}

struct Harness {
    text: String,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    width: f32,
    mode: Mode,
    family: &'static str,
    font_px: f32,
    line_px: f32,
    layout: Rc<RefCell<Option<TabTextLayout>>>,
}

impl Render for Harness {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mut el = tab_text(self.text.clone());
        if !self.highlights.is_empty() {
            el = el.with_highlights(self.highlights.clone());
        }
        if self.mode == Mode::BreakWords {
            el = el.break_words();
        }
        *self.layout.borrow_mut() = Some(el.layout().clone());
        // Not stretched (`items_start`): the text reports its widest line,
        // as a scroll box takes it.
        let mut box_div = div()
            .w(px(self.width))
            .font_family(self.family)
            .text_size(px(self.font_px))
            .line_height(px(self.line_px))
            .flex()
            .flex_col()
            .items_start();
        if self.mode == Mode::Pre {
            box_div = box_div.whitespace_nowrap();
        }
        div().flex().items_start().child(box_div.child(el))
    }
}

struct Ui {
    #[allow(dead_code)]
    view: Entity<Harness>,
    layout: Rc<RefCell<Option<TabTextLayout>>>,
    cx: VisualTestContext,
}

impl Ui {
    fn draw(&mut self) -> TabTextLayout {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        self.cx.run_until_parked();
        self.layout.borrow().clone().expect("rendered")
    }

    fn space_advance(&mut self, family: &'static str, font_px: f32) -> f32 {
        self.cx.update(|window, _| {
            let mut style = window.text_style();
            style.font_family = family.into();
            let line =
                window
                    .text_system()
                    .shape_line(" ".into(), px(font_px), &[style.to_run(1)], None);
            f32::from(line.width())
        })
    }
}

struct Spec<'a> {
    text: &'a str,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    width: f32,
    mode: Mode,
    family: &'static str,
    font_px: f32,
    line_px: f32,
}

/// Geist Mono 10.5px on 20 px lines (a5fb151c's cases).
fn mono(text: &str, width: f32, mode: Mode) -> Spec<'_> {
    Spec {
        text,
        highlights: Vec::new(),
        width,
        mode,
        family: fonts::MONO,
        font_px: 10.5,
        line_px: 20.,
    }
}

fn open(spec: Spec<'_>) -> Ui {
    let app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Light, cx);
    });
    let layout = Rc::new(RefCell::new(None));
    let l = layout.clone();
    let harness = Harness {
        text: spec.text.to_owned(),
        highlights: spec.highlights,
        width: spec.width,
        mode: spec.mode,
        family: spec.family,
        font_px: spec.font_px,
        line_px: spec.line_px,
        layout: l,
    };
    let (handle, view) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, move |_, cx| {
                cx.new(|_| harness)
            })
        })
        .expect("window opens");
    let cx = VisualTestContext::from_window(handle, &app);
    cx.simulate_window_resize(handle, size(px(1400.), px(900.)));
    Ui { view, layout, cx }
}

fn approx(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.05
}

/// The visual lines' text.
fn lines<'a>(layout: &TabTextLayout, text: &'a str) -> Vec<&'a str> {
    layout
        .lines()
        .expect("laid out")
        .into_iter()
        .map(|r| &text[r])
        .collect()
}

// ------------------------------- tab stops --------------------------------

#[test]
fn leading_tab_stops_at_8_columns_not_28px() {
    let mut ui = open(mono("\tx", 400., Mode::Pre));
    let space = ui.space_advance(fonts::MONO, 10.5);
    let expected = TAB_SIZE * space;
    // Geist Mono 10.5px: 8 * space ~ 50.4 px, well away from CoreText's 28 px.
    assert!(
        (expected - 28.).abs() > 10.,
        "test font should distinguish 8-column stop ({expected}) from CoreText 28 px"
    );
    let layout = ui.draw();
    assert!(approx(layout.x_for(0, 0).unwrap(), 0.));
    let x_after_tab = layout.x_for(0, 1).unwrap();
    assert!(
        approx(x_after_tab, expected),
        "expected 'x' at {expected} px (8 columns), got {x_after_tab} px"
    );
}

#[test]
fn mid_line_and_column_8_boundary_tabs() {
    // "a\tb": 'b' lands at column 8 (8 * space).
    let mut ui = open(mono("a\tb", 400., Mode::Pre));
    let space = ui.space_advance(fonts::MONO, 10.5);
    let layout = ui.draw();
    let x_a_end = layout.x_for(0, 1).unwrap();
    let x_b = layout.x_for(0, 2).unwrap();
    let expected_b = tab_stop(x_a_end, space);
    assert!(
        approx(x_b, expected_b) && approx(x_b, 8. * space),
        "expected 'b' at {expected_b} px, got {x_b} px"
    );

    // "abcdefgh\tx": 8 monospace chars fill column 8, so tab advances to column 16.
    let mut ui2 = open(mono("abcdefgh\tx", 400., Mode::Pre));
    let layout2 = ui2.draw();
    let x_x = layout2.x_for(0, 9).unwrap();
    assert!(
        approx(x_x, 16. * space),
        "expected 'x' at {} px (column 16), got {x_x} px",
        16. * space
    );
}

#[test]
fn multiple_consecutive_tabs_advance_one_stop_each() {
    let mut ui = open(mono("\t\tx", 400., Mode::Pre));
    let space = ui.space_advance(fonts::MONO, 10.5);
    let layout = ui.draw();
    assert!(approx(layout.x_for(0, 0).unwrap(), 0.));
    assert!(approx(layout.x_for(0, 1).unwrap(), 8. * space));
    assert!(approx(layout.x_for(0, 2).unwrap(), 16. * space));

    let mut ui2 = open(mono("a\t\tb", 400., Mode::Pre));
    let layout2 = ui2.draw();
    assert!(approx(layout2.x_for(0, 2).unwrap(), 8. * space));
    assert!(approx(layout2.x_for(0, 3).unwrap(), 16. * space));
}

#[test]
fn trailing_tab_sets_line_width_to_next_stop() {
    let mut ui = open(mono("a\t", 400., Mode::Pre));
    let space = ui.space_advance(fonts::MONO, 10.5);
    let layout = ui.draw();
    let w = layout.line_width(0).unwrap();
    assert!(
        approx(w, 8. * space),
        "expected trailing tab width {}, got {w}",
        8. * space
    );
}

/// The find bar's highlight style (`#ffe14d` behind `#111`).
fn find_style() -> HighlightStyle {
    HighlightStyle {
        color: Some(Hsla {
            h: 0.0,
            s: 0.0,
            l: 0.07,
            a: 1.0,
        }),
        background_color: Some(Hsla {
            h: 0.14,
            s: 1.0,
            l: 0.65,
            a: 1.0,
        }),
        ..Default::default()
    }
}

/// Highlights shape their runs but move nothing: a highlight crossing a
/// tab, or ending at one, leaves every char where the plain text has it
/// (within float noise: the pieces' x add up per run).
#[test]
fn highlights_crossing_and_adjacent_to_tabs_keep_the_stops() {
    let text = "first\nab\tcd\tx";
    let mut plain = open(mono(text, 400., Mode::PreWrap));
    let space = plain.space_advance(fonts::MONO, 10.5);
    let plain = plain.draw();
    for highlights in [
        vec![(7..10, find_style())],
        vec![(6..8, find_style()), (9..11, find_style())],
        vec![(2..12, find_style())],
    ] {
        let mut ui = open(Spec {
            highlights: highlights.clone(),
            ..mono(text, 400., Mode::PreWrap)
        });
        let layout = ui.draw();
        assert_eq!(
            lines(&layout, text),
            ["first", "ab\tcd\tx"],
            "{highlights:?}"
        );
        for line in 0..2 {
            for k in 0..=lines(&layout, text)[line].len() {
                let (got, want) = (layout.x_for(line, k), plain.x_for(line, k));
                assert!(
                    (got.unwrap() - want.unwrap()).abs() < 1e-3,
                    "{highlights:?}: line {line} byte {k}: {got:?}, plain {want:?}"
                );
            }
        }
        assert!(approx(layout.x_for(1, 3).unwrap(), 8. * space));
        assert!(approx(layout.x_for(1, 6).unwrap(), 16. * space));
    }
}

// --------------------------- lines and breaks -----------------------------

/// U36c2n: the text's last `\n` makes no line, in `pre` and in `pre-wrap`,
/// with a tab or without (a5fb151c drew one on both paths); a blank line
/// before it is a line.
#[test]
fn the_text_s_last_newline_makes_no_line() {
    for mode in [Mode::Pre, Mode::PreWrap] {
        for (text, want) in [
            ("one\ntwo\n", &["one", "two"][..]),
            ("one\n\ttwo\n", &["one", "\ttwo"][..]),
            ("one\ntwo\n\n", &["one", "two", ""][..]),
            ("\n", &[""][..]),
        ] {
            let mut ui = open(mono(text, 400., mode));
            let layout = ui.draw();
            assert_eq!(lines(&layout, text), want, "{text:?}");
            assert_eq!(
                layout.size().unwrap().height,
                px(20. * want.len() as f32),
                "{text:?}"
            );
        }
    }
}

/// U36c2n: text with no tab breaks where Blink does too (a5fb151c handed it
/// to GPUI's `StyledText`, whose UAX #14 wrap breaks after each `/`): a
/// stack trace's path before its "(" and after its "-", never after a "/".
#[test]
fn text_without_a_tab_breaks_where_chromium_breaks() {
    let text = "    at check (/Users/me/project/hooks/check-token.js:12:34)";
    // 30 columns of Geist Mono 10.5px.
    let mut ui = open(mono(text, 30. * 6.3 + 1., Mode::PreWrap));
    let layout = ui.draw();
    assert_eq!(
        lines(&layout, text),
        [
            "    at check ",
            "(/Users/me/project/hooks/check-",
            "token.js:12:34)"
        ]
    );
}

/// `white-space: pre`: no line wraps, however narrow the box, with a tab
/// or without; the element is as wide as its widest line.
#[test]
fn pre_never_wraps() {
    for text in [
        "a long line of words in a narrow box",
        "a\tlong line\tof words",
    ] {
        let mut ui = open(mono(text, 60., Mode::Pre));
        let layout = ui.draw();
        assert_eq!(lines(&layout, text), [text]);
        let w = layout.line_width(0).unwrap();
        assert!(w > 60., "{text:?}: {w}");
        assert_eq!(layout.size().unwrap().width, px(w).ceil());
    }
}

/// `overflow-wrap: normal` (the memory page's `<pre>`): a run with no break
/// opportunity overflows whole, and the element reports its widest line,
/// wider than the box, so an `overflow-x: auto` box scrolls it sideways
/// (a5fb151c clamped the width to the box). The words around it still wrap
/// at the box's width.
#[test]
fn an_unbreakable_run_overflows_and_the_element_reports_its_widest_line() {
    let path = format!("/usr/{}x.js", "node_modules/pkg/".repeat(4));
    let text = format!("see {path} and some words after it");
    let mut ui = open(mono(&text, 120., Mode::PreWrap));
    let layout = ui.draw();
    let got = lines(&layout, &text);
    assert_eq!(got[0], "see ");
    assert_eq!(got[1], format!("{path} "));
    assert!(got.len() > 3, "the words after it wrap: {got:?}");
    // Its ink (the space after it hangs) is the widest line.
    let ink = layout.x_for(1, path.len()).unwrap();
    assert!(ink > 120.);
    assert_eq!(layout.size().unwrap().width, px(ink).ceil());
}

/// `overflow-wrap: break-word` (Tailwind's `break-words`, the chat's
/// fallback and community's messages): the same run breaks at the box's
/// edge, between graphemes, and nothing overflows.
#[test]
fn break_words_breaks_a_run_at_the_edge() {
    let path = format!("/usr/{}x.js", "node_modules/pkg/".repeat(4));
    let text = format!("see {path} and");
    let mut ui = open(mono(&text, 120., Mode::BreakWords));
    let layout = ui.draw();
    let got = lines(&layout, &text);
    assert_eq!(got[0], "see ");
    // 19 columns of 6.3 px fit in 120.
    assert_eq!(got[1], &path[..19]);
    assert!(layout.size().unwrap().width <= px(120.));
}

/// a5fb151c's: the 8-column tab pushes "bcdefghij" past 90 px, so `pre-wrap`
/// wraps after the tab (CoreText's 28 px tab would have kept one line);
/// `pre` keeps it whole.
#[test]
fn nowrap_does_not_wrap_and_pre_wrap_wraps_at_8_column_width() {
    let text = "a\tbcdefghij";
    let mut ui_nowrap = open(mono(text, 90., Mode::Pre));
    let l_nowrap = ui_nowrap.draw();
    assert_eq!(l_nowrap.line_count(), Some(1));
    assert!(l_nowrap.line_width(0).unwrap() > 90.);

    let mut ui_wrap = open(mono(text, 90., Mode::PreWrap));
    let l_wrap = ui_wrap.draw();
    // The tab hangs at the end of the first line.
    assert_eq!(lines(&l_wrap, text), ["a\t", "bcdefghij"]);
}

// ------------------------------- the golden -------------------------------

struct Case<'a> {
    name: &'a str,
    text: &'a str,
    /// Chromium's visual lines, each with the `\n` that ends it dropped.
    lines: Vec<Range<usize>>,
    /// Per line: each byte's x from the line's start (`None`: no rect).
    x: Vec<Vec<Option<f32>>>,
    height: f32,
}

fn case(c: &Value) -> Case<'_> {
    let text = c["text"].as_str().unwrap();
    let byte = |v: &Value| v.as_u64().unwrap() as usize;
    let mut lines = Vec::new();
    let mut x = Vec::new();
    for l in c["lines"].as_array().unwrap() {
        let (start, end) = (byte(&l["start"]), byte(&l["end"]));
        let end = if text[..end].ends_with('\n') {
            end - 1
        } else {
            end
        };
        lines.push(start..end);
        x.push(
            l["x"].as_array().unwrap()[..end - start]
                .iter()
                .map(|v| v.as_f64().map(|v| v as f32))
                .collect(),
        );
    }
    Case {
        name: c["name"].as_str().unwrap(),
        text,
        lines,
        x,
        height: c["height"].as_f64().unwrap() as f32,
    }
}

/// Every golden case of `site`, laid out by `TabText` in `mode`: Chromium's
/// lines, its height, and each char where Chromium set it, within `tol`
/// px. The cases and the largest gap seen.
fn check_site(site: &str, mode: Mode, tol: f32) -> (usize, f32) {
    let g: Value = serde_json::from_str(GOLDEN).unwrap();
    let (mut n, mut worst) = (0, 0f32);
    for c in g["cases"].as_array().unwrap() {
        if c["site"] != site {
            continue;
        }
        let want = case(c);
        let name = want.name;
        let family = match c["family"].as_str().unwrap() {
            "Geist Mono" => fonts::MONO,
            "Geist" => fonts::SANS,
            other => panic!("font {other}"),
        };
        let num = |k: &str| c[k].as_f64().unwrap() as f32;
        let mut ui = open(Spec {
            text: want.text,
            highlights: Vec::new(),
            width: num("width"),
            mode,
            family,
            font_px: num("font_px"),
            line_px: num("line_height"),
        });
        let layout = ui.draw();
        let show = |r: &Range<usize>| &want.text[r.clone()];
        let got = layout.lines().expect("laid out");
        assert_eq!(
            got.iter().map(show).collect::<Vec<_>>(),
            want.lines.iter().map(show).collect::<Vec<_>>(),
            "{site} {name}: the lines"
        );
        assert_eq!(got, want.lines, "{site} {name}");
        assert_eq!(
            layout.size().unwrap().height,
            px(want.height),
            "{site} {name}: height"
        );
        for (i, (line, xs)) in want.lines.iter().zip(&want.x).enumerate() {
            for (k, x) in xs.iter().enumerate() {
                let Some(x) = x else { continue };
                let at = layout.x_for(i, k).expect("a line");
                // Inside a ligature (Geist's "tt" in "https"), CoreText
                // gives a byte the next glyph's x where Chromium splits
                // the ligature's advance: the ligature's ends are checked.
                if k + 1 < xs.len() && layout.x_for(i, k + 1) == Some(at) {
                    eprintln!("{site} {name}: line {i} byte {k} inside a ligature");
                    continue;
                }
                worst = worst.max((at - x).abs());
                assert!(
                    (at - x).abs() <= tol,
                    "{site} {name}: line {i} ({:?}) byte {k} at {at}, Chromium {x}",
                    show(line)
                );
            }
        }
        n += 1;
    }
    eprintln!("{site}: {n} cases, each char within {worst} px of Chromium's");
    (n, worst)
}

/// The memory page's `<pre>`s (page.tsx:366, :621: Geist Mono 11px,
/// `whitespace-pre-wrap`): the cards' font, whose cases these are (the
/// line height doesn't move a char).
#[test]
fn the_memory_pre_s_font_lays_out_as_chromium() {
    let (n, worst) = check_site("card_pre_wrap", Mode::PreWrap, 1. / 32.);
    assert_eq!(n, 8, "cases (worst gap {worst})");
}

/// The files viewer's loading `<pre>` (HighlightedEditor.tsx:59, Geist Mono
/// 12px) and the Ask preview's (AskUserQuestionPrompt.tsx:789,
/// `whitespace-pre` 12px): a tool call's `<pre>` cases, `white-space: pre`.
#[test]
fn the_files_and_ask_pre_s_font_lays_out_as_chromium() {
    let (n, worst) = check_site("call_pre", Mode::Pre, 1. / 32.);
    assert_eq!(n, 8, "cases (worst gap {worst})");
}

/// The chat's PlainMarkdownFallback (Markdown.tsx:391, Geist 14px,
/// `whitespace-pre-wrap break-words`): runs too long for the line break at
/// its edge.
#[test]
fn the_plain_fallback_s_font_lays_out_as_chromium() {
    let (n, worst) = check_site("plain_fallback", Mode::BreakWords, 1. / 32.);
    assert_eq!(n, 16, "cases (worst gap {worst})");
}

/// Community's MessageBody (MessageBody.tsx:23, Geist 14px on 24 px lines,
/// `whitespace-pre-wrap break-words`).
#[test]
fn the_message_body_s_font_lays_out_as_chromium() {
    let (n, worst) = check_site("message_body", Mode::BreakWords, 1. / 32.);
    assert_eq!(n, 16, "cases (worst gap {worst})");
}
