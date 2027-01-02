//! The cards' controls under the pointer (GF565): each look changes to the
//! web's `hover:` value in a dark and a light theme, and a disabled button
//! keeps its own. Rendered by GPUI's headless Metal renderer at 2x and read
//! pixel by pixel; skipped without Metal.

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::probe;
use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use claudius_prompts::target::samples;
use claudius_prompts::view::style::{Colors, a, h, step};
use claudius_prompts::{ChatPrompts, FixturePrompts, PromptTarget};
use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, Hsla,
    InputEvent as _, IntoElement, MouseMoveEvent, ParentElement as _, Pixels, Point, Render,
    Styled as _, Window, WindowBounds, WindowOptions, div, point, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
use serde_json::{Value, json};

const WINDOW: (f32, f32) = (1280., 820.);

struct Host {
    prompts: ChatPrompts,
    colors: Colors,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .relative()
            .bg(h(self.colors.background))
            .flex()
            .flex_col()
            .child(self.prompts.banner.clone())
            .child(self.prompts.inline.clone())
            .child(self.prompts.overlays.clone())
    }
}

struct Stage {
    cx: HeadlessAppContext,
    window: AnyWindowHandle,
    host: Entity<Host>,
    sent: Arc<FixturePrompts>,
    colors: Colors,
}

struct Frame {
    raw: Vec<u8>,
    width: usize,
    scale: f32,
}

impl Frame {
    fn at(&self, x: Pixels, y: Pixels) -> [u8; 3] {
        let p = |v: Pixels| (f32::from(v) * self.scale) as usize;
        let i = (p(y) * self.width + p(x)) * 4;
        [self.raw[i], self.raw[i + 1], self.raw[i + 2]]
    }

    /// How many device pixels of `b` are close to `c`.
    fn count(&self, b: Bounds<Pixels>, c: [u8; 3]) -> usize {
        let step = px(1. / self.scale);
        let (mut n, mut y) = (0, b.top());
        while y < b.bottom() {
            let mut x = b.left();
            while x < b.right() {
                n += usize::from(diff(self.at(x, y), c) <= 6);
                x += step;
            }
            y += step;
        }
        n
    }
}

fn over(src: Hsla, dst: [u8; 3]) -> [u8; 3] {
    let s = gpui::Rgba::from(src);
    let mix = |c: f32, d: u8| (c * 255. * s.a + f32::from(d) * (1. - s.a)).round() as u8;
    [mix(s.r, dst[0]), mix(s.g, dst[1]), mix(s.b, dst[2])]
}

fn diff(a: [u8; 3], b: [u8; 3]) -> u8 {
    a.iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(y))
        .max()
        .unwrap_or(0)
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

fn stage(theme: ThemeName, event: Option<Value>) -> Stage {
    probe::enable();
    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(AppleTextSystem::new()),
        Arc::new(IconAssets),
        || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(theme, cx);
    });
    let colors = Colors::of(theme);
    let sent = FixturePrompts::new("s1");
    if let Some(e) = event {
        sent.event(e);
    }
    let target: Arc<dyn PromptTarget> = sent.clone();
    let (window, host) = cx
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
                        colors,
                    })
                },
            )
        })
        .expect("the window");
    cx.run_until_parked();
    Stage {
        cx,
        window,
        host,
        sent,
        colors,
    }
}

impl Stage {
    fn prompts(&mut self, f: impl FnOnce(&ChatPrompts, &mut Window, &mut App)) {
        let host = self.host.clone();
        self.cx
            .update_window(self.window, |_, window, cx| {
                let p = host.read(cx).prompts.clone();
                f(&p, window, cx);
            })
            .unwrap();
        self.cx.run_until_parked();
    }

    fn hover(&mut self, position: Point<Pixels>) {
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.dispatch_event(
                    MouseMoveEvent {
                        position,
                        ..Default::default()
                    }
                    .to_platform_input(),
                    cx,
                );
            })
            .unwrap();
        self.cx.run_until_parked();
    }

    fn bounds(&mut self, id: &str) -> Bounds<Pixels> {
        self.cx
            .update_window(self.window, |_, window, _| probe::find(window, id))
            .unwrap()
            .and_then(|s| s.bounds)
            .unwrap_or_else(|| panic!("{id} is not drawn"))
    }

    fn frame(&mut self) -> Frame {
        let image = self.cx.capture_screenshot(self.window).expect("a frame");
        let width = image.width() as usize;
        Frame {
            raw: image.into_raw(),
            width,
            scale: width as f32 / WINDOW.0,
        }
    }

    /// `id`'s fill beside its label, idle and under the pointer, and what
    /// it lies on.
    fn fills(&mut self, id: &str) -> ([u8; 3], [u8; 3], [u8; 3]) {
        self.hover(point(px(1.), px(1.)));
        let b = self.bounds(id);
        let idle = self.frame();
        self.hover(b.center());
        let hovered = self.frame();
        let (x, y) = (b.left() + px(3.), b.center().y);
        (
            idle.at(x, y),
            hovered.at(x, y),
            idle.at(b.left() - px(5.), y),
        )
    }

    /// Under the pointer `id` is filled with `want`, which it wasn't.
    #[track_caller]
    fn check(&mut self, id: &str, want: Hsla) {
        let theme = self.colors.theme;
        let (idle, hovered, under) = self.fills(id);
        let want = over(want, under);
        assert!(
            diff(hovered, want) <= 2,
            "{theme:?} {id}: {hovered:?} under the pointer, not {want:?}"
        );
        assert_ne!(idle, hovered, "{theme:?} {id} changes");
    }

    /// The icon or label of `id` takes the foreground color too.
    #[track_caller]
    fn check_text(&mut self, id: &str) {
        let fg = over(h(self.colors.foreground), [0; 3]);
        self.hover(point(px(1.), px(1.)));
        let b = self.bounds(id);
        let idle = self.frame().count(b, fg);
        self.hover(b.center());
        let hovered = self.frame().count(b, fg);
        assert!(
            idle < hovered,
            "{:?} {id}: {idle} {hovered}",
            self.colors.theme
        );
    }

    #[track_caller]
    fn check_still(&mut self, id: &str) {
        let (idle, hovered, _) = self.fills(id);
        assert_eq!(idle, hovered, "{:?} {id} is disabled", self.colors.theme);
    }
}

