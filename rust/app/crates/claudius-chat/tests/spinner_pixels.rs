//! U27a1: the working row's `Loader2` turns on screen (`animate-spin`,
//! MessageList.tsx:815), on the window's one clock, and holds
//! still under reduced motion (`globals.css`). U27a1a: so does a streaming
//! reply's header dot fade and come back (`animate-pulse`,
//! AssistantMessage.tsx:96), at its phase. Read pixel by pixel from
//! gpui's headless Metal renderer (no window on screen), on the test
//! dispatcher's clock, in the manner of `tests/focus_pixels.rs`. Skipped
//! without Metal.

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_chat::fixture::DEMO_START_MS;
use claudius_chat::{TranscriptChange, TranscriptSource, TranscriptView};
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::state::ChatState;
use claudius_client::{DisplayBlock, DisplayMessage, Role};
use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use futures::channel::oneshot;
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, HeadlessAppContext, WindowBounds, WindowOptions, px,
    size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

const WINDOW: (f32, f32) = (700., 300.);

struct Source(Mutex<ChatState>);

impl TranscriptSource for Source {
    fn read(&self, _: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        f(&self.0.lock().unwrap());
        true
    }

    fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
        unbounded().1
    }

    fn fetch(&self, _: FetchRequest) -> Option<oneshot::Receiver<FetchOutcome>> {
        None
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

/// A prompt, and the turn it started still running: the working row
/// under it.
fn running() -> ChatState {
    let mut s = ChatState::new("s");
    let mut m = DisplayMessage::new("u1", Role::User, vec![DisplayBlock::text("Run the tests.")]);
    m.created_at = Some(DEMO_START_MS);
    s.messages = vec![Arc::new(m)];
    s.pending = true;
    s
}

/// A prompt, and its reply streaming with no working row under it, so
/// the header's dot is the only animation.
fn streaming() -> ChatState {
    let mut s = running();
    let mut m = DisplayMessage::new("a1", Role::Assistant, vec![DisplayBlock::text("Running.")]);
    m.streaming = Some(true);
    s.messages.push(Arc::new(m));
    s.pending = false;
    s
}

struct Stage {
    cx: HeadlessAppContext,
    handle: AnyWindowHandle,
}

impl Stage {
    fn open(state: ChatState) -> Stage {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(ThemeName::Dark, cx);
        });
        let source: Arc<dyn TranscriptSource> = Arc::new(Source(Mutex::new(state)));
        let (handle, _) = cx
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
                            let mut v = TranscriptView::new(source, "s", ThemeName::Dark, cx);
                            // The same tip each run.
                            v.set_tip_rng(Box::new(|| 0.));
                            v
                        })
                    },
                )
            })
            .expect("the window");
        let mut stage = Stage { cx, handle };
        stage.draw();
        stage
    }

    fn draw(&mut self) {
        for _ in 0..4 {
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

    /// `ms` later on the test clock, without a draw (GF836): what moves is
    /// changed in the finished picture.
    fn later(&mut self, ms: u64) {
        let draws = self.draws();
        self.cx
            .background_executor
            .advance_clock(Duration::from_millis(ms));
        self.cx.run_until_parked();
        assert_eq!(self.draws(), draws, "nothing is drawn");
    }

    fn draws(&mut self) -> usize {
        self.cx
            .update_window(self.handle, |_, window, _| window.frames_drawn())
            .expect("the window")
    }

    fn frame(&mut self) -> (Vec<u8>, usize) {
        let image = self.cx.capture_screenshot(self.handle).expect("a frame");
        let width = image.width() as usize;
        (image.into_raw(), width)
    }
}

/// The box, in window pixels, around every pixel that differs between two
/// frames: `None` when they are the same.
fn changed(a: &(Vec<u8>, usize), b: &(Vec<u8>, usize)) -> Option<Bounds<f32>> {
    assert_eq!(a.1, b.1);
    let width = a.1;
    let scale = width as f32 / WINDOW.0;
    let (mut lo, mut hi) = ((usize::MAX, usize::MAX), (0, 0));
    for (i, (pa, pb)) in a.0.chunks(4).zip(b.0.chunks(4)).enumerate() {
        if pa.iter().zip(pb).any(|(x, y)| x.abs_diff(*y) > 3) {
            let (x, y) = (i % width, i / width);
            lo = (lo.0.min(x), lo.1.min(y));
            hi = (hi.0.max(x), hi.1.max(y));
        }
    }
    (hi.0 >= lo.0 && lo.0 != usize::MAX).then(|| Bounds {
        origin: gpui::point(lo.0 as f32 / scale, lo.1 as f32 / scale),
        size: gpui::size(
            (hi.0 - lo.0 + 1) as f32 / scale,
            (hi.1 - lo.1 + 1) as f32 / scale,
        ),
    })
}

#[test]
fn the_working_rows_spinner_turns_and_reduced_motion_holds_it() {
    if !metal() {
        return;
    }
    let mut stage = Stage::open(running());
    let start = stage.frame();
    // A quarter of its 1 s turn later, the spinner has turned, and nothing
    // else moved: what changed fits in its 14 px box (`h-3.5 w-3.5`).
    stage.later(250);
    let turned = stage.frame();
    let at = changed(&start, &turned).expect("the spinner turned");
    assert!(
        at.size.width <= 14. && at.size.height <= 14.,
        "only the spinner moved: {at:?}"
    );
    // On again: a different place in its turn.
    stage.later(330);
    let on = stage.frame();
    assert!(changed(&turned, &on).is_some(), "it keeps turning");
    // Reduced motion stills it where it starts, and it stays there.
    stage.cx.update(|cx| cx.set_reduce_motion(true));
    stage.draw();
    let still = stage.frame();
    assert_eq!(changed(&start, &still), None, "still at its start");
    stage.later(250);
    assert_eq!(changed(&still, &stage.frame()), None, "and stays still");
}

/// A pixel's distance from another: the largest channel difference.
fn dist(a: [u8; 4], b: [u8; 4]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(y))
        .max()
        .unwrap_or(0) as f32
}

