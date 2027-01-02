//! U21c2z1: the `!` command output's thin scrollbar at the Bash box's
//! rounded bottom, read back pixel by pixel from gpui's headless Metal
//! renderer (no window on screen). Skipped without Metal.
//!
//! The output (`max-h-80 overflow-auto px-2 py-1.5 scroll-thin`,
//! UserMessage.tsx:372) is the last child of the box's `overflow-hidden
//! rounded-lg border` (:355-357), so its thumbs run into the box's bottom
//! corners. Chromium clips them with the box's padding-box curve (the 8 px
//! radius less the 1 px border, about the same centre). Measured on a
//! static page with the same CSS in playwright's headless shell
//! (`--hide-scrollbars` dropped, device scale 2):
//! - the vertical thumb at the end of its track, and the sideways one at
//!   either end, are their own 4 px box cut by that curve;
//! - the output starts under the header, so no thumb meets a top corner;
//! - with both scrollbars, the vertical thumb stops 8 px above the bottom
//!   and only the sideways one at its start meets a curve;
//! - when an outer scroller cuts the box (here the pinned prompt's
//!   `max-h-[20vh]`, MessageList.tsx:687), the thumb stays on its whole
//!   track and is cut square at the scroller's edge.
//!
//! Each check classes the device pixels of a region by where their centre
//! is, half a pixel from each edge: the thumb's colour inside both the
//! box's curve and the thumb's own 4 px box; the box's fill inside the
//! curve off the thumb (a pixel off: gpui snaps the thumb's edges to
//! device pixels); its border in the 1 px ring; the bubble behind it past
//! the outer curve. The fill, ring and bubble colours are read from the
//! frame where nothing else is drawn.

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::probe;
use claudius_chat::fixture::{self, DEMO_START_MS, EventLine};
use claudius_chat::rows::Row;
use claudius_chat::script::Script;
use claudius_chat::view::BASH_OUTPUT_MAX_H;
use claudius_chat::{TranscriptChange, TranscriptSource, TranscriptView};
use claudius_client::state::ChatState;
use claudius_gpui_theme::thin_scroll::{THIN_PX, THIN_RADIUS_PX};
use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, Modifiers, Pixels,
    PlatformInput, ScrollDelta, ScrollEvent, ScrollSource, TouchPhase, WindowBounds, WindowOptions,
    point, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
use gpui_kit::component::ActiveTheme as _;

const WINDOW: (f32, f32) = (900., 800.);
/// The box's `rounded-lg`.
const RADIUS: f32 = 8.;
/// The output's `text-[12px]` lines and its `py-1.5`.
const LEADING: f32 = 18.;
const PAD_Y: f32 = 6.;
/// The pinned prompt's `max-h-[20vh]`.
const PIN_VH: f32 = 0.2;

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

fn off(a: [u8; 3], b: [u8; 3]) -> u8 {
    a.iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(y))
        .max()
        .unwrap_or(0)
}

/// A rounded box's signed distance (window px, negative inside).
fn rrect_sdf((l, t, r, b): (f32, f32, f32, f32), rad: f32, x: f32, y: f32) -> f32 {
    let qx = x.clamp(l + rad, r - rad);
    let qy = y.clamp(t + rad, b - rad);
    let d = (x - qx).hypot(y - qy);
    if d > 0. {
        d - rad
    } else {
        -(x - l).min(r - x).min(y - t).min(b - y) - rad
    }
}

/// A captured frame, read at window positions.
struct Frame {
    raw: Vec<u8>,
    width: usize,
    scale: f32,
}

impl Frame {
    fn device(&self, x: usize, y: usize) -> [u8; 3] {
        let i = (y * self.width + x) * 4;
        [self.raw[i], self.raw[i + 1], self.raw[i + 2]]
    }

    /// The device pixel through window (x, y).
    fn at(&self, x: f32, y: f32) -> [u8; 3] {
        self.device((x * self.scale) as usize, (y * self.scale) as usize)
    }
}

/// The Bash box in window px: its padding box (inside the 1 px border,
/// `t` the header's top) and the top of its output, under the header.
#[derive(Clone, Copy, Debug)]
struct Bash {
    l: f32,
    t: f32,
    r: f32,
    b: f32,
    out: f32,
}