const THEMES: [ThemeName; 2] = [ThemeName::Dark, ThemeName::Light];

fn accent(c: &Colors) -> Hsla {
    a(c.accent, 90.)
}

#[test]
fn the_permission_card_s_buttons() {
    if !metal() {
        return;
    }
    for theme in THEMES {
        let mut s = stage(theme, Some(samples::permission_bash("p1")));
        let c = s.colors;
        s.check("permission-allow-once", accent(&c));
        s.check("permission-allow-session", h(c.panel_2));
        s.check("permission-deny-toggle", a(step("red-500"), 20.));
        s.check("permission-auto-mode-switch", a(c.accent, 20.));
        s.check_text("permission-input-toggle");
        s.prompts(|p, window, cx| {
            let v = p.overlays.read(cx).permission().cloned().unwrap();
            v.update(cx, |v, cx| v.toggle_deny(window, cx));
        });
        s.check("permission-deny-with-feedback", h(step("red-500")));
    }
}

#[test]
fn the_plan_s_buttons() {
    if !metal() {
        return;
    }
    for theme in THEMES {
        let mut s = stage(theme, Some(samples::plan("plan-1")));
        let c = s.colors;
        s.check("plan-overlay-accept-auto", accent(&c));
        s.check("plan-overlay-accept", h(c.panel_2));
        s.check("plan-overlay-edit", h(c.panel_2));
        s.check("plan-overlay-reject", h(c.panel_2));
        for id in ["plan-overlay-minimize", "plan-overlay-close"] {
            s.check(id, h(c.panel_2));
            s.check_text(id);
        }
        s.prompts(|p, window, cx| {
            let v = p.overlays.read(cx).plan().cloned().unwrap();
            let field = v.read(cx).feedback_input().unwrap();
            field.update(cx, |f, cx| f.insert("Smaller steps", window, cx));
        });
        s.check("plan-overlay-reject", a(step("violet-500"), 25.));
        s.prompts(|p, _, cx| {
            let v = p.overlays.read(cx).plan().cloned().unwrap();
            v.update(cx, |v, cx| v.set_minimized(true, cx));
        });
        s.check("plan-overlay-restore", h(c.panel_2));
    }
}

#[test]
fn the_mcp_card_s_buttons_and_the_plan_banner_s_exit() {
    if !metal() {
        return;
    }
    for theme in THEMES {
        let mut s = stage(theme, Some(samples::elicitation_form("e1")));
        let c = s.colors;
        s.check("mcp-elicitation-submit", accent(&c));
        s.check("mcp-elicitation-decline", a(step("red-500"), 20.));

        let mut s = stage(theme, None);
        s.sent
            .update(|chat| chat.permission_mode = Some(json!("plan")));
        s.cx.run_until_parked();
        s.check("plan-mode-exit", a(step("violet-500"), 20.));
    }
}

#[test]
fn the_question_card_s_controls() {
    if !metal() {
        return;
    }
    let q = |n: &str| {
        json!({
            "question": format!("{n}?"), "header": n, "multiSelect": false,
            "options": [{ "label": "Alpha", "description": "" }, { "label": "Beta", "description": "" }]
        })
    };
    for theme in THEMES {
        let mut s = stage(theme, None);
        let c = s.colors;
        let input = json!({ "questions": [q("One"), q("Two")] });
        s.prompts(|p, _, cx| {
            p.reopen_ask("tu1", &input, cx);
        });
        s.check_still("ask-next");
        s.check("ask-tab-1", h(c.panel));
        s.check("ask-option-other", a(c.panel_2, 60.));
        for id in ["ask-minimize", "ask-cancel"] {
            s.check(id, h(c.panel_2));
            s.check_text(id);
        }
        let view =
            s.cx.update(|cx| {
                s.host
                    .read(cx)
                    .prompts
                    .overlays
                    .read(cx)
                    .resurrected()
                    .cloned()
            })
            .unwrap();
        s.prompts(|_, _, cx| view.update(cx, |v, cx| v.pick(0, cx)));
        s.check("ask-next", accent(&c));
        s.prompts(|_, _, cx| view.update(cx, |v, cx| v.set_active(1, cx)));
        s.check("ask-prev", h(c.panel_2));
        s.check_still("ask-submit");
    }
}
