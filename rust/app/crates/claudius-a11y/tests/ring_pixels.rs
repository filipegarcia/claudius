//! The focus ring as it is drawn (U22c3): three pressables on a plain
//! surface, each focused from the keyboard in turn and read back pixel by
//! pixel from gpui's headless Metal renderer (no window on screen).
//!
//! - A transparent control and a filled one with the default (inset) ring:
//!   2 px of the ring's colour along the inside of the edge, the control's
//!   own surface inside that, and nothing outside it.
//! - A control its content covers, with the outer ring: 2 px around the
//!   outside of the edge, and the content untouched.
//!
//! A ring that is an outer `box-shadow` on the transparent control fails
//! here: GPUI paints that shadow as a filled box under the element, so the
//! whole control comes out in the ring's colour. Skipped without Metal.

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::{Pressable as _, Ring, Role};
use claudius_gpui_theme::{ThemeName, hsla, icons::IconAssets};
use claudius_theme::Theme as Tokens;
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Context, Entity, FocusHandle, HeadlessAppContext,
    Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, KeyUpEvent, Keystroke,
    ParentElement as _, PlatformInput, Render, Styled as _, Window, WindowBounds, WindowOptions,
    div, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

const THEME: ThemeName = ThemeName::Dark;
/// Each control's box: `LEFT[i]`, `TOP`, `W` x `H`, in window pixels.
const LEFT: [f32; 3] = [20., 100., 180.];
const TOP: f32 = 20.;
const W: f32 = 60.;
const H: f32 = 40.;
const WINDOW: (f32, f32) = (260., 80.);

/// The filled control's background and the covered control's content:
/// opaque, and unlike the surface and the accent in both themes.
fn fill() -> Hsla {
    gpui::rgb(0x1d4ed8).into()
}

fn cover() -> Hsla {
    gpui::rgb(0xb91c1c).into()
}

fn surface() -> Hsla {
    hsla(Tokens::of(THEME).palette.background)
}

fn accent() -> Hsla {
    Ring::of(THEME).color
}

struct Stage {
    /// The page's own focus (not a tab stop): Root's Tab binding needs a
    /// focused element under it.
    focus: FocusHandle,
}

impl Render for Stage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let at = |id: &'static str, i: usize| {
            div()
                .id(id)
                .absolute()
                .left(px(LEFT[i]))
                .top(px(TOP))
                .w(px(W))
                .h(px(H))
        };
        div()
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .bg(surface())
            // No background: what the ring is drawn on is the surface.
            .child(at("clear", 0).pressable(Role::Button, "Clear", THEME))
            .child(
                at("filled", 1)
                    .bg(fill())
                    .pressable(Role::Button, "Filled", THEME),
            )
            // Its content covers it, as a thumbnail's picture does.
            .child(
                at("covered", 2)
                    .child(div().size_full().bg(cover()))
                    .pressable(Role::Button, "Covered", Ring::of(THEME).outer()),
            )
    }
}

fn draw(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .expect("the window");
    }
    cx.run_until_parked();
}

/// A key's press and release, as the keyboard sends them: a focus it moves
/// is a keyboard focus, so `focus_visible` applies.
fn press(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, key: &'static str) {
    let keystroke = Keystroke::parse(key).expect("a key");
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_event(
            PlatformInput::KeyDown(KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
                prefer_character_input: false,
            }),
            cx,
        );
        window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
    })
    .expect("the window");
    draw(cx, handle);
}

/// The frame after `tabs` Tabs from an unfocused window, as a reader of
/// the pixel at a window position.
struct Frame {
    /// RGBA, row by row.
    raw: Vec<u8>,
    width: usize,
    scale: f32,
}

impl Frame {
    fn at(&self, x: f32, y: f32) -> [u8; 3] {
        // The middle of the window pixel.
        let p = |v: f32| ((v + 0.5) * self.scale) as usize;
        let i = (p(y) * self.width + p(x)) * 4;
        [self.raw[i], self.raw[i + 1], self.raw[i + 2]]
    }

    /// The pixel `dx` right of control `i`'s left edge (negative: outside
    /// it), half way down.
    fn in_from_left(&self, i: usize, dx: f32) -> [u8; 3] {
        self.at(LEFT[i] + dx, TOP + H / 2.)
    }

    /// The same from its top edge, half way across.
    fn in_from_top(&self, i: usize, dy: f32) -> [u8; 3] {
        self.at(LEFT[i] + W / 2., TOP + dy)
    }

    /// The same from its right and bottom edges, inwards.
    fn in_from_right(&self, i: usize, dx: f32) -> [u8; 3] {
        self.at(LEFT[i] + W - 1. - dx, TOP + H / 2.)
    }

    fn in_from_bottom(&self, i: usize, dy: f32) -> [u8; 3] {
        self.at(LEFT[i] + W / 2., TOP + H - 1. - dy)
    }

    fn middle(&self, i: usize) -> [u8; 3] {
        self.at(LEFT[i] + W / 2., TOP + H / 2.)
    }
}

