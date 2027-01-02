//! U21c2y: the rounded cards' corners, read back pixel by pixel from
//! gpui's headless Metal renderer (no window on screen). Skipped without
//! Metal.
//!
//! Chromium clips the children of the cards' `overflow-hidden rounded-xl
//! border` (PermissionPrompt.tsx:152, McpElicitationPrompt.tsx:108,
//! Overlay.tsx:152) and of the ask's `overflow-hidden rounded-2xl`
//! (AskUserQuestionPrompt.tsx:347) to the card's inner curve, so outside a
//! card's curve only the backdrop shows. GPUI's content mask is a
//! rectangle: the footers' `bg-[var(--panel-2)]/50` (`/40` on the ask),
//! the deny panel's `bg-[var(--panel)]/60` and the inline ask's top strip
//! painted a square patch over the backdrop at the card's corners.
//!
//! The host is black. The backdrop (`bg-black/60`) and the cards' shadows
//! are black too, so the frame is black wherever no card is, however far
//! a shadow spreads: the card is the one box that isn't, and a pixel
//! outside its curve (past the antialiased edge) that isn't the
//! backdrop's black is a child's paint.
//!
//! U21c2z: the plan body's thin scrollbar thumb at the end of its track,
//! and the footer's `border-t` while it passes the panel's rounded bottom
//! (a short window, the body scrolled), are clipped to the panel's curve
//! too, as Chromium clips them (measured on a static page with the same
//! CSS in playwright's headless shell: the thumb is its 4 px box cut by
//! the 11 px padding-box curve; nothing of the border is lit past the
//! outer curve).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use claudius_prompts::target::samples;
use claudius_prompts::view::style::{Colors, PANEL_RADIUS, a, clipped_fill, panel};
use claudius_prompts::{ChatPrompts, FixturePrompts, PromptTarget};
use claudius_theme::Rgba;
use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, Window, WindowBounds, WindowOptions, div, point,
    px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
use serde_json::json;

/// The ask's `rounded-2xl`.
const ASK_RADIUS: f32 = 16.;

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

fn bytes(c: Rgba) -> [u8; 3] {
    hsla_bytes(claudius_gpui_theme::hsla(c))
}

fn hsla_bytes(c: Hsla) -> [u8; 3] {
    let c = gpui::Rgba::from(c);
    let byte = |v: f32| (v * 255.).round() as u8;
    [byte(c.r), byte(c.g), byte(c.b)]
}

/// `src` over `dst` (straight alpha), as bytes.
fn over(src: Hsla, dst: [u8; 3]) -> [u8; 3] {
    let s = gpui::Rgba::from(src);
    let mix = |c: f32, d: u8| (c * 255. * s.a + f32::from(d) * (1. - s.a)).round() as u8;
    [mix(s.r, dst[0]), mix(s.g, dst[1]), mix(s.b, dst[2])]
}

fn off(a: [u8; 3], b: [u8; 3]) -> u8 {
    a.iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(y))
        .max()
        .unwrap_or(0)
}

const BLACK: [u8; 3] = [0, 0, 0];

