//! U36c2i: a `!` command's output (`PreWrapText`, UserMessage.tsx:374,
//! Geist Mono 12px on 18 px lines) paints a tab where Chromium does
//! (`tab-size: 8`: the next stop 8 spaces on, 57.6 px), not at CoreText's
//! 28 px stop, and paints its find highlights (TranscriptSearch's
//! `::highlight()`, `#ffe14d` behind the text) on the pieces the tabs cut
//! the line into: a match after a tab at the tab's stop, and nothing under
//! a tab a match takes in. Chromium paints a `::highlight()` under the
//! characters and spaces of a match but not under its tabs:
//! `pre_wrap_text_golden.json`'s `highlights` (recorded by
//! `rust/scripts/clamp-text-golden.mjs` in headless Chromium from a 2x
//! screenshot, Geist Mono 12px on 18 px lines, this text and these
//! queries) hold the yellow runs of each line, and this test checks the
//! painted ones against them, each end within half a px (one device
//! pixel: Chromium's anti-aliased edge pixel isn't counted, and gpui snaps
//! a quad's edges to the nearest device pixel).
//!
//! The layout's x is checked against Chromium's in `pre_wrap_text.rs`;
//! this reads what is painted, pixel by pixel from gpui's headless Metal
//! renderer (no window on screen), as `hook_reason_tab_pixels.rs` does.
//! The output's lines: "x", "\tx", eight spaces then "x", 39 "a"s, a tab
//! and "y" (its tab 280.8 px in, to the stop at 288; the tab CoreText
//! shaped runs on past the "y", to about 304 px, and so would its
//! background if the piece weren't clipped at the tab), and "abc\tz" (its
//! tab 21.6 px in: the clip at the tab is snapped to the device pixel the
//! tab's background would start on, or that pixel shows as a sliver).
//!
//! Skipped without Metal.

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_chat::fixture::{self, DEMO_START_MS, EventLine};
use claudius_chat::rows::Row;
use claudius_chat::script::Script;
use claudius_chat::view::pre_wrap::PreWrapHandle;
use claudius_chat::{FindHighlight, TranscriptChange, TranscriptSource, TranscriptView};
use claudius_client::state::ChatState;
use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, WindowBounds,
    WindowOptions, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

const WINDOW: (f32, f32) = (1200., 700.);
/// Geist Mono 12px's column, and Chromium's stop: 8 of them.
const COL: f32 = 7.2;
const STOP: f32 = 8. * COL;
/// The output's lines (`text_px(…, 12., 18.)`).
const LEADING: f32 = 18.;
/// The fourth line's 39 "a"s before its tab.
const RUN: usize = 39;
/// The output's lines.
const LINES: usize = 5;
/// Chromium's find highlights over [`stdout`] (clamp-text-golden.mjs).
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

fn stdout() -> String {
    format!("x\n\tx\n        x\n{}\ty\nabc\tz", "a".repeat(RUN))
}

/// The golden's find `name`: its query, and the yellow runs Chromium paints
/// on each line of [`stdout`] for it, in px from the text's left edge.
fn chromium(name: &str) -> (String, Vec<Vec<(f32, f32)>>) {
    let g: serde_json::Value = serde_json::from_str(GOLDEN).unwrap();
    let h = g["highlights"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["name"] == name)
        .unwrap_or_else(|| panic!("no {name} in the golden"));
    assert_eq!(h["text"].as_str(), Some(stdout().as_str()), "{name}'s text");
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
    (h["query"].as_str().unwrap().to_owned(), runs)
}

fn bang(stdout: &str) -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user(&format!(
        "<bash-input>cat tabs.txt</bash-input><bash-stdout>{stdout}</bash-stdout><bash-stderr></bash-stderr>"
    ));
    s.lines()
}

