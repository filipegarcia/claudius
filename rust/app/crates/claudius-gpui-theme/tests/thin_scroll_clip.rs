//! U21c2z: [`ThinScroll::clip_to`], a thin-scroll box in an
//! `overflow-hidden rounded-xl border` container (the plan panel,
//! Overlay.tsx:152, around its `overflow-auto scroll-thin` body, :188),
//! read back pixel by pixel from gpui's headless Metal renderer (no window
//! on screen). Skipped without Metal.
//!
//! Chromium clips the container's children, the body's scrollbar thumb
//! with them, to the padding box's curve (the 12 px radius less the 1 px
//! border, about the same centre): measured on a static page with the
//! same CSS in playwright's headless shell, a thumb at the end of its track
//! is its own 4 px box cut by that curve. GPUI's content mask is a
//! rectangle, so without the clip the thumb's square-ish end painted past
//! the curve, over whatever is behind the container.
//!
//! Each scene is drawn twice: `plain` (gpui-component's own thumb, no
//! clip) and `clipped`. A blue host, a black container with a green
//! border, the light theme's thumb. Then:
//! - inside the padding box's curve (by half a pixel), `clipped` is
//!   `plain`, pixel for pixel: the thumb where gpui-component puts it, in
//!   its colour, with its own corners;
//! - past it, only the container paints: its green ring, and the host's
//!   blue past the outer curve (where `plain` shows the thumb);
//! - with the thumb away from the corners, hovered, or dragged, the two
//!   frames are the same bytes.

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::thin_scroll::{ThinScroll, thin_scroll, thin_scroll_y};
use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Context, HeadlessAppContext, InteractiveElement as _,
    IntoElement, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement as _, PlatformInput, Point, Render, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, Window, WindowBounds, WindowOptions, div, point,
    px, rgb, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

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

const WINDOW: (f32, f32) = (280., 240.);
/// The container (window px): `rounded-xl` (12) with a 1 px border.
const PANEL: (f32, f32, f32, f32) = (40., 40., 240., 200.);
const RADIUS: f32 = 12.;
const BLUE: [u8; 3] = [0, 0, 255];
const GREEN: [u8; 3] = [0, 255, 0];

/// The box in the container: a header `header` px high above it, its
/// content tall (`overflow-y-auto`) or wide (`overflow-auto`).
#[derive(Clone, Copy)]
struct Spec {
    header: f32,
    sideways: bool,
    clipped: bool,
    outer: bool,
}

struct Page {
    spec: Spec,
    scroll: ScrollHandle,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let Spec {
            header,
            sideways,
            clipped,
            outer,
        } = self.spec;
        let content = if sideways {
            div().w(px(700.)).h(px(20.))
        } else {
            div().w_full().h(px(700.))
        };
        let body = div().flex_1().min_h_0().child(content);
        let scroll: ThinScroll = if sideways {
            thin_scroll("box", body)
        } else {
            thin_scroll_y("box", body)
        };
        let scroll = scroll
            .frame(|f| f.flex().flex_col().flex_1().min_h_0())
            .handle(self.scroll.clone());
        let scroll = if clipped {
            scroll.clip_to(RADIUS, 1.)
        } else {
            scroll
        };
        let (l, t, r, b) = PANEL;
        let panel = div()
            .w(px(r - l))
            .h(px(b - t))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(RADIUS))
            .border_1()
            .border_color(rgb(0x00ff00))
            .bg(rgb(0x000000))
            .child(div().flex_none().h(px(header)))
            .child(scroll);
        let host = div().size_full().relative().bg(rgb(0x0000ff));
        if outer {
            host.child(
                div()
                    .absolute()
                    .left(px(l))
                    .top(px(t))
                    .id("outer")
                    .w(px(r - l))
                    .h(px(CUT - t))
                    .overflow_y_scroll()
                    .child(panel),
            )
        } else {
            host.child(panel.absolute().left(px(l)).top(px(t)))
        }
    }
}

/// A captured frame.
struct Frame {
    raw: Vec<u8>,
    width: usize,
    height: usize,
    scale: f32,
}

impl Frame {
    fn device(&self, x: usize, y: usize) -> [u8; 3] {
        let i = (y * self.width + x) * 4;
        [self.raw[i], self.raw[i + 1], self.raw[i + 2]]
    }

    fn at(&self, x: f32, y: f32) -> [u8; 3] {
        self.device((x * self.scale) as usize, (y * self.scale) as usize)
    }
}

