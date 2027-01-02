//! U43a1, U43b: the cards' feedback fields against headless Chromium
//! (`rust/scripts/plan-editor-clip.test.mjs`, its third test): the plan
//! card's "Tell Claude what to change" (PlanOverlay.tsx:159-180) and the
//! permission card's deny feedback (PermissionPrompt.tsx:670-704), which
//! have the same label and textarea classes and `rows={2}`.
//!
//! Chromium, in both cards and both themes: the box 16 px in and 32 down
//! in its row, the row's content wide, 50 px tall, 6 px corners; its text
//! 12 px Geist on 16 px lines from 9 px in (a 1 px border and `p-2`),
//! "Keep the old API" 90.234 px wide; `--foreground` on `--panel-2`, the
//! border `--border` and, with the focus, `--accent` at 60% over the
//! box's background. The labels are tracked: 218.734 px and 173.734 px.
//! The deny panel is 139 px (620 and 460 px cards): the box 32 px down,
//! 7 px of line under it, the `mt-2` row 97 down with 30 px buttons.
//!
//! Natively both boxes were gpui-component's default Medium input (14 px
//! text on 20 px lines, 11 / 9 px in, the input theme's colours and focus
//! ring), the labels untracked, and the deny box 56 px over 26 px buttons
//! (a 134 px panel).
//!
//! macOS (the CoreText text system; the colours through the headless
//! Metal renderer, skipped without one).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::icons::IconAssets;
use claudius_gpui_theme::{ThemeName, fonts};
use claudius_prompts::target::samples;
use claudius_prompts::view::feedback;
use claudius_prompts::view::style::{Colors, a, h};
use claudius_prompts::{ChatPrompts, FixturePrompts, PromptTarget};
use claudius_theme::Rgba;
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, Hsla,
    IntoElement, Modifiers, ParentElement as _, Pixels, Render, Styled as _, TestAppContext,
    TestDispatcher, VisualTestContext, Window, WindowBounds, WindowOptions, div, point, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
use gpui_kit::Focusable as _;
use gpui_kit::component::input::TextareaState;
use serde_json::{Value, json};

/// The text Chromium measured in the boxes' font.
const SAMPLE: &str = "Keep the old API";
/// Its width there: 12 px Geist.
const SAMPLE_W: f32 = 90.234_375;

struct Host {
    prompts: ChatPrompts,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // The app's root sets the page's Geist (claudius-app's `ui.rs`, the
        // body's `font-family: var(--font-sans)`).
        div()
            .size_full()
            .relative()
            .font_family(fonts::SANS)
            .child(self.prompts.overlays.clone())
    }
}

fn target(events: &[Value]) -> Arc<dyn PromptTarget> {
    let t = FixturePrompts::new("s1");
    t.update(|s| s.permission_mode = Some(json!("plan")));
    for e in events {
        t.event(e.clone());
    }
    t
}

/// A card's feedback field, as the tests reach it.
#[derive(Clone, Copy, Debug)]
enum Card {
    Plan,
    Permission,
}

impl Card {
    fn events(self) -> Vec<Value> {
        match self {
            Card::Plan => vec![samples::plan("plan-1")],
            Card::Permission => vec![samples::permission_bash("p1")],
        }
    }

    /// The row the box is in, the box, and the label.
    fn selectors(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Card::Plan => ("plan-feedback-row", "plan-feedback", "plan-feedback-label"),
            Card::Permission => (
                "permission-deny-panel",
                "permission-deny-feedback",
                "permission-deny-label",
            ),
        }
    }

    /// Shows the field: the plan's is there; "Deny…" opens the deny
    /// panel (its box takes the focus, `autoFocus`).
    fn show(self, host: &Entity<Host>, window: &mut Window, cx: &mut gpui::App) {
        if let Card::Permission = self {
            let v = host
                .read(cx)
                .prompts
                .overlays
                .read(cx)
                .permission()
                .cloned();
            v.expect("the card")
                .update(cx, |v, cx| v.toggle_deny(window, cx));
        }
    }

    fn input(self, host: &Entity<Host>, cx: &gpui::App) -> Entity<TextareaState> {
        let overlays = host.read(cx).prompts.overlays.read(cx);
        match self {
            Card::Plan => overlays.plan().expect("the plan").read(cx).feedback_input(),
            Card::Permission => overlays
                .permission()
                .expect("the card")
                .read(cx)
                .feedback_input(),
        }
        .expect("the feedback box")
    }
}

// ---- layout (CoreText) ------------------------------------------------------

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    cx
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

