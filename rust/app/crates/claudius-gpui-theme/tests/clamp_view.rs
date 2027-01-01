//! U36c2: [`clamped_text`] in a headless window (`TestAppContext`, CoreText,
//! the bundled Geist): what it draws at the Agents description's size
//! (Geist 10px on 14 px lines), that the cut follows the width on the
//! frame it changes, hard breaks, white space at the end, the graphemes
//! GPUI's wrapper gives, and no accessibility node; and (U36c2b) every
//! `white-space: pre-wrap` golden case at the hook reason's size (Geist
//! Mono 10.5px on 20 px lines, `line-clamp-3`); (U36c2e) where its tabs
//! are set, there and in Geist 10px (`clamp_text_golden.json`'s `tabs`);
//! (U36c2h) a lone `\r` in `normal`. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use claudius_gpui_theme::clamp::{
    Drawn, Spaces, TAB_SIZE, bytes_wrapped, clamped_text, grapheme_boundaries, laid_out, tab_stop,
};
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
/// line (the golden's `trailing_spaces_hang`, at its 166 px). Since
/// U13f8 this holds for a plain StyledText as well as the clamp.
#[test]
fn white_space_at_the_end_makes_no_line() {
    let text = "Plans and writes database migrations safely, one step at a time.";
    let mut ui = open(text, 166.);
    let drawn = ui.drawn();
    assert_eq!(drawn.lines().count(), 2, "{drawn:?}");
    let spaced = format!("{text}                    ");
    ui.set(|v| v.text = spaced.clone());
    assert_eq!(ui.drawn(), drawn);
    assert_eq!(ui.plain_lines(), 2, "GPUI's own wrap of {spaced:?}");
}

/// U13f8: the first line of Chromium's `hangs_the_wrap_space` golden.
/// Keep the break space in the text, even when it extends past the edge.
#[test]
fn plain_text_hangs_the_wrap_space() {
    let mut ui = open(REVIEW, 230.);
    ui.drawn();
    let wrapped = ui.plain.borrow().as_ref().unwrap().wrapped_text();
    assert_eq!(
        wrapped.lines().next(),
        Some("Independent code review on the current branch: ")
    );
    assert_eq!(wrapped.replace('\n', ""), REVIEW);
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
/// so a fix shows. None since U36c2f: UAX #14 broke after the "/" of
/// "(/Users/me/" (`pre_wrap_an_indented_line_cut`), where Chromium breaks
/// before the "(", and the clamp now breaks where Blink's own breaker
/// does. Since U36c2c's breaker ([`wrap_line`]'s hanging spaces) the
/// wrap's space and a run of spaces at a wrap hang as in Chromium
/// (`pre_wrap_keeps_the_wrap_space`,
/// `pre_wrap_cuts_in_a_run_of_spaces_at_a_wrap`), and since U36c2e a tab
/// is set at Chromium's stop (`pre_wrap_a_tab_hangs_at_the_wrap` needs it).
///
/// [`wrap_line`]: claudius_gpui_theme::clamp::wrap_line
const PRE_WRAP_GPUI_DIFFERS: &[(&str, &str)] = &[];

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
    assert_eq!(same.len(), 32, "{same:?}");
}

/// U36c2e: a tab in pre-wrap is set at Chromium's stop (`tab-size: 8`:
/// the golden's `pre_wrap_a_tab` sets "indented" at 50.4 px, 8 x 6.3).
/// The clamp moves the text after each tab itself; since U36c2r GPUI's own
/// shaping (the vendored gpui-pre's `apply_tab_stops`) puts it at the same
/// stop, where it was CoreText's default 28 px.
#[test]
fn a_tab_is_set_at_chromium_s_stop_not_coretext_s() {
    let mut ui = open_with("\tx", 400., true);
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
    assert!(
        (f32::from(tab) - TAB_SIZE * f32::from(column)).abs() < 1e-3,
        "GPUI's own stop, Chromium's since U36c2r: {tab:?}"
    );
    assert_eq!(ui.drawn(), "\tx");
    let x = ui.drawn.borrow().as_ref().unwrap().x_for(0, 1).unwrap();
    assert!(
        (x - TAB_SIZE * f32::from(column)).abs() < 1e-3,
        "Chromium's 8 columns: {x}"
    );
    // Two tabs, and one after two columns: the next stops, 100.8 and 50.4.
    ui.set(|v| v.text = "\t\tx".into());
    ui.drawn();
    let x = ui.drawn.borrow().as_ref().unwrap().x_for(0, 2).unwrap();
    assert!((x - 100.8).abs() < 1e-3, "{x}");
    ui.set(|v| v.text = "ab\tx".into());
    ui.drawn();
    let x = ui.drawn.borrow().as_ref().unwrap().x_for(0, 3).unwrap();
    assert!((x - 50.4).abs() < 1e-3, "{x}");
}