/// A captured frame, read at window positions.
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

    /// The device pixel through window (x, y).
    fn at(&self, x: f32, y: f32) -> [u8; 3] {
        self.device((x * self.scale) as usize, (y * self.scale) as usize)
    }

    /// The box (window px: left, top, right, bottom) of every pixel that
    /// isn't black.
    fn lit_box(&self) -> (f32, f32, f32, f32) {
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
        for y in 0..self.height {
            for x in 0..self.width {
                if off(self.device(x, y), BLACK) > 2 {
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x + 1);
                    y1 = y1.max(y + 1);
                }
            }
        }
        assert!(x0 < x1 && y0 < y1, "a card is drawn");
        let s = self.scale;
        (x0 as f32 / s, y0 as f32 / s, x1 as f32 / s, y1 as f32 / s)
    }

    /// Every device pixel of `card`'s `corner` square (side `r`) whose
    /// centre is more than a pixel outside the card's curve, with its
    /// colour.
    fn outside(
        &self,
        card: (f32, f32, f32, f32),
        r: f32,
        corner: Corner,
    ) -> Vec<(f32, f32, [u8; 3])> {
        let (l, t, rt, b) = card;
        let s = self.scale;
        let (cx, cy) = corner.centre(card, r);
        let (x0, y0) = match corner {
            Corner::TopLeft => (l, t),
            Corner::TopRight => (rt - r, t),
            Corner::BottomLeft => (l, b - r),
            Corner::BottomRight => (rt - r, b - r),
        };
        let mut out = Vec::new();
        for dy in 0..(r * s) as usize {
            for dx in 0..(r * s) as usize {
                let (x, y) = (x0 + (dx as f32 + 0.5) / s, y0 + (dy as f32 + 0.5) / s);
                if (x - cx).hypot(y - cy) > r + 1. {
                    out.push((x, y, self.at(x, y)));
                }
            }
        }
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    const ALL: [Corner; 4] = [
        Corner::TopLeft,
        Corner::TopRight,
        Corner::BottomLeft,
        Corner::BottomRight,
    ];

    /// The centre of the corner's curve, `r` in from both edges.
    fn centre(self, (l, t, rt, b): (f32, f32, f32, f32), r: f32) -> (f32, f32) {
        match self {
            Corner::TopLeft => (l + r, t + r),
            Corner::TopRight => (rt - r, t + r),
            Corner::BottomLeft => (l + r, b - r),
            Corner::BottomRight => (rt - r, b - r),
        }
    }

    /// A point inside the card's inner curve by 2 px, on the corner's
    /// diagonal: what a child at the corner paints there.
    fn inside(self, card: (f32, f32, f32, f32), r: f32) -> (f32, f32) {
        let (cx, cy) = self.centre(card, r);
        let d = (r - 3.) * std::f32::consts::FRAC_1_SQRT_2;
        match self {
            Corner::TopLeft => (cx - d, cy - d),
            Corner::TopRight => (cx + d, cy - d),
            Corner::BottomLeft => (cx - d, cy + d),
            Corner::BottomRight => (cx + d, cy + d),
        }
    }
}

struct Host {
    prompts: ChatPrompts,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .relative()
            .bg(gpui::black())
            .flex()
            .flex_col()
            .child(self.prompts.inline.clone())
            .child(self.prompts.overlays.clone())
    }
}

/// One card on screen.
struct Scene {
    name: &'static str,
    seed: &'static str,
    window: (f32, f32),
    radius: f32,
    /// Drives the cards once they're drawn.
    setup: fn(&ChatPrompts, &mut Window, &mut App),
    /// What the card paints just inside its corners (top left, top right,
    /// bottom left, bottom right), where a check is made.
    inside: fn(&Colors) -> [Option<[u8; 3]>; 4],
    /// The corners whose outside is checked.
    outside: &'static [Corner],
}

fn stage(theme: ThemeName, scene: &Scene) -> (HeadlessAppContext, AnyWindowHandle, Entity<Host>) {
    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(AppleTextSystem::new()),
        Arc::new(IconAssets),
        || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(theme, cx);
    });
    let t = FixturePrompts::new("s1");
    let unknown = samples::seed(&t, scene.seed);
    assert!(unknown.is_empty(), "{unknown:?}");
    let target: Arc<dyn PromptTarget> = t;
    let (w, hgt) = scene.window;
    let (handle, host) = cx
        .update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(w), px(hgt)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_, cx| {
                    cx.new(|cx| Host {
                        prompts: ChatPrompts::new(target, theme, cx),
                    })
                },
            )
        })
        .expect("the window");
    draw(&mut cx, handle);
    let setup = scene.setup;
    let h2 = host.clone();
    cx.update_window(handle, |_, window, cx| {
        let p = h2.read(cx).prompts.clone();
        setup(&p, window, cx);
    })
    .expect("the window");
    draw(&mut cx, handle);
    (cx, handle, host)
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

fn frame(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, window_w: f32) -> Frame {
    let image = cx.capture_screenshot(handle).expect("a frame");
    let (width, height) = (image.width() as usize, image.height() as usize);
    Frame {
        raw: image.into_raw(),
        width,
        height,
        scale: width as f32 / window_w,
    }
}

/// The colour the footers paint: `bg-[var(--panel-2)]/50` over the card.
fn footer(c: &Colors) -> [u8; 3] {
    over(a(c.panel_2, 50.), bytes(c.panel))
}

fn ask_strip(c: &Colors) -> [u8; 3] {
    over(a(c.panel_2, 40.), bytes(c.panel))
}

