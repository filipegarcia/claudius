//! U36c2k: GPUI's own wrap breaks where Blink does, as the clamp does.
//!
//! The vendored gpui-pre's `LineWrapper::break_indices`
//! (`vendor/gpui-pre-0.3.12.patch`, `vendor/README.md`) decides where any
//! wrapped GPUI text may break: a `StyledText` or a `div`'s text (the line
//! layout's wrap), a gpui-component `TextView` paragraph with inline code
//! (`LineWrapper::wrap_line`) and GPUI's own clamp. It broke by UAX #14
//! alone (after a `/` before a letter, after a `|`, around a `\r`, never
//! after the spaces before a `)`); it now has the clamp's rule,
//! [`break_opportunities`] (U36c2f: Blink's ASCII pair table, UAX #14 next
//! to non-ASCII), measured in headless Chromium
//! (`tests/fixtures/clamp_text_golden.json`).
//!
//! The agreement is checked through GPUI's real layout, in a headless
//! window (`TestAppContext`, CoreText, the bundled Geist 14px): for each
//! byte offset of a string, the string is laid out at the narrowest width
//! its text up to that offset fits in, and the offset is a break
//! opportunity when GPUI's first line ends there. Two layouts: the line
//! layout's (`shape_text`, what a `StyledText` calls; the spaces before
//! the offset hang, U13f8) and `LineWrapper::wrap_line` (character
//! advances, as `TextView`'s inline flow wraps). Each string follows
//! [`LEAD`], so a line always has an opportunity before the offset and
//! GPUI never falls back to cutting a word where it overflows.
//!
//! Strings: the golden's `pairs` (every two printable ASCII characters in
//! six contexts, 53,016) and `sweeps` (14), and the app's own kinds of
//! text, [`APP_TEXT`] (paths, URLs, `key=value`, `a.b.c`, `foo|bar`, stack
//! traces), where the clamp's rule is the reference. On base GPUI (UAX #14
//! alone) both layouts differed on 2,304 pairs (1,962 breaks Chromium
//! doesn't have, 342 it has), 9 of the 14 sweeps (24 and 15) and 21 of the
//! 24 app strings (67 and 12). What the rule can't change: the line layout
//! breaks only where a glyph starts, so not inside Geist's `->` and `-->`
//! ligatures, where Chromium does ([`Laid::clustered`], U36c2k1). Then two
//! plain `StyledText`s: a stack trace line wraps before its "(" and a URL
//! only after its "-"s, as Chromium.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use claudius_gpui_theme::clamp::{break_opportunities, wrap_line};
use claudius_gpui_theme::fonts;
use gpui::{
    App, AppContext as _, Context, Font, IndentAdjustment, IntoElement, LineFragment,
    ParentElement as _, Render, ShapedLine, SharedString, Styled as _, StyledText, TestAppContext,
    TestDispatcher, TextLayout, TextRun, VisualTestContext, Window, WindowOptions, WrappedLine,
    div, px, size,
};
use gpui_apple::AppleTextSystem;
use icu_segmenter::LineSegmenter;
use serde_json::Value;

const TEXT: &str = include_str!("fixtures/clamp_text_golden.json");

/// The text before each string: a word wider than any one character of
/// it, and a U+200B, which both rules always break after (UAX #14's
/// LB8; the clamp asks ICU next to non-ASCII). So the first line has a
/// break opportunity before any offset in the string but those in a run
/// of spaces it starts with, and changes no opportunity inside the string
/// (no UAX #14 rule looks back past a U+200B; the clamp's `-` rule sees
/// no letter or digit before the string).
const LEAD: &str = "wwwwwwww\u{200b}";

/// The font size the layouts use (the chat's text).
const SIZE: f32 = 14.;

/// How much wider than the text up to an offset the forcing width is.
const SLACK: f32 = 0.01;