/// One frame's pixels, in device pixels, and the scale to them.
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
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(theme, cx);
        });
        let state = fixture::replay("s", &bang(&stdout()));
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
    /// does, no hit current (all `#ffe14d`); `None` clears it.
    fn find(&mut self, query: Option<&str>) {
        let view = self.view.clone();
        self.cx.update(|cx| {
            view.update(cx, |v, cx| {
                v.set_find_highlight(
                    query.map(|q| FindHighlight {
                        query: q.to_owned(),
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

    /// The output's text, as the last frame laid it out.
    fn stdout(&mut self) -> PreWrapHandle {
        let view = self.view.clone();
        self.cx.update(|cx| {
            let v = view.read(cx);
            let uuid = v
                .transcript()
                .rows
                .iter()
                .find_map(|r| match r {
                    Row::User(u) => Some(u.uuid.clone()),
                    _ => None,
                })
                .expect("the user row");
            v.pre_wrap(&format!("bash:{uuid}:0/stdout"))
                .expect("the output is drawn")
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

    /// Per line of the output, in px from the text's left edge: the first
    /// column with ink (a third of the way from the box's background,
    /// read just left of the text, to the text's strongest contrast).
    fn ink_starts(&mut self) -> Vec<Option<f32>> {
        let text = self.stdout();
        let layout = text.layout().expect("laid out");
        assert_eq!(layout.lines.len(), LINES, "{LINES} lines: {layout:?}");
        let origin = text.origin().expect("drawn");
        let f = self.frame();
        let dev = |v: f32| (v * f.scale as f32).round() as usize;
        let (x0, y0) = (f32::from(origin.x), f32::from(origin.y));
        let xs = dev(x0 - 2.)..dev(x0 + 320.);
        let bg = f.pixel(dev(x0 - 4.), dev(y0 + 1.));
        let rows =
            |line: usize| dev(y0 + line as f32 * LEADING)..dev(y0 + (line + 1) as f32 * LEADING);
        let full = (0..LINES)
            .flat_map(|l| rows(l).flat_map(|y| xs.clone().map(move |x| (x, y))))
            .map(|(x, y)| diff(f.pixel(x, y), bg))
            .max()
            .unwrap_or(0);
        assert!(full >= 60, "text in the output: {full}");
        (0..LINES)
            .map(|line| {
                xs.clone()
                    .find(|&x| rows(line).any(|y| diff(f.pixel(x, y), bg) > full / 3))
                    .map(|x| x as f32 / f.scale as f32 - x0)
            })
            .collect()
    }

    /// Per line, in px from the text's left edge: each highlighted run,
    /// from its first column to past its last, read one pixel below the
    /// line's top (the highlight fills the line's height; the glyphs don't
    /// reach that high).
    fn highlights(&mut self) -> Vec<Vec<(f32, f32)>> {
        let text = self.stdout();
        let origin = text.origin().expect("drawn");
        let f = self.frame();
        let dev = |v: f32| (v * f.scale as f32).round() as usize;
        let (x0, y0) = (f32::from(origin.x), f32::from(origin.y));
        let xs = dev(x0 - 4.)..dev(x0 + 340.);
        let px = |x: usize| x as f32 / f.scale as f32 - x0;
        (0..LINES)
            .map(|line| {
                let y = dev(y0 + line as f32 * LEADING + 1.);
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

/// Whether the lines' runs `got` are `want`, each end within half a px.
fn runs_near(got: &[Vec<(f32, f32)>], want: &[Vec<(f32, f32)>]) -> bool {
    got.len() == want.len()
        && got.iter().zip(want).all(|(g, w)| {
            g.len() == w.len()
                && g.iter()
                    .zip(w)
                    .all(|(g, w)| near(g.0, w.0) && near(g.1, w.1))
        })
}

fn paints_tabs_and_highlights_at_chromium_s_stops(theme: ThemeName) {
    let mut stage = Stage::open(theme);

    // The "x" after the tab starts where the one after eight spaces does,
    // a stop right of the first line's.
    let ink = stage.ink_starts();
    eprintln!("{theme:?}: ink from {ink:?}");
    let [Some(first), Some(tab), Some(spaces), Some(_), Some(_)] = ink[..] else {
        panic!("{theme:?}: ink on each line: {ink:?}");
    };
    assert!(
        near(tab, spaces),
        "{theme:?}: after the tab at {tab}, after 8 spaces at {spaces}"
    );
    assert!(
        near(tab - first, STOP),
        "{theme:?}: after the tab {} px right of the first line, not {STOP}",
        tab - first
    );

    // Each "x" highlighted where it is drawn: the one after the tab at the
    // tab's stop, with the piece it was cut into. Then matches that take a
    // tab in: their characters highlighted, their tabs bare, as Chromium
    // paints them (the module doc): "a\ty" is yellow under the last "a"
    // and under the "y" at the stop, not between them nor on to CoreText's
    // own tab end, and "\tz" only under the "z".
    for name in ["bash_output_finds_x", "bash_output_finds_across_tabs"] {
        let (query, want) = chromium(name);
        stage.find(Some(&query));
        let hl = stage.highlights();
        eprintln!("{theme:?}: {query:?} highlighted {hl:?}");
        assert!(
            runs_near(&hl, &want),
            "{theme:?}: {query:?} highlighted {hl:?}, Chromium {want:?}"
        );
    }
}

#[test]
fn a_bash_output_paints_its_tabs_and_their_highlights_at_chromium_s_stops() {
    if !metal() {
        return;
    }
    paints_tabs_and_highlights_at_chromium_s_stops(ThemeName::Dark);
    paints_tabs_and_highlights_at_chromium_s_stops(ThemeName::Light);
}