fn off(a: [u8; 3], b: [u8; 3]) -> u8 {
    a.iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(y))
        .max()
        .unwrap_or(0)
}

fn draw(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) {
    for _ in 0..4 {
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .expect("the window");
    }
    cx.run_until_parked();
}

/// Where the scroll goes: a fraction of the way to the end.
#[derive(Clone, Copy, Debug)]
enum At {
    Start,
    End,
    /// The end less this many px of scroll.
    EndLess(f32),
    Middle,
}

/// What the pointer does once the box is scrolled.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Pointer {
    Away,
    /// Moved onto the thumb's middle (read from the drawn frame).
    OnThumb,
    /// Pressed on the thumb, then moved off the box, still down.
    Dragging,
    /// The drag released off the box (no move after it).
    Released,
    /// Released, then the pointer moved again.
    ReleasedMoved,
}

fn shoot(spec: Spec, at: At, pointer: Pointer, thumb_at: Option<Point<f32>>) -> Frame {
    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(AppleTextSystem::new()),
        Arc::new(IconAssets),
        || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Light, cx);
    });
    let scroll = ScrollHandle::new();
    let page_scroll = scroll.clone();
    let (handle, _page) = cx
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
                    cx.new(|_| Page {
                        spec,
                        scroll: page_scroll,
                    })
                },
            )
        })
        .expect("the window");
    draw(&mut cx, handle);
    let max = scroll.max_offset();
    let full = if spec.sideways { max.x } else { max.y };
    assert!(full > px(100.), "the box scrolls: {max:?}");
    let to = match at {
        At::Start => px(0.),
        At::End => full,
        At::EndLess(d) => full - px(d),
        At::Middle => full / 2.,
    };
    scroll.set_offset(if spec.sideways {
        point(-to, px(0.))
    } else {
        point(px(0.), -to)
    });
    draw(&mut cx, handle);
    let send = |cx: &mut HeadlessAppContext, event: PlatformInput| {
        cx.update_window(handle, |_, window, cx| {
            window.dispatch_event(event, cx);
        })
        .expect("the window");
        draw(cx, handle);
    };
    let thumb = thumb_at.map(|p| point(px(p.x), px(p.y)));
    let away = point(px(10.), px(10.));
    let moved = |position: Point<gpui::Pixels>, down: bool| {
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: down.then_some(MouseButton::Left),
            modifiers: Modifiers::default(),
        })
    };
    match pointer {
        Pointer::Away => {}
        Pointer::OnThumb => send(&mut cx, moved(thumb.expect("the thumb"), false)),
        Pointer::Dragging | Pointer::Released | Pointer::ReleasedMoved => {
            let on = thumb.expect("the thumb");
            send(&mut cx, moved(on, false));
            send(
                &mut cx,
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position: on,
                    modifiers: Modifiers::default(),
                    click_count: 1,
                    first_mouse: false,
                }),
            );
            // Off the box sideways (the scroll stays where it is).
            let off_box = if spec.sideways {
                point(on.x, on.y - px(60.))
            } else {
                point(on.x - px(150.), on.y)
            };
            send(&mut cx, moved(off_box, true));
            if pointer != Pointer::Dragging {
                send(
                    &mut cx,
                    PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position: off_box,
                        modifiers: Modifiers::default(),
                        click_count: 1,
                    }),
                );
                if pointer == Pointer::ReleasedMoved {
                    send(&mut cx, moved(away, false));
                }
            }
        }
    }
    let image = cx.capture_screenshot(handle).expect("a frame");
    let (width, height) = (image.width() as usize, image.height() as usize);
    Frame {
        raw: image.into_raw(),
        width,
        height,
        scale: width as f32 / WINDOW.0,
    }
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

/// The frames' differing device pixels (window px, plain, clipped).
fn differences(plain: &Frame, clipped: &Frame) -> Vec<(f32, f32, [u8; 3], [u8; 3])> {
    assert_eq!((plain.width, plain.height), (clipped.width, clipped.height));
    let mut out = Vec::new();
    for y in 0..plain.height {
        for x in 0..plain.width {
            let (a, b) = (plain.device(x, y), clipped.device(x, y));
            if a != b {
                out.push((
                    (x as f32 + 0.5) / plain.scale,
                    (y as f32 + 0.5) / plain.scale,
                    a,
                    b,
                ));
            }
        }
    }
    out
}

