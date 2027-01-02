//! U22c5: the keyboard focus on the Self-update card's controls, read
//! pixel by pixel from gpui's headless Metal renderer (no window on
//! screen): the "Open updater" link and the plain, emerald and amber
//! buttons each show the toolkit's accent ring, in both themes.
//!
//! Each control has a 1 px border, which GPUI paints over the ring's outer
//! pixel: the ring's inner pixel, just inside the border, is the theme's
//! accent, whatever the button's own fill. Without the focus that pixel is
//! the button's fill. Skipped without Metal.

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::{Ring, probe};
use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use claudius_self_update::UpdaterStatus;
use claudius_updater::fixture::{DEMO_LABEL, FixtureOps, available};
use claudius_updater::{Updater, UpdaterCard};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, Keystroke,
    Pixels, WindowBounds, WindowOptions, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

const WINDOW: (f32, f32) = (700., 240.);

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

struct Stage {
    cx: HeadlessAppContext,
    handle: AnyWindowHandle,
}

impl Stage {
    /// The card over a fake updater in the state `kind`.
    fn open(theme: ThemeName, kind: &str) -> Stage {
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
        let ops = match kind {
            "idle" => FixtureOps::unarmed(),
            _ => FixtureOps::armed(),
        };
        match kind {
            "available" => ops.push_check(available(DEMO_LABEL)),
            "blocked-app-management" => ops.set_launch(Some(UpdaterStatus::BlockedAppManagement {
                message: "the swap didn't take".into(),
            })),
            _ => {}
        }
        let u = cx.update(|cx| cx.new(|_| Updater::new(ops.clone())));
        cx.update(|cx| u.update(cx, |u: &mut Updater, cx: &mut Context<Updater>| u.mount(cx)));
        for _ in 0..3 {
            cx.run_until_parked();
        }
        assert_eq!(cx.update(|cx| u.read(cx).status().kind()), kind);
        let (handle, _card): (AnyWindowHandle, Entity<UpdaterCard>) = cx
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
                            let mut c = UpdaterCard::new(theme);
                            c.set_updater(u, cx);
                            c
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

    /// Tab, as the keyboard: `focus_visible` (the ring) applies.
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

    fn bounds(&mut self, id: &str) -> Bounds<Pixels> {
        self.cx
            .update_window(self.handle, |_, window, _| probe::find(window, id))
            .expect("the window")
            .and_then(|s| s.bounds)
            .unwrap_or_else(|| panic!("{id} is drawn"))
    }

    /// The pixels just inside the middle of each side of `b`'s border.
    fn inside_border(&mut self, b: Bounds<Pixels>) -> [[u8; 3]; 4] {
        let image = self.cx.capture_screenshot(self.handle).expect("a frame");
        let (width, raw) = (image.width() as usize, image.into_raw());
        let scale = width as f32 / WINDOW.0;
        let at = |x: f32, y: f32| {
            let p = |v: f32| ((v + 0.5) * scale) as usize;
            let i = (p(y) * width + p(x)) * 4;
            [raw[i], raw[i + 1], raw[i + 2]]
        };
        let (l, t) = (f32::from(b.origin.x), f32::from(b.origin.y));
        let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
        let (cx, cy) = ((l + w / 2.).floor(), (t + h / 2.).floor());
        [
            at(l + 1., cy),
            at(l + w - 2., cy),
            at(cx, t + 1.),
            at(cx, t + h - 2.),
        ]
    }
}

fn same(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 3)
}

fn accent(theme: ThemeName) -> [u8; 3] {
    let c = gpui::Rgba::from(Ring::of(theme).color);
    let byte = |v: f32| (v * 255.).round() as u8;
    [byte(c.r), byte(c.g), byte(c.b)]
}

/// The control `id` of the card in state `kind`, the `tabs`-th tab stop:
/// no accent inside its border until the keyboard focus is on it, the
/// accent on all four sides then, and none again once the focus moves on.
fn ringed(kind: &str, id: &str, tabs: usize) {
    if !metal() {
        return;
    }
    for theme in [ThemeName::Dark, ThemeName::Light] {
        let ring = accent(theme);
        let mut stage = Stage::open(theme, kind);
        let b = stage.bounds(id);
        let plain = stage.inside_border(b);
        assert!(
            plain.iter().all(|p| !same(*p, ring)),
            "{theme:?} {id}: no ring without the focus: {plain:?}"
        );
        for _ in 0..tabs {
            stage.tab();
        }
        let focused = stage.inside_border(b);
        assert!(
            focused.iter().all(|p| same(*p, ring)),
            "{theme:?} {id}: the accent {ring:?} on each side: {focused:?}"
        );
        stage.tab();
        let after = stage.inside_border(b);
        assert_eq!(
            after, plain,
            "{theme:?} {id}: the ring leaves with the focus"
        );
    }
}

#[test]
fn the_open_updater_link_is_ringed() {
    ringed("idle", "updater-open", 1);
}