/// The app's own kinds of text: what the transcript, the tool cards and
/// the pages show in GPUI text (no golden: the clamp's rule, which the
/// golden checks, is the reference).
const APP_TEXT: &[&str] = &[
    "/Users/me/projects/claudius/rust/app/crates/claudius-chat/src/view.rs",
    "    at check (/Users/me/project/src/file.rs:12:5)",
    "    at Object.<anonymous> (/Users/me/app/node_modules/jest-circus/build/utils.js:298:28)",
    "thread 'main' panicked at src/main.rs:42:9: called `Option::unwrap()` on a `None` value",
    "  File \"/usr/lib/python3.12/site-packages/requests/api.py\", line 59, in request",
    "error[E0308]: mismatched types --> crates/claudius-chat/src/view.rs:3190:17",
    "https://github.com/anthropics/claude-code/blob/main/docs/line-breaking.md",
    "https://example.com/search?q=line+break&lang=en-US&page=2#results",
    "git@github.com:example/repo.git (fetch)",
    "~/.claude/projects/-Users-me-claudius/aaaaaaaa-bbbb-cccc-dddd-000002301b01.jsonl",
    "C:\\Users\\me\\AppData\\Local\\Programs\\claudius\\resources\\app.asar",
    "RUST_LOG=debug CARGO_INCREMENTAL=0 cargo test --workspace --no-fail-fast",
    "key=value&other=thing;max_tokens=8192,temperature=0.7",
    "claudius_gpui_theme::clamp::break_opportunities(text).contains(&b)",
    "com.example.app.MainActivity a.b.c.d v1.2.3-beta.4+build.5",
    "cat src/lib.rs | grep -n foo|bar | sort -u > /tmp/out.txt",
    "@anthropic-ai/claude-agent-sdk@0.2.1 node@22.11.0 user.name@example.com",
    "--output=/tmp/out.json --verbose -j6 --features=test-support,font-kit",
    "Read(./src/**/*.ts) Bash(npm run test:*) Edit(lib/server/session.ts)",
    "Edit `lib/server/session.ts` and run `bun run lint` (see docs/README.md).",
    "src/text_system/line_wrapper.rs:545:5 [warning] unused variable: `ix`",
    "50% (5/10) [ok] {done} <none> a/b/c 1/2/3 -1 x-1 2024-12-19T05:21:00Z",
    "Caf\u{e9}/na\u{ef}ve-path/\u{65e5}\u{672c}\u{8a9e}.txt \u{2192} r\u{e9}sum\u{e9} \u{2014} final.pdf",
    "\u{201c}quoted/path\u{201d} \u{2018}it\u{2019}s\u{2019} 10\u{a0}MB \u{2026}/tail",
];

struct Para {
    text: SharedString,
    width: f32,
    layout: Rc<RefCell<Option<TextLayout>>>,
}

impl Render for Para {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let text = StyledText::new(self.text.clone());
        *self.layout.borrow_mut() = Some(text.layout().clone());
        div().flex().flex_col().items_start().child(
            div()
                .w(px(self.width))
                .font_family(fonts::SANS)
                .text_size(px(SIZE))
                .line_height(px(20.))
                .child(text),
        )
    }
}

struct Ui {
    layout: Rc<RefCell<Option<TextLayout>>>,
    cx: VisualTestContext,
}

impl Ui {
    /// The plain `StyledText`'s lines on the last frame, a `\n` at each
    /// soft wrap.
    fn wrapped(&mut self) -> String {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        self.cx.run_until_parked();
        self.layout.borrow().as_ref().unwrap().wrapped_text()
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
    let layout = Rc::new(RefCell::new(None));
    let l = layout.clone();
    let text = SharedString::from(text.to_owned());
    let (handle, _) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, move |_, cx| {
                cx.new(|_| Para {
                    text,
                    width,
                    layout: l,
                })
            })
        })
        .unwrap();
    let cx = VisualTestContext::from_window(handle, &app);
    cx.simulate_resize(size(px(1200.), px(600.)));
    Ui { layout, cx }
}

fn sans() -> Font {
    gpui::font(fonts::SANS)
}

