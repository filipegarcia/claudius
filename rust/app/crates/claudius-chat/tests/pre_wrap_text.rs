//! U36c2i: `PreWrapText` (claudius-chat's `white-space: pre-wrap` text,
//! U06f) breaks and sets tabs as Chromium does, at every font it is drawn
//! in, in a headless GPUI window (`TestAppContext`, CoreText, the bundled
//! Geist): `claudius-gpui-theme/tests/fixtures/pre_wrap_text_golden.json`
//! (rust/scripts/clamp-text-golden.mjs) lays the texts of the clamp's
//! pre-wrap golden out whole in headless Chromium, at the Bash output's
//! font (Geist Mono 12px), the cards' (Geist Mono 11px), the reminder
//! body's (Geist 10.5px), the compaction summary's (Geist 11px) and, as
//! `white-space: pre`, a tool call's `<pre>` (Geist Mono 12px): every
//! visual line, every char's x on it, the box's height.
//!
//! Then the drawing sites, through `TranscriptView`: a `!` command's
//! output with tabs and a path (UserMessage.tsx:374), an opened reminder
//! (SystemPill.tsx:290) and compaction summary (:431), and a tool call's
//! result `<pre>` (ToolCall.tsx:455, no wrap). macOS (the CoreText text
//! system).

#![cfg(target_os = "macos")]

use std::ops::Range;
use std::sync::Arc;

use claudius_chat::TranscriptView;
use claudius_chat::fixture::{DEMO_START_MS, EventLine, FixtureTranscripts};
use claudius_chat::rows::{Pill, Row};
use claudius_chat::script::Script;
use claudius_chat::verbose::Verbose;
use claudius_chat::view::pre_wrap::{PreWrapHandle, PreWrapLayout, PreWrapText};
use claudius_gpui_theme::{ThemeName, fonts};
use gpui::{
    AppContext as _, Bounds, Context, Entity, IntoElement, Modifiers, ParentElement as _, Pixels,
    Render, Styled as _, TestAppContext, TestDispatcher, VisualTestContext, Window, div, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

const GOLDEN: &str =
    include_str!("../../claudius-gpui-theme/tests/fixtures/pre_wrap_text_golden.json");

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Light, cx);
    });
    cx
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..4 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

// ------------------------------ the golden --------------------------------

/// One golden case's box: `width` wide, in its font, the text not
/// stretched (as each site's column lays it out).
struct Pre {
    text: String,
    width: f32,
    family: &'static str,
    size: f32,
    line_height: f32,
    wraps: bool,
    handle: PreWrapHandle,
}

impl Render for Pre {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mut text = PreWrapText::new(self.text.clone()).with_handle(self.handle.clone());
        if !self.wraps {
            text = text.no_wrap();
        }
        div()
            .w(px(self.width))
            .font_family(self.family)
            .text_size(px(self.size))
            .line_height(px(self.line_height))
            .flex()
            .flex_col()
            .items_start()
            .child(text)
    }
}

struct Case<'a> {
    name: &'a str,
    text: &'a str,
    /// Chromium's visual lines, each with the `\n` that ends it dropped
    /// (a hard line's `\n` is in no `PreWrapText` line).
    lines: Vec<Range<usize>>,
    /// Per line: each byte's x from the line's start (`None`: no rect).
    x: Vec<Vec<Option<f32>>>,
    height: f32,
}

fn case(c: &Value) -> Case<'_> {
    let text = c["text"].as_str().unwrap();
    let num = |v: &Value| v.as_f64().unwrap() as f32;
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
        height: num(&c["height"]),
    }
}

/// Lays a golden case's text out as its site does and hands back the
/// layout.
fn lay(c: &Value) -> PreWrapHandle {
    let family = match c["family"].as_str().unwrap() {
        "Geist Mono" => fonts::MONO,
        "Geist" => fonts::SANS,
        other => panic!("font {other}"),
    };
    let num = |k: &str| c[k].as_f64().unwrap() as f32;
    let handle = PreWrapHandle::default();
    let pre = Pre {
        text: c["text"].as_str().unwrap().to_owned(),
        width: num("width"),
        family,
        size: num("font_px"),
        line_height: num("line_height"),
        wraps: match c["white_space"].as_str().unwrap() {
            "pre-wrap" => true,
            "pre" => false,
            other => panic!("white-space {other}"),
        },
        handle: handle.clone(),
    };
    let mut app = app();
    let (_, cx) = app.add_window_view(|_, _| pre);
    cx.simulate_resize(size(px(1200.), px(800.)));
    settle(cx);
    handle
}

