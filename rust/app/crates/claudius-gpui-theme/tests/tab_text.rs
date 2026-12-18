//! U36c2j: [`tab_text`] / [`TabText`] in a headless window (`TestAppContext`,
//! CoreText, bundled Geist Mono & Geist): 8-column `tab-size: 8` stops
//! (matching Chromium, not CoreText's 28 px), leading/mid-line/consecutive
//! tabs, styled highlight runs crossing and adjacent to tabs, `whitespace_nowrap`
//! (`pre`) vs `whitespace_normal` (`pre-wrap`), and the zero-allocation fast
//! path when no `'\t'` is present.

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

struct Harness {
    text: String,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    width: f32,
    nowrap: bool,
    mono: bool,
    layout: Rc<RefCell<Option<TabTextLayout>>>,
}

impl Render for Harness {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mut el = tab_text(self.text.clone());
        if !self.highlights.is_empty() {
            el = el.with_highlights(self.highlights.clone());
        }
        *self.layout.borrow_mut() = Some(el.layout().clone());
        let (family, font_px, line_px) = if self.mono {
            (fonts::MONO, 10.5, 20.)
        } else {
            (fonts::SANS, 10., 14.)
        };
        let mut box_div = div()
            .w(px(self.width))
            .font_family(family)
            .text_size(px(font_px))
            .line_height(px(line_px));
        if self.nowrap {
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
        self.cx.run_until_parked();
        self.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        self.cx.run_until_parked();
        self.layout.borrow().clone().expect("rendered")
    }

    fn space_advance(&mut self, mono: bool) -> f32 {
        let (family, font_px) = if mono {
            (fonts::MONO, 10.5)
        } else {
            (fonts::SANS, 10.)
        };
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

fn open(
    text: &str,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    width: f32,
    nowrap: bool,
    mono: bool,
) -> Ui {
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
    let text = text.to_owned();
    let (handle, view) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, move |_, cx| {
                cx.new(|_| Harness {
                    text,
                    highlights,
                    width,
                    nowrap,
                    mono,
                    layout: l,
                })
            })
        })
        .expect("window opens");
    let cx = VisualTestContext::from_window(handle, &app);
    cx.simulate_window_resize(handle, size(px(800.), px(600.)));
    Ui { view, layout, cx }
}

fn approx(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.05
}

#[test]
fn non_tab_text_uses_fast_path() {
    let mut ui = open("hello world", Vec::new(), 300., false, true);
    let layout = ui.draw();
    assert!(
        !layout.has_tabs(),
        "no-tab text must take StyledText fast path"
    );
    assert_eq!(layout.text().as_deref(), Some("hello world"));
    assert_eq!(layout.line_count(), Some(1));
}

#[test]
fn leading_tab_stops_at_8_columns_not_28px() {
    let mut ui = open("\tx", Vec::new(), 400., true, true);
    let space = ui.space_advance(true);
    let expected = TAB_SIZE * space;
    // Sanity check: Geist Mono 10.5px has 8*space ≈ 50.4 px, well away from CoreText's 28 px.
    assert!(
        (expected - 28.).abs() > 10.,
        "test font should distinguish 8-column stop ({expected}) from CoreText 28 px"
    );
    let layout = ui.draw();
    assert!(layout.has_tabs());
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
    let mut ui = open("a\tb", Vec::new(), 400., true, true);
    let space = ui.space_advance(true);
    let layout = ui.draw();
    let x_a_end = layout.x_for(0, 1).unwrap();
    let x_b = layout.x_for(0, 2).unwrap();
    let expected_b = tab_stop(x_a_end, space);
    assert!(
        approx(x_b, expected_b) && approx(x_b, 8. * space),
        "expected 'b' at {expected_b} px, got {x_b} px"
    );

    // "abcdefgh\tx": 8 monospace chars fill column 8, so tab advances to column 16.
    let mut ui2 = open("abcdefgh\tx", Vec::new(), 400., true, true);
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
    let mut ui = open("\t\tx", Vec::new(), 400., true, true);
    let space = ui.space_advance(true);
    let layout = ui.draw();
    assert!(approx(layout.x_for(0, 0).unwrap(), 0.));
    assert!(approx(layout.x_for(0, 1).unwrap(), 8. * space));
    assert!(approx(layout.x_for(0, 2).unwrap(), 16. * space));

    let mut ui2 = open("a\t\tb", Vec::new(), 400., true, true);
    let layout2 = ui2.draw();
    assert!(approx(layout2.x_for(0, 2).unwrap(), 8. * space));
    assert!(approx(layout2.x_for(0, 3).unwrap(), 16. * space));
}