/// Every device pixel of the frame, against the container's curves:
/// inside the padding box's curve `clipped` is `plain`; in the ring, the
/// border's green; past the outer curve, the host's blue. Returns how
/// many pixels `plain` paints past the outer curve that aren't blue (the
/// thumb poking out, where the scene puts it at a corner).
fn check_clip(what: &str, plain: &Frame, clipped: &Frame) -> usize {
    let outer = PANEL;
    let inner = (PANEL.0 + 1., PANEL.1 + 1., PANEL.2 - 1., PANEL.3 - 1.);
    let mut wrong = Vec::new();
    let (mut inside, mut ring, mut outside, mut poke) = (0, 0, 0, 0);
    for dy in 0..clipped.height {
        for dx in 0..clipped.width {
            let (x, y) = (
                (dx as f32 + 0.5) / clipped.scale,
                (dy as f32 + 0.5) / clipped.scale,
            );
            let si = rrect_sdf(inner, RADIUS - 1., x, y);
            let so = rrect_sdf(outer, RADIUS, x, y);
            let got = clipped.device(dx, dy);
            let want = if si <= -0.5 {
                inside += 1;
                plain.device(dx, dy)
            } else if si >= 0.25 && so <= -0.25 {
                ring += 1;
                GREEN
            } else if so >= 0.25 {
                outside += 1;
                if off(plain.device(dx, dy), BLUE) > 2 {
                    poke += 1;
                }
                BLUE
            } else {
                continue;
            };
            if off(got, want) > 1 {
                wrong.push((x, y, got, want));
            }
        }
    }
    assert!(
        inside > 1000 && ring > 100 && outside > 1000,
        "{what}: {inside} {ring} {outside}"
    );
    assert!(
        wrong.is_empty(),
        "{what}: {} pixels wrong, the first {:?}",
        wrong.len(),
        &wrong[..wrong.len().min(6)]
    );
    poke
}

/// A thumb at the container's corner, at the end (or start) of its track:
/// cut on the padding box's curve, its own corners kept where they are the
/// tighter, nothing past the curve; where gpui-component's own thumb
/// pokes out.
#[test]
fn a_thumb_at_the_containers_corner_is_cut_on_its_curve() {
    if !metal() {
        return;
    }
    let cases = [
        // The vertical thumb at the end of its track: the bottom right.
        ("down, at the end", 30., false, At::End, true),
        // Its end 2 px above the track's (6 px of scroll short of it).
        (
            "down, 6 px short of the end",
            30.,
            false,
            At::EndLess(6.),
            true,
        ),
        // Far enough up, the curve leaves it alone.
        (
            "down, 60 px short of the end",
            30.,
            false,
            At::EndLess(60.),
            false,
        ),
        // A box at the container's top: the thumb at the top right.
        (
            "down, at the top of a box at the top",
            0.,
            false,
            At::Start,
            true,
        ),
        // The sideways thumb: the bottom left, then the bottom right.
        ("across, at the start", 100., true, At::Start, true),
        ("across, at the end", 100., true, At::End, true),
    ];
    for (what, header, sideways, at, pokes) in cases {
        let spec = |clipped| Spec {
            header,
            sideways,
            clipped,
            outer: false,
        };
        let plain = shoot(spec(false), at, Pointer::Away, None);
        let clipped = shoot(spec(true), at, Pointer::Away, None);
        let poke = check_clip(what, &plain, &clipped);
        assert_eq!(
            poke > 4,
            pokes,
            "{what}: the plain thumb lights {poke} device px past the outer curve"
        );
        if !pokes {
            let diff = differences(&plain, &clipped);
            assert!(diff.is_empty(), "{what}: {:?}", &diff[..diff.len().min(6)]);
        }
    }
}