fn runs(font: &Font, len: usize) -> [TextRun; 1] {
    [TextRun {
        len,
        font: font.clone(),
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    }]
}

/// Where the first soft wrap of a laid out line starts its next line (a
/// byte offset into the line's text).
fn first_wrap(line: &WrappedLine) -> Option<usize> {
    let b = line.wrap_boundaries.first()?;
    Some(line.unwrapped_layout.runs[b.run_ix].glyphs[b.glyph_ix].index)
}

/// What GPUI's line layout does at some offsets of a string.
struct Laid {
    /// The offsets it breaks at.
    breaks: Vec<usize>,
    /// The offsets no glyph starts at: inside a cluster CoreText shaped as
    /// one glyph run (Geist's `->` ligature), where the line layout
    /// can't break whatever the rule says.
    clustered: Vec<usize>,
}

/// Of the offsets `at` into `text`, those GPUI's line layout (a
/// `StyledText`'s `shape_text`) breaks at: `LEAD + text` laid out at the
/// width its ink up to the offset takes, the spaces before the offset
/// hanging (U13f8), plus [`SLACK`]; an opportunity when the first line
/// ends at the offset.
fn layout_breaks(window: &mut Window, text: &str, at: &[usize]) -> Laid {
    let font = sans();
    let full = SharedString::from(format!("{LEAD}{text}"));
    let ts = window.text_system();
    let line = ts.shape_line(full.clone(), px(SIZE), &runs(&font, full.len()), None);
    let starts: Vec<usize> = line
        .runs
        .iter()
        .flat_map(|run| run.glyphs.iter().map(|glyph| glyph.index))
        .collect();
    let clustered = at
        .iter()
        .copied()
        .filter(|b| !starts.contains(&(LEAD.len() + b)))
        .collect();
    let breaks = at
        .iter()
        .copied()
        .filter(|&b| {
            let b = LEAD.len() + b;
            let ink = full[..b].trim_end_matches(' ').len();
            let wrap = line.x_for_index(ink) + px(SLACK);
            let lines = ts
                .shape_text(
                    full.clone(),
                    px(SIZE),
                    &runs(&font, full.len()),
                    Some(wrap),
                    None,
                )
                .unwrap();
            first_wrap(&lines[0]) == Some(b)
        })
        .collect();
    Laid { breaks, clustered }
}

/// Of the offsets `at` into `text`, those `LineWrapper::wrap_line` breaks
/// at: `LEAD + text` wrapped at the sum of its characters' advances up to
/// the offset (`TextSystem::layout_width`, what the wrapper adds, in the
/// same order), plus [`SLACK`]; an opportunity when the first line ends
/// at the offset. An offset before a space or a tab is none: neither rule
/// breaks there (the clamp's, nor UAX #14's LB7 / LB21), and the wrapper,
/// which doesn't hang spaces, would cut a run of spaces that starts the
/// string where it overflows.
fn wrapper_breaks(cx: &App, text: &str, at: &[usize]) -> Vec<usize> {
    let font = sans();
    let full = format!("{LEAD}{text}");
    let ts = cx.text_system();
    let id = ts.resolve_font(&font);
    let mut wrapper = ts.line_wrapper(font, px(SIZE));
    at.iter()
        .copied()
        .filter(|&b| !text[b..].starts_with([' ', '\t']))
        .filter(|&b| {
            let b = LEAD.len() + b;
            let mut width = px(0.);
            for c in full[..b].chars() {
                width += ts.layout_width(id, px(SIZE), c);
            }
            let fragments = [LineFragment::text(&full)];
            let first = wrapper
                .wrap_line(&fragments, width + px(SLACK), IndentAdjustment::NoIndent)
                .next()
                .map(|boundary| boundary.ix);
            first == Some(b)
        })
        .collect()
}

/// The clamp's opportunities ([`break_opportunities`]) among `at`, for
/// `text` after [`LEAD`], as GPUI sees it.
fn clamp_s(text: &str, at: &[usize]) -> Vec<usize> {
    let all = break_opportunities(&format!("{LEAD}{text}"));
    at.iter()
        .copied()
        .filter(|b| all.binary_search(&(LEAD.len() + b)).is_ok())
        .collect()
}