#[test]
fn trailing_tab_sets_line_width_to_next_stop() {
    let mut ui = open("a\t", Vec::new(), 400., true, true);
    let space = ui.space_advance(true);
    let layout = ui.draw();
    let w = layout.line_width(0).unwrap();
    assert!(
        approx(w, 8. * space),
        "expected trailing tab width {}, got {w}",
        8. * space
    );
}

#[test]
fn highlights_crossing_and_adjacent_to_tabs() {
    let bg = Hsla {
        h: 0.14,
        s: 1.0,
        l: 0.65,
        a: 1.0,
    };
    let fg = Hsla {
        h: 0.0,
        s: 0.0,
        l: 0.07,
        a: 1.0,
    };
    let hl = HighlightStyle {
        color: Some(fg),
        background_color: Some(bg),
        ..Default::default()
    };

    // Highlight crosses the tab ("b\tc" in "ab\tcd", bytes 1..4).
    let mut ui = open("ab\tcd", vec![(1..4, hl)], 400., true, true);
    let space = ui.space_advance(true);
    let layout = ui.draw();
    assert_eq!(layout.tab_fill_count(0), Some(1));
    assert!(approx(layout.x_for(0, 3).unwrap(), 8. * space));

    // Highlights strictly adjacent to the tab ("ab" = 0..2, "cd" = 3..5): no tab fill.
    let mut ui2 = open("ab\tcd", vec![(0..2, hl), (3..5, hl)], 400., true, true);
    let layout2 = ui2.draw();
    assert_eq!(layout2.tab_fill_count(0), Some(0));
    assert!(approx(layout2.x_for(0, 3).unwrap(), 8. * space));

    // Multi-line highlight crossing a tab on the second line ("first\na\tb", bytes 6..9).
    let mut ui3 = open("first\na\tb", vec![(6..9, hl)], 400., true, true);
    let layout3 = ui3.draw();
    assert_eq!(layout3.line_count(), Some(2));
    assert_eq!(layout3.tab_fill_count(0), Some(0));
    assert_eq!(layout3.tab_fill_count(1), Some(1));
    assert!(approx(layout3.x_for(1, 2).unwrap(), 8. * space));
}

#[test]
fn nowrap_does_not_wrap_and_pre_wrap_wraps_at_8_column_width() {
    // In Geist Mono 10.5px: 8 * space ≈ 50.4 px.
    // "a\tbcdefghij" has width ≈ 50.4 + 9 * 6.3 ≈ 107.1 px.
    // In a 90 px container:
    // - nowrap keeps it on 1 line with width > 90 px.
    // - normal wraps it onto 2 lines ("a" on line 0, "bcdefghij" on line 1)
    //   whereas CoreText's 28 px tab would have kept it on 1 line (28 + 56.7 = 84.7 <= 90)!
    let text = "a\tbcdefghij";

    let mut ui_nowrap = open(text, Vec::new(), 90., true, true);
    let l_nowrap = ui_nowrap.draw();
    assert_eq!(l_nowrap.line_count(), Some(1));
    assert!(l_nowrap.line_width(0).unwrap() > 90.);

    let mut ui_wrap = open(text, Vec::new(), 90., false, true);
    let l_wrap = ui_wrap.draw();
    assert_eq!(
        l_wrap.line_count(),
        Some(2),
        "8-column tab must push 'bcdefghij' past 90 px and wrap to 2 lines"
    );
    assert_eq!(l_wrap.text().as_deref(), Some("a\nbcdefghij"));
}