/// `card`'s field shown in a `w` x `h` window.
fn open(
    app: &mut TestAppContext,
    card: Card,
    (w, h): (f32, f32),
) -> (Entity<Host>, &mut VisualTestContext) {
    let target = target(&card.events());
    let (host, cx) = app.add_window_view(|_, cx| Host {
        prompts: ChatPrompts::new(target, ThemeName::Dark, cx),
    });
    cx.simulate_resize(size(px(w), px(h)));
    settle(cx);
    cx.update(|window, cx| card.show(&host, window, cx));
    settle(cx);
    (host, cx)
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

/// `selector`'s box from `parent`'s origin: (left, top, width, height).
fn place(cx: &mut VisualTestContext, parent: &'static str, selector: &'static str) -> [f32; 4] {
    let (p, b) = (bounds(cx, parent), bounds(cx, selector));
    [
        f32::from(b.left() - p.left()),
        f32::from(b.top() - p.top()),
        f32::from(b.size.width),
        f32::from(b.size.height),
    ]
}

/// The box in its row, the text inside it, and the label's tracking: the
/// same in both cards.
#[test]
fn both_feedback_boxes_are_chromium_s_inside() {
    for card in [Card::Plan, Card::Permission] {
        let mut app = app();
        let (host, cx) = open(&mut app, card, (1280., 800.));
        let (row, box_, label) = card.selectors();
        let at = format!("{card:?}");

        // 16 px in, 32 down, the row's content wide, 50 tall.
        let row_w = f32::from(bounds(cx, row).size.width);
        assert_eq!(place(cx, row, box_), [16., 32., row_w - 32., 50.], "{at}");

        // The text: 9 px in from the box's left and top edges, 12 px
        // Geist (the sample Chromium's width) on 16 px lines.
        let input = cx.read(|cx| card.input(&host, cx));
        cx.update(|window, cx| window.focus(&input.focus_handle(cx), cx));
        cx.simulate_input(SAMPLE);
        settle(cx);
        let (first, sample, line) = cx.read(|cx| {
            let s = input.read(cx);
            (
                s.range_to_bounds(&(0..1)).expect("drawn"),
                s.range_to_bounds(&(0..SAMPLE.len())).expect("drawn"),
                s.line_height(),
            )
        });
        let origin = bounds(cx, box_).origin;
        assert_eq!(first.origin - origin, point(px(9.), px(9.)), "{at}");
        assert_eq!(line, Some(px(16.)), "{at}");
        let w = f32::from(sample.size.width);
        assert!((w - SAMPLE_W).abs() < 0.05, "{at}: the sample is {w} px");

        // `tracking-wide`: 0.25 px after each of the label's characters,
        // Chromium's width rounded up (GPUI's text box is).
        let want: f64 = match card {
            Card::Plan => 218.734_375,
            Card::Permission => 173.734_375,
        };
        let text = match card {
            Card::Plan => "plan-feedback-label-text",
            Card::Permission => "permission-deny-label-text",
        };
        assert_eq!(place(cx, label, text)[2], want.ceil() as f32, "{at}");
        assert_eq!(place(cx, row, label)[1..], [13., row_w - 32., 15.], "{at}");
    }
}

/// A press in the box's padding above or below the text focuses the
/// textarea, as on a textarea's own padding (the input pads its own text,
/// U21c2t; before, its frame was 6 px in from the box's top and bottom).
#[test]
fn a_press_on_a_box_s_padding_focuses_it() {
    for card in [Card::Plan, Card::Permission] {
        for dy in [2.5_f32, 47.5] {
            let mut app = app();
            let (host, cx) = open(&mut app, card, (1280., 800.));
            let input = cx.read(|cx| card.input(&host, cx));
            let focused = |cx: &mut VisualTestContext| {
                cx.update(|window, cx| input.focus_handle(cx).is_focused(window))
            };
            cx.update(|window, cx| window.blur(cx));
            settle(cx);
            assert!(!focused(cx), "{card:?}");
            let b = bounds(cx, card.selectors().1);
            cx.simulate_click(point(b.center().x, b.top() + px(dy)), Modifiers::none());
            settle(cx);
            assert!(focused(cx), "{card:?}: a press {dy} px down the box");
        }
    }
}

/// The deny panel at Chromium's 1280 x 800 and 500 x 700 (620 and 460 px
/// cards): 139 px, the label 13 px down and 15 tall, the box 32 down and
/// 50 tall, the `mt-2` row 97 down and its buttons 30 tall, `pb-3`.
#[test]
fn the_deny_panel_is_chromium_s_139_px() {
    for (w, h, card_w) in [(1280., 800., 620.), (500., 700., 460.)] {
        let mut app = app();
        let (_, cx) = open(&mut app, Card::Permission, (w, h));
        let at = format!("{w}x{h}");
        assert_eq!(
            f32::from(bounds(cx, "permission-modal").size.width),
            card_w,
            "{at}"
        );
        let panel = "permission-deny-panel";
        assert_eq!(
            place(cx, panel, panel)[2..],
            [card_w - 2., 139.],
            "{at}: the panel"
        );
        let inner = card_w - 34.;
        assert_eq!(
            place(cx, panel, "permission-deny-label"),
            [16., 13., inner, 15.],
            "{at}"
        );
        assert_eq!(
            place(cx, panel, "permission-deny-feedback"),
            [16., 32., inner, 50.],
            "{at}"
        );
        assert_eq!(
            place(cx, panel, "permission-deny-row"),
            [16., 97., inner, 30.],
            "{at}"
        );
        for button in ["permission-deny-plain", "permission-deny-with-feedback"] {
            assert_eq!(place(cx, panel, button)[1], 97., "{at} {button}");
            assert_eq!(place(cx, panel, button)[3], 30., "{at} {button}");
        }
        // `px-3`: Chromium's 153.219 and 133.344 px, rounded up as GPUI
        // rounds a text box's width (it was `px-2.5`, 4 px narrower).
        for (button, want) in [
            ("permission-deny-plain", 153.218_75_f32),
            ("permission-deny-with-feedback", 133.343_75),
        ] {
            assert_eq!(place(cx, panel, button)[2], want.ceil(), "{at} {button}");
        }
    }
}

// ---- colours (headless Metal) ----------------------------------------------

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

const WINDOW: (f32, f32) = (1280., 800.);

struct Stage {
    cx: HeadlessAppContext,
    handle: AnyWindowHandle,
    host: Entity<Host>,
}

impl Stage {
    fn new(theme: ThemeName, card: Card) -> Stage {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(theme, cx);
        });
        let target = target(&card.events());
        let (handle, host) = cx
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
                        cx.new(|cx| Host {
                            prompts: ChatPrompts::new(target, theme, cx),
                        })
                    },
                )
            })
            .expect("the window");
        let mut s = Stage { cx, handle, host };
        s.draw();
        let host = s.host.clone();
        s.cx.update_window(s.handle, |_, window, cx| card.show(&host, window, cx))
            .expect("the window");
        s.draw();
        s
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

    fn focus(&mut self, card: Card) {
        let host = self.host.clone();
        self.cx
            .update_window(self.handle, |_, window, cx| {
                let input = card.input(&host, cx);
                window.focus(&input.focus_handle(cx), cx);
            })
            .expect("the window");
        self.draw();
    }

    fn blur(&mut self) {
        self.cx
            .update_window(self.handle, |_, window, cx| window.blur(cx))
            .expect("the window");
        self.draw();
    }

    /// The device pixel through window point (x, y).
    fn pixel(&mut self, x: f32, y: f32) -> [u8; 3] {
        let image = self.cx.capture_screenshot(self.handle).expect("a frame");
        let width = image.width() as usize;
        let scale = width as f32 / WINDOW.0;
        let raw = image.into_raw();
        let (x, y) = ((x * scale) as usize, (y * scale) as usize);
        let i = (y * width + x) * 4;
        [raw[i], raw[i + 1], raw[i + 2]]
    }
}