#[test]
fn the_plain_button_is_ringed() {
    ringed("idle", "electron-update-check", 2);
}

#[test]
fn the_emerald_button_is_ringed() {
    ringed("available", "electron-update-start-download", 2);
}

#[test]
fn the_amber_button_is_ringed() {
    ringed(
        "blocked-app-management",
        "electron-update-app-management",
        2,
    );
}

impl Stage {
    /// The pixel at the middle of each side of `b`'s 1 px border.
    fn on_border(&mut self, b: Bounds<Pixels>) -> [[u8; 3]; 4] {
        let image = self.cx.capture_screenshot(self.handle).expect("a frame");
        let (width, raw) = (image.width() as usize, image.into_raw());
        let scale = width as f32 / WINDOW.0;
        let at = |x: f32, y: f32| {
            let p = |v: f32| ((v + 0.5) * scale) as usize;
            let i = (p(y) * width + p(x)) * 4;
            [raw[i], raw[i + 1], raw[i + 2]]
        };
        let (l, t) = (f32::from(b.origin.x), f32::from(b.origin.y));
        let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
        let (cx, cy) = ((l + w / 2.).floor(), (t + h / 2.).floor());
        [at(l, cy), at(l + w - 1., cy), at(cx, t), at(cx, t + h - 1.)]
    }

    /// Inside `b`, the pixel farthest from `fill`: a glyph's core.
    fn ink(&mut self, b: Bounds<Pixels>, fill: [u8; 3]) -> [u8; 3] {
        let image = self.cx.capture_screenshot(self.handle).expect("a frame");
        let scale = image.width() as f32 / WINDOW.0;
        let d = |v: Pixels| (f32::from(v) * scale) as u32;
        let (x0, y0) = (d(b.origin.x) + 3, d(b.origin.y) + 3);
        let (x1, y1) = (x0 + d(b.size.width) - 6, y0 + d(b.size.height) - 6);
        let dist = |p: [u8; 3]| -> u32 {
            p.iter()
                .zip(fill)
                .map(|(a, b)| u32::from(a.abs_diff(b)))
                .sum()
        };
        (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .map(|(x, y)| {
                let p = image.get_pixel(x, y).0;
                [p[0], p[1], p[2]]
            })
            .max_by_key(|p| dist(*p))
            .expect("a pixel")
    }
}

/// A glyph core's colour: antialiasing leaves a few levels off.
fn inked(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 8)
}

fn rgb8(name: &str) -> [u8; 3] {
    let [r, g, b, _] = claudius_theme::tailwind::color(name)
        .expect("a ported step")
        .to_rgba8();
    [r, g, b]
}

/// U19f1: on the light themes the emerald button's border is solid
/// emerald-500 (`light-theme:border-emerald-500`), focused or not, so the
/// inset ring under it no longer shows through it (the 40% border made the
/// ring's outer pixel olive). Its label is emerald-800 there and the amber
/// one's amber-800; the dark theme keeps the 40% border and the pale labels.
#[test]
fn the_light_tinted_buttons_have_a_solid_border_and_dark_labels() {
    if !metal() {
        return;
    }
    let solid = rgb8("emerald-500");
    for theme in [ThemeName::Light, ThemeName::Paper, ThemeName::TuiLight] {
        let mut stage = Stage::open(theme, "available");
        let id = "electron-update-start-download";
        let b = stage.bounds(id);
        let plain = stage.on_border(b);
        assert!(
            plain.iter().all(|p| same(*p, solid)),
            "{theme:?}: a solid emerald-500 border {solid:?}: {plain:?}"
        );
        let fill = stage.inside_border(b)[0];
        let ink = stage.ink(b, fill);
        assert!(
            inked(ink, rgb8("emerald-800")),
            "{theme:?}: the label is emerald-800: {ink:?}"
        );
        stage.tab();
        stage.tab();
        let focused = stage.on_border(b);
        assert!(
            focused.iter().all(|p| same(*p, solid)),
            "{theme:?}: the ring doesn't tint the border: {focused:?}"
        );
        let mut stage = Stage::open(theme, "blocked-app-management");
        let b = stage.bounds("electron-update-app-management");
        let fill = stage.inside_border(b)[0];
        let ink = stage.ink(b, fill);
        assert!(
            inked(ink, rgb8("amber-800")),
            "{theme:?}: the amber label is amber-800: {ink:?}"
        );
    }
    // Dark: the translucent border over the card, the pale label.
    let mut stage = Stage::open(ThemeName::Dark, "available");
    let b = stage.bounds("electron-update-start-download");
    let border = stage.on_border(b);
    assert!(
        border.iter().all(|p| !same(*p, solid)),
        "Dark: the 40% border stays: {border:?}"
    );
    let fill = stage.inside_border(b)[0];
    let ink = stage.ink(b, fill);
    assert!(
        inked(ink, rgb8("emerald-100")),
        "Dark: the label is emerald-100: {ink:?}"
    );
}
