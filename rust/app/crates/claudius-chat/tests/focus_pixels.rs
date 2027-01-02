//! U22e1: three of the transcript's controls whose keyboard focus is drawn
//! in a way of its own, read pixel by pixel from gpui's headless Metal
//! renderer (no window on screen), in the manner of
//! `claudius-a11y/tests/ring_pixels.rs`:
//!
//! - a prompt's footer button is drawn at no opacity until its row is
//!   hovered (`opacity-0 group-hover:opacity-100`, UserMessage.tsx:172):
//!   with the keyboard focus on it, it shows, in its accent ring;
//! - the lightbox's X is white on black in every theme: so is its ring;
//! - the Restore files dialog's accent button is filled with the accent:
//!   its ring is the foreground.
//!
//! Each ring is the toolkit's inset one: 2 px along the inside of the
//! control's edge. Skipped without Metal.

#![cfg(target_os = "macos")]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use claudius_a11y::{Ring, Role, probe};
use claudius_chat::fixture::{self, DEMO_START_MS};
use claudius_chat::script::{Script, THUMB_PNG_B64};
use claudius_chat::{TranscriptChange, TranscriptSource, TranscriptView};
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::state::ChatState;
use claudius_client::{DisplayBlock, DisplayMessage};
use claudius_gpui_theme::{ThemeName, hsla, icons::IconAssets};
use claudius_theme::Theme as Tokens;
use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use futures::channel::oneshot;
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, Hsla, Keystroke, Pixels,
    WindowBounds, WindowOptions, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

const WINDOW: (f32, f32) = (900., 600.);

/// One state; each request is answered with the next queued body.
struct Source {
    state: Mutex<ChatState>,
    replies: Mutex<VecDeque<&'static str>>,
}

impl TranscriptSource for Source {
    fn read(&self, _: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        f(&self.state.lock().unwrap());
        true
    }

    fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
        unbounded().1
    }

    fn fetch(&self, _: FetchRequest) -> Option<oneshot::Receiver<FetchOutcome>> {
        let (tx, rx) = oneshot::channel();
        if let Some(body) = self.replies.lock().unwrap().pop_front() {
            let _ = tx.send(FetchOutcome::Response {
                status: 200,
                body: body.into(),
            });
        }
        Some(rx)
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

/// The middles of a box's left and right edges, `d` px inwards.
fn sides(b: Bounds<Pixels>, d: f32) -> [(&'static str, f32, f32); 2] {
    let (l, t) = (f32::from(b.origin.x), f32::from(b.origin.y));
    let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
    let cy = (t + h / 2.).floor();
    [("left", l + d, cy), ("right", l + w - 1. - d, cy)]
}

fn rgb(c: Hsla) -> [u8; 3] {
    let c = gpui::Rgba::from(c);
    let byte = |v: f32| (v * 255.).round() as u8;
    [byte(c.r), byte(c.g), byte(c.b)]
}

/// Equal within what the renderer's colour conversion rounds off.
fn same(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 3)
}

/// Whether `f` shows `color` at each of `points`.
fn drawn(f: &Frame, points: &[(&'static str, f32, f32)], color: [u8; 3]) -> Result<(), String> {
    for (what, x, y) in points {
        let got = f.at(*x, *y);
        if !same(got, color) {
            return Err(format!("{what}: drew {got:?}, not {color:?}"));
        }
    }
    Ok(())
}

/// Where a 2 px inset ring shows in a box whose content leaves the middle
/// of its left and right edges free, and no border: the two pixels in
/// from each.
fn ring_sides(b: Bounds<Pixels>) -> Vec<(&'static str, f32, f32)> {
    [0., 1.].into_iter().flat_map(|d| sides(b, d)).collect()
}

/// Where a 2 px inset ring shows in a box whose content reaches its left
/// and right edges (a footer button: its icon and label, no padding): the
/// two ends of its top and bottom pixel rows.
fn ring_corners(b: Bounds<Pixels>) -> Vec<(&'static str, f32, f32)> {
    let (l, t) = (f32::from(b.origin.x), f32::from(b.origin.y));
    let (r, bottom) = (
        l + f32::from(b.size.width) - 1.,
        t + f32::from(b.size.height) - 1.,
    );
    vec![
        ("top left", l, t),
        ("top left + 1", l + 1., t),
        ("top right", r, t),
        ("bottom left", l, bottom),
        ("bottom right", r, bottom),
        ("bottom right - 1", r - 1., bottom),
    ]
}

struct Stage {
    cx: HeadlessAppContext,
    handle: AnyWindowHandle,
    view: Entity<TranscriptView>,
}

impl Stage {
    fn open(theme: ThemeName, state: ChatState, replies: &[&'static str]) -> Stage {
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
        let source: Arc<dyn TranscriptSource> = Arc::new(Source {
            state: Mutex::new(state),
            replies: Mutex::new(replies.iter().copied().collect()),
        });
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

    fn frame(&mut self) -> Frame {
        let image = self.cx.capture_screenshot(self.handle).expect("a frame");
        let width = image.width() as usize;
        Frame {
            raw: image.into_raw(),
            width,
            scale: width as f32 / WINDOW.0,
        }
    }

    /// Where the one drawn `role` named `name` is; `last` picks the last
    /// drawn of several (a dialog's button over the row's).
    fn bounds(&mut self, role: Role, name: &str, last: bool) -> Bounds<Pixels> {
        let mut found = self
            .cx
            .update_window(self.handle, |_, window, _| {
                probe::all(window)
                    .into_iter()
                    .filter(|s| s.in_tree() && s.role() == Some(role) && s.name() == Some(name))
                    .filter_map(|s| s.bounds)
                    .collect::<Vec<_>>()
            })
            .expect("the window");
        assert!(
            found.len() == 1 || (last && !found.is_empty()),
            "{name:?} is drawn: {found:?}"
        );
        // The dialog's is the lower one.
        found.sort_by(|a, b| a.origin.y.partial_cmp(&b.origin.y).unwrap());
        found.pop().unwrap()
    }

    /// Tab, as the keyboard: the focus it moves is a keyboard focus, so
    /// `focus_visible` (the ring) applies.
    fn tab(&mut self) {
        self.cx
            .update_window(self.handle, |_, window, cx| {
                window.focus_next(cx);
                // A key no one binds: the keyboard is the last input.
                window.dispatch_keystroke(Keystroke::parse("f19").expect("a key"), cx);
            })
            .expect("the window");
        self.draw();
    }

    /// Tabs until `points` are all `color`; panics with the misses when
    /// no tab stop does that.
    fn focus_shows(&mut self, points: &[(&'static str, f32, f32)], color: [u8; 3]) -> Frame {
        let at = points;
        let mut misses = Vec::new();
        for _ in 0..12 {
            self.tab();
            let f = self.frame();
            match drawn(&f, at, color) {
                Ok(()) => return f,
                Err(e) => misses.push(e),
            }
        }
        misses.sort();
        misses.dedup();
        panic!("no tab stop ringed {at:?} in {color:?}: {misses:#?}");
    }
}

fn message(uuid: &str, role: claudius_client::Role, text: &str) -> Arc<DisplayMessage> {
    let mut m = DisplayMessage::new(uuid, role, vec![DisplayBlock::text(text)]);
    m.created_at = Some(DEMO_START_MS);
    Arc::new(m)
}

fn one_turn() -> ChatState {
    let mut s = ChatState::new("s");
    s.session_id = Some("sess".into());
    s.messages = vec![
        message("u1", claudius_client::Role::User, "hello there"),
        message("a1", claudius_client::Role::Assistant, "hi"),
    ];
    s
}

fn accent(theme: ThemeName) -> [u8; 3] {
    rgb(Ring::of(theme).color)
}

#[test]
fn a_hidden_footer_button_shows_with_its_ring_on_the_keyboard_focus() {
    if !metal() {
        return;
    }
    for theme in [ThemeName::Dark, ThemeName::Light] {
        let mut stage = Stage::open(theme, one_turn(), &[]);
        let at = stage.bounds(Role::Button, "Copy", false);
        // Not hovered, not focused: nothing of the button is drawn. Its
        // box is the bubble's fill from edge to edge.
        let plain = stage.frame();
        let fill = plain.at(f32::from(at.origin.x) - 2., f32::from(at.center().y));
        let (l, w) = (f32::from(at.origin.x), f32::from(at.size.width));
        for i in 0..w as usize {
            let got = plain.at(l + i as f32, f32::from(at.center().y).floor());
            assert!(same(got, fill), "{theme:?}, {i} px in: drew {got:?}");
        }
        let ring = ring_corners(at);
        assert!(drawn(&plain, &ring, accent(theme)).is_err());

        // The first tab stop: the accent ring at full strength, and the
        // button's icon and text inside it.
        stage.tab();
        let focused = stage.frame();
        drawn(&focused, &ring, accent(theme)).unwrap_or_else(|e| panic!("{theme:?}: {e}"));
        let drawn = (2..w as usize - 2)
            .filter(|i| {
                let got = focused.at(l + *i as f32, f32::from(at.center().y).floor());
                !same(got, fill)
            })
            .count();
        assert!(drawn > 0, "{theme:?}: the icon and the label show");
    }
}

#[test]
fn the_lightbox_s_x_is_ringed_in_white() {
    if !metal() {
        return;
    }
    for theme in [ThemeName::Dark, ThemeName::Light] {
        let mut s = Script::new("s", DEMO_START_MS);
        s.ready().replay_done();
        s.user_with_image("See ", THUMB_PNG_B64, " please.");
        s.text("msg_1", "Seen.");
        s.result();
        let mut stage = Stage::open(theme, fixture::replay("s", &s.lines()), &[]);
        let view = stage.view.clone();
        let (uuid, thumb) = stage.cx.update(|cx| {
            use claudius_chat::rows::{InlinePart, Row, UserSegment};
            view.read(cx)
                .transcript()
                .rows
                .iter()
                .find_map(|r| match r {
                    Row::User(u) => u.body.iter().find_map(|s| match s {
                        UserSegment::Images { parts } => parts.iter().find_map(|p| match p {
                            InlinePart::Image(t) => Some((u.uuid.clone(), t.clone())),
                            InlinePart::Text(_) => None,
                        }),
                        _ => None,
                    }),
                    _ => None,
                })
                .expect("the image")
        });
        stage.cx.update(|cx| {
            view.update(cx, |v, cx| v.open_lightbox(&uuid, thumb, cx));
        });
        stage.draw();
        let at = stage.bounds(Role::Button, "Close", false);
        // A circle: its edge's own pixel is blended, the next one in is
        // the ring.
        let ring: Vec<_> = sides(at, 1.).into_iter().collect();
        let white = [255, 255, 255];
        assert!(drawn(&stage.frame(), &ring, white).is_err(), "{theme:?}");
        stage.focus_shows(&ring, white);
    }
}

#[test]
fn the_dialog_s_accent_button_is_ringed_in_the_foreground() {
    if !metal() {
        return;
    }
    const PREVIEW: &str =
        r#"{"result":{"canRewind":true,"filesChanged":["src/a.ts"],"insertions":3,"deletions":1}}"#;
    for theme in [ThemeName::Dark, ThemeName::Light] {
        let mut stage = Stage::open(theme, one_turn(), &[PREVIEW]);
        let view = stage.view.clone();
        stage.cx.update(|cx| {
            view.update(cx, |v, cx| v.restore_files("u1", cx));
        });
        stage.draw();
        let p = Tokens::of(theme).palette;
        let (fg, fill) = (rgb(hsla(p.foreground)), accent(theme));
        // The accent button: filled with the accent to its edge.
        let confirm = stage.bounds(Role::Button, "Restore files", true);
        let plain = stage.frame();
        let ring = ring_sides(confirm);
        drawn(&plain, &ring, fill).unwrap_or_else(|e| panic!("{theme:?}: {e}"));
        let focused = stage.focus_shows(&ring, fg);
        // Inside the ring the fill stays (third pixel in).
        for (side, x, y) in sides(confirm, 2.) {
            let got = focused.at(x, y);
            assert!(same(got, fill), "{theme:?}, {side}: drew {got:?}");
        }
        // The plain button beside it takes the accent ring. Its 1 px
        // border is painted over the ring's outer pixel, so one pixel of
        // the ring shows, just inside the border.
        let cancel = stage.bounds(Role::Button, "Cancel", false);
        let ring = sides(cancel, 1.);
        assert!(drawn(&focused, &ring, fill).is_err());
        let mut stage = Stage::open(theme, one_turn(), &[PREVIEW]);
        let view = stage.view.clone();
        stage.cx.update(|cx| {
            view.update(cx, |v, cx| v.restore_files("u1", cx));
        });
        stage.draw();
        stage.focus_shows(&ring, fill);
    }
}
