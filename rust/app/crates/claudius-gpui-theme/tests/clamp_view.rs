//! U36c2: [`clamped_text`] in a headless window (`TestAppContext`, CoreText,
//! the bundled Geist): what it draws at the Agents description's size
//! (Geist 10px on 14 px lines), that the cut follows the width on the
//! frame it changes, hard breaks, white space at the end, the graphemes
//! GPUI's wrapper gives, and no accessibility node. macOS (the CoreText
//! text system).

#![cfg(target_os = "macos")]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use claudius_gpui_theme::clamp::{Drawn, clamped_text, grapheme_boundaries};
use claudius_gpui_theme::fonts;
use gpui::{
    AppContext as _, Context, Element as _, Entity, IntoElement, ParentElement as _, Render,
    Styled as _, StyledText, TestAppContext, TestDispatcher, TextLayout, VisualTestContext, Window,
    WindowOptions, div, px, size,
};
use gpui_apple::AppleTextSystem;

/// The Agents fixture's code-reviewer description (U36c's example).
const REVIEW: &str = "Independent code review on the current branch: reads the diff, surfaces correctness, performance and API-contract risks.";

struct Clamp {
    text: String,
    width: f32,
    lines: usize,
    pre_wrap: bool,
    drawn: Rc<RefCell<Option<Drawn>>>,
    /// The same text as a plain `StyledText` beside it (GPUI's own wrap).
    plain: Rc<RefCell<Option<TextLayout>>>,
}

impl Render for Clamp {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mut clamp = clamped_text(self.text.clone(), self.lines);
        if self.pre_wrap {
            clamp = clamp.pre_wrap();
        }
        *self.drawn.borrow_mut() = Some(clamp.drawn().clone());
        let plain = StyledText::new(self.text.clone());
        *self.plain.borrow_mut() = Some(plain.layout().clone());
        let col = || {
            div()
                .w(px(self.width))
                .font_family(fonts::SANS)
                .text_size(px(10.))
                .line_height(px(14.))
        };
        div()
            .flex()
            .flex_col()
            .items_start()
            .child(col().child(clamp))
            .child(col().child(plain))
    }
}

struct Ui {
    view: Entity<Clamp>,
    drawn: Rc<RefCell<Option<Drawn>>>,
    plain: Rc<RefCell<Option<TextLayout>>>,
    cx: VisualTestContext,
}

impl Ui {
    fn drawn(&mut self) -> String {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        self.cx.run_until_parked();
        self.drawn
            .borrow()
            .as_ref()
            .and_then(Drawn::text)
            .expect("laid out")
    }

    /// GPUI's own lines for the text (a plain `StyledText`, same width).
    fn plain_lines(&mut self) -> usize {
        self.drawn();
        self.plain
            .borrow()
            .as_ref()
            .unwrap()
            .wrapped_text()
            .lines()
            .count()
    }

    fn set(&mut self, f: impl FnOnce(&mut Clamp)) {
        self.cx.update(|_, cx| {
            self.view.update(cx, |v, cx| {
                f(v);
                cx.notify();
            })
        });
    }
}

fn open(text: &str, width: f32) -> Ui {
    let app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Light, cx);
    });
    let drawn = Rc::new(RefCell::new(None));
    let plain = Rc::new(RefCell::new(None));
    let (d, p) = (drawn.clone(), plain.clone());
    let text = text.to_owned();
    let (handle, view) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, move |_, cx| {
                cx.new(|_| Clamp {
                    text,
                    width,
                    lines: 2,
                    pre_wrap: false,
                    drawn: d,
                    plain: p,
                })
            })
        })
        .unwrap();
    let cx = VisualTestContext::from_window(handle, &app);
    cx.simulate_resize(size(px(800.), px(600.)));
    Ui {
        view,
        drawn,
        plain,
        cx,
    }
}

/// U36c's width (the Agents list: 288 px less `px-3`): Chromium keeps the
/// second line's own words, "…and API-…"; GPUI's clamp drew "…and API-co…".
#[test]
fn the_agents_width_keeps_the_last_line_s_words() {
    let mut ui = open(REVIEW, 264.);
    assert_eq!(
        ui.drawn(),
        "Independent code review on the current branch: reads \n\
         the diff, surfaces correctness, performance and API-\u{2026}"
    );
}

/// U36c2c: trailing spaces hang, matching Chromium's `trims_the_last_word`
/// at 242 px ("performance an…") and `hangs_the_wrap_space` at 230 px
/// ("performance…").
#[test]
fn a_narrower_box_trims_the_last_word() {
    let mut ui = open(REVIEW, 242.);
    assert_eq!(
        ui.drawn(),
        "Independent code review on the current branch: \n\
         reads the diff, surfaces correctness, performance an\u{2026}"
    );
    ui.set(|v| v.width = 230.);
    assert_eq!(
        ui.drawn(),
        "Independent code review on the current branch: \n\
         reads the diff, surfaces correctness, performance\u{2026}"
    );
}

/// U36c2c: golden `keeps_a_space_before_the_ellipsis` at 183 px — the
/// trailing space after "a" hangs so "a" stays on line 2, then trimming
/// "a" for the "…" leaves the space before "…".
#[test]
fn keeps_a_space_before_the_ellipsis_at_183_px() {
    let text = "Reads every file in the working tree and writes a summary of what changed to a changelog-entry-in-the-repository-root.";
    let mut ui = open(text, 183.);
    assert_eq!(
        ui.drawn(),
        "Reads every file in the working tree and \n\
         writes a summary of what changed to \u{2026}"
    );
}

