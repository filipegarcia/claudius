//! U21c2j: the transcript's three `scroll-thin` boxes draw the
//! stylesheet's scrollbar thumb (app/globals.css:231-239) while they
//! scroll: the plan preview and the drafted report (`max-h-96
//! overflow-y-auto scroll-thin`, ToolCall.tsx:403, :413) and the opened
//! hook reason (`max-h-60 overflow-auto scroll-thin`, SystemPill.tsx:330).
//!
//! The frames are read pixel by pixel from gpui's headless Metal renderer
//! (no window on screen), as `outer_ring_pixels.rs` reads its rings. The
//! thumb is the only thing in these frames that is 8 px wide, taller than
//! it is wide, and `var(--border)` all over: the test finds it by that,
//! and then checks where it stands, how long it is and that the wheel
//! moves it down its track to the box's other end.
//!
//! Skipped without Metal.

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_chat::fixture::{self, DEMO_START_MS, EventLine};
use claudius_chat::rows::{AssistantBlock, Pill, Row};
use claudius_chat::script::Script;
use claudius_chat::view::{
    COMPACT_BODY_MAX_H, HOOK_REASON_MAX_H, PREVIEW_MAX_H, REMINDER_BODY_MAX_H,
};
use claudius_chat::{TranscriptChange, TranscriptSource, TranscriptView};
use claudius_client::state::ChatState;
use claudius_gpui_theme::thin_scroll::THIN_PX;
use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, Modifiers, PlatformInput,
    ScrollDelta, ScrollEvent, ScrollSource, TouchPhase, WindowBounds, WindowOptions, point, px,
    size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
use gpui_kit::component::ActiveTheme as _;
use serde_json::json;

const WINDOW: (f32, f32) = (900., 700.);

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

/// A thumb found in a frame, in window px.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Thumb {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
}

impl Thumb {
    fn bottom(&self) -> f32 {
        self.top + self.height
    }
}

/// One frame: RGBA, row by row.
struct Frame {
    raw: Vec<u8>,
    width: usize,
    height: usize,
    scale: usize,
}

impl Frame {
    fn is(&self, x: usize, y: usize, colour: [u8; 3]) -> bool {
        let i = (y * self.width + x) * 4;
        self.raw[i..i + 3]
            .iter()
            .zip(colour)
            .all(|(a, b)| a.abs_diff(b) <= 3)
    }

    /// Every block of `colour` that is exactly [`THIN_PX`] wide along its
    /// middle rows and taller than that: the columns are found on each
    /// image row as runs of the colour of that width, and rows with the
    /// same run are joined. (The thumb's rounded ends are narrower on
    /// their first and last rows: the block found is the thumb less those
    /// rows, within 4 px at each end.)
    ///
    /// `joined`: the thumb stands against a 1 px border of its own colour
    /// (`var(--border)` both), so its rows run one pixel further.
    fn thumbs(&self, colour: [u8; 3], joined: bool) -> Vec<Thumb> {
        let wide = THIN_PX as usize * self.scale;
        let run = wide + if joined { self.scale } else { 0 };
        let mut open: Vec<(usize, usize, usize)> = Vec::new(); // x, first row, last row
        let mut found = Vec::new();
        for y in 0..self.height {
            let mut x = 0;
            let mut runs = Vec::new();
            while x < self.width {
                if !self.is(x, y, colour) {
                    x += 1;
                    continue;
                }
                let start = x;
                while x < self.width && self.is(x, y, colour) {
                    x += 1;
                }
                if x - start == run {
                    runs.push(start);
                }
            }
            let mut still = Vec::new();
            for (x, first, last) in open.drain(..) {
                if runs.contains(&x) {
                    still.push((x, first, y));
                } else {
                    found.push((x, first, last));
                }
            }
            for x in runs {
                if !still.iter().any(|(sx, _, _)| *sx == x) {
                    still.push((x, y, y));
                }
            }
            open = still;
        }
        found.extend(open);
        let s = self.scale as f32;
        found
            .into_iter()
            .filter(|(_, first, last)| last - first + 1 > wide)
            .map(|(x, first, last)| Thumb {
                left: x as f32 / s,
                top: first as f32 / s,
                width: wide as f32 / s,
                height: (last - first + 1) as f32 / s,
            })
            .collect()
    }
}

struct Stage {
    cx: HeadlessAppContext,
    handle: AnyWindowHandle,
    view: Entity<TranscriptView>,
    thumb: [u8; 3],
    /// The box's border is the thumb's colour ([`Frame::thumbs`]).
    joined: bool,
}

