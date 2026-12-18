//! U36c2: [`clamped_text`] in a headless window (`TestAppContext`, CoreText,
//! the bundled Geist): what it draws at the Agents description's size
//! (Geist 10px on 14 px lines), that the cut follows the width on the
//! frame it changes, hard breaks, white space at the end, the graphemes
//! GPUI's wrapper gives, and no accessibility node; and (U36c2b) every
//! `white-space: pre-wrap` golden case at the hook reason's size (Geist
//! Mono 10.5px on 20 px lines, `line-clamp-3`). macOS (the CoreText text
//! system).

#![cfg(target_os = "macos")]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use claudius_gpui_theme::clamp::{Drawn, Spaces, clamped_text, grapheme_boundaries, laid_out};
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
    /// The hook reason's font (U36c2b): `font-mono text-[10.5px] leading-5`,
    /// else the Agents description's Geist 10px on 14 px lines.
    mono: bool,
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
        let (family, size, line) = if self.mono {
            (fonts::MONO, 10.5, 20.)
        } else {
            (fonts::SANS, 10., 14.)
        };
        let col = || {
            div()
                .w(px(self.width))
                .font_family(family)
                .text_size(px(size))
                .line_height(px(line))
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
    open_with(text, width, false)
}

/// `hook`: the hook reason's box (U36c2b), `.pre_wrap()` in Geist Mono
/// 10.5px on 20 px lines, `line-clamp-3`.
fn open_with(text: &str, width: f32, hook: bool) -> Ui {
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
                    lines: if hook { 3 } else { 2 },
                    pre_wrap: hook,
                    mono: hook,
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

/// A case of `tests/fixtures/clamp_pre_wrap_golden.json` and what Chromium
/// drew for it, in [`Drawn::text`]'s shape: the lines it shows (of what
/// the box lays out, [`laid_out`]), a `\n` between them, the last one
/// ending in its "…" when cut.
fn chromium_pre_wrap(name: &str) -> (String, f32, String) {
    let g: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/clamp_pre_wrap_golden.json")).unwrap();
    let c = g["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == name)
        .unwrap_or_else(|| panic!("no golden case {name}"));
    let text = c["text"].as_str().unwrap().to_owned();
    let width = c["width"].as_f64().unwrap() as f32;
    let max = c["lines_max"].as_u64().unwrap() as usize;
    let shown = laid_out(&text, Spaces::PreWrap);
    let lines: Vec<&str> = c["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            (
                l["start"].as_u64().unwrap() as usize,
                l["end"].as_u64().unwrap() as usize,
            )
        })
        .filter(|&(s, _)| s <= shown.len())
        .map(|(s, e)| shown[s..e.min(shown.len())].trim_end_matches('\n'))
        .collect();
    let drawn = match c["drawn_last_line"].as_str() {
        Some(last) => {
            let mut kept = lines[..max - 1].to_vec();
            kept.push(last);
            kept.join("\n")
        }
        None => lines.join("\n"),
    };
    (text, width, drawn)
}

/// The pre-wrap golden cases whose lines the clamp breaks otherwise than
/// Chromium, so it draws something else; each asserted to still differ,
/// so a fix shows. Since U36c2c's breaker ([`wrap_line`]'s hanging
/// spaces) the wrap's space and a run of spaces at a wrap hang as in
/// Chromium (`pre_wrap_keeps_the_wrap_space`,
/// `pre_wrap_cuts_in_a_run_of_spaces_at_a_wrap` draw its lines). A tab
/// is set at CoreText's stop (U36c2e) but breaks and cuts the same.
///
/// [`wrap_line`]: claudius_gpui_theme::clamp::wrap_line
const PRE_WRAP_GPUI_DIFFERS: &[(&str, &str)] = &[(
    "pre_wrap_an_indented_line_cut",
    "U36c2f: UAX #14 (`wrap_line`'s icu_segmenter, as GPUI's own wrap) \
     breaks after the \"/\" of \"(/Users/me/\"; Chromium breaks before \
     the \"(\"",
)];

/// Every pre-wrap golden case at its width in GPUI: the clamp draws
/// Chromium's three lines, the third's "…" after its own spaces.
#[test]
fn pre_wrap_draws_chromium_s_lines() {
    let g: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/clamp_pre_wrap_golden.json")).unwrap();
    let mut same = Vec::new();
    let mut differ = Vec::new();
    for c in g["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let (text, width, want) = chromium_pre_wrap(name);
        let mut ui = open_with(&text, width, true);
        let got = ui.drawn();
        if got == want {
            same.push(name);
        } else {
            differ.push((name, got, want));
        }
    }
    let known: Vec<&str> = PRE_WRAP_GPUI_DIFFERS.iter().map(|(n, _)| *n).collect();
    let names: Vec<&str> = differ.iter().map(|(n, ..)| *n).collect();
    assert_eq!(names, known, "GPUI against Chromium: {differ:#?}");
    assert!(same.len() >= 10, "{same:?}");
}

/// A tab in pre-wrap: Chromium's stops are 8 columns (`tab-size: 8`; the
/// golden's `pre_wrap_a_tab` sets "indented" at 50.4 px, 8 x 6.3), GPUI's
/// CoreText's default 28 px stops. The clamp's rule takes the x GPUI laid
/// out, so it cuts at the right place on GPUI's line; the line itself is
/// set otherwise (U36c2e, the opened reason too). Pinned so a fix shows.
#[test]
fn a_tab_is_coretext_s_not_chromium_s() {
    let mut ui = open_with("x", 100., true);
    let (tab, column) = ui.cx.update(|window, _| {
        let font = gpui::font(fonts::MONO);
        let shape = |t: &'static str| {
            window.text_system().shape_line(
                t.into(),
                px(10.5),
                &[gpui::TextRun {
                    len: t.len(),
                    font: font.clone(),
                    color: gpui::black(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }],
                None,
            )
        };
        (shape("\tx").x_for_index(1), shape("x").width())
    });
    assert_eq!(f32::from(column), 6.3, "Geist Mono 10.5px");
    assert_eq!(tab, px(28.), "CoreText's stop");
    assert_ne!(
        f32::from(tab),
        8. * f32::from(column),
        "Chromium's 8 columns"
    );
}