/// Every char boundary strictly inside `text`.
fn inside(text: &str) -> Vec<usize> {
    text.char_indices().map(|(i, _)| i).skip(1).collect()
}

/// `text` with a `|` at byte `b`, cut to a few characters each side.
fn mark(text: &str, b: usize) -> String {
    let before: String = text[..b].chars().rev().take(12).collect();
    let before: String = before.chars().rev().collect();
    let after: String = text[b..].chars().take(12).collect();
    format!("{before}|{after}")
}

/// Where GPUI and the reference disagree, over a set of strings.
#[derive(Default)]
struct Tally {
    strings: usize,
    checked: usize,
    differ: usize,
    /// GPUI breaks, Chromium (the clamp) doesn't.
    gpui_only: Vec<String>,
    /// Chromium (the clamp) breaks, GPUI doesn't.
    blink_only: Vec<String>,
    /// Chromium (the clamp) breaks inside a shaped cluster, where GPUI's
    /// line layout can't ([`Laid::clustered`]): not the rule's doing.
    in_cluster: Vec<String>,
}

impl Tally {
    /// `gpui`: where GPUI broke among `at`; `blink`: where the reference
    /// does; `clustered`: offsets inside a shaped cluster.
    fn add(
        &mut self,
        text: &str,
        at: &[usize],
        gpui: &[usize],
        blink: &[usize],
        clustered: &[usize],
    ) {
        self.strings += 1;
        self.checked += at.len();
        let only = |a: &[usize], b: &[usize]| -> Vec<usize> {
            a.iter().copied().filter(|x| !b.contains(x)).collect()
        };
        let g = only(gpui, blink);
        let (k, c): (Vec<usize>, Vec<usize>) = only(blink, gpui)
            .into_iter()
            .partition(|b| clustered.contains(b));
        if !g.is_empty() || !c.is_empty() {
            self.differ += 1;
        }
        self.gpui_only.extend(g.into_iter().map(|b| mark(text, b)));
        self.blink_only.extend(c.into_iter().map(|b| mark(text, b)));
        self.in_cluster.extend(k.into_iter().map(|b| mark(text, b)));
    }

    fn summary(&self, name: &str) -> String {
        format!(
            "{name}: {} strings, {} offsets, {} strings differ; GPUI-only breaks {}: {:?}; Chromium-only breaks {}: {:?}; Chromium's inside a shaped cluster {}: {:?}",
            self.strings,
            self.checked,
            self.differ,
            self.gpui_only.len(),
            self.gpui_only,
            self.blink_only.len(),
            self.blink_only,
            self.in_cluster.len(),
            self.in_cluster,
        )
    }

    fn agrees(&self) -> bool {
        self.differ == 0
    }
}

/// A headless window and app, for the layouts.
fn window() -> Ui {
    open("", 100.)
}

fn golden() -> Value {
    serde_json::from_str(TEXT).unwrap()
}

/// The golden's `sweeps`, each with Chromium's opportunities (the text's
/// end left out).
fn sweeps() -> Vec<(String, Vec<usize>)> {
    let g = golden();
    let sweeps = g["sweeps"].as_array().unwrap();
    assert_eq!(sweeps.len(), 14);
    sweeps
        .iter()
        .map(|s| {
            let text = s["text"].as_str().unwrap().to_owned();
            let breaks = s["breaks"]
                .as_array()
                .unwrap()
                .iter()
                .map(|b| b.as_u64().unwrap() as usize)
                .collect();
            (text, breaks)
        })
        .collect()
}