/// Scrolls the plan's body so the footer's top border is `D` px above the
/// panel's inner bottom (the body's bottom): the footer, the body's last
/// child, is `h` high, so its top is there at an offset of `max - h + D`.
fn footer_border_at<const D: u32>(p: &ChatPrompts, _: &mut Window, cx: &mut App) {
    let v = p.overlays.read(cx).plan().cloned().expect("the plan");
    let scroll = v.read(cx).body_scroll();
    // Children of `plan-overlay-body` when not editing: note (0), preview (1),
    // feedback row (2), footer (3).
    let footer = scroll.bounds_for_item(3).expect("the footer");
    let max = scroll.max_offset().y;
    let offset = max - footer.size.height + px(D as f32);
    assert!(
        offset > px(0.),
        "the body scrolls past the footer's top: {max:?}"
    );
    scroll.set_offset(point(px(0.), -offset));
}

fn scenes() -> Vec<Scene> {
    const ALL: &[Corner] = &Corner::ALL;
    vec![
        Scene {
            name: "permission",
            seed: "permission-queue",
            window: (1280., 800.),
            radius: PANEL_RADIUS,
            setup: |_, _, _| {},
            inside: |c| {
                let (p, f) = (Some(bytes(c.panel)), Some(footer(c)));
                [p, p, f, f]
            },
            outside: ALL,
        },
        Scene {
            name: "permission-deny-feedback",
            seed: "permission",
            window: (1280., 800.),
            radius: PANEL_RADIUS,
            setup: |p, window, cx| {
                let v = p.overlays.read(cx).permission().cloned().expect("the card");
                v.update(cx, |v, cx| v.toggle_deny(window, cx));
            },
            // `bg-[var(--panel)]/60` over the card.
            inside: |c| [Some(bytes(c.panel)); 4],
            outside: ALL,
        },
        Scene {
            name: "elicitation",
            seed: "elicitation",
            window: (1280., 800.),
            radius: PANEL_RADIUS,
            setup: |_, _, _| {},
            inside: |c| {
                let (p, f) = (Some(bytes(c.panel)), Some(footer(c)));
                [p, p, f, f]
            },
            outside: ALL,
        },
        Scene {
            name: "plan",
            seed: "plan-mode,plan",
            window: (1280., 800.),
            radius: PANEL_RADIUS,
            setup: |_, _, _| {},
            inside: |c| {
                let (p, f) = (Some(bytes(c.panel)), Some(footer(c)));
                [p, p, f, f]
            },
            outside: ALL,
        },
        // The body scrolled so the footer runs on under the panel's bottom,
        // which cuts it. The scrollbar's strip is the bottom right's 8 px
        // (no track: the panel shows).
        Scene {
            name: "plan-long",
            seed: "plan-mode,plan-long",
            window: (1280., 800.),
            radius: PANEL_RADIUS,
            setup: footer_border_at::<20>,
            inside: |c| {
                let (p, f) = (Some(bytes(c.panel)), Some(footer(c)));
                [p, p, f, p]
            },
            outside: ALL,
        },
        Scene {
            name: "plan-long-scrolled",
            seed: "plan-mode,plan-long",
            window: (1280., 800.),
            radius: PANEL_RADIUS,
            setup: |p, _, cx| {
                let v = p.overlays.read(cx).plan().cloned().expect("the plan");
                v.read(cx).body_scroll().scroll_to_bottom();
            },
            // The body's thumb at the end of its track: inside the curve
            // at the bottom right, cut by it (U21c2z).
            inside: |c| {
                let p = Some(bytes(c.panel));
                [p, p, Some(footer(c)), Some(bytes(c.border))]
            },
            outside: ALL,
        },
        // A short window, the body scrolled so the footer's top border is
        // 1, 2 or 4 px above the panel's inner bottom: it ends on the
        // curve, as the panel clips it (U21c2z).
        Scene {
            name: "plan-footer-border-1",
            seed: "plan-mode,plan-long",
            window: (1280., 400.),
            radius: PANEL_RADIUS,
            setup: footer_border_at::<1>,
            inside: |c| {
                [
                    Some(bytes(c.panel)),
                    Some(bytes(c.panel)),
                    Some(bytes(c.panel)),
                    None,
                ]
            },
            outside: ALL,
        },
        Scene {
            name: "plan-footer-border-2",
            seed: "plan-mode,plan-long",
            window: (1280., 400.),
            radius: PANEL_RADIUS,
            setup: footer_border_at::<2>,
            inside: |c| {
                [
                    Some(bytes(c.panel)),
                    Some(bytes(c.panel)),
                    Some(bytes(c.panel)),
                    None,
                ]
            },
            outside: ALL,
        },
        Scene {
            name: "plan-footer-border-4",
            seed: "plan-mode,plan-long",
            window: (1280., 400.),
            radius: PANEL_RADIUS,
            setup: footer_border_at::<4>,
            inside: |c| {
                [
                    Some(bytes(c.panel)),
                    Some(bytes(c.panel)),
                    Some(bytes(c.panel)),
                    None,
                ]
            },
            outside: ALL,
        },
        // A short window: the 55vh editor runs on under the panel's
        // bottom (the body scrolls), its `focus:bg-[var(--panel-2)]` cut
        // by the panel's curve.
        Scene {
            name: "plan-edit-short",
            seed: "plan-mode,plan",
            window: (1280., 280.),
            radius: PANEL_RADIUS,
            setup: |p, window, cx| {
                let v = p.overlays.read(cx).plan().cloned().expect("the plan");
                v.update(cx, |v, cx| v.edit(window, cx));
            },
            inside: |c| {
                let p = Some(bytes(c.panel));
                [p, p, Some(bytes(c.panel_2)), p]
            },
            outside: ALL,
        },
        Scene {
            name: "ask-resurrected",
            seed: "",
            window: (1280., 800.),
            radius: ASK_RADIUS,
            setup: |p, _, cx| {
                let input = json!({ "questions": samples::ask_two("old")["questions"].clone() });
                p.reopen_ask("toolu_old", &input, cx);
            },
            inside: |c| {
                let (p, f) = (Some(bytes(c.panel)), Some(ask_strip(c)));
                [p, p, f, f]
            },
            outside: ALL,
        },
        // The live ask, inline: its tool-call strip on top, the footer
        // under, both `bg-[var(--panel-2)]/40`.
        Scene {
            name: "ask-inline",
            seed: "ask",
            window: (1280., 800.),
            radius: ASK_RADIUS,
            setup: |_, _, _| {},
            inside: |c| [Some(ask_strip(c)); 4],
            outside: ALL,
        },
    ]
}