/// The x of byte `index` of drawn line `line` on the last frame.
fn x_for(ui: &mut Ui, line: usize, index: usize) -> f32 {
    ui.drawn();
    ui.drawn
        .borrow()
        .as_ref()
        .and_then(|d| d.x_for(line, index))
        .expect("laid out")
}

/// U36c2e: every pre-wrap golden case with a tab, in GPUI: each char of
/// the third line (the last allowed one; on a line that starts at a soft
/// wrap too) and the "…" sit where Chromium set them, within its 1/64 px
/// rounding of each stop (1/32 px after two; the "…" within the half
/// pixel its ink was read at).
#[test]
fn pre_wrap_tabs_sit_where_chromium_set_them() {
    let g: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/clamp_pre_wrap_golden.json")).unwrap();
    let mut seen = Vec::new();
    for c in g["cases"].as_array().unwrap() {
        let text = c["text"].as_str().unwrap();
        if !text.contains('\t') {
            continue;
        }
        let name = c["name"].as_str().unwrap();
        let width = c["width"].as_f64().unwrap() as f32;
        let start = c["lines"][2]["start"].as_u64().unwrap() as usize;
        let keep = c["keep"].as_u64().map(|k| k as usize);
        let mut ui = open_with(text, width, true);
        for p in c["x"].as_array().unwrap() {
            let (b, want) = (
                p[0].as_u64().unwrap() as usize,
                p[1].as_f64().unwrap() as f32,
            );
            if keep.is_some_and(|k| b > k) {
                continue;
            }
            let got = x_for(&mut ui, 2, b - start);
            assert!(
                (got - want).abs() <= 1. / 32.,
                "{name}: byte {b} at {got}, Chromium {want}"
            );
        }
        if let (Some(k), Some(ell)) = (keep, c["ellipsis_x"].as_f64()) {
            let got = x_for(&mut ui, 2, k - start);
            assert!(
                (got - ell as f32).abs() <= 0.5,
                "{name}: the \u{2026} at {got}, Chromium {ell}"
            );
        }
        seen.push(name.to_owned());
    }
    assert_eq!(
        seen,
        [
            "pre_wrap_a_tab",
            "pre_wrap_a_tab_before_a_break",
            "pre_wrap_tabs_set_at_8_columns",
            "pre_wrap_a_tab_on_a_wrapped_line",
            "pre_wrap_a_tab_hangs_at_the_wrap",
            "pre_wrap_two_tabs_after_a_stop",
            "hook_reason_with_tabs_at_the_chat_width",
            "pre_wrap_a_tab_stops_from_its_wrapped_line_s_start",
            "pre_wrap_a_wrapped_line_s_tab_sets_the_next_wrap",
        ]
    );
}