impl Bash {
    /// The padding box's curve (`RADIUS` less the border).
    fn inner(&self, x: f32, y: f32) -> f32 {
        rrect_sdf((self.l, self.t, self.r, self.b), RADIUS - 1., x, y)
    }

    /// The border box's.
    fn outer(&self, x: f32, y: f32) -> f32 {
        rrect_sdf(
            (self.l - 1., self.t - 1., self.r + 1., self.b + 1.),
            RADIUS,
            x,
            y,
        )
    }
}

/// The colours a check expects.
#[derive(Clone, Copy, Debug)]
struct Paints {
    thumb: [u8; 3],
    fill: [u8; 3],
    ring: [u8; 3],
    bubble: [u8; 3],
}

/// A wrong pixel: where its centre is (window px), its class, what it
/// was and what it should have been.
type Wrong = (f32, f32, usize, [u8; 3], [u8; 3]);

/// What a region's device pixels were found to be: how many of each class
/// (thumb, fill, ring, bubble) were checked, and the wrong ones.
struct Checked {
    counts: [usize; 4],
    wrong: Vec<Wrong>,
}

impl Checked {
    fn assert(&self, what: &str, least: [usize; 4]) {
        assert!(
            self.counts.iter().zip(least).all(|(n, l)| *n >= l),
            "{what}: {:?} pixels (thumb, fill, ring, bubble), wanted at least {least:?}",
            self.counts
        );
        assert!(
            self.wrong.is_empty(),
            "{what}: {} pixels wrong (x, y, class, got, want), the first {:?}",
            self.wrong.len(),
            &self.wrong[..self.wrong.len().min(6)]
        );
    }
}

/// Every device pixel of `region` (window px: left, top, right, bottom)
/// above `cut` against the box `bash` with a thumb at `thumb` (window px,
/// its own [`THIN_RADIUS_PX`] corners; `None`: no thumb there).
fn check(
    f: &Frame,
    bash: Bash,
    thumb: Option<(f32, f32, f32, f32)>,
    paints: Paints,
    region: (f32, f32, f32, f32),
    cut: f32,
) -> Checked {
    let (x0, y0, x1, y1) = region;
    let y1 = y1.min(cut);
    let mut out = Checked {
        counts: [0; 4],
        wrong: Vec::new(),
    };
    let s = f.scale;
    for dy in (y0 * s).floor() as usize..(y1 * s).floor() as usize {
        for dx in (x0 * s).floor() as usize..(x1 * s).ceil() as usize {
            let (x, y) = ((dx as f32 + 0.5) / s, (dy as f32 + 0.5) / s);
            if y > cut - 0.5 {
                continue;
            }
            let si = bash.inner(x, y);
            let so = bash.outer(x, y);
            let st = thumb.map_or(f32::MAX, |t| rrect_sdf(t, THIN_RADIUS_PX, x, y));
            let (k, want) = if si <= -0.5 && st <= -0.5 {
                (0, paints.thumb)
            } else if si <= -0.5 && st >= 0.5 {
                (1, paints.fill)
            } else if si >= 0.25 && so <= -0.25 {
                (2, paints.ring)
            } else if so >= 0.25 {
                (3, paints.bubble)
            } else {
                continue;
            };
            out.counts[k] += 1;
            let got = f.device(dx, dy);
            if off(got, want) > 3 {
                out.wrong.push((x, y, k, got, want));
            }
        }
    }
    out
}

/// The `!` command `cmd` with `stdout` as a prompt.
fn bang(s: &mut Script, cmd: &str, stdout: &str) {
    s.user(&format!(
        "<bash-input>{cmd}</bash-input><bash-stdout>{stdout}</bash-stdout><bash-stderr></bash-stderr>"
    ));
}

/// The `!` command, then a reply and a later prompt: the box is not the
/// pinned prompt's, and is in view whole.
fn earlier(stdout: &str) -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    bang(&mut s, "seq 60", stdout);
    s.text("msg_1", "The output is above.");
    s.result();
    s.user("Thanks.");
    s.text("msg_2", "You're welcome.");
    s.result();
    s.lines()
}

/// The `!` command as the latest prompt: pinned, in a `max-h-[20vh]`
/// scroller that cuts the box.
fn latest(stdout: &str) -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    bang(&mut s, "seq 60", stdout);
    s.lines()
}