/// The card's corners: outside each curve, the backdrop's black; just
/// inside, what the card's corner rows paint. Light and dark, each card.
#[test]
fn nothing_paints_outside_the_cards_rounded_corners() {
    if !metal() {
        return;
    }
    for theme in [ThemeName::Dark, ThemeName::Light] {
        let c = Colors::of(theme);
        for scene in scenes() {
            let (mut cx, handle, _host) = stage(theme, &scene);
            let f = frame(&mut cx, handle, scene.window.0);
            let what = format!("{theme:?} {}", scene.name);
            let backdrop = f.at(1., 1.);
            assert!(
                off(backdrop, BLACK) <= 1,
                "{what}: the backdrop is {backdrop:?}"
            );
            let card = f.lit_box();
            let (l, t, r, b) = card;
            assert!(r - l > 300. && b - t > 100., "{what}: the card is {card:?}");
            let radius = scene.radius;
            for corner in scene.outside {
                let px = f.outside(card, radius, *corner);
                assert!(
                    px.len() > 40,
                    "{what} {corner:?}: {} pixels checked",
                    px.len()
                );
                let stray: Vec<_> = px
                    .iter()
                    .filter(|(_, _, got)| off(*got, backdrop) > 2)
                    .collect();
                assert!(
                    stray.is_empty(),
                    "{what} {corner:?}: {} of {} pixels outside the curve aren't the \
                     backdrop {backdrop:?}, the first {:?} (card {card:?})",
                    stray.len(),
                    px.len(),
                    &stray[..stray.len().min(4)]
                );
            }
            for (corner, want) in Corner::ALL.into_iter().zip((scene.inside)(&c)) {
                let Some(want) = want else { continue };
                let (x, y) = corner.inside(card, radius);
                let got = f.at(x, y);
                assert!(
                    off(got, want) <= 3,
                    "{what} {corner:?}: inside the curve at ({x}, {y}) is {got:?}, not {want:?}"
                );
            }
        }
    }
}

