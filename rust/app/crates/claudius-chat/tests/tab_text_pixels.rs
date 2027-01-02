//! U36c2n: a reply too deep for markdown shows as plain text
//! (PlainMarkdownFallback, Markdown.tsx:389-398: `whitespace-pre-wrap
//! break-words`, the chat's 14px Geist on 28 px lines), drawn by
//! claudius-gpui-theme's `TabText`, and it paints a tab where Chromium does
//! (`tab-size: 8`: the next stop 8 spaces on, 28 px in Geist 14px) and its
//! find highlights (TranscriptSearch's `::highlight()`, `#ffe14d` behind the
//! text) under the characters of a match and not under its tabs.
//! a5fb151c's `TabText` painted the reverse: no background under a
//! highlighted character (`ShapedLine::paint` draws none) and a fill under
//! a highlighted tab.
//!
//! The expected runs are Chromium's: `pre_wrap_text_golden.json`'s
//! `plain_fallback_finds_*` (rust/scripts/clamp-text-golden.mjs, headless
//! Chromium, a 2x screenshot of this text at this font, read `probe_y` px
//! below each line's top: Chromium paints a `::highlight()` over the text's
//! own height, so 1 px down a 28 px line is above it, and 6 px down is
//! above the glyphs), each end within half a px. The text: 65 `>`s and
//! " deep" (too deep: more than 64 levels of quotes), then "x", "\tx", 8
//! spaces and "x", 39 "a"s, a tab and "y", and "abc\tz".
//!
//! Pixels from gpui's headless Metal renderer (no window on screen), as
//! `pre_wrap_tab_pixels.rs` reads them. Skipped without Metal.

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_chat::fixture::{self, DEMO_START_MS, EventLine};
use claudius_chat::rows::{AssistantBlock, Row};
use claudius_chat::script::Script;
use claudius_chat::{FindHighlight, TranscriptChange, TranscriptSource, TranscriptView};
use claudius_client::state::ChatState;
use claudius_gpui_theme::tab_text::TabTextLayout;
use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, WindowBounds,
    WindowOptions, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

const WINDOW: (f32, f32) = (1200., 700.);
/// Geist 14px's space is 3.5 px: Chromium's stop is 8 of them.
const STOP: f32 = 28.;
/// The reply's lines (`leading-7`).
const LEADING: f32 = 28.;
/// The text's lines.
const LINES: usize = 6;
const GOLDEN: &str =
    include_str!("../../claudius-gpui-theme/tests/fixtures/pre_wrap_text_golden.json");

struct Source(Mutex<ChatState>);

impl TranscriptSource for Source {
    fn read(&self, _: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        f(&self.0.lock().unwrap());
        true
    }

    fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
        unbounded().1
    }
}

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

fn text() -> String {
    format!(
        "{} deep\nx\n\tx\n        x\n{}\ty\nabc\tz",
        ">".repeat(65),
        "a".repeat(39)
    )
}

/// The golden's find `name`: its query, the row it was read at, and the
/// yellow runs Chromium paints on each line of [`text`] for it, in px from
/// the text's left edge.
#[allow(clippy::type_complexity)]
fn chromium(name: &str) -> (String, f32, Vec<Vec<(f32, f32)>>) {
    let g: serde_json::Value = serde_json::from_str(GOLDEN).unwrap();
    let h = g["highlights"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["name"] == name)
        .unwrap_or_else(|| panic!("no {name} in the golden"));
    assert_eq!(h["text"].as_str(), Some(text().as_str()), "{name}'s text");
    assert_eq!(h["font_px"].as_f64(), Some(14.), "{name}'s font");
    assert_eq!(h["line_height"].as_f64(), Some(LEADING as f64));
    let px = |v: &serde_json::Value| v.as_f64().unwrap() as f32;
    let runs = h["runs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| {
            line.as_array()
                .unwrap()
                .iter()
                .map(|r| (px(&r[0]), px(&r[1])))
                .collect()
        })
        .collect();
    (
        h["query"].as_str().unwrap().to_owned(),
        px(&h["probe_y"]),
        runs,
    )
}

fn reply() -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Show it.");
    s.text("msg_1", &text());
    s.result();
    s.lines()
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

/// The find highlight's `#ffe14d`.
fn yellow(p: [u8; 3]) -> bool {
    diff(p, [0xff, 0xe1, 0x4d]) <= 40
}

struct Stage {
    cx: HeadlessAppContext,
    handle: AnyWindowHandle,
    view: Entity<TranscriptView>,
}