impl Stage {
    /// The device pixel in the window rect (x, y, w, h) farthest from `bg`:
    /// in text, a glyph's fully covered pixel, the ink's own colour.
    fn farthest_from(&mut self, (x, y, w, h): (f32, f32, f32, f32), bg: [u8; 3]) -> [u8; 3] {
        let image = self.cx.capture_screenshot(self.handle).expect("a frame");
        let width = image.width() as usize;
        let scale = width as f32 / WINDOW.0;
        let raw = image.into_raw();
        let span = |from: f32, len: f32| (from * scale) as usize..((from + len) * scale) as usize;
        let mut far = (0, bg);
        for py in span(y, h) {
            for px in span(x, w) {
                let i = (py * width + px) * 4;
                let p = [raw[i], raw[i + 1], raw[i + 2]];
                let d: u32 = p
                    .iter()
                    .zip(bg)
                    .map(|(a, b)| u32::from(a.abs_diff(b)))
                    .sum();
                if d > far.0 {
                    far = (d, p);
                }
            }
        }
        far.1
    }
}

fn bytes(c: Rgba) -> [u8; 3] {
    let c = gpui::Rgba::from(claudius_gpui_theme::hsla(c));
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

/// Chromium's pixels (2x): --panel-2 inside, the border --border, and with
/// the focus `--accent` at 60% over --panel-2.
fn chromium(theme: ThemeName) -> ([u8; 3], [u8; 3], [u8; 3]) {
    match theme {
        ThemeName::Dark => ([26, 26, 31], [42, 42, 49], [140, 81, 64]),
        ThemeName::Light => ([241, 239, 233], [216, 212, 204], [211, 146, 109]),
        _ => unreachable!(),
    }
}

/// Both boxes draw Chromium's colours: the box's background inside its
/// padding, its 1 px border at the top and left edges' middles, the
/// border's focus colour while the textarea has the focus (no ring), in
/// the dark and light palettes. (Natively the box was the input theme's
/// background and border, and the focus drew the theme's ring.)
#[test]
fn both_feedback_boxes_draw_chromium_s_colours() {
    if !metal() {
        return;
    }
    for card in [Card::Plan, Card::Permission] {
        // The box where the layout puts it (CoreText, as the stage).
        let mut app = app();
        let (_, cx) = open(&mut app, card, WINDOW);
        let b = bounds(cx, card.selectors().1);
        let (l, t) = (f32::from(b.left()), f32::from(b.top()));
        let (r, bottom) = (f32::from(b.right()), f32::from(b.bottom()));
        let (mx, my) = ((l + r) / 2., (t + bottom) / 2.);
        for theme in [ThemeName::Dark, ThemeName::Light] {
            let c = Colors::of(theme);
            let (inside, border, focus) = chromium(theme);
            assert_eq!(bytes(c.panel_2), inside, "{theme:?}");
            assert_eq!(bytes(c.border), border, "{theme:?}");
            assert!(off(over(a(c.accent, 60.), inside), focus) <= 1, "{theme:?}");

            let mut s = Stage::new(theme, card);
            let at = format!("{card:?} {theme:?}");
            s.focus(card);
            for (x, y, want, what) in [
                (mx, t + 0.25, focus, "top border, focused"),
                (l + 0.25, my, focus, "left border, focused"),
                (r - 3., bottom - 3., inside, "padding, focused"),
            ] {
                let got = s.pixel(x, y);
                assert!(off(got, want) <= 3, "{at}: {what} {got:?}, not {want:?}");
            }
            // Just outside the border: no focus ring.
            let ring = s.pixel(mx, t - 1.75);
            assert!(
                off(ring, focus) > 20 && off(ring, border) > 3,
                "{at}: {ring:?} outside the box's top"
            );
            s.blur();
            for (x, y, want, what) in [
                (mx, t + 0.25, border, "top border"),
                (l + 0.25, my, border, "left border"),
                (r - 3., bottom - 3., inside, "padding"),
            ] {
                let got = s.pixel(x, y);
                assert!(off(got, want) <= 3, "{at}: {what} {got:?}, not {want:?}");
            }
        }
    }
}

/// U43a2: both boxes paint their placeholder in Tailwind preflight's
/// `::placeholder` colour, `color-mix(in oklab, currentcolor 50%,
/// transparent)`: the box's text colour (`--foreground`) at 50%, which
/// `plan-editor-clip.test.mjs`'s third test reads off Chromium. (Natively
/// it was gpui-kit's `muted_foreground`, `--muted`.) Read off a glyph's
/// fully covered pixels: the placeholder's first line's pixel farthest
/// from the box's background, blurred, in the dark and light palettes.
/// Chromium's, the same pixel of the plan card's box in a 2x screenshot
/// (headless Chromium 2026-12-26, the mjs test's page): (129, 129, 132)
/// on --panel-2 dark, (133, 132, 132) light.
#[test]
fn both_feedback_boxes_draw_preflight_s_placeholder_colour() {
    if !metal() {
        return;
    }
    for card in [Card::Plan, Card::Permission] {
        let mut app = app();
        let (_, cx) = open(&mut app, card, WINDOW);
        let b = bounds(cx, card.selectors().1);
        let inset = feedback::INSET;
        let line = (
            f32::from(b.left()) + inset,
            f32::from(b.top()) + inset,
            f32::from(b.size.width) - 2. * inset,
            feedback::LEADING,
        );
        for (theme, text, ink) in [
            (ThemeName::Dark, [231, 231, 234], [129, 129, 132]),
            (ThemeName::Light, [26, 26, 31], [133, 132, 132]),
        ] {
            let c = Colors::of(theme);
            let (inside, _, _) = chromium(theme);
            // Chromium's `--foreground` (the mjs test's `COLORS.text`), at
            // 50% over --panel-2 Chromium's ink.
            assert_eq!(bytes(c.foreground), text, "{theme:?}");
            let want = over(a(c.foreground, 50.), inside);
            assert!(off(want, ink) <= 1, "{theme:?}: {want:?}, {ink:?}");
            let muted = over(h(c.muted), inside);
            assert!(off(ink, muted) > 10, "{theme:?}: --muted is apart");

            let mut s = Stage::new(theme, card);
            s.blur();
            let got = s.farthest_from(line, inside);
            let at = format!("{card:?} {theme:?}");
            assert!(
                off(got, ink) <= 3,
                "{at}: the placeholder's ink {got:?}, not Chromium's {ink:?}"
            );
        }
    }
}