fn lines(n: usize) -> String {
    (1..=n)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// One unbreakable line far wider than the box (`PreWrapText` keeps it
/// whole, so the output scrolls sideways) above `n` short ones.
fn wide(n: usize) -> String {
    format!("{}\n{}", "x".repeat(300), lines(n))
}

struct Stage {
    cx: HeadlessAppContext,
    handle: AnyWindowHandle,
    view: Entity<TranscriptView>,
    thumb: [u8; 3],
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
        };
        stage.draw();
        stage
    }

    fn draw(&mut self) {
        // Markdown parses (some in the background), the list measures, and
        // a box that starts to scroll draws its bar a frame later.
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

    fn frame(&mut self) -> Frame {
        let image = self.cx.capture_screenshot(self.handle).expect("a frame");
        let width = image.width() as usize;
        Frame {
            raw: image.into_raw(),
            width,
            scale: width as f32 / WINDOW.0,
        }
    }

    /// The layout bounds of the drawn elements whose id `pick` takes.
    fn probed(&mut self, pick: impl Fn(&str) -> bool) -> Vec<Bounds<Pixels>> {
        self.cx
            .update_window(self.handle, |_, window, _| {
                probe::all(window)
                    .into_iter()
                    .filter(|s| s.path.last().is_some_and(|last| pick(last)))
                    .filter_map(|s| s.bounds)
                    .collect()
            })
            .expect("the window")
    }

    /// The Bash box of the prompt, from its header's bounds (the header
    /// spans the box's padding box at its top), its output `height` high.
    fn bash(&mut self, height: f32) -> Bash {
        let view = self.view.clone();
        let ids: Vec<String> = self.cx.update(|cx| {
            view.read(cx)
                .transcript()
                .rows
                .iter()
                .filter_map(|r| match r {
                    Row::User(u) => Some(format!("bash-{}-0", u.uuid)),
                    _ => None,
                })
                .collect()
        });
        let found = self.probed(|id| ids.iter().any(|i| i == id));
        assert_eq!(found.len(), 1, "one Bash header is drawn: {found:?}");
        let h = found[0];
        let (l, t, r, out) = (
            f32::from(h.left()),
            f32::from(h.top()),
            f32::from(h.right()),
            f32::from(h.bottom()),
        );
        Bash {
            l,
            t,
            r,
            b: out + height,
            out,
        }
    }

    /// The top of the transcript row that holds `bash`.
    fn row_top(&mut self, bash: Bash) -> f32 {
        let at = point(px(bash.l + 1.), px(bash.t + 1.));
        let rows = self.probed(|id| id.starts_with("row-"));
        let row = rows
            .into_iter()
            .find(|b| b.contains(&at))
            .expect("the row holding the box");
        f32::from(row.top())
    }

    /// The colours around `bash`, read where only each is drawn: its fill
    /// in the output's top padding right of the text, its right border
    /// half way through, and the bubble 4 px right of it.
    fn paints(&mut self, bash: Bash) -> Paints {
        let f = self.frame();
        let y = bash.out + 3.;
        Paints {
            thumb: self.thumb,
            fill: f.at(bash.r - 12., y),
            ring: f.at(bash.r + 0.5, y),
            bubble: f.at(bash.r + 4., y),
        }
    }

    /// A wheel turn of (`dx`, `dy`) px with the pointer at (`x`, `y`).
    fn wheel(&mut self, (x, y): (f32, f32), dx: f32, dy: f32) {
        self.cx
            .update_window(self.handle, |_, window, cx| {
                window.dispatch_event(
                    PlatformInput::Scroll(ScrollEvent {
                        position: point(px(x), px(y)),
                        delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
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

/// gpui-component's vertical thumb on a `track`-long track starting at
/// `top` over `content` px, scrolled `offset` px: its length and where it
/// starts (gpui-base 0.10 `ThumbGeometry`, no inset, an 8 px least
/// length).
fn thumb_along(top: f32, track: f32, content: f32, offset: f32) -> (f32, f32) {
    let length = (track / content * track).max(THIN_PX).min(track);
    let start = top + (offset / (content - track)).clamp(0., 1.) * (track - length);
    (start, length)
}

/// The vertical thumb at the end of its track: its own 4 px box cut by the
/// box's bottom-right curve. The thumb's colour inside both, the box's
/// fill beside it, the border's ring, and the bubble past the outer curve.
/// At the start of its track (under the header) it is its own box whole.
#[test]
fn the_thumb_at_the_end_of_its_track_stops_on_the_boxs_curve() {
    if !metal() {
        return;
    }
    for theme in [ThemeName::Dark, ThemeName::Light] {
        let mut stage = Stage::open(theme, &earlier(&lines(60)));
        let bash = stage.bash(BASH_OUTPUT_MAX_H);
        let paints = stage.paints(bash);
        let content = 60. * LEADING + 2. * PAD_Y;
        let at = (bash.l + 40., bash.out + 100.);

        // At rest: the thumb's top end, under the header, is its own.
        let (start, length) = thumb_along(bash.out, BASH_OUTPUT_MAX_H, content, 0.);
        let thumb = (bash.r - THIN_PX, start, bash.r, start + length);
        let f = stage.frame();
        let region = (bash.r - 10., bash.out, bash.r + 1.5, bash.out + 20.);
        check(&f, bash, Some(thumb), paints, region, f32::MAX)
            .assert(&format!("{theme:?} at rest, top right"), [40, 40, 10, 10]);

        stage.wheel(at, 0., -100_000.);
        let thumb = (bash.r - THIN_PX, bash.b - length, bash.r, bash.b);
        let f = stage.frame();
        let region = (bash.r - 10., bash.b - 14., bash.r + 1.5, bash.b + 1.5);
        check(&f, bash, Some(thumb), paints, region, f32::MAX).assert(
            &format!("{theme:?} at the end, bottom right"),
            [40, 4, 4, 4],
        );
    }
}

/// Away from the corners the thumb is gpui-component's: where its
/// `ThumbGeometry` puts it, its own 4 px corners, every pixel of its strip.
#[test]
fn a_thumb_mid_track_is_gpui_components() {
    if !metal() {
        return;
    }
    for theme in [ThemeName::Dark, ThemeName::Light] {
        let mut stage = Stage::open(theme, &earlier(&lines(60)));
        let bash = stage.bash(BASH_OUTPUT_MAX_H);
        let paints = stage.paints(bash);
        let content = 60. * LEADING + 2. * PAD_Y;
        stage.wheel((bash.l + 40., bash.out + 100.), 0., -300.);
        let (start, length) = thumb_along(bash.out, BASH_OUTPUT_MAX_H, content, 300.);
        let thumb = (bash.r - THIN_PX, start, bash.r, start + length);
        let f = stage.frame();
        let region = (bash.r - THIN_PX - 1., bash.out, bash.r, bash.b);
        check(&f, bash, Some(thumb), paints, region, f32::MAX)
            .assert(&format!("{theme:?} mid-track"), [400, 400, 0, 0]);
    }
}

/// `overflow-auto`: a line `pre-wrap` can't break scrolls the output
/// sideways, and the sideways thumb, along the box's bottom, meets the
/// bottom-left curve at its start (at rest) and the bottom-right one at
/// its end. With the vertical bar too, the vertical thumb stops 8 px above
/// the bottom and the corner the two leave is empty (Chromium paints it
/// white: U21c2z1a), so only the sideways thumb at its start meets a curve.
#[test]
fn a_sideways_thumb_stops_on_the_curve_at_either_end() {
    if !metal() {
        return;
    }
    for theme in [ThemeName::Dark, ThemeName::Light] {
        // Three lines and the bar's 8 px under them.
        let height = 3. * LEADING + 2. * PAD_Y + THIN_PX;
        let mut stage = Stage::open(theme, &earlier(&wide(2)));
        let bash = stage.bash(height);
        let paints = stage.paints(bash);
        let f = stage.frame();
        assert!(
            off(f.at(bash.l + 60., bash.b + 0.5), paints.ring) <= 3,
            "{theme:?}: the box's bottom border at {}",
            bash.b
        );
        // Its length doesn't matter here: it reaches past these corners.
        let long = (bash.r - bash.l) / 2.;
        let thumb = (bash.l, bash.b - THIN_PX, bash.l + long, bash.b);
        let region = (bash.l - 1.5, bash.b - 10., bash.l + 14., bash.b + 1.5);
        check(&f, bash, Some(thumb), paints, region, f32::MAX).assert(
            &format!("{theme:?} sideways at rest, bottom left"),
            [40, 4, 4, 4],
        );

        stage.wheel((bash.l + 40., bash.out + 20.), -100_000., 0.);
        let thumb = (bash.r - long, bash.b - THIN_PX, bash.r, bash.b);
        let f = stage.frame();
        let region = (bash.r - 14., bash.b - 10., bash.r + 1.5, bash.b + 1.5);
        check(&f, bash, Some(thumb), paints, region, f32::MAX).assert(
            &format!("{theme:?} sideways at the end, bottom right"),
            [40, 4, 4, 4],
        );

        // Both bars: the sideways thumb at rest is cut at the bottom left;
        // the vertical one, at the end of its track, stops short of the
        // empty corner.
        let mut stage = Stage::open(theme, &earlier(&wide(60)));
        let bash = stage.bash(BASH_OUTPUT_MAX_H);
        let paints = stage.paints(bash);
        let thumb = (bash.l, bash.b - THIN_PX, bash.l + 40., bash.b);
        let f = stage.frame();
        let region = (bash.l - 1.5, bash.b - 10., bash.l + 14., bash.b + 1.5);
        check(&f, bash, Some(thumb), paints, region, f32::MAX)
            .assert(&format!("{theme:?} both, sideways at rest"), [40, 4, 4, 4]);
        stage.wheel((bash.l + 40., bash.out + 100.), 0., -100_000.);
        // The last content pixel and the thumb end at the top of
        // the horizontal bar. Its padding is outside the visible strip.
        let content = 61. * LEADING + 2. * PAD_Y;
        let track = BASH_OUTPUT_MAX_H - THIN_PX;
        let length = track * track / content;
        let end = bash.b - THIN_PX;
        let thumb = (bash.r - THIN_PX, end - length, bash.r, end);
        let f = stage.frame();
        let region = (bash.r - 10., bash.b - 24., bash.r + 1.5, bash.b + 1.5);
        check(&f, bash, Some(thumb), paints, region, f32::MAX)
            .assert(&format!("{theme:?} both, down at the end"), [40, 40, 4, 4]);
    }
}

/// The pinned prompt's `max-h-[20vh]` scroller cuts the box: the thumb
/// keeps to its whole track (gpui-component's, under the cut too) and is
/// cut square at the scroller's edge, as Chromium draws it. At rest it is
/// whole above the cut; at the end of its track it is under the cut, out
/// of sight; half way across the cut its rows run full width up to it.
#[test]
fn a_box_the_pinned_prompt_cuts_keeps_its_thumb_on_its_track() {
    if !metal() {
        return;
    }
    for theme in [ThemeName::Dark, ThemeName::Light] {
        let mut stage = Stage::open(theme, &latest(&lines(60)));
        let bash = stage.bash(BASH_OUTPUT_MAX_H);
        let paints = stage.paints(bash);
        let cut = stage.row_top(bash) + WINDOW.1 * PIN_VH;
        let content = 60. * LEADING + 2. * PAD_Y;
        let (_, length) = thumb_along(bash.out, BASH_OUTPUT_MAX_H, content, 0.);
        assert!(
            cut > bash.out + length + 4. && cut < bash.b - length,
            "{theme:?}: the scroller cuts the box at {cut}: {bash:?}"
        );
        let region = (bash.r - THIN_PX - 1., bash.out, bash.r, cut);
        let at = (bash.l + 40., bash.out + 40.);
        let thumb_at = |offset: f32| {
            let (start, length) = thumb_along(bash.out, BASH_OUTPUT_MAX_H, content, offset);
            (bash.r - THIN_PX, start, bash.r, start + length)
        };

        let f = stage.frame();
        check(&f, bash, Some(thumb_at(0.)), paints, region, cut)
            .assert(&format!("{theme:?} cut, at rest"), [300, 100, 0, 0]);

        stage.wheel(at, 0., -100_000.);
        let f = stage.frame();
        check(&f, bash, None, paints, region, cut)
            .assert(&format!("{theme:?} cut, at the end"), [0, 200, 0, 0]);

        // Its middle on the cut.
        let extent = content - BASH_OUTPUT_MAX_H;
        let travel = BASH_OUTPUT_MAX_H - length;
        let offset = ((cut - bash.out - length / 2.) / travel * extent).round();
        stage.wheel(at, 0., 100_000.);
        stage.wheel(at, 0., -offset);
        let f = stage.frame();
        check(&f, bash, Some(thumb_at(offset)), paints, region, cut)
            .assert(&format!("{theme:?} cut, across the cut"), [300, 100, 0, 0]);
    }
}