/// Up column `x` from `y` to the first pixel of `border` (a row's top
/// border): its y.
fn border_above(f: &Frame, x: f32, y: f32, border: [u8; 3]) -> f32 {
    let mut y = y;
    while y > 0. {
        if off(f.at(x, y), border) <= 3 {
            return y;
        }
        y -= 0.5;
    }
    panic!("no border above ({x}, {y})");
}

/// Square where the card doesn't round them: the permission card's
/// buttons row above the open deny panel; the plan editor above the
/// footer; the footer beside the scrollbar's strip, where the panel's
/// curve leaves it all but square (Chromium cuts under half a pixel).
#[test]
fn rows_off_the_curve_stay_square() {
    if !metal() {
        return;
    }
    for theme in [ThemeName::Dark, ThemeName::Light] {
        let c = Colors::of(theme);
        let border = bytes(c.border);
        let all = scenes();
        let scene = |name: &str| all.iter().find(|s| s.name == name).expect("a scene");

        // The buttons row's bottom left, just above the deny panel's
        // top border, 0.5 px in from the card's border.
        let s = scene("permission-deny-feedback");
        let (mut cx, handle, _host) = stage(theme, s);
        let f = frame(&mut cx, handle, s.window.0);
        let (l, _, _, b) = f.lit_box();
        let x = l + 1.5;
        let y = border_above(&f, x, b - PANEL_RADIUS - 2., border);
        let got = f.at(x, y - 1.5);
        assert!(
            off(got, footer(&c)) <= 3,
            "{theme:?}: the buttons row's corner above the deny panel is {got:?}, not {:?}",
            footer(&c)
        );

        // The editor's bottom left, just above the footer's top border.
        let s = Scene {
            name: "plan-edit",
            window: (1280., 800.),
            ..scene_copy(scene("plan-edit-short"))
        };
        let (mut cx, handle, _host) = stage(theme, &s);
        let f = frame(&mut cx, handle, s.window.0);
        let (l, _, _, b) = f.lit_box();
        let x = l + 1.5;
        let y = border_above(&f, x, b - PANEL_RADIUS - 2., border);
        let got = f.at(x, y - 1.5);
        assert!(
            off(got, bytes(c.panel_2)) <= 3,
            "{theme:?}: the editor's corner above the footer is {got:?}"
        );

        // The cut footer's bottom right, left of the scrollbar's 8 px.
        let s = scene("plan-long");
        let (mut cx, handle, _host) = stage(theme, s);
        let f = frame(&mut cx, handle, s.window.0);
        let (_, _, r, b) = f.lit_box();
        let got = f.at(r - 1. - 8. - 1.5, b - 1. - 1.5);
        assert!(
            off(got, footer(&c)) <= 3,
            "{theme:?}: the cut footer's corner by the scrollbar is {got:?}, not {:?}",
            footer(&c)
        );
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

/// U21c2z: what the panel's curve cuts reaches the curve and no further,
/// pixel by pixel, half a pixel from each edge (the panel's border, painted
/// over the children, is opaque in its 1 px ring; past the outer curve by a
/// quarter pixel the panel paints nothing, so only a child could).
///
/// - The body's thumb at the end of its track (plan-long-scrolled): in the
///   scrollbar's 8 px, its 4 px box inside the panel's padding-box curve
///   (11 px about the outer 12's centre), the panel's colour in the rest
///   of that curve, the panel's border in the ring, the backdrop outside.
/// - The footer's top border 1, 2 and 4 px above the panel's inner bottom:
///   along its row at the bottom left, the border's colour up to the
///   inner curve (no gap before the panel's own border ring, the same
///   colour), the ring, then the backdrop (no square end past it).
#[test]
fn the_cut_thumb_and_border_reach_the_curve() {
    if !metal() {
        return;
    }
    for theme in [ThemeName::Dark, ThemeName::Light] {
        let c = Colors::of(theme);
        let (border, panel_bg) = (bytes(c.border), bytes(c.panel));
        let all = scenes();
        let scene = |name: &str| all.iter().find(|s| s.name == name).expect("a scene");

        let s = scene("plan-long-scrolled");
        let (mut cx, handle, _host) = stage(theme, s);
        let f = frame(&mut cx, handle, s.window.0);
        let card = f.lit_box();
        let (l, t, r, b) = card;
        let inner = (l + 1., t + 1., r - 1., b - 1.);
        let thumb = (r - 9., b - 61., r - 1., b - 1.);
        let mut checked = [0; 4];
        let mut wrong = Vec::new();
        for dy in ((b - 14.) * f.scale) as usize..(b * f.scale) as usize {
            for dx in ((r - 9.) * f.scale) as usize..(r * f.scale) as usize {
                let (x, y) = ((dx as f32 + 0.5) / f.scale, (dy as f32 + 0.5) / f.scale);
                let si = rrect_sdf(inner, PANEL_RADIUS - 1., x, y);
                let so = rrect_sdf(card, PANEL_RADIUS, x, y);
                let st = rrect_sdf(thumb, 4., x, y);
                let (k, want) = if si <= -0.5 && st <= -0.5 {
                    (0, border)
                } else if si <= -0.5 && st >= 0.25 {
                    (1, panel_bg)
                } else if si >= 0.25 && so <= -0.25 {
                    (2, border)
                } else if so >= 0.25 {
                    (3, BLACK)
                } else {
                    continue;
                };
                checked[k] += 1;
                let got = f.device(dx, dy);
                if off(got, want) > 3 {
                    wrong.push((x, y, k, got, want));
                }
            }
        }
        assert!(
            checked[0] > 40 && checked[2] > 4 && checked[3] > 4,
            "{theme:?} thumb: {checked:?} pixels (thumb, panel, ring, backdrop)"
        );
        assert!(
            wrong.is_empty(),
            "{theme:?} thumb (card {card:?}): {} pixels wrong, the first {:?}",
            wrong.len(),
            &wrong[..wrong.len().min(6)]
        );

        for d in [1., 2., 4.] {
            let name = format!("plan-footer-border-{d}");
            let s = scene(&name);
            let (mut cx, handle, _host) = stage(theme, s);
            let f = frame(&mut cx, handle, s.window.0);
            let card = f.lit_box();
            let (l, t, r, b) = card;
            let inner = (l + 1., t + 1., r - 1., b - 1.);
            // The border's row: its top `d` above the inner bottom.
            let top = b - 1. - d;
            let mut checked = [0; 3];
            let mut wrong = Vec::new();
            for dy in (top * f.scale) as usize..((top + 1.) * f.scale) as usize {
                for dx in (l * f.scale) as usize..((l + 24.) * f.scale) as usize {
                    let (x, y) = ((dx as f32 + 0.5) / f.scale, (dy as f32 + 0.5) / f.scale);
                    let si = rrect_sdf(inner, PANEL_RADIUS - 1., x, y);
                    let so = rrect_sdf(card, PANEL_RADIUS, x, y);
                    let (k, want) = if si <= -0.5 {
                        (0, border)
                    } else if si >= 0.25 && so <= -0.25 {
                        (1, border)
                    } else if so >= 0.25 {
                        (2, BLACK)
                    } else {
                        continue;
                    };
                    checked[k] += 1;
                    let got = f.device(dx, dy);
                    if off(got, want) > 3 {
                        wrong.push((x, y, k, got, want));
                    }
                }
            }
            assert!(
                checked[0] > 10 && checked[1] > 0 && checked[2] > 0,
                "{theme:?} {name}: {checked:?} pixels (border, ring, backdrop)"
            );
            assert!(
                wrong.is_empty(),
                "{theme:?} {name} (card {card:?}): {} pixels wrong, the first {:?}",
                wrong.len(),
                &wrong[..wrong.len().min(6)]
            );
        }
    }
}

fn scene_copy(s: &Scene) -> Scene {
    Scene {
        name: s.name,
        seed: s.seed,
        window: s.window,
        radius: s.radius,
        setup: s.setup,
        inside: s.inside,
        outside: s.outside,
    }
}

/// [`clipped_fill`] alone: a 200 x 120 panel (12 px corners, 1 px border)
/// whose body scrolls a 40 px row under the panel's bottom. Wherever the
/// row stands, the frame is Chromium's clip: the row's colour inside both
/// the row and the panel's inner curve, the panel's colour elsewhere inside
/// the curve, and the black host outside the panel's curve. The row's
/// bottom 30, 5 and 0 px above the panel's inner bottom, 20 px under it,
/// and only its top 6 px in view; full width, and 8 px short of the right
/// as beside a scrollbar.
#[test]
fn clipped_fill_is_the_rows_part_inside_the_panels_curve() {
    if !metal() {
        return;
    }
    struct Rows {
        colors: Colors,
        scroll: ScrollHandle,
        inset: f32,
    }
    impl Render for Rows {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().bg(gpui::black()).p(px(40.)).child(
                panel(&self.colors, 200.).h(px(120.)).child(
                    div()
                        .id("body")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .child(div().h(px(150.)))
                        .child(
                            div()
                                .relative()
                                .h(px(40.))
                                .mr(px(self.inset))
                                .child(clipped_fill(gpui::red(), PANEL_RADIUS)),
                        )
                        .child(div().h(px(200.))),
                ),
            )
        }
    }
    const WINDOW: (f32, f32) = (300., 220.);
    // The panel's outer and inner boxes (window px).
    let outer = (40., 40., 240., 160.);
    let inner = (41., 41., 239., 159.);
    let red = hsla_bytes(gpui::red());
    // A rounded box's signed distance (negative inside).
    let sdf = |(l, t, r, b): (f32, f32, f32, f32), rad: f32, x: f32, y: f32| {
        let qx = x.clamp(l + rad, r - rad);
        let qy = y.clamp(t + rad, b - rad);
        (x - qx).hypot(y - qy) - rad
    };
    for theme in [ThemeName::Dark, ThemeName::Light] {
        let colors = Colors::of(theme);
        let panel_bg = bytes(colors.panel);
        assert!(off(panel_bg, red) > 40 && off(panel_bg, BLACK) > 10);
        for inset in [0., 8.] {
            // The row's bottom (window px), and the scroll that puts it
            // there: its top is 41 + 150 - offset.
            for bottom in [129., 154., 159., 179., 193.] {
                let offset = 41. + 150. + 40. - bottom;
                let mut cx = HeadlessAppContext::with_platform(
                    Arc::new(AppleTextSystem::new()),
                    Arc::new(IconAssets),
                    || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
                );
                cx.update(|cx| {
                    gpui_kit::init(cx);
                    claudius_gpui_theme::init(theme, cx);
                });
                let scroll = ScrollHandle::new();
                let rows_scroll = scroll.clone();
                let (handle, _rows) = cx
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
                                cx.new(|_| Rows {
                                    colors,
                                    scroll: rows_scroll,
                                    inset,
                                })
                            },
                        )
                    })
                    .expect("the window");
                draw(&mut cx, handle);
                scroll.set_offset(point(px(0.), px(-offset)));
                draw(&mut cx, handle);
                assert_eq!(scroll.offset().y, px(-offset), "the scroll holds");
                let f = frame(&mut cx, handle, WINDOW.0);
                let row = (41., bottom - 40., 239. - inset, bottom);
                let what = format!("{theme:?} inset {inset} bottom {bottom}");
                let (mut red_n, mut panel_n, mut black_n) = (0, 0, 0);
                let mut wrong = Vec::new();
                for dy in 0..(WINDOW.1 * f.scale) as usize {
                    for dx in 0..(WINDOW.0 * f.scale) as usize {
                        let x = (dx as f32 + 0.5) / f.scale;
                        let y = (dy as f32 + 0.5) / f.scale;
                        let got = f.device(dx, dy);
                        let want = if sdf(outer, 12., x, y) > 1. {
                            black_n += 1;
                            BLACK
                        } else if sdf(inner, 11., x, y) < -1. {
                            let in_row = x > row.0 + 1.
                                && x < row.2 - 1.
                                && y > row.1 + 1.
                                && y < row.3 - 1.;
                            let off_row = x < row.0 - 1.
                                || x > row.2 + 1.
                                || y < row.1 - 1.
                                || y > row.3 + 1.;
                            if in_row {
                                red_n += 1;
                                red
                            } else if off_row {
                                panel_n += 1;
                                panel_bg
                            } else {
                                continue;
                            }
                        } else {
                            continue;
                        };
                        if off(got, want) > 2 {
                            wrong.push((x, y, got, want));
                        }
                    }
                }
                assert!(red_n > 100 && panel_n > 100 && black_n > 1000, "{what}");
                assert!(
                    wrong.is_empty(),
                    "{what}: {} pixels wrong, the first {:?}",
                    wrong.len(),
                    &wrong[..wrong.len().min(6)]
                );
            }
        }
    }
}