/// The pixel at `(x, y)` in window points.
fn pixel(f: &(Vec<u8>, usize), x: f32, y: f32) -> [u8; 4] {
    let scale = f.1 as f32 / WINDOW.0;
    let (px, py) = ((x * scale) as usize, (y * scale) as usize);
    let i = (py * f.1 + px) * 4;
    [f.0[i], f.0[i + 1], f.0[i + 2], f.0[i + 3]]
}

#[test]
fn a_streaming_replys_dot_fades_at_its_phase_and_reduced_motion_holds_it() {
    if !metal() {
        return;
    }
    let mut stage = Stage::open(streaming());
    let start = stage.frame();
    // Half its 2 s cycle on (`animate-pulse`: opacity 1 -> 0.5 -> 1), the
    // dot has faded, and nothing else moved: what changed is its 6 px.
    stage.later(500);
    let quarter = stage.frame();
    stage.later(500);
    let half = stage.frame();
    let at = changed(&start, &half).expect("the dot faded");
    assert!(
        at.size.width <= 6. && at.size.height <= 6.,
        "only the dot changed: {at:?}"
    );
    let (cx, cy) = (
        at.origin.x + at.size.width / 2.,
        at.origin.y + at.size.height / 2.,
    );
    // Its center against the page a dot's width to its left.
    let bg = pixel(&start, at.origin.x - 6., cy);
    let full = dist(pixel(&start, cx, cy), bg);
    let q = dist(pixel(&quarter, cx, cy), bg) / full;
    let h = dist(pixel(&half, cx, cy), bg) / full;
    assert!(full > 40., "the dot stands out: {full}");
    // `pulse_opacity`: 0.75 at a quarter, 0.5 at the half.
    assert!((0.6..0.9).contains(&q), "a quarter in: {q}");
    assert!((0.35..0.65).contains(&h), "half way: {h}");
    // Coming back, then whole again at the end of its cycle.
    stage.later(500);
    let back = dist(pixel(&stage.frame(), cx, cy), bg) / full;
    assert!((0.6..0.9).contains(&back), "three quarters in: {back}");
    stage.later(500);
    assert_eq!(changed(&start, &stage.frame()), None, "a cycle later");
    // Half way again, reduced motion puts it back where it starts, and
    // it stays there.
    stage.later(1_000);
    assert!(changed(&half, &stage.frame()).is_none(), "the same phase");
    stage.cx.update(|cx| cx.set_reduce_motion(true));
    stage.draw();
    let still = stage.frame();
    assert_eq!(changed(&start, &still), None, "still at its start");
    stage.later(500);
    assert_eq!(changed(&still, &stage.frame()), None, "and stays still");
}
