//! U36c2r: a tab in a reply's fenced code block (CodeBlock.tsx's Shiki
//! `<pre>`, globals.css `.shiki-host pre`: `white-space: pre`, no
//! `tab-size`, so `tab-size: 8`) advances to Chromium's next stop, eight of
//! the code font's spaces from the line's start, not to CoreText's every
//! 28 px. The block is gpui-kit's `TextView` code block, which shapes its
//! lines through GPUI's text system; the vendored gpui-pre sets the stops
//! (`text_system/line_layout.rs`, `apply_tab_stops`).
//!
//! The code font is monospace, so in Chromium a character after a tab
//! starts exactly where the same character does after spaces filling the
//! line to the next multiple of 8 columns. The block holds such pairs, and
//! each pair's last glyph must start in the same pixel column:
//!
//! ```text
//! x
//! \tx          (a tab from column 0: the stop at column 8)
//!         x    (8 spaces)
//! ab\tx        (a tab from column 2: the stop at column 8)
//! ab      x    (6 spaces)
//! abcdefgh\tx  (a tab from column 8: the stop at column 16)
//! abcdefgh        x
//! ```
//!
//! CoreText put the first "x" after a tab 28 px in, about 3.9 columns of
//! the 12 px code font, so the pairs differed by about 30 px.
//!
//! Pixels from gpui's headless Metal renderer (no window on screen), as
//! `tab_text_pixels.rs` reads them. Skipped without Metal.

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_chat::fixture::{self, DEMO_START_MS, EventLine};
use claudius_chat::script::Script;
use claudius_chat::{TranscriptChange, TranscriptSource, TranscriptView};
use claudius_client::state::ChatState;
use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, WindowBounds,
    WindowOptions, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

const WINDOW: (f32, f32) = (1200., 700.);

/// The code block's lines, in pairs after the first: a tab, then spaces to
/// the same stop.
const CODE: [&str; 7] = [
    "x",
    "\tx",
    "        x",
    "ab\tx",
    "ab      x",
    "abcdefgh\tx",
    "abcdefgh        x",
];

/// `CODE_BLOCK_BACKGROUND` (`#0a0a0a`), on every palette.
const BLOCK_BG: [u8; 3] = [0x0a, 0x0a, 0x0a];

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

fn reply() -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Show it.");
    s.text(
        "msg_1",
        &format!("Tabs:\n\n```\n{}\n```\n", CODE.join("\n")),
    );
    s.result();
    s.lines()
}

struct Frame {
    raw: Vec<u8>,
    width: usize,
    height: usize,
    scale: usize,
}

impl Frame {
    fn pixel(&self, x: usize, y: usize) -> [u8; 3] {
        let i = (y * self.width + x) * 4;
        [self.raw[i], self.raw[i + 1], self.raw[i + 2]]
    }
}

fn diff(p: [u8; 3], q: [u8; 3]) -> u32 {
    (0..3).map(|i| p[i].abs_diff(q[i]) as u32).sum()
}

fn open(theme: ThemeName) -> Frame {
    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(AppleTextSystem::new()),
        Arc::new(IconAssets),
        || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(theme, cx);
    });
    let state = fixture::replay("s", &reply());
    let source: Arc<dyn TranscriptSource> = Arc::new(Source(Mutex::new(state)));
    let (handle, _view): (AnyWindowHandle, Entity<TranscriptView>) = cx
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
    for _ in 0..6 {
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .expect("the window");
    }
    cx.run_until_parked();
    let image = cx.capture_screenshot(handle).expect("a frame");
    let (width, height) = (image.width() as usize, image.height() as usize);
    let scale = width / WINDOW.0 as usize;
    assert_eq!(scale * WINDOW.0 as usize, width, "a whole scale");
    Frame {
        raw: image.into_raw(),
        width,
        height,
        scale,
    }
}

