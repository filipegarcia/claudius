//! T07b2d2: [`tracked_text`], letter-spacing in lines that wrap, against
//! headless Chromium (`rust/scripts/tracking-chromium.test.mjs`: the TS's
//! markup over the compiled globals.css and the bundled Geist). The splash
//! greeting (`text-3xl font-semibold tracking-tight` in SplashScreen.tsx's
//! `px-8 text-center` column) and the welcome title (WelcomeSplash.tsx's
//! `max-w-md text-center` column): where the lines break, each line's
//! width, the box. The rules without a window first.

use claudius_gpui_theme::tracking::{
    TRACKING_TIGHT, glyph_shift, spaced_features, tracked_lines, visual_shifts,
};
use gpui::{FontFeatures, FontId, GlyphId, LineLayout, ShapedGlyph, ShapedRun, point, px};

/// Every character 10 px wide, as a shaped width.
fn tens(s: &str) -> f32 {
    10. * s.chars().count() as f32
}

#[test]
fn tracking_tight_is_tailwind_s() {
    assert_eq!(TRACKING_TIGHT, -0.025);
}

#[test]
fn a_line_holds_what_fits_with_the_spacing_after_its_last_character() {
    // "ab cd": with -1 px after each character "ab cd" is 45 wide.
    assert_eq!(
        tracked_lines("ab cd", Some(45.), -1., tens),
        vec![(0..5, 45.)]
    );
    // At 44 it breaks: "ab" is 18 (the space hangs, its spacing too), "cd"
    // 18.
    assert_eq!(
        tracked_lines("ab cd", Some(44.), -1., tens),
        vec![(0..3, 18.), (3..5, 18.)]
    );
    // The last character's spacing counts when the line is fitted: "ab"
    // with +1 px is 22, so a 21 px line can't hold it (it overflows alone).
    assert_eq!(
        tracked_lines("ab cd", Some(21.), 1., tens),
        vec![(0..3, 22.), (3..5, 22.)]
    );
    // No width: one line. No text: no line (an empty block has none).
    assert_eq!(tracked_lines("ab cd", None, 1., tens), vec![(0..5, 55.)]);
    assert!(tracked_lines("", Some(10.), 1., tens).is_empty());
    // Chromium's break opportunities: never after a `/` before a letter.
    assert_eq!(
        tracked_lines("a/b c", Some(35.), 0., tens),
        vec![(0..4, 30.), (4..5, 10.)]
    );
}

#[test]
fn the_spacing_turns_the_common_ligatures_off() {
    let off = spaced_features(&FontFeatures::default());
    assert_eq!(
        off.tag_value_list(),
        [("liga".to_string(), 0), ("clig".to_string(), 0)]
    );
    // A setting already there stays (code text's own `liga` 0, `calt` 0).
    let code = claudius_gpui_theme::fonts::code_features();
    assert_eq!(
        spaced_features(&code).tag_value_list(),
        [
            ("liga".to_string(), 0),
            ("calt".to_string(), 0),
            ("clig".to_string(), 0)
        ]
    );
}

/// A line of glyphs at `xs` for the characters at bytes `indices`.
fn layout(glyphs: &[(f32, usize)]) -> LineLayout {
    LineLayout {
        font_size: px(10.),
        width: px(100.),
        ascent: px(8.),
        descent: px(2.),
        runs: vec![ShapedRun {
            font_id: FontId(0),
            glyphs: glyphs
                .iter()
                .map(|&(x, index)| ShapedGlyph {
                    id: GlyphId(index as u32),
                    position: point(px(x), px(0.)),
                    index,
                    is_emoji: false,
                })
                .collect(),
        }],
        len: glyphs.iter().map(|g| g.1).max().unwrap_or(0) + 1,
    }
}

#[test]
fn left_to_right_glyphs_move_by_the_characters_before_them() {
    let text = "\u{c9}TE";
    let line = layout(&[(0., 0), (7., 2), (14., 3)]);
    let shifts = visual_shifts(&line, text, px(1.));
    let want: Vec<_> = [0, 2, 3]
        .iter()
        .map(|&i| glyph_shift(text, i, px(1.)))
        .collect();
    assert_eq!(shifts, want);
    assert_eq!(shifts, [px(0.), px(1.), px(2.)]);
}