/// U36c2k: every opportunity Chromium has in the golden's `sweeps` (stack
/// traces, a URL, ASCII punctuation, accented Latin, dashes and quotes,
/// CJK, emoji, U+00A0, U+200B, lone `\r`s), and no other, is where GPUI's
/// line layout and its `LineWrapper` break. [`LEAD`] changes none of the
/// clamp's opportunities in them.
#[test]
fn gpui_breaks_the_golden_sweeps_where_chromium_does() {
    let mut ui = window();
    let (shape, wrap) = ui.cx.update(|window, cx| {
        let (mut shape, mut wrap) = (Tally::default(), Tally::default());
        for (text, chromium) in sweeps() {
            let all = inside(&text);
            assert_eq!(clamp_s(&text, &all), chromium, "{text:?} after LEAD");
            let s = layout_breaks(window, &text, &all);
            shape.add(&text, &all, &s.breaks, &chromium, &s.clustered);
            let w = wrapper_breaks(cx, &text, &all);
            wrap.add(&text, &all, &w, &chromium, &[]);
        }
        (shape, wrap)
    });
    assert_eq!((shape.strings, shape.checked), (14, 600));
    assert_eq!(wrap.checked, 600);
    assert!(shape.in_cluster.is_empty(), "{:?}", shape.in_cluster);
    assert!(
        shape.agrees() && wrap.agrees(),
        "{}\n{}",
        shape.summary("line layout"),
        wrap.summary("LineWrapper")
    );
}

/// U36c2k: between every two printable ASCII characters in the golden's
/// six contexts (53,016 pairs), GPUI's `LineWrapper` breaks exactly where
/// Chromium does: Blink's ASCII table, so never after a `/`, `.`, `:`,
/// `|` or `=` before a letter. UAX #14 alone (base GPUI's rule) differs
/// on 2,304 of them.
#[test]
fn gpui_breaks_the_golden_pairs_where_chromium_does() {
    let mut ui = window();
    let g = golden();
    let pairs = g["pairs"].as_array().unwrap();
    assert_eq!(pairs.len(), 6);
    let (wrap, shape, uax_differs) = ui.cx.update(|window, cx| {
        let (mut wrap, mut shape, mut uax_differs) = (Tally::default(), Tally::default(), 0);
        for ctx in pairs {
            let (pre, post) = (ctx["pre"].as_str().unwrap(), ctx["post"].as_str().unwrap());
            let rows = ctx["rows"].as_object().unwrap();
            assert_eq!(rows.len(), 94, "{pre:?} {post:?}");
            for (a, row) in rows {
                let row = row.as_str().unwrap();
                for b in '!'..='~' {
                    let text = format!("{pre}{a}{b}{post}");
                    let at = [pre.len() + a.len()];
                    let chromium: Vec<usize> = if row.contains(b) {
                        at.to_vec()
                    } else {
                        Vec::new()
                    };
                    assert_eq!(clamp_s(&text, &at), chromium, "{text:?} after LEAD");
                    let w = wrapper_breaks(cx, &text, &at);
                    wrap.add(&text, &at, &w, &chromium, &[]);
                    let s = layout_breaks(window, &text, &at);
                    shape.add(&text, &at, &s.breaks, &chromium, &s.clustered);
                    let uax = LineSegmenter::new_for_non_complex_scripts(Default::default())
                        .segment_str(&text)
                        .any(|i| i == at[0]);
                    uax_differs += usize::from(uax == chromium.is_empty());
                }
            }
        }
        (wrap, shape, uax_differs)
    });
    assert_eq!((wrap.checked, shape.checked), (6 * 94 * 94, 6 * 94 * 94));
    assert_eq!(uax_differs, 2304);
    // Geist shapes "->" as one glyph: Chromium breaks inside it (each
    // line is shaped apart), GPUI's line layout can't (U36c2k1).
    assert_eq!(
        shape.in_cluster,
        ["-|>", "x-|>x", "1-|>1", "(-|>)", "-|>", "x-|>"]
    );
    assert!(
        wrap.agrees() && shape.agrees(),
        "UAX #14 alone differs on {uax_differs} pairs\n{}\n{}",
        wrap.summary("LineWrapper"),
        shape.summary("line layout")
    );
}