/// The code block's text lines, top to bottom: per line, the device x of
/// each run of ink (columns with ink, split where a gap of 2 px or more
/// opens). The block is the widest box of `#0a0a0a` rows on the frame.
fn code_lines(f: &Frame) -> Vec<Vec<usize>> {
    // Rows where the block's background runs at least 200 px wide, and its
    // horizontal extent on them.
    let min_run = 200 * f.scale;
    let mut rows = Vec::new();
    let (mut left, mut right) = (usize::MAX, 0);
    for y in 0..f.height {
        let mut run = 0;
        let mut start = 0;
        for x in 0..f.width {
            if diff(f.pixel(x, y), BLOCK_BG) <= 3 {
                if run == 0 {
                    start = x;
                }
                run += 1;
                if run == min_run {
                    rows.push(y);
                    left = left.min(start);
                }
                if run >= min_run {
                    right = right.max(x);
                }
            } else {
                run = 0;
            }
        }
    }
    assert!(!rows.is_empty(), "a code block on the frame");
    let (top, bottom) = (rows[0], *rows.last().unwrap());
    // Inside the block, clear of its border and 8 px rounding (the code
    // sits 12 px in), the rows with ink, grouped into lines.
    let inset = 10 * f.scale;
    let xs = left + inset..right.saturating_sub(inset);
    let (top, bottom) = (top + inset, bottom.saturating_sub(inset));
    let full = (top..=bottom)
        .flat_map(|y| xs.clone().map(move |x| (x, y)))
        .map(|(x, y)| diff(f.pixel(x, y), BLOCK_BG))
        .max()
        .unwrap_or(0);
    assert!(full >= 60, "text in the code block: {full}");
    let ink = |x: usize, y: usize| diff(f.pixel(x, y), BLOCK_BG) > full / 3;
    let mut lines: Vec<std::ops::Range<usize>> = Vec::new();
    let mut open: Option<usize> = None;
    for y in top..=bottom {
        let any = xs.clone().any(|x| ink(x, y));
        match (any, open) {
            (true, None) => open = Some(y),
            (false, Some(s)) => {
                lines.push(s..y);
                open = None;
            }
            _ => {}
        }
    }
    if let Some(s) = open {
        lines.push(s..bottom + 1);
    }
    let gap = 2 * f.scale;
    lines
        .into_iter()
        .map(|ys| {
            let cols: Vec<usize> = xs
                .clone()
                .filter(|&x| ys.clone().any(|y| ink(x, y)))
                .collect();
            let mut starts = Vec::new();
            let mut last: Option<usize> = None;
            for x in cols {
                if last.is_none_or(|l| x - l > gap) {
                    starts.push(x);
                }
                last = Some(x);
            }
            starts
        })
        .collect()
}

fn tabs_stop_where_spaces_do(theme: ThemeName) {
    let f = open(theme);
    let lines = code_lines(&f);
    eprintln!("{theme:?}: ink runs per line {lines:?}");
    assert_eq!(
        lines.len(),
        CODE.len(),
        "{theme:?}: the code's lines, found {lines:?}"
    );
    let code = &lines[..];
    let last = |l: &Vec<usize>| *l.last().expect("ink on the line") as f32 / f.scale as f32;
    let first = |l: &Vec<usize>| l[0] as f32 / f.scale as f32;
    let near = |a: f32, b: f32| (a - b).abs() <= 0.5;
    let x0 = first(&code[0]);
    for pair in [1, 3, 5] {
        let (tab, spaces) = (last(&code[pair]), last(&code[pair + 1]));
        assert!(
            near(tab, spaces),
            "{theme:?}: {:?}'s last glyph at {tab}, {:?}'s at {spaces}",
            CODE[pair],
            CODE[pair + 1]
        );
    }
    // The first stop is 8 of the code font's spaces in (about 57.8 px at
    // 12.04 px), well right of CoreText's 28 px; the next is as far again.
    let stop = last(&code[1]) - x0;
    assert!(
        stop > 50. && stop < 65.,
        "{theme:?}: the first stop {stop} px in"
    );
    assert!(
        near(last(&code[5]) - x0, 2. * stop),
        "{theme:?}: the second stop {} px in, not {}",
        last(&code[5]) - x0,
        2. * stop
    );
}

#[test]
fn a_code_block_s_tabs_stop_where_8_columns_of_spaces_do() {
    if !metal() {
        return;
    }
    // Light palettes: the block is the frame's only `#0a0a0a` (Dark's
    // background, `#0b0b0c`, is a hair off it).
    tabs_stop_where_spaces_do(ThemeName::Light);
    tabs_stop_where_spaces_do(ThemeName::Paper);
}