impl Stage {
    fn open(theme: ThemeName) -> Stage {
        Stage::open_with(theme, &reply())
    }

    fn open_with(theme: ThemeName, lines: &[EventLine]) -> Stage {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(theme, cx);
        });
        let state = fixture::replay("s", lines);
        let source: Arc<dyn TranscriptSource> = Arc::new(Source(Mutex::new(state)));
        let (handle, view): (AnyWindowHandle, Entity<TranscriptView>) = cx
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
                        cx.new(|cx| {
                            let mut v = TranscriptView::new(source, "s", theme, cx);
                            v.set_now(DEMO_START_MS + 3_600_000.0, cx);
                            v
                        })
                    },
                )
            })
            .expect("the window");
        let mut stage = Stage { cx, handle, view };
        stage.draw();
        stage
    }

    fn draw(&mut self) {
        for _ in 0..6 {
            self.cx.run_until_parked();
            self.cx
                .update_window(self.handle, |_, window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                })
                .expect("the window");
        }
        self.cx.run_until_parked();
    }

    /// Highlights `query` (a regular expression) as the transcript's find
    /// does, no hit current (all `#ffe14d`).
    fn find(&mut self, query: &str) {
        let view = self.view.clone();
        self.cx.update(|cx| {
            view.update(cx, |v, cx| {
                v.set_find_highlight(
                    Some(FindHighlight {
                        query: query.to_owned(),
                        match_case: true,
                        use_regex: true,
                        current_uuid: None,
                        current_occurrence: 0,
                    }),
                    cx,
                )
            })
        });
        self.draw();
    }

    /// The reply's fallback, as the last frame laid it out.
    fn fallback(&mut self) -> TabTextLayout {
        let view = self.view.clone();
        self.cx.update(|cx| {
            let v = view.read(cx);
            let (uuid, index) = v
                .transcript()
                .rows
                .iter()
                .find_map(|r| match r {
                    Row::Assistant(a) => a.blocks.iter().find_map(|b| match b {
                        AssistantBlock::Text {
                            index, too_deep, ..
                        } => {
                            assert!(*too_deep, "the reply is too deep for markdown");
                            Some((a.uuid.clone(), *index))
                        }
                        _ => None,
                    }),
                    _ => None,
                })
                .expect("the reply");
            v.plain_fallback(&format!("plain:t:{uuid}:{index}"))
                .expect("the fallback is drawn")
        })
    }

    fn frame(&mut self) -> Frame {
        let image = self.cx.capture_screenshot(self.handle).expect("a frame");
        let width = image.width() as usize;
        let scale = width / WINDOW.0 as usize;
        assert_eq!(scale * WINDOW.0 as usize, width, "a whole scale");
        Frame {
            raw: image.into_raw(),
            width,
            scale,
        }
    }

    /// Per line, in px from the text's left edge: the first column with
    /// ink (a third of the way from the background, read just left of the
    /// text, to the text's strongest contrast).
    fn ink_starts(&mut self) -> Vec<Option<f32>> {
        let text = self.fallback();
        assert_eq!(text.line_count(), Some(LINES), "{:?}", text.text());
        let origin = text.origin().expect("drawn");
        let f = self.frame();
        let dev = |v: f32| (v * f.scale as f32).round() as usize;
        let (x0, y0) = (f32::from(origin.x), f32::from(origin.y));
        let xs = dev(x0 - 2.)..dev(x0 + 340.);
        let bg = f.pixel(dev(x0 - 4.), dev(y0 + 1.));
        let rows =
            |line: usize| dev(y0 + line as f32 * LEADING)..dev(y0 + (line + 1) as f32 * LEADING);
        let full = (0..LINES)
            .flat_map(|l| rows(l).flat_map(|y| xs.clone().map(move |x| (x, y))))
            .map(|(x, y)| diff(f.pixel(x, y), bg))
            .max()
            .unwrap_or(0);
        assert!(full >= 60, "text in the reply: {full}");
        (0..LINES)
            .map(|line| {
                xs.clone()
                    .find(|&x| rows(line).any(|y| diff(f.pixel(x, y), bg) > full / 3))
                    .map(|x| x as f32 / f.scale as f32 - x0)
            })
            .collect()
    }

    /// Per line, in px from the text's left edge: each yellow run, from its
    /// first column to past its last, read `probe` px below the line's top.
    fn highlights(&mut self, probe: f32) -> Vec<Vec<(f32, f32)>> {
        let text = self.fallback();
        let origin = text.origin().expect("drawn");
        let f = self.frame();
        let dev = |v: f32| (v * f.scale as f32).round() as usize;
        let (x0, y0) = (f32::from(origin.x), f32::from(origin.y));
        let xs = dev(x0 - 4.)..dev(x0 + 360.);
        let px = |x: usize| x as f32 / f.scale as f32 - x0;
        (0..LINES)
            .map(|line| {
                let y = dev(y0 + line as f32 * LEADING + probe);
                let mut runs = Vec::new();
                let mut run: Option<usize> = None;
                for x in xs.clone() {
                    match (yellow(f.pixel(x, y)), run) {
                        (true, None) => run = Some(x),
                        (false, Some(start)) => {
                            runs.push((px(start), px(x)));
                            run = None;
                        }
                        _ => {}
                    }
                }
                if let Some(start) = run {
                    runs.push((px(start), px(xs.end)));
                }
                runs
            })
            .collect()
    }
}