/// U36c2e: `clamp_text_golden.json`'s Geist Mono 10.5px and Geist 10px
/// lines with tabs, in a pre-wrap box of that font: the text after each
/// tab starts where Chromium's does (Geist's stops every 20 px, half a
/// space short of one moving on). CoreText's pen before a tab is within
/// 0.2 px of Chromium's; where that put it on the other side of a stop's
/// half space, the case would be skipped (none is).
#[test]
fn tabs_sit_where_chromium_set_them_in_mono_and_sans() {
    let g: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/clamp_text_golden.json")).unwrap();
    let (mut checked, mut skipped, mut max_pen_gap) = (0, Vec::new(), 0f32);
    for t in g["tabs"].as_array().unwrap() {
        let text = t["text"].as_str().unwrap();
        let (family, size) = (
            t["family"].as_str().unwrap(),
            t["font_px"].as_f64().unwrap(),
        );
        let mono = match (family, size) {
            ("Geist Mono", 10.5) => true,
            ("Geist", 10.) => false,
            _ => continue,
        };
        let space = t["space"].as_f64().unwrap() as f32;
        let x: HashMap<usize, f32> = t["x"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                (
                    p[0].as_u64().unwrap() as usize,
                    p[1].as_f64().unwrap() as f32,
                )
            })
            .collect();
        let mut ui = open_with(text, 1000., mono);
        ui.set(|v| v.pre_wrap = true);
        assert_eq!(ui.drawn(), text);
        for (i, _) in text.match_indices('\t') {
            let (pen, chromium_pen) = (x_for(&mut ui, 0, i), x[&i]);
            max_pen_gap = max_pen_gap.max((pen - chromium_pen).abs());
            // Chromium's pen is snapped down to 1/64 px: take the middle of
            // the 1/64 it stands for.
            let chromium_stop = tab_stop(chromium_pen + 1. / 128., space);
            if (tab_stop(pen, space) - chromium_stop).abs() > 1e-3 {
                skipped.push(format!("{text:?} at {pen}, Chromium {chromium_pen}"));
                continue;
            }
            let (got, want) = (x_for(&mut ui, 0, i + 1), x[&(i + 1)]);
            assert!(
                (got - want).abs() <= 1. / 64. + 1e-3,
                "{family} {text:?}: after the tab at {got}, Chromium {want}"
            );
            checked += 1;
        }
    }
    assert!(
        max_pen_gap < 0.2,
        "CoreText's pen is {max_pen_gap} px off Chromium's"
    );
    assert_eq!((checked, skipped.len()), (39, 0), "{skipped:#?}");
}

/// U36c2h: a lone `\r` set through the DOM is white space in `normal`: it
/// collapses with the spaces around it (golden `a_lone_cr_is_a_space`,
/// at its 183 px: "…tree and \r writes…" wraps after "and", and
/// "changed\rto" reads "changed to").
#[test]
fn a_lone_cr_is_a_space_in_normal() {
    let text = "Reads every file\rin the working tree and \r writes a summary of what changed\rto the changelog.";
    let mut ui = open(text, 183.);
    assert_eq!(
        ui.drawn(),
        "Reads every file in the working tree and \nwrites a summary of what changed to\u{2026}"
    );
}

/// GF905: two lines of a long text cost what those of a short one do, and
/// read the same as when all of it is wrapped.
#[test]
fn a_long_text_wraps_no_more_than_a_short_one() {
    let long = |n: usize| REVIEW.chars().cycle().take(n).collect::<String>();
    let wrapped = |n: usize| {
        let mut ui = open(&long(n), 264.);
        let before = bytes_wrapped();
        ui.drawn();
        bytes_wrapped() - before
    };
    let (short, all) = (wrapped(300), wrapped(3000));
    eprintln!("bytes wrapped in a draw: {short} of 300, {all} of 3,000");
    assert!(all <= short * 2, "{short}, then {all}");

    for hook in [false, true] {
        for width in [12., 40., 90., 183., 264., 500.] {
            // So many lines that all of it is wrapped.
            let text = long(600);
            let mut whole = open_with(&text, width, hook);
            whole.set(|v| v.lines = usize::MAX);
            let lines = whole.drawn();
            let lines: Vec<&str> = lines.split('\n').collect();
            let mut ui = open_with(&text, width, hook);
            let drawn = ui.drawn();
            let drawn: Vec<&str> = drawn.split('\n').collect();
            let max = if hook { 3 } else { 2 };
            assert_eq!(drawn.len(), max.min(lines.len()), "{width}");
            assert_eq!(drawn[..max - 1], lines[..max - 1], "{width}");
            let last = drawn[max - 1].strip_suffix('\u{2026}').unwrap();
            assert!(lines[max - 1].starts_with(last), "{width}: {last:?}");
        }
    }
}
