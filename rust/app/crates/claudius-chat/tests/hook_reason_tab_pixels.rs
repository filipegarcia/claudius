//! U36c2e: a failed hook's reason draws a tab where Chromium draws it
//! (`tab-size: 8`: the next stop 8 spaces on, 50.4 px in Geist Mono
//! 10.5px), not at CoreText's 28 px stop, closed (`line-clamp-3`) and
//! opened (`max-h-60 overflow-auto`, SystemPill.tsx:329-330).
//!
//! The layout's x is checked against Chromium's in
//! `claudius-gpui-theme/tests/clamp_view.rs`; this reads what is painted,
//! pixel by pixel from gpui's headless Metal renderer (no window on
//! screen), as `thin_scroll_pixels.rs` reads its thumbs: the reason is
//! "x", "\tx" and eight spaces then "x", one a line, and the second
//! line's "x" starts its ink in the same column as the third's, 50.4 px
//! right of the first's.
//!
//! Skipped without Metal.

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::probe;
use claudius_chat::fixture::{self, DEMO_START_MS, EventLine};
use claudius_chat::rows::{Pill, Row};
use claudius_chat::script::Script;
use claudius_chat::{TranscriptChange, TranscriptSource, TranscriptView};
use claudius_client::state::ChatState;
use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, Pixels, WindowBounds,
    WindowOptions, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
use serde_json::json;

const WINDOW: (f32, f32) = (900., 600.);
/// Chromium's stop: 8 spaces of Geist Mono 10.5px.
const STOP: f32 = 8. * 6.3;
/// The reason's lines (`leading-[20px]`, SystemPill.tsx:330).
const LEADING: f32 = 20.;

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

fn failed_hook(stderr: &str) -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready();
    s.event(json!({"type": "sdk", "message": {
        "type": "system", "subtype": "hook_started", "uuid": "hook-started", "hook_id": "h1",
        "hook_name": "SessionStart", "hook_event": "SessionStart"}}));
    s.event(json!({"type": "sdk", "message": {
        "type": "system", "subtype": "hook_response", "uuid": "hook-response", "hook_id": "h1",
        "hook_name": "SessionStart", "hook_event": "SessionStart", "output": "", "stdout": "",
        "stderr": stderr, "exit_code": 2, "outcome": "error"}}));
    s.replay_done();
    s.lines()
}

struct Stage {
    cx: HeadlessAppContext,
    handle: AnyWindowHandle,
    view: Entity<TranscriptView>,
}