/// U36c2d: golden `one_word_wider_than_the_box` at 120 px — an unbreakable
/// word overflows on a single line (clipped by `ContentMask`, no "…"),
/// whereas GPUI's own wrap splits it mid-word onto multiple lines.
#[test]
fn one_word_wider_than_the_box_overflows_without_ellipsis() {
    let word = "Pneumonoultramicroscopicsilicovolcanoconiosis";
    let mut ui = open(word, 120.);
    assert_eq!(ui.drawn(), word);
    assert!(ui.plain_lines() > 1, "GPUI's own wrap splits {word:?}");
}

/// U36c2d: golden `nothing_fits_keeps_one_grapheme` at 12 px — each
/// overflowing word takes its own line, and the last line keeps its first
/// grapheme before the "…".
#[test]
fn nothing_fits_keeps_one_grapheme_at_12_px() {
    let mut ui = open("wm wm wm", 12.);
    assert_eq!(ui.drawn(), "wm \nw\u{2026}");
}

/// The cut is made at layout time: a new width is drawn on its own frame.
#[test]
fn the_cut_follows_the_width_on_the_same_frame() {
    let mut ui = open(REVIEW, 264.);
    assert!(ui.drawn().ends_with("and API-\u{2026}"));
    ui.set(|v| v.width = 242.);
    assert!(ui.drawn().ends_with("performance an\u{2026}"));
    ui.set(|v| v.width = 230.);
    assert!(ui.drawn().ends_with("correctness, performance\u{2026}"));
    ui.set(|v| v.width = 600.);
    assert_eq!(ui.drawn(), REVIEW);
    ui.set(|v| v.lines = 1);
    ui.set(|v| v.width = 264.);
    assert_eq!(
        ui.drawn(),
        "Independent code review on the current branch: reads\u{2026}"
    );
}

/// U36c2d: by default `clamped_text` collapses white space like CSS
/// `white-space: normal` (`\n`, `\r\n`, `\t`, runs of spaces become a
/// single space); `.pre_wrap()` preserves hard breaks (Chromium on
/// `white-space: pre-line` / `pre-wrap`).
#[test]
fn white_space_normal_collapses_newlines_and_pre_wrap_preserves_them() {
    let mut ui = open("First line of the note\nsecond line here\nthird line", 264.);
    assert_eq!(
        ui.drawn(),
        "First line of the note second line here third line"
    );
    ui.set(|v| v.text = "  alpha \r\n\t  beta  ".into());
    assert_eq!(ui.drawn(), "alpha beta");

    // With `.pre_wrap()`, hard breaks end lines as in Chromium's pre-line /
    // pre-wrap golden cases.
    ui.set(|v| {
        v.pre_wrap = true;
        v.text = "First line of the note\nsecond line here\nthird line".into();
    });
    assert_eq!(
        ui.drawn(),
        "First line of the note\nsecond line here\u{2026}"
    );
    ui.set(|v| v.text = "First line\n\nthird line".into());
    assert_eq!(ui.drawn(), "First line\n\u{2026}");
    // Two lines and a break at the end: nothing more, no "…".
    ui.set(|v| v.text = "First line\nsecond line\n".into());
    assert_eq!(ui.drawn(), "First line\nsecond line");
    // Golden `a_hard_break_line_trimmed` at 185 px.
    ui.set(|v| {
        v.width = 185.;
        v.text = "Short\nA second line that runs to the very edge\nmore".into();
    });
    assert_eq!(
        ui.drawn(),
        "Short\nA second line that runs to the very edg\u{2026}"
    );
}

/// White space at the end of the text hangs in Chromium: it never makes a
/// line (the golden's `trailing_spaces_hang`, at its 166 px). GPUI's own
/// wrap counts it, and moves the last word down.
#[test]
fn white_space_at_the_end_makes_no_line() {
    let text = "Plans and writes database migrations safely, one step at a time.";
    let mut ui = open(text, 166.);
    let drawn = ui.drawn();
    assert_eq!(drawn.lines().count(), 2, "{drawn:?}");
    let spaced = format!("{text}                    ");
    ui.set(|v| v.text = spaced.clone());
    assert_eq!(ui.drawn(), drawn);
    assert_eq!(ui.plain_lines(), 3, "GPUI's own wrap of {spaced:?}");
}

/// The graphemes GPUI's own wrapper breaks a too-long word at: a
/// decomposed "é", a flag (two regional indicators) and a family (a ZWJ
/// sequence) stay whole.
#[test]
fn graphemes_come_from_gpui_s_wrapper() {
    let mut ui = open("x", 100.);
    let line = "xe\u{301}\u{1f1f5}\u{1f1f9}\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467} a";
    let got = ui.cx.update(|_, cx| {
        let mut w = cx
            .text_system()
            .line_wrapper(gpui::font(fonts::SANS), px(10.));
        grapheme_boundaries(&mut w, line, 7)
    });
    // x | é (3 bytes) | flag (8) | family (18) | space | a | end
    assert_eq!(got, [8, 11, 19, 37, 38, 39], "{line:?}");
}

/// No node of its own, as a `StyledText`: the page names and describes its
/// controls from the data, so a reader gets the whole text.
#[test]
fn the_element_has_no_accessibility_node() {
    assert_eq!(clamped_text(REVIEW, 2).a11y_role(), None);
}
