//! U05z7: ink KaTeX draws past an inline formula's box is drawn whole. The
//! line holds only the box, and the raster paints past it, over the lines
//! around it, as KaTeX's spans do; nothing may clip it, not the formula's
//! own element, not the paragraph or the row around it. A display block
//! clips it at its edge (U05z7b): the browser's `.katex-display` has
//! `overflow-y: hidden`, and the block is Chromium's line (the struts on
//! it) and its padding.
//!
//! The formulas are 2 em rules with an empty box (`\smash` zeroes it,
//! KaTeX's `smash.js`): one reaching up from its baseline over the
//! paragraph above, one hanging down over the one below, inline and as
//! display math, where they reach far past the block's padding. A rule is
//! solid, so its middle column is the text color all the way. The frames
//! are read pixel by pixel from gpui's headless Metal renderer (no window
//! on screen), as `outer_ring_pixels.rs` reads its rings.
//!
//! Skipped without Metal.

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_a11y::probe;
use claudius_chat::TranscriptView;
use claudius_chat::fixture::{DEMO_START_MS, FixtureTranscripts};
use claudius_chat::math::KATEX_SCALE;
use claudius_chat::script;
use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, Pixels, WindowBounds,
    WindowOptions, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
use gpui_kit::component::ActiveTheme as _;

const WINDOW: (f32, f32) = (900., 900.);

/// Logical px per em of the math font: KaTeX's 1.21 of the 14 px text.
const EM: f32 = 14. * KATEX_SCALE;

/// `.katex-display`'s `padding: 0.25em 0`, of the 14 px text.
const PAD: f32 = 14. * 0.25;

/// A 2 em rule above the baseline and one below it, both with a 0 / 0 box.
const UP: &str = r"\smash{\rule{0.5em}{2em}}";
const DOWN: &str = r"\smash[b]{\rule[-2em]{0.5em}{2em}}";

/// A 2 em rule reaching left of a 0-wide box and one reaching right (U05z7a).
const LEFT: &str = r"\mathllap{\rule{2em}{0.5em}}";
const RIGHT: &str = r"\mathrlap{\rule{2em}{0.5em}}";

/// Drawn once the images have decoded: a rule with no ink past its box.
const READY: &str = r"\rule{0.5em}{1em}";