/// Every golden case of `site`: Chromium's lines, its height, and each
/// char where Chromium set it, within `tol` px. The largest gap seen.
fn check_site(site: &str, tol: f32) -> (usize, f32) {
    let g: Value = serde_json::from_str(GOLDEN).unwrap();
    let (mut n, mut worst) = (0, 0f32);
    for c in g["cases"].as_array().unwrap() {
        if c["site"] != site {
            continue;
        }
        let want = case(c);
        let handle = lay(c);
        let got: PreWrapLayout = handle.layout().expect("laid out");
        let name = want.name;
        let show = |r: &Range<usize>| &want.text[r.clone()];
        assert_eq!(
            got.lines.iter().map(show).collect::<Vec<_>>(),
            want.lines.iter().map(show).collect::<Vec<_>>(),
            "{site} {name}: the lines"
        );
        assert_eq!(got.lines, want.lines, "{site} {name}");
        assert_eq!(got.size.height, px(want.height), "{site} {name}: height");
        for (i, (line, xs)) in want.lines.iter().zip(&want.x).enumerate() {
            for (k, x) in xs.iter().enumerate() {
                let Some(x) = x else { continue };
                let at = handle.x_for(i, k).expect("a line");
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

/// A `!` command's output: Geist Mono 12px (UserMessage.tsx:374). Each x
/// within 1/32 px (Chromium snaps each rect to 1/64 px; CoreText's
/// advances, the sans's kerning too, are Chromium's: every site's worst
/// gap is under 0.022 px).
#[test]
fn the_bash_output_s_font_lays_out_as_chromium() {
    let (n, worst) = check_site("bash_output", 1. / 32.);
    assert_eq!(n, 20, "cases (worst gap {worst})");
}

/// JsonBlock, TaskBlock and WorkflowBlock's `<pre>`s: Geist Mono 11px.
#[test]
fn the_cards_font_lays_out_as_chromium() {
    let (n, worst) = check_site("card_pre_wrap", 1. / 32.);
    assert_eq!(n, 8, "cases (worst gap {worst})");
}

/// A reminder's body: Geist 10.5px.
#[test]
fn the_reminder_body_s_font_lays_out_as_chromium() {
    let (n, worst) = check_site("reminder_body", 1. / 32.);
    assert_eq!(n, 8, "cases (worst gap {worst})");
}

/// The compaction summary: Geist 11px.
#[test]
fn the_compaction_summary_s_font_lays_out_as_chromium() {
    let (n, worst) = check_site("compaction_summary", 1. / 32.);
    assert_eq!(n, 8, "cases (worst gap {worst})");
}

/// A tool call's `<pre>` (`white-space: pre`, Geist Mono 12px): no line
/// wraps, however wide, and its tabs sit at the same stops.
#[test]
fn a_tool_call_s_pre_lays_out_as_chromium() {
    let (n, worst) = check_site("call_pre", 1. / 32.);
    assert_eq!(n, 8, "cases (worst gap {worst})");
}

// ------------------------------- the sites --------------------------------

/// The transcript under GPUI Kit's `Root`, as the app's windows are: its
/// theme sets the window's text in Geist (`font.family`), as the body's
/// `font-sans`.
fn open<'a>(
    app: &'a mut TestAppContext,
    lines: &[EventLine],
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    let src = FixtureTranscripts::new();
    src.insert("s", lines);
    let source: Arc<dyn claudius_chat::TranscriptSource> = Arc::new(src);
    let mut view = None;
    let (_, cx) = app.add_window_view(|window, cx| {
        let v = cx.new(|cx| {
            let mut v = TranscriptView::new(source, "s", ThemeName::Light, cx);
            v.set_verbose(Verbose::Verbose, cx);
            v
        });
        view = Some(v.clone());
        gpui_kit::base::Root::new(v, window, cx)
    });
    cx.simulate_resize(size(px(1000.), px(1600.)));
    settle(cx);
    (view.expect("the transcript"), cx)
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

/// A row's `pre-wrap` text (`TranscriptView::pre_wrap`).
fn pre_wrap(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, key: &str) -> PreWrapHandle {
    cx.update(|_, cx| view.read(cx).pre_wrap(key))
        .unwrap_or_else(|| panic!("{key} is drawn"))
}

/// The golden's x for line `line` of `name` at `site`.
fn golden_x(site: &str, name: &str, line: usize) -> Vec<Option<f32>> {
    let g: Value = serde_json::from_str(GOLDEN).unwrap();
    let c = g["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["site"] == site && c["name"] == name)
        .unwrap_or_else(|| panic!("no golden {site} {name}"));
    case(c).x.swap_remove(line)
}

/// Line `line` of `handle` sets each char where Chromium did at `site`
/// (the golden's `pre_wrap_two_tabs_after_a_stop`, "abcdefgh\t\tij": two
/// tabs, the first eight spaces in, to the next two stops).
fn tabs_as_chromium(handle: &PreWrapHandle, line: usize, site: &str, tol: f32) {
    let want = golden_x(site, "pre_wrap_two_tabs_after_a_stop", 2);
    assert_eq!(want.len(), "abcdefgh\t\tij".len());
    for (k, x) in want.iter().enumerate() {
        let x = x.expect("a rect");
        let at = handle.x_for(line, k).expect("the line");
        assert!(
            (at - x).abs() <= tol,
            "{site}: byte {k} at {at}, Chromium {x}"
        );
    }
}

const TWO_TABS: &str = "one\ntwo\nabcdefgh\t\tij\nfour";

/// A path with no `-` or `?`: Chromium has no break opportunity in it, so
/// it overflows its line whole (UAX #14 alone breaks after each `/`).
fn long_path() -> String {
    format!(
        "/Users/me/projects/claudius/{}index.js:120:7",
        "node_modules/some_package/dist/".repeat(6)
    )
}

fn bang(command: &str, stdout: &str, stderr: &str) -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user(&format!(
        "<bash-input>{command}</bash-input><bash-stdout>{stdout}</bash-stdout><bash-stderr>{stderr}</bash-stderr>"
    ));
    s.lines()
}

fn user_uuid(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| {
        view.read(cx)
            .transcript()
            .rows
            .iter()
            .find_map(|r| match r {
                Row::User(u) => Some(u.uuid.clone()),
                _ => None,
            })
            .expect("the user row")
    })
}

/// A `!` command's stdout (UserMessage.tsx:374): its tabs at Chromium's
/// stops in Geist Mono 12px (57.6 px apart), a path that Chromium can't
/// break overflowing its line whole (the box scrolls sideways), and no
/// line after the output's last `\n`. Its stderr is the same text in red.
#[test]
fn a_bash_output_sets_tabs_and_keeps_a_path_whole_as_chromium() {
    let path = long_path();
    let stdout = format!("{TWO_TABS}\n  at {path}\n");
    let mut app = app();
    let (view, cx) = open(&mut app, &bang("cat trace.txt", &stdout, &stdout));
    let uuid = user_uuid(&view, cx);
    for part in ["stdout", "stderr"] {
        let handle = pre_wrap(&view, cx, &format!("bash:{uuid}:0/{part}"));
        let layout = handle.layout().expect("laid out");
        let lines: Vec<&str> = layout.lines.iter().map(|r| &stdout[r.clone()]).collect();
        assert_eq!(
            lines,
            ["one", "two", "abcdefgh\t\tij", "four", "  at ", &path[..]],
            "{part}"
        );
        // 18 px lines (`text_px(…, 12., 18.)`), none after the last `\n`.
        assert_eq!(layout.size.height, px(6. * 18.), "{part}");
        tabs_as_chromium(&handle, 2, "bash_output", 1. / 32.);
        // The path's line is wider than the scroll box: it scrolls sideways.
        let viewport = bounds(cx, "bash-output");
        assert!(
            layout.size.width > viewport.size.width,
            "{part}: the path overflows {viewport:?}: {layout:?}"
        );
    }
    assert_eq!(bounds(cx, "bash-stdout").size.height, px(6. * 18.));
}

fn reminder(body: &str) -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user(&format!(
        "<system-reminder>\n{body}\n</system-reminder>\nCarry on."
    ));
    s.text("msg_1", "Carrying on.");
    s.result();
    s.lines()
}

fn compaction(summary: &str) -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Carry on.");
    s.text("msg_1", "Carrying on.");
    s.result();
    s.compact_summary(summary);
    s.user("And then?");
    s.text("msg_2", "Then the rest.");
    s.result();
    s.lines()
}

/// The uuid of the first pill `pick` takes.
fn pill(
    view: &Entity<TranscriptView>,
    cx: &mut VisualTestContext,
    pick: impl Fn(&Pill) -> bool,
) -> String {
    cx.update(|_, cx| {
        view.read(cx)
            .transcript()
            .rows
            .iter()
            .find_map(|r| match r {
                Row::System(s) if pick(&s.pill) => Some(s.uuid.clone()),
                _ => None,
            })
            .expect("the pill")
    })
}

fn toggle(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, uuid: &str) {
    cx.update(|_, cx| view.update(cx, |v, cx| v.toggle(format!("pill:{uuid}"), cx)));
    settle(cx);
}

/// An opened pill's `pre-wrap` text (`part`, the body or the summary): its
/// tabs where Chromium set them in its font, and a path Chromium can't
/// break whole on its line.
fn check_pill(lines: &[EventLine], pick: fn(&Pill) -> bool, part: &str, site: &str) {
    let path = long_path();
    let mut app = app();
    let (view, cx) = open(&mut app, lines);
    let uuid = pill(&view, cx, pick);
    toggle(&view, cx, &uuid);
    let handle = pre_wrap(&view, cx, &format!("pill:{uuid}/{part}"));
    let layout = handle.layout().expect("laid out");
    let text = format!("{TWO_TABS}\nsee {path}");
    let got: Vec<&str> = layout
        .lines
        .iter()
        .map(|r| text.get(r.clone()).unwrap_or("?"))
        .collect();
    assert_eq!(
        got,
        ["one", "two", "abcdefgh\t\tij", "four", "see ", &path[..]],
        "{site}"
    );
    tabs_as_chromium(&handle, 2, site, 1. / 32.);
}

/// An opened system reminder's body (SystemPill.tsx:290, Geist 10.5px).
#[test]
fn a_reminder_body_sets_tabs_and_keeps_a_path_whole_as_chromium() {
    let body = format!("{TWO_TABS}\nsee {}", long_path());
    check_pill(
        &reminder(&body),
        |p| matches!(p, Pill::Reminder { .. }),
        "body",
        "reminder_body",
    );
}

/// An opened compaction summary (SystemPill.tsx:431, Geist 11px).
#[test]
fn a_compaction_summary_sets_tabs_and_keeps_a_path_whole_as_chromium() {
    let summary = format!("{TWO_TABS}\nsee {}", long_path());
    check_pill(
        &compaction(&summary),
        |p| matches!(p, Pill::Compaction { .. }),
        "summary",
        "compaction_summary",
    );
}

/// A tool call's result `<pre>` (ToolCall.tsx:455, `white-space: pre`,
/// `text-xs` on 16 px lines): its text box is as wide as Chromium's
/// widest line, the two tabs at their stops (115.2 px, then "ij": 129.6
/// px wide; base drew the tabs with CoreText's own stops), and the
/// result's last `\n` makes no line (four lines, not five).
#[test]
fn a_tool_result_sets_tabs_as_chromium_and_never_wraps() {
    let want = golden_x("call_pre", "pre_wrap_two_tabs_after_a_stop", 2);
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Run it.");
    s.tool(
        "msg_1",
        "toolu_1",
        "Bash",
        json!({"command": "cat tabs.txt"}),
    );
    s.tool_result("toolu_1", &format!("{TWO_TABS}\n"), false);
    s.result();
    let mut app = app();
    let (_, cx) = open(&mut app, &s.lines());
    let b = bounds(cx, "tool-toggle:Bash");
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
    let text = bounds(cx, "tool-call-result-text");
    assert_eq!(text.size.height, px(4. * 16.));
    // "j"'s right edge: the last x the golden has for "abcdefgh\t\tij" is
    // "j"'s left, one 7.2 px column short.
    let right = want.last().unwrap().unwrap() + 7.2;
    assert_eq!(text.size.width, px(right).ceil(), "right edge {right}");
}

/// U36c2x: `PreWrapText` folded onto `TabText` inherits the offered-width echo
/// safeguard — a column parent with `items_start` that hands the reported
/// width of an overflowing line back as `available.width` must not re-wrap
/// the surrounding lines at that wider width — while preserving `no_wrap()`,
/// `PreWrapHandle`, and highlight inspection.
#[test]
fn items_start_column_echo_does_not_rewrap_and_preserves_handle_and_highlights() {
    use claudius_chat::find_highlight::styled_highlight;
    use gpui::HighlightStyle;

    struct BoxView {
        text: String,
        highlights: Vec<(Range<usize>, HighlightStyle)>,
        width: f32,
        no_wrap: bool,
        handle: PreWrapHandle,
    }

    impl Render for BoxView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let mut el = PreWrapText::new(self.text.clone())
                .with_highlights(self.highlights.clone())
                .with_handle(self.handle.clone());
            if self.no_wrap {
                el = el.no_wrap();
            }
            div().flex().items_start().child(
                div()
                    .w(px(self.width))
                    .font_family(fonts::MONO)
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .flex()
                    .flex_col()
                    .items_start()
                    .child(el),
            )
        }
    }

    let path = format!("/usr/{}x.js", "node_modules/pkg/".repeat(4));
    let text = format!("see {path} and some words after it");
    let path_start = 4;
    let path_end = path_start + path.len();
    let after_start = text.find("after").unwrap();
    let highlights = vec![
        (path_start..path_end, styled_highlight(false)),
        (after_start..after_start + 5, styled_highlight(true)),
    ];

    // 1. Wrapping mode under an `items_start` column parent (offered-width echo).
    let handle = PreWrapHandle::default();
    let mut app_cx = app();
    let (_, cx) = app_cx.add_window_view(|_, _| BoxView {
        text: text.clone(),
        highlights: highlights.clone(),
        width: 120.,
        no_wrap: false,
        handle: handle.clone(),
    });
    cx.simulate_resize(size(px(1200.), px(800.)));
    settle(cx);

    let layout = handle.layout().expect("laid out");
    let got: Vec<&str> = layout.lines.iter().map(|r| &text[r.clone()]).collect();
    // Without the offered-width echo safeguard, the second Taffy pass offers
    // the overflowing path's width (~500 px) as `available.width` and collapses
    // "and some words after it" onto a single line.
    assert_eq!(
        got,
        vec!["see ", &format!("{path} "), "and some words ", "after it"]
    );
    assert_eq!(layout.wrap_width, Some(px(120.)));
    let path_ink = handle.x_for(1, path.len()).expect("path line x");
    assert!(path_ink > 120.);
    assert_eq!(layout.size.width, px(path_ink).ceil());
    assert_eq!(layout.size.height, px(4. * 18.));
    assert!(handle.origin().is_some());
    assert_eq!(handle.highlights().as_deref(), Some(highlights.as_slice()));

    // 2. `no_wrap()` mode keeps the entire line whole with identical highlights.
    let no_wrap_handle = PreWrapHandle::default();
    let mut app_cx = app();
    let (_, cx) = app_cx.add_window_view(|_, _| BoxView {
        text: text.clone(),
        highlights: highlights.clone(),
        width: 120.,
        no_wrap: true,
        handle: no_wrap_handle.clone(),
    });
    cx.simulate_resize(size(px(1200.), px(800.)));
    settle(cx);

    let nw_layout = no_wrap_handle.layout().expect("laid out");
    assert_eq!(nw_layout.lines, vec![0..text.len()]);
    assert_eq!(nw_layout.wrap_width, None);
    assert_eq!(nw_layout.size.height, px(18.));
    assert!(nw_layout.size.width > layout.size.width);
    assert!(no_wrap_handle.origin().is_some());
    assert_eq!(
        no_wrap_handle.highlights().as_deref(),
        Some(highlights.as_slice())
    );
}