/// Away from the corners the clipped box draws gpui-component's thumb,
/// byte for byte: in the middle of its track, hovered (the hover colour),
/// dragged off the box (still the hover colour, as gpui-component's
/// active thumb), released there (the normal colour at once, before the
/// pointer moves again) and moved. And at the corner, hovered, the clip
/// is the same with the hover colour.
#[test]
fn the_thumb_is_gpui_components_in_every_state() {
    if !metal() {
        return;
    }
    let (_, inner_top, inner_right, inner_bottom) =
        (PANEL.0 + 1., PANEL.1 + 1., PANEL.2 - 1., PANEL.3 - 1.);
    let down = |clipped| Spec {
        header: 30.,
        sideways: false,
        clipped,
        outer: false,
    };
    let across = |clipped| Spec {
        header: 100.,
        sideways: true,
        clipped,
        outer: false,
    };
    // The thumb's middle, where the drawn frame has it: the strip's
    // middle column (row), from its first to its last lit pixel.
    let thumb_middle = |f: &Frame, sideways: bool| -> Point<f32> {
        let lit = |c: [u8; 3]| off(c, [0, 0, 0]) > 40;
        if sideways {
            let y = inner_bottom - 4.;
            let xs: Vec<f32> = (0..f.width)
                .map(|x| (x as f32 + 0.5) / f.scale)
                .filter(|x| *x > PANEL.0 + 12. && *x < inner_right - 12. && lit(f.at(*x, y)))
                .collect();
            point((xs[0] + xs[xs.len() - 1]) / 2., y)
        } else {
            let x = inner_right - 4.;
            let ys: Vec<f32> = (0..f.height)
                .map(|y| (y as f32 + 0.5) / f.scale)
                .filter(|y| *y > inner_top + 12. && *y < inner_bottom - 12. && lit(f.at(x, *y)))
                .collect();
            point(x, (ys[0] + ys[ys.len() - 1]) / 2.)
        }
    };
    for (name, spec, sideways) in [
        ("down", down as fn(bool) -> Spec, false),
        ("across", across, true),
    ] {
        let rest = shoot(spec(false), At::Middle, Pointer::Away, None);
        let mid = thumb_middle(&rest, sideways);
        let normal = rest.at(mid.x, mid.y);
        for pointer in [
            Pointer::Away,
            Pointer::OnThumb,
            Pointer::Dragging,
            Pointer::Released,
            Pointer::ReleasedMoved,
        ] {
            let plain = shoot(spec(false), At::Middle, pointer, Some(mid));
            let clipped = shoot(spec(true), At::Middle, pointer, Some(mid));
            let diff = differences(&plain, &clipped);
            let what = format!("{name} {pointer:?}");
            assert!(
                diff.is_empty(),
                "{what}: {} pixels differ, the first {:?}",
                diff.len(),
                &diff[..diff.len().min(6)]
            );
            // The states show: the hover colour on the thumb while it is
            // hovered or dragged, the normal one at rest.
            let now = clipped.at(mid.x, mid.y);
            let hot = matches!(pointer, Pointer::OnThumb | Pointer::Dragging);
            assert_eq!(
                off(now, normal) > 8,
                hot,
                "{what}: {now:?} against {normal:?}"
            );
        }
    }
    // At the corner, hovered: the clip holds in the hover colour.
    let rest = shoot(down(false), At::End, Pointer::Away, None);
    let mid = thumb_middle(&rest, false);
    let plain = shoot(down(false), At::End, Pointer::OnThumb, Some(mid));
    let clipped = shoot(down(true), At::End, Pointer::OnThumb, Some(mid));
    assert!(
        off(clipped.at(mid.x, mid.y), rest.at(mid.x, mid.y)) > 8,
        "hovered"
    );
    assert!(check_clip("down, at the end, hovered", &plain, &clipped) > 4);
}

// With a 30 px header the track runs from y=71 to 199.
const CUT: f32 = 135.;

#[test]
fn an_outer_scroller_cuts_the_whole_track_square() {
    if !metal() {
        return;
    }
    for (at, visible) in [(At::Start, true), (At::Middle, true), (At::End, false)] {
        let scene = |outer| {
            shoot(
                Spec {
                    header: 30.,
                    sideways: false,
                    clipped: outer,
                    outer,
                },
                at,
                Pointer::Away,
                None,
            )
        };
        // Crop the unmasked component's frame at the outer edge. The
        // thumb never touches a real panel corner in the visible area.
        let full = scene(false);
        let cut = scene(true);
        assert_eq!((full.width, full.height), (cut.width, cut.height));
        let mut lit = 0;
        for y in 0..cut.height {
            for x in 0..cut.width {
                let above = (y as f32 + 0.5) / cut.scale < CUT;
                let expected = if above { full.device(x, y) } else { BLUE };
                assert_eq!(cut.device(x, y), expected, "at ({x}, {y}), {at:?}");
                let col = (x as f32 + 0.5) / cut.scale;
                let row = (y as f32 + 0.5) / cut.scale;
                if (231.0..239.0).contains(&col) && (71.0..CUT).contains(&row) && expected[0] > 40 {
                    lit += 1;
                }
            }
        }
        assert_eq!(lit > 0, visible, "{at:?} thumb pixels: {lit}");
        if matches!(at, At::Middle) {
            for x in 231..239 {
                assert!(cut.at(x as f32 + 0.5, CUT - 0.5)[0] > 40);
            }
        }
    }
}