fn near(got: f32, want: f32) -> bool {
    (got - want).abs() <= 0.5
}

fn runs_near(got: &[Vec<(f32, f32)>], want: &[Vec<(f32, f32)>]) -> bool {
    got.len() == want.len()
        && got.iter().zip(want).all(|(g, w)| {
            g.len() == w.len()
                && g.iter()
                    .zip(w)
                    .all(|(g, w)| near(g.0, w.0) && near(g.1, w.1))
        })
}

fn paints_tabs_and_highlights_as_chromium(theme: ThemeName) {
    let mut stage = Stage::open(theme);

    // The "x" after the tab starts where the one after eight spaces does,
    // a stop right of the first line's.
    let ink = stage.ink_starts();
    eprintln!("{theme:?}: ink from {ink:?}");
    let [
        Some(_),
        Some(first),
        Some(tab),
        Some(spaces),
        Some(_),
        Some(_),
    ] = ink[..]
    else {
        panic!("{theme:?}: ink on each line: {ink:?}");
    };
    assert!(
        near(tab, spaces),
        "{theme:?}: after the tab at {tab}, after 8 spaces at {spaces}"
    );
    assert!(
        near(tab - first, STOP),
        "{theme:?}: after the tab {} px right of the \"x\" line, not {STOP}",
        tab - first
    );

    // Each "x" highlighted where it is drawn, the one with no tab before it
    // too; then matches that take a tab in: their characters highlighted,
    // their tabs bare, as Chromium paints them.
    for name in ["plain_fallback_finds_x", "plain_fallback_finds_across_tabs"] {
        let (query, probe, want) = chromium(name);
        stage.find(&query);
        let hl = stage.highlights(probe);
        eprintln!("{theme:?}: {query:?} highlighted {hl:?}");
        assert!(
            runs_near(&hl, &want),
            "{theme:?}: {query:?} highlighted {hl:?}, Chromium {want:?}"
        );
    }
}

/// `break-words` (Markdown.tsx:391): in a too-deep reply, a run with no
/// break opportunity wider than the bubble moves to a line of its own and
/// breaks at the bubble's edge (the golden's `plain_fallback` break-word
/// cases are the layout's), so the text is no wider than the bubble.
/// Without it the run stays whole on one line, about 3000 px wide.
#[test]
fn a_too_deep_reply_breaks_a_long_run_at_the_bubble_s_edge() {
    if !metal() {
        return;
    }
    let run = "a".repeat(400);
    let text = format!("{} deep\n{run}", ">".repeat(65));
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Show it.");
    s.text("msg_1", &text);
    s.result();
    let mut stage = Stage::open_with(ThemeName::Dark, &s.lines());
    let layout = stage.fallback();
    let lines = layout.lines().expect("laid out");
    assert!(
        lines.len() >= 4,
        "the run over three lines or more: {lines:?}"
    );
    assert_eq!(&text[lines[0].clone()], format!("{} deep", ">".repeat(65)));
    let rest: String = lines[1..].iter().map(|r| &text[r.clone()]).collect();
    assert_eq!(rest, run);
    let width = layout.size().expect("laid out").width;
    assert!(width < px(WINDOW.0 - 200.), "within the bubble: {width:?}");
}

#[test]
fn a_too_deep_reply_paints_its_tabs_and_their_highlights_as_chromium() {
    if !metal() {
        return;
    }
    paints_tabs_and_highlights_as_chromium(ThemeName::Dark);
    paints_tabs_and_highlights_as_chromium(ThemeName::Light);
}