/// U36c2k: the app's own kinds of text ([`APP_TEXT`]: paths, URLs,
/// `key=value`, `a.b.c`, `foo|bar`, stack traces, CLI flags, permission
/// rules, accented and CJK paths): GPUI's line layout and its
/// `LineWrapper` break where the clamp does, at every offset.
#[test]
fn gpui_breaks_app_text_where_the_clamp_does() {
    let mut ui = window();
    let (shape, wrap) = ui.cx.update(|window, cx| {
        let (mut shape, mut wrap) = (Tally::default(), Tally::default());
        for text in APP_TEXT {
            let all = inside(text);
            let blink = clamp_s(text, &all);
            let s = layout_breaks(window, text, &all);
            shape.add(text, &all, &s.breaks, &blink, &s.clustered);
            let w = wrapper_breaks(cx, text, &all);
            wrap.add(text, &all, &w, &blink, &[]);
        }
        (shape, wrap)
    });
    assert_eq!(shape.strings, APP_TEXT.len());
    // Geist's "-->" ligature (U36c2k1, as "->" in the pairs).
    assert_eq!(
        shape.in_cluster,
        ["ched types -|-> crates/cl", "hed types --|> crates/cla"]
    );
    assert!(
        shape.agrees() && wrap.agrees(),
        "{}\n{}",
        shape.summary("line layout"),
        wrap.summary("LineWrapper")
    );
}

/// U36c2k: a `\n` in the text `LineWrapper::wrap_line` gets is still a
/// break opportunity after it (UAX #14's hard break; Blink's table has
/// none), so a line that overflows after it wraps there, not mid-word
/// (the wrapper doesn't restart its line at a `\n`). The line layout
/// never sees one (`shape_text` splits the lines first).
#[test]
fn the_wrapper_breaks_after_a_newline() {
    let mut ui = window();
    let ix = ui.cx.update(|_, cx| {
        let text = "aaaa\nbbbbbbbb";
        let ts = cx.text_system();
        let id = ts.resolve_font(&sans());
        let mut width = px(0.);
        for c in "aaaabbbbbb".chars() {
            width += ts.layout_width(id, px(SIZE), c);
        }
        let mut wrapper = ts.line_wrapper(sans(), px(SIZE));
        let fragments = [LineFragment::text(text)];
        wrapper
            .wrap_line(&fragments, width, IndentAdjustment::NoIndent)
            .map(|boundary| boundary.ix)
            .collect::<Vec<_>>()
    });
    assert_eq!(ix, [5]);
}

/// `text` shaped in the layouts' font, unwrapped.
fn shape(ui: &mut Ui, text: &str) -> ShapedLine {
    ui.cx.update(|window, _| {
        let t = SharedString::from(text.to_owned());
        let len = t.len();
        window
            .text_system()
            .shape_line(t, px(SIZE), &runs(&sans(), len), None)
    })
}

/// The clamp's lines for `text` at `wrap` ([`wrap_line`]: Chromium's
/// breaks, the wrap's spaces hanging), joined by `\n` as
/// `TextLayout::wrapped_text` joins GPUI's.
fn clamp_lines(ui: &mut Ui, text: &str, wrap: f32) -> String {
    let line = shape(ui, text);
    wrap_line(text, wrap, |i| f32::from(line.x_for_index(i)))
        .into_iter()
        .map(|(r, _)| &text[r])
        .collect::<Vec<_>>()
        .join("\n")
}

/// U36c2k: a stack trace line in a plain `StyledText`, at a width its
/// "(/Users/…)" fits in but the whole line doesn't, wraps before the "("
/// as Chromium does (golden sweep 0: no break inside the path). UAX #14
/// broke it after a "/". The space before the "(" stays on the first line
/// (U13f8's hang).
#[test]
fn a_stack_trace_wraps_before_its_paren() {
    let text = "    at check (/Users/me/project/src/file.rs:12:5)";
    let mut probe = window();
    let width = f32::from(shape(&mut probe, &text[13..]).width()).ceil() + 1.;
    assert!(
        width < f32::from(shape(&mut probe, text).width()),
        "it wraps"
    );
    let want = "    at check \n(/Users/me/project/src/file.rs:12:5)";
    assert_eq!(clamp_lines(&mut probe, text, width), want, "the clamp's");
    assert_eq!(open(text, width).wrapped(), want);
}