impl Stage {
    fn open(theme: ThemeName, lines: &[EventLine]) -> Stage {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(theme, cx);
        });
        probe::enable();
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
                            // The reason's text block is probed: where it is.
                            v.set_a11y_always(true, cx);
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

    /// Opens (or closes) the failed hook's reason.
    fn toggle(&mut self) {
        let view = self.view.clone();
        self.cx.update(|cx| {
            view.update(cx, |v, cx| {
                let keys: Vec<String> = v
                    .transcript()
                    .rows
                    .iter()
                    .filter_map(|r| match r {
                        Row::System(s) if matches!(s.pill, Pill::HookFailure { .. }) => {
                            Some(format!("pill:{}", s.uuid))
                        }
                        _ => None,
                    })
                    .collect();
                assert_eq!(keys.len(), 1, "one failed hook");
                v.toggle(keys[0].clone(), cx);
            })
        });
        self.draw();
    }

    /// Where the failed hook's pill row is drawn.
    fn pill(&mut self) -> Bounds<Pixels> {
        let found = self
            .cx
            .update_window(self.handle, |_, window, _| {
                probe::all(window)
                    .into_iter()
                    // The opened reason scroller shares the pill ID prefix.
                    .filter(|s| s.role() == Some(gpui_kit::Role::Button))
                    .filter(|s| s.path.last().is_some_and(|l| l.starts_with("pill-")))
                    .filter_map(|s| s.bounds)
                    .collect::<Vec<_>>()
            })
            .expect("the window");
        assert_eq!(found.len(), 1, "one pill drawn: {found:?}");
        found[0]
    }

    /// The first column with ink on each of the reason's first `lines`
    /// lines, in px from the reason box's left edge. The box is found
    /// below the pill as the first row off the window's background (its
    /// top border) and that row's first column off it (its left border);
    /// its text starts inside the 1 px border and 8 px padding, and ink
    /// is a pixel off the box's own background (read in that padding) by
    /// a third of the text's own contrast.
    fn ink_starts(&mut self, lines: usize) -> Vec<Option<f32>> {
        let pill = self.pill();
        let image = self.cx.capture_screenshot(self.handle).expect("a frame");
        let (width, height) = (image.width() as usize, image.height() as usize);
        let scale = width / WINDOW.0 as usize;
        assert_eq!(scale * WINDOW.0 as usize, width, "a whole scale");
        let raw = image.into_raw();
        let pixel = |x: usize, y: usize| {
            let i = (y * width + x) * 4;
            [raw[i], raw[i + 1], raw[i + 2]]
        };
        let diff = |p: [u8; 3], bg: [u8; 3]| -> u32 {
            p.iter().zip(bg).map(|(a, b)| a.abs_diff(b) as u32).sum()
        };
        let off = |p: [u8; 3], bg: [u8; 3], by: u32| diff(p, bg) > by;
        let dev = |v: Pixels| (f32::from(v) * scale as f32).round() as usize;
        let col = dev(pill.left() + px(30.));
        let below = dev(pill.bottom()) + 1;
        let window_bg = pixel(col, below);
        let top = (below..height)
            .find(|&y| off(pixel(col, y), window_bg, 12))
            .expect("the reason box's top border");
        let text_top = top + 9 * scale;
        let row = text_top - 1;
        let left = (0..width)
            .find(|&x| off(pixel(x, row), window_bg, 12))
            .expect("the reason box's left border");
        let right = (left..width)
            .rev()
            .find(|&x| off(pixel(x, row), window_bg, 12))
            .expect("the reason box's right border");
        let bg = pixel(left + 4 * scale, row);
        let leading = LEADING as usize * scale;
        let (xs, ys) = (
            left + 2 * scale..right - 2 * scale,
            text_top..text_top + lines * leading,
        );
        // Ink: a third of the way from the box's background to the text's
        // colour (red-200 on the light theme's pale red is faint).
        let full = ys
            .clone()
            .flat_map(|y| xs.clone().map(move |x| (x, y)))
            .map(|(x, y)| diff(pixel(x, y), bg))
            .max()
            .unwrap_or(0);
        assert!(full >= 30, "text in the reason box: {full}");
        (0..lines)
            .map(|line| {
                let rows = text_top + line * leading..text_top + (line + 1) * leading;
                xs.clone()
                    .find(|&x| rows.clone().any(|y| off(pixel(x, y), bg, full / 3)))
                    .map(|x| (x - left) as f32 / scale as f32)
            })
            .collect()
    }
}

/// The second line's "x" (after a tab) starts where the third's (after
/// eight spaces) does, a stop right of the first's: within a device
/// pixel. CoreText's own stop would put it 28 px right of the first; the
/// tab's pieces painted at the line's start, on the first.
fn sets_the_tab_at_chromium_s_stop(theme: ThemeName) {
    let mut stage = Stage::open(theme, &failed_hook("x\n\tx\n        x"));
    for state in ["closed", "opened"] {
        let ink = stage.ink_starts(3);
        let [Some(first), Some(tab), Some(spaces)] = ink[..] else {
            panic!("{theme:?} {state}: ink on each line: {ink:?}");
        };
        assert!(
            (tab - spaces).abs() <= 0.5,
            "{theme:?} {state}: after the tab at {tab}, after 8 spaces at {spaces}"
        );
        assert!(
            (tab - first - STOP).abs() <= 0.5,
            "{theme:?} {state}: after the tab {} px right of the first line, not {STOP}",
            tab - first
        );
        stage.toggle();
    }
}

#[test]
fn a_failed_hook_s_reason_paints_its_tab_at_chromium_s_stop() {
    if !metal() {
        return;
    }
    sets_the_tab_at_chromium_s_stop(ThemeName::Dark);
    sets_the_tab_at_chromium_s_stop(ThemeName::Light);
}