#[test]
fn right_to_left_glyphs_move_by_the_characters_drawn_left_of_them() {
    // Three Hebrew letters (two bytes each) drawn right to left: the
    // first character's glyph is the rightmost.
    let text = "\u{5d0}\u{5d1}\u{5d2}";
    let line = layout(&[(14., 0), (7., 2), (0., 4)]);
    assert_eq!(visual_shifts(&line, text, px(1.)), [px(2.), px(1.), px(0.)]);
}

#[test]
fn a_cluster_s_glyphs_move_together_and_count_its_characters() {
    // "fi" as one glyph, then "x": x moves by both characters; a mark
    // drawn as a second glyph of its base's cluster moves as the base.
    let line = layout(&[(0., 0), (9., 2)]);
    assert_eq!(visual_shifts(&line, "fix", px(1.)), [px(0.), px(2.)]);
    let line = layout(&[(0., 0), (2., 0), (8., 3)]);
    assert_eq!(
        visual_shifts(&line, "e\u{301}x", px(1.)),
        [px(0.), px(0.), px(2.)]
    );
}

#[cfg(target_os = "macos")]
mod chromium {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;

    use claudius_gpui_theme::ThemeName;
    use claudius_gpui_theme::tracking::{TRACKING_TIGHT, TrackedDrawn, tracked_text};
    use gpui::{
        AppContext as _, Bounds, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
        ParentElement as _, Pixels, Render, Styled as _, TestAppContext, TestDispatcher,
        VisualTestContext, Window, WindowOptions, div, px, size,
    };
    use gpui_apple::AppleTextSystem;

    /// The column a heading sits in.
    #[derive(Clone, Copy)]
    enum Column {
        /// SplashScreen's `px-8` across the window.
        Splash,
        /// WelcomeSplash's `<main>` (`p-8`) and its `max-w-md` column.
        Welcome,
    }

    struct Heading {
        text: String,
        column: Column,
        drawn: Rc<RefCell<Option<TrackedDrawn>>>,
    }

    impl Render for Heading {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let t = tracked_text(self.text.clone(), TRACKING_TIGHT);
            *self.drawn.borrow_mut() = Some(t.drawn().clone());
            // `text-3xl font-semibold`, centred.
            let heading = div()
                .debug_selector(|| "heading".into())
                .text_size(px(30.))
                .line_height(px(36.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_center()
                .child(t);
            let column = div().flex().flex_col().items_center().child(heading);
            let page = div()
                .size_full()
                .font_family(claudius_gpui_theme::fonts::SANS)
                .flex();
            match self.column {
                Column::Splash => page.flex_col().px(px(32.)).child(column),
                Column::Welcome => page
                    .items_center()
                    .justify_center()
                    .p(px(32.))
                    .child(column.max_w(px(448.)).w_full()),
            }
        }
    }

    struct Ui {
        view: Entity<Heading>,
        drawn: Rc<RefCell<Option<TrackedDrawn>>>,
        cx: VisualTestContext,
    }

    impl Ui {
        fn open(text: &str, column: Column, width: f32) -> Self {
            let app = TestAppContext::build_with_text_system(
                TestDispatcher::new(0),
                None,
                Arc::new(AppleTextSystem::new()),
            );
            app.update(|cx| {
                gpui_kit::init(cx);
                claudius_gpui_theme::init(ThemeName::Dark, cx);
            });
            let drawn = Rc::new(RefCell::new(None));
            let d = drawn.clone();
            let text = text.to_owned();
            let (handle, view) = app
                .update(|cx| {
                    gpui_kit::open_window(WindowOptions::default(), cx, move |_, cx| {
                        cx.new(|_| Heading {
                            text,
                            column,
                            drawn: d,
                        })
                    })
                })
                .unwrap();
            let cx = VisualTestContext::from_window(handle, &app);
            cx.simulate_resize(size(px(width), px(600.)));
            let mut ui = Ui { view, drawn, cx };
            ui.settle();
            ui
        }

        fn settle(&mut self) {
            for _ in 0..2 {
                self.cx.run_until_parked();
                self.cx.update(|window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                });
            }
        }

        fn resize(&mut self, width: f32) {
            self.cx.simulate_resize(size(px(width), px(600.)));
            self.settle();
        }

        fn set_text(&mut self, text: &str) {
            let text = text.to_owned();
            self.cx.update(|_, cx| {
                self.view.update(cx, |v, cx| {
                    v.text = text;
                    cx.notify();
                })
            });
            self.settle();
        }