fn frame(tabs: usize) -> Frame {
    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(AppleTextSystem::new()),
        Arc::new(IconAssets),
        || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(THEME, cx);
    });
    let (handle, stage): (AnyWindowHandle, Entity<Stage>) = cx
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
                    cx.new(|cx| Stage {
                        focus: cx.focus_handle(),
                    })
                },
            )
        })
        .expect("the window");
    cx.update_window(handle, |_, window, cx| {
        let focus = stage.read(cx).focus.clone();
        window.focus(&focus, cx);
    })
    .expect("the window");
    draw(&mut cx, handle);
    for _ in 0..tabs {
        press(&mut cx, handle, "tab");
    }
    let image = cx.capture_screenshot(handle).expect("a screenshot");
    let width = image.width() as usize;
    Frame {
        raw: image.into_raw(),
        width,
        scale: width as f32 / WINDOW.0,
    }
}

fn rgb(c: Hsla) -> [u8; 3] {
    let c = gpui::Rgba::from(c);
    let byte = |v: f32| (v * 255.).round() as u8;
    [byte(c.r), byte(c.g), byte(c.b)]
}

/// Equal within what the renderer's colour conversion rounds off.
#[track_caller]
fn assert_color(got: [u8; 3], want: Hsla, what: &str) {
    let want = rgb(want);
    let off = got
        .iter()
        .zip(want)
        .map(|(g, w)| g.abs_diff(w))
        .max()
        .unwrap_or(0);
    assert!(off <= 3, "{what}: drew {got:?}, not {want:?}");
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

/// An inset ring on control `i` whose own surface is `inside`: 2 px of
/// accent along each edge, `inside` from the third pixel in, and the
/// window's surface just outside.
#[track_caller]
fn assert_inset_ring(f: &Frame, i: usize, inside: Hsla) {
    for (side, read) in [
        (
            "left",
            Frame::in_from_left as fn(&Frame, usize, f32) -> [u8; 3],
        ),
        ("top", Frame::in_from_top),
        ("right", Frame::in_from_right),
        ("bottom", Frame::in_from_bottom),
    ] {
        assert_color(read(f, i, 0.), accent(), &format!("{side}, first pixel in"));
        assert_color(
            read(f, i, 1.),
            accent(),
            &format!("{side}, second pixel in"),
        );
        assert_color(read(f, i, 2.), inside, &format!("{side}, third pixel in"));
        assert_color(read(f, i, -1.), surface(), &format!("{side}, just outside"));
    }
    assert_color(f.middle(i), inside, "the middle");
}

/// No ring at all on control `i`, whose surface is `inside`.
#[track_caller]
fn assert_no_ring(f: &Frame, i: usize, inside: Hsla) {
    assert_color(f.in_from_left(i, 0.), inside, "the first pixel in");
    assert_color(f.in_from_left(i, -1.), surface(), "just outside");
    assert_color(f.middle(i), inside, "the middle");
}

#[test]
fn nothing_is_ringed_before_the_keyboard_focuses_a_control() {
    if !metal() {
        return;
    }
    let f = frame(0);
    assert_no_ring(&f, 0, surface());
    assert_no_ring(&f, 1, fill());
    assert_no_ring(&f, 2, cover());
}

/// The regression of U22c3: with the ring as an outer shadow, the middle of
/// the transparent control was the accent.
#[test]
fn a_transparent_control_keeps_its_surface_inside_the_ring() {
    if !metal() {
        return;
    }
    let f = frame(1);
    assert_inset_ring(&f, 0, surface());
    assert_no_ring(&f, 1, fill());
    assert_no_ring(&f, 2, cover());
}

#[test]
fn a_filled_control_keeps_its_background_inside_the_ring() {
    if !metal() {
        return;
    }
    let f = frame(2);
    assert_no_ring(&f, 0, surface());
    assert_inset_ring(&f, 1, fill());
    assert_no_ring(&f, 2, cover());
}

/// The outer ring of a covered control: its content up to the edge, 2 px of
/// accent around it, and the surface from the third pixel out.
#[test]
fn a_covered_control_is_ringed_around_its_outside() {
    if !metal() {
        return;
    }
    let f = frame(3);
    assert_no_ring(&f, 0, surface());
    assert_no_ring(&f, 1, fill());
    for (side, read) in [
        (
            "left",
            Frame::in_from_left as fn(&Frame, usize, f32) -> [u8; 3],
        ),
        ("top", Frame::in_from_top),
        ("right", Frame::in_from_right),
        ("bottom", Frame::in_from_bottom),
    ] {
        assert_color(read(&f, 2, 0.), cover(), &format!("{side}, first pixel in"));
        assert_color(
            read(&f, 2, -1.),
            accent(),
            &format!("{side}, first pixel out"),
        );
        assert_color(
            read(&f, 2, -2.),
            accent(),
            &format!("{side}, second pixel out"),
        );
        assert_color(
            read(&f, 2, -3.),
            surface(),
            &format!("{side}, third pixel out"),
        );
    }
    assert_color(f.middle(2), cover(), "the middle");
}