fn reply() -> String {
    let gap = "\u{00a0}".repeat(12);
    format!(
        "A paragraph above the rules, a line of plain text.\n\n\
         Ready $${READY}$$, up $${UP}$$ and down $${DOWN}$$ in one line.\n\n\
         A paragraph below the rules.\n\n\
         {gap}$${LEFT}$${gap}$${RIGHT}$${gap}.\n\n\
         $$\n{UP}\n$$\n\n\
         Between the display blocks.\n\n\
         $$\n{DOWN}\n$$\n\n\
         After the display blocks."
    )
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

/// One frame: RGBA, row by row.
struct Frame {
    raw: Vec<u8>,
    width: usize,
    scale: f32,
}

impl Frame {
    /// The pixel at a window position (the middle of that window pixel).
    fn at(&self, x: f32, y: f32) -> [u8; 3] {
        let p = |v: f32| ((v + 0.5) * self.scale) as usize;
        let i = (p(y) * self.width + p(x)) * 4;
        [self.raw[i], self.raw[i + 1], self.raw[i + 2]]
    }
}

struct Stage {
    cx: HeadlessAppContext,
    handle: AnyWindowHandle,
    /// The text color, which the rules are drawn in.
    ink: [u8; 3],
}

impl Stage {
    fn open() -> Stage {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        let ink = cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(ThemeName::Light, cx);
            let c = gpui::Rgba::from(cx.theme().foreground);
            let byte = |v: f32| (v * 255.).round() as u8;
            [byte(c.r), byte(c.g), byte(c.b)]
        });
        probe::enable();
        let src = FixtureTranscripts::new();
        src.insert("s", &script::turn("s", DEMO_START_MS, "q", &reply()));
        let source: Arc<dyn claudius_chat::TranscriptSource> = Arc::new(src);
        let (handle, _): (AnyWindowHandle, Entity<TranscriptView>) = cx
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
                            let mut v = TranscriptView::new(source, "s", ThemeName::Light, cx);
                            v.set_now(DEMO_START_MS + 3_600_000.0, cx);
                            v
                        })
                    },
                )
            })
            .expect("the window");
        let mut stage = Stage { cx, handle, ink };
        // The formula images decode on the background threads: draw until
        // the plain rule shows, then twice more.
        let start = Instant::now();
        loop {
            stage.draw();
            if let [ready] = stage.find("math-inline-", READY)[..] {
                let (x, y) = mid(ready);
                let f = stage.frame();
                if stage.is_ink(&f, x, y) {
                    break;
                }
            }
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "the formulas never drew"
            );
            std::thread::sleep(Duration::from_millis(25));
        }
        stage.draw();
        stage.draw();
        stage
    }

    fn draw(&mut self) {
        for _ in 0..3 {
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

    fn frame(&mut self) -> Frame {
        let image = self.cx.capture_screenshot(self.handle).expect("a frame");
        let width = image.width() as usize;
        Frame {
            raw: image.into_raw(),
            width,
            scale: width as f32 / WINDOW.0,
        }
    }

    /// Where the formula `tex` drawn as `id_prefix` (`math-inline-`,
    /// `math-block-`) is: the probe's node, the element's bounds.
    fn bounds(&mut self, id_prefix: &str, tex: &str) -> Bounds<Pixels> {
        let found = self.find(id_prefix, tex);
        assert_eq!(found.len(), 1, "one {id_prefix}{tex:?}: {found:?}");
        found[0]
    }

    fn find(&mut self, id_prefix: &str, tex: &str) -> Vec<Bounds<Pixels>> {
        self.cx
            .update_window(self.handle, |_, window, _| {
                probe::all(window)
                    .into_iter()
                    .filter(|s| s.path.last().is_some_and(|id| id.starts_with(id_prefix)))
                    .filter(|s| s.name() == Some(tex))
                    .filter_map(|s| s.bounds)
                    .collect()
            })
            .expect("the window")
    }

    /// The text color, within what antialiasing and the renderer's color
    /// conversion leave of it in the middle of a solid rule.
    fn is_ink(&self, f: &Frame, x: f32, y: f32) -> bool {
        f.at(x, y)
            .iter()
            .zip(self.ink)
            .all(|(a, b)| a.abs_diff(b) <= 8)
    }
}

fn mid(b: Bounds<Pixels>) -> (f32, f32) {
    let c = b.center();
    (f32::from(c.x), f32::from(c.y))
}

/// The rule's middle column `x`, from its baseline `y` up (`up`) or down,
/// at a quarter, a half, and seven eighths of its 2 em: every one is ink.
fn rule_is_drawn(stage: &Stage, f: &Frame, what: &str, x: f32, y: f32, up: bool) {
    let dir = if up { -1. } else { 1. };
    let missing: Vec<f32> = [0.25, 1.0, 1.75]
        .into_iter()
        .filter(|em| !stage.is_ink(f, x, y + dir * em * EM))
        .collect();
    assert!(
        missing.is_empty(),
        "{what}: no ink {missing:?} em {} its baseline at ({x}, {y}): {:?}",
        if up { "above" } else { "below" },
        missing
            .iter()
            .map(|em| f.at(x, y + dir * em * EM))
            .collect::<Vec<_>>()
    );
}

/// Inline: the box is the 1 px floor at the baseline (the line holds no
/// more), and the rules reach 2 em past it, over the paragraphs above and
/// below.
#[test]
fn inline_ink_past_the_box_is_drawn_whole() {
    if !metal() {
        return;
    }
    let mut stage = Stage::open();
    let f = stage.frame();
    for (tex, up) in [(UP, true), (DOWN, false)] {
        let b = stage.bounds("math-inline-", tex);
        assert!(
            f32::from(b.size.height) <= 1.,
            "{tex}: the line holds a 0 / 0 box, not the rule: {b:?}"
        );
        // The box's top is the baseline (no height above it).
        let x = f32::from(b.origin.x) + 0.25 * EM;
        rule_is_drawn(&stage, &f, tex, x, f32::from(b.origin.y), up);
    }
}

/// Display (U05z7b): the block is Chromium's line, KaTeX_Main's strut (15
/// px above the baseline and 5.3125 below at 16.94 px per em: the 0 / 0
/// box adds nothing), and its padding. The rules are drawn up to the
/// block's edge and cut there, as `overflow-y: hidden` cuts them; until
/// U05z7b they were drawn whole.
#[test]
fn display_ink_past_the_block_is_clipped() {
    if !metal() {
        return;
    }
    let mut stage = Stage::open();
    let f = stage.frame();
    for (tex, up) in [(UP, true), (DOWN, false)] {
        let b = stage.bounds("math-block-", tex);
        let h = f32::from(b.size.height);
        assert!(
            (h - (20.3125 + 2. * PAD)).abs() <= 1.,
            "{tex}: the block is the strut and its padding: {b:?}"
        );
        // Centered; the baseline is the strut's, under the padding.
        let (x, _) = mid(b);
        let y = f32::from(b.origin.y) + PAD + 15.;
        let dir = if up { -1. } else { 1. };
        assert!(stage.is_ink(&f, x, y + dir * 3.), "{tex}: by its baseline");
        // The block's edge the rule reaches past, and just inside it.
        let edge = f32::from(if up { b.origin.y } else { b.bottom() });
        assert!(
            stage.is_ink(&f, x, edge - dir * 2.),
            "{tex}: inside the edge"
        );
        let past: Vec<f32> = [2., 6., 12.]
            .into_iter()
            .filter(|d| stage.is_ink(&f, x, edge + dir * d))
            .collect();
        assert!(
            past.is_empty(),
            "{tex}: ink {past:?} px past the block's edge at ({x}, {edge})"
        );
    }
}

/// U05z7a: inline `\mathllap` and `\mathrlap` keep their 1 px box floor and
/// paint their 2 em rules unclipped to the left and right of that box.
#[test]
fn inline_horizontal_ink_past_the_box_is_drawn_whole() {
    if !metal() {
        return;
    }
    let mut stage = Stage::open();
    let f = stage.frame();
    for (tex, left) in [(LEFT, true), (RIGHT, false)] {
        let b = stage.bounds("math-inline-", tex);
        assert!(
            f32::from(b.size.width) <= 1.,
            "{tex}: the line holds a 0-wide box (1 px floor), not the rule: {b:?}"
        );
        let dir = if left { -1. } else { 1. };
        let x0 = f32::from(b.origin.x);
        let (_, y) = mid(b);
        let missing: Vec<f32> = [0.25, 1.0, 1.75]
            .into_iter()
            .filter(|em| !stage.is_ink(&f, x0 + dir * em * EM, y))
            .collect();
        assert!(
            missing.is_empty(),
            "{tex}: no ink {missing:?} em {} of ({x0}, {y}): {:?}",
            if left { "left" } else { "right" },
            missing
                .iter()
                .map(|em| f.at(x0 + dir * em * EM, y))
                .collect::<Vec<_>>()
        );
        // The opposite side is page background, not ink.
        assert!(
            !stage.is_ink(&f, x0 - dir * 0.5 * EM, y),
            "{tex}: unexpected ink on opposite side"
        );
    }
}