/// U36c2k: a URL in a sentence, in a plain `StyledText`, wraps only where
/// Blink breaks inside a URL: after a "-" before a letter (or a "?"),
/// never after a "/" or a ".". At a width that holds the text up to
/// "blob/", UAX #14 ended the first line there.
#[test]
fn a_url_wraps_only_where_blink_breaks() {
    let text =
        "Read https://github.com/anthropics/claude-code/blob/main/docs/line-breaking.md first.";
    let mut probe = window();
    let upto = "Read https://github.com/anthropics/claude-code/blob/";
    let width = f32::from(shape(&mut probe, upto).width()).ceil() + 1.;
    let want =
        "Read https://github.com/anthropics/claude-\ncode/blob/main/docs/line-breaking.md first.";
    assert_eq!(clamp_lines(&mut probe, text, width), want, "the clamp's");
    assert_eq!(open(text, width).wrapped(), want);
}

/// U36c2k1a: Chromium in Geist Sans (scripts/geist-arrows-golden.mjs),
/// at fixed widths independent of the unwrapped glyph's caret positions.
/// These opportunities exist even though CoreText shaped one arrow.
/// U36c2k1b should replace the observed GPUI offsets with the golden ones.
#[test]
fn geist_arrow_breaks_inside_shaped_clusters() {
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("fixtures/geist_arrows.json")).unwrap();
    let mut ui = window();
    assert_eq!(cases.len(), 8);
    for case in &cases {
        let text = case["text"].as_str().unwrap();
        let end = case["end"].as_u64().unwrap() as usize;
        assert_eq!(clamp_s(text, &[end]), [end]);
        let width = case["width"].as_f64().unwrap() as f32;
        let got = ui.cx.update(|window, _| {
            let full = SharedString::from(format!("{LEAD}{text}"));
            let lines = window
                .text_system()
                .shape_text(
                    full.clone(),
                    px(SIZE),
                    &runs(&sans(), full.len()),
                    Some(px(width)),
                    None,
                )
                .unwrap();
            first_wrap(&lines[0]).map(|b| b - LEAD.len())
        });
        assert_ne!(got, Some(end), "{case}");
    }
}

/// U05v: retained Markdown can skip measurement for many frames. A new
/// width needs new breaks but should reuse the live CoreText shaping.
#[test]
fn retained_glyphs_survive_idle_frames_without_pinning_dropped_lines() {
    let mut ui = open("unrelated", 300.);
    let shape = |cx: &mut VisualTestContext, width: f32| {
        cx.update(|window, _| {
            let text = SharedString::from("retained code line with several words");
            window
                .text_system()
                .shape_text(
                    text.clone(),
                    px(SIZE),
                    &runs(&sans(), text.len()),
                    Some(px(width)),
                    None,
                )
                .unwrap()
                .remove(0)
        })
    };
    let idle = |cx: &mut VisualTestContext| {
        for _ in 0..4 {
            cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
    };
    let wide = shape(&mut ui.cx, 900.);
    idle(&mut ui.cx);
    let narrow = shape(&mut ui.cx, 70.);
    assert!(wide.wrap_boundaries.is_empty());
    assert!(!narrow.wrap_boundaries.is_empty());
    assert!(Arc::ptr_eq(
        &wide.unwrapped_layout,
        &narrow.unwrapped_layout
    ));
    let glyphs = Arc::downgrade(&wide.unwrapped_layout);
    drop((wide, narrow));
    idle(&mut ui.cx);
    assert!(glyphs.upgrade().is_none());
    assert!(!shape(&mut ui.cx, 70.).wrap_boundaries.is_empty());
}