impl Stage {
    fn open(theme: ThemeName, lines: &[EventLine]) -> Stage {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        let thumb = cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(theme, cx);
            let c = gpui::Rgba::from(cx.theme().scrollbar_thumb);
            let byte = |v: f32| (v * 255.).round() as u8;
            assert_eq!(c.a, 1., "an opaque thumb");
            [byte(c.r), byte(c.g), byte(c.b)]
        });
        // `var(--border)`, the stylesheet's thumb.
        let [r, g, b, _] = claudius_theme::Theme::of(theme).palette.border.to_rgba8();
        assert_eq!(thumb, [r, g, b]);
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
        let mut stage = Stage {
            cx,
            handle,
            view,
            thumb,
            joined: false,
        };
        stage.draw();
        stage
    }

    fn draw(&mut self) {
        // Markdown parses (some in the background) and the list measures.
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

    /// Opens every tool card, every failed hook's reason, every compaction
    /// summary and every system reminder.
    fn open_all(&mut self) {
        let view = self.view.clone();
        self.cx.update(|cx| {
            view.update(cx, |v, cx| {
                let mut keys = Vec::new();
                for r in &v.transcript().rows {
                    match r {
                        Row::Assistant(a) => {
                            for b in &a.blocks {
                                if let AssistantBlock::Tool(t) = b {
                                    keys.push(t.card.key().to_owned());
                                }
                            }
                        }
                        Row::System(s)
                            if matches!(
                                s.pill,
                                Pill::HookFailure { .. }
                                    | Pill::Compaction { .. }
                                    | Pill::Reminder { .. }
                            ) =>
                        {
                            keys.push(format!("pill:{}", s.uuid));
                        }
                        _ => {}
                    }
                }
                assert!(!keys.is_empty(), "something to open");
                for k in keys {
                    v.toggle(k, cx);
                }
            })
        });
        self.draw();
    }

    fn frame(&mut self) -> Frame {
        let image = self.cx.capture_screenshot(self.handle).expect("a frame");
        let (width, height) = (image.width() as usize, image.height() as usize);
        let frame = Frame {
            raw: image.into_raw(),
            width,
            height,
            scale: width / WINDOW.0 as usize,
        };
        assert_eq!(frame.scale * WINDOW.0 as usize, width, "a whole scale");
        frame
    }

    /// The thumbs in the frame drawn now.
    fn thumbs(&mut self) -> Vec<Thumb> {
        let (thumb, joined) = (self.thumb, self.joined);
        self.frame().thumbs(thumb, joined)
    }

    /// The pixel in the first column right of `thumb`, and the one two
    /// columns further, both half way down it.
    fn right_of(&mut self, thumb: Thumb) -> ([u8; 3], [u8; 3]) {
        let frame = self.frame();
        let y = ((thumb.top + thumb.height / 2.) * frame.scale as f32) as usize;
        let x = ((thumb.left + thumb.width) * frame.scale as f32) as usize;
        let at = |x: usize| {
            let i = (y * frame.width + x) * 4;
            [frame.raw[i], frame.raw[i + 1], frame.raw[i + 2]]
        };
        (at(x), at(x + 2 * frame.scale))
    }

    /// A wheel turn of `dy` px with the pointer `left` px left of `thumb`.
    fn wheel(&mut self, thumb: Thumb, dy: f32) {
        let at = point(px(thumb.left - 60.), px(thumb.top + thumb.height / 2.));
        self.cx
            .update_window(self.handle, |_, window, cx| {
                window.dispatch_event(
                    PlatformInput::Scroll(ScrollEvent {
                        position: at,
                        delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                        modifiers: Modifiers::default(),
                        touch_phase: TouchPhase::Moved,
                        source: ScrollSource::Pointer,
                    }),
                    cx,
                );
            })
            .expect("the window");
        self.draw();
    }
}

fn paragraph() -> String {
    "The settings loader reads three files and merges them in order, so a later file wins. "
        .repeat(6)
}

fn plan_turn(plan: &str) -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready();
    s.user("Plan how to split the settings loader.");
    s.tool("msg_1", "toolu_plan", "ExitPlanMode", json!({"plan": plan}));
    s.tool_result("toolu_plan", "User approved the plan.", false);
    s.replay_done();
    s.lines()
}

fn feedback_turn(details: &str) -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready();
    s.tool(
        "msg_1",
        "toolu_fb",
        "SendFeedback",
        json!({"title": "Settings", "details": details}),
    );
    s.replay_done();
    s.lines()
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

/// What the box of a scene must draw, in both themes: no thumb while its
/// content fits (`short`); with the long content one thumb, [`THIN_PX`]
/// wide and shorter than its `track` (the box's height inside its
/// border), standing at the track's top; after a long wheel turn the same
/// thumb at the track's bottom; and back.
///
/// `bordered`: the box has a 1 px border, and the thumb stands inside it:
/// the pixel right of the thumb is the border's, not what is drawn
/// outside the box.
fn draws_its_thumb(short: &[EventLine], long: &[EventLine], track: f32, bordered: bool) {
    draws_a_thumb(short, long, track, bordered, false)
}