        fn heading(&mut self) -> Bounds<Pixels> {
            self.cx
                .debug_bounds("heading")
                .expect("the heading is drawn")
        }

        fn lines(&mut self) -> Vec<(String, f32)> {
            self.drawn
                .borrow()
                .as_ref()
                .and_then(TrackedDrawn::lines)
                .expect("laid out")
        }
    }

    /// CoreText's advances against Chromium's (HarfBuzz) LayoutUnits.
    const CLOSE: f32 = 0.02;

    /// Chromium's lines: each line's text and width, then the box's width
    /// and height.
    #[track_caller]
    fn assert_chromium(ui: &mut Ui, lines: &[(&str, f32)], (w, h): (f32, f32)) {
        let got = ui.lines();
        assert_eq!(
            got.iter().map(|l| l.0.as_str()).collect::<Vec<_>>(),
            lines.iter().map(|l| l.0).collect::<Vec<_>>(),
            "the lines"
        );
        for ((text, got), (_, want)) in got.iter().zip(lines) {
            assert!((got - want).abs() < CLOSE, "{text:?}: {got} vs {want}");
        }
        let b = ui.heading();
        assert_eq!(
            (f32::from(b.size.width), f32::from(b.size.height)),
            (w, h),
            "the box"
        );
    }

    /// The greeting at the splash tests' clock, one line in an 800 px
    /// window: 386.375 wide (406.625 untracked), its box the line rounded
    /// up and centred, so the line starts where Chromium's does.
    #[test]
    fn the_greeting_is_chromium_s_line() {
        let mut ui = Ui::open("What are we building today?", Column::Splash, 800.);
        assert_chromium(
            &mut ui,
            &[("What are we building today?", 386.375)],
            (387., 36.),
        );
        let b = ui.heading();
        // Chromium: the line at 206.8125.
        let start = f32::from(b.origin.x) + (387. - 386.375) / 2.;
        assert!((start - 206.8125).abs() < CLOSE, "{start}");
        // 459 px: the 395 px column holds the tracked line (not the
        // untracked 406.625).
        ui.resize(459.);
        assert_chromium(
            &mut ui,
            &[("What are we building today?", 386.375)],
            (387., 36.),
        );
    }

    /// 360 px: the 296 px column breaks after "building" (the space hangs),
    /// each line centred in a box as wide as the column, as Chromium's
    /// `fit-content` heading.
    #[test]
    fn the_greeting_wraps_where_chromium_s_does() {
        let mut ui = Ui::open("What are we building today?", Column::Splash, 360.);
        assert_chromium(
            &mut ui,
            &[("What are we building", 285.), ("today?", 95.046875)],
            (296., 72.),
        );
        assert_eq!(f32::from(ui.heading().origin.x), 32.);
    }

    /// Geist's `ff` and `fi` ligatures are off with the spacing on, as
    /// Blink shapes it: 351.390625 (CoreText's ligatures made it 346.65).
    #[test]
    fn the_spacing_shapes_without_ligatures() {
        let mut ui = Ui::open("Coffee's ready, office fluff", Column::Splash, 800.);
        assert_chromium(
            &mut ui,
            &[("Coffee's ready, office fluff", 351.39062)],
            (352., 36.),
        );
    }

    /// The welcome title: 288.78125 in a 1280 px window and in a 360 px
    /// one (its 296 px column holds it; untracked it is 303.03), and in two
    /// lines at 300 px (the 236 px column).
    #[test]
    fn the_welcome_title_is_chromium_s() {
        let mut ui = Ui::open("Welcome to Claudius", Column::Welcome, 1280.);
        assert_chromium(&mut ui, &[("Welcome to Claudius", 288.78125)], (289., 36.));
        ui.resize(360.);
        assert_chromium(&mut ui, &[("Welcome to Claudius", 288.78125)], (289., 36.));
        ui.resize(300.);
        assert_chromium(
            &mut ui,
            &[("Welcome to", 163.59375), ("Claudius", 118.875)],
            (236., 72.),
        );
        // White space collapses, as in `white-space: normal`.
        ui.resize(1280.);
        ui.set_text("  Welcome \n to\tClaudius ");
        assert_chromium(&mut ui, &[("Welcome to Claudius", 288.78125)], (289., 36.));
    }
}