/// [`draws_its_thumb`]; `joined`: the box's border is `var(--border)`,
/// the thumb's own colour, so the two are one block of colour.
fn draws_a_thumb(
    short: &[EventLine],
    long: &[EventLine],
    track: f32,
    bordered: bool,
    joined: bool,
) {
    if !metal() {
        return;
    }
    for theme in [ThemeName::Dark, ThemeName::Light] {
        let mut stage = Stage::open(theme, short);
        stage.open_all();
        assert_eq!(stage.thumbs(), [], "{theme:?}: nothing to scroll");

        let mut stage = Stage::open(theme, long);
        stage.joined = joined;
        assert_eq!(stage.thumbs(), [], "{theme:?}: closed");
        stage.open_all();
        let thumbs = stage.thumbs();
        assert_eq!(thumbs.len(), 1, "{theme:?}: one thumb: {thumbs:?}");
        let top = thumbs[0];
        assert_eq!(top.width, THIN_PX);
        if bordered {
            let (edge, outside) = stage.right_of(top);
            assert_ne!(edge, outside, "{theme:?}: the border right of {top:?}");
        }
        // The rounded ends hide up to 4 px of its length at each end.
        assert!(
            top.height >= THIN_PX && top.height < track * 0.9,
            "{theme:?}: {top:?} on a {track} px track"
        );

        stage.wheel(top, -100_000.);
        let thumbs = stage.thumbs();
        assert_eq!(thumbs.len(), 1, "{theme:?}: scrolled: {thumbs:?}");
        let end = thumbs[0];
        assert_eq!((end.left, end.width), (top.left, top.width));
        // (Its length is the same to a device pixel at each end: they
        // land on half pixels and their first row blends with the box.)
        assert!(
            (end.height - top.height).abs() <= 1.,
            "{theme:?}: {top:?} then {end:?}"
        );
        // From the track's top to its bottom, less the hidden ends.
        let travelled = end.bottom() - top.top;
        let hidden = track - travelled;
        assert!(
            // (And the device pixel each end's first row can blend away.)
            (4. ..=9.).contains(&hidden),
            "{theme:?}: from {top:?} to {end:?} on a {track} px track"
        );
        stage.wheel(end, 100_000.);
        assert_eq!(stage.thumbs(), [top], "{theme:?}: and back");
    }
}

#[test]
fn the_plan_preview_draws_its_thumb() {
    let long = vec![paragraph(); 4].join("\n\n");
    draws_its_thumb(
        &plan_turn("Split the loader."),
        &plan_turn(&long),
        PREVIEW_MAX_H,
        false,
    );
}

#[test]
fn the_drafted_report_draws_its_thumb() {
    let long = vec![paragraph(); 5].join("\n\n");
    draws_its_thumb(
        &feedback_turn("The slider jumps."),
        &feedback_turn(&long),
        PREVIEW_MAX_H,
        false,
    );
}

#[test]
fn the_opened_hook_reason_draws_its_thumb() {
    let forty: Vec<String> = (1..=40).map(|i| format!("line {i} of the trace")).collect();
    // Inside its 1 px border.
    draws_its_thumb(
        &failed_hook(&forty[..5].join("\n")),
        &failed_hook(&forty.join("\n")),
        HOOK_REASON_MAX_H - 2.,
        true,
    );
}

// ---- U21c2k: the boxes that scrolled bare -----------------------------

fn bash_turn(output: &str) -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready();
    s.user("Run it.");
    s.tool("msg_1", "toolu_1", "Bash", json!({"command": "seq"}));
    s.tool_result("toolu_1", output, false);
    s.replay_done();
    s.lines()
}

fn numbered(n: usize) -> String {
    let lines: Vec<String> = (1..=n).map(|i| format!("line {i}")).collect();
    lines.join("\n")
}

/// ToolCall.tsx:455: `max-h-80 overflow-auto scroll-thin`, no border.
#[test]
fn a_tall_tool_result_draws_its_thumb() {
    draws_its_thumb(&bash_turn("done"), &bash_turn(&numbered(60)), 320., false);
}

fn compaction_turn(summary: &str) -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready();
    s.user("Carry on.");
    s.text("msg_1", "Carrying on.");
    s.result();
    // (Nothing after it: the transcript fits the window, so the wheel
    // has only the box to scroll.)
    s.compact_summary(summary);
    s.replay_done();
    s.lines()
}

/// SystemPill.tsx:431: `max-h-80 overflow-auto scroll-thin`, inside its
/// 1 px border.
#[test]
fn the_opened_compaction_summary_draws_its_thumb() {
    let long = vec![paragraph(); 6].join("\n\n");
    draws_a_thumb(
        &compaction_turn("Ported the loader."),
        &compaction_turn(&long),
        COMPACT_BODY_MAX_H - 2.,
        true,
        true,
    );
}

fn reminder_turn(body: &str) -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready();
    s.user(&format!(
        "<system-reminder>\n{body}\n</system-reminder>\nCarry on."
    ));
    s.text("msg_1", "Carrying on.");
    s.result();
    s.replay_done();
    s.lines()
}

/// SystemPill.tsx:290: `max-h-60 overflow-auto scroll-thin`, inside its
/// 1 px border.
#[test]
fn the_opened_reminder_draws_its_thumb() {
    let long = vec![paragraph(); 6].join("\n\n");
    draws_a_thumb(
        &reminder_turn("The to-do list is empty."),
        &reminder_turn(&long),
        REMINDER_BODY_MAX_H - 2.,
        true,
        true,
    );
}
