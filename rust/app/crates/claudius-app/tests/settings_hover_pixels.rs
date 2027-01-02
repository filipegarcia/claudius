//! The Settings page's choices as they are drawn (GF566): the web's fills for
//! a chosen one, for the others, and for the one under the pointer, read back
//! pixel by pixel from gpui's headless Metal renderer (no window on screen).
//! Skipped without Metal. macOS only.

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::probe;
use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::Route;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use claudius_settings::fixture::FixtureSettingsData;
use claudius_theme::{Rgba, Theme as Tokens};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, Modifiers,
    MouseMoveEvent, Pixels, PlatformInput, Point, WindowBounds, WindowOptions, point, px, size,
};
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

/// Tall enough to hold what a search leaves: nothing to scroll.
const SIZE: (f32, f32) = (1280., 4000.);

struct Stage {
    cx: HeadlessAppContext,
    handle: AnyWindowHandle,
    shell: Entity<Shell>,
}

impl Stage {
    fn open() -> Stage {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            claudius_app::init(ThemeName::Dark, cx);
            cx.set_reduce_motion(true);
        });
        probe::enable();
        let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
        let (handle, shell): (AnyWindowHandle, Entity<Shell>) = cx
            .update(|cx| {
                gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds {
                            origin: Default::default(),
                            size: size(px(SIZE.0), px(SIZE.1)),
                        })),
                        focus: false,
                        show: false,
                        ..Default::default()
                    },
                    cx,
                    |window, cx| {
                        cx.new(|cx| {
                            let mut shell = Shell::with_store(
                                data,
                                Appearance::Fixed(ThemeName::Dark),
                                LocalStore::in_memory(),
                                window,
                                cx,
                            );
                            shell.set_settings_data(
                                Arc::new(FixtureSettingsData::demo()),
                                "/launch/dir".into(),
                                cx,
                            );
                            shell
                        })
                    },
                )
            })
            .expect("the window");
        let mut stage = Stage {
            cx,
            handle,
            shell: shell.clone(),
        };
        // The workspaces land first (they route to the active chat).
        stage.draw();
        stage
            .cx
            .update(|cx| shell.update(cx, |s, cx| s.navigate(Route::Settings, cx)));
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

    /// Only the sections `q` finds, at the top of the page.
    fn search(&mut self, q: &str) {
        let shell = self.shell.clone();
        self.cx
            .update_window(self.handle, |_, window, cx| {
                let screen = shell.read(cx).settings_screen().cloned();
                let screen = screen.expect("the settings screen");
                screen.update(cx, |s, cx| s.set_query(q, window, cx));
            })
            .expect("the window");
        self.draw();
    }

    fn pointer(&mut self, position: Point<Pixels>) {
        self.cx
            .update_window(self.handle, |_, window, cx| {
                window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position,
                        pressed_button: None,
                        modifiers: Modifiers::none(),
                    }),
                    cx,
                );
            })
            .expect("the window");
        self.draw();
    }

    /// The control's fill (the pixel in its padding, 4 px in from its left
    /// edge), without and with the pointer over it.
    fn fills(&mut self, id: &str) -> [[u8; 3]; 2] {
        let b = self
            .cx
            .update_window(self.handle, |_, window, _| probe::find(window, id))
            .expect("the window")
            .and_then(|s| s.bounds)
            .unwrap_or_else(|| panic!("{id} isn't drawn"));
        assert!(f32::from(b.bottom()) < SIZE.1, "{id} is inside the window");
        let at = point(b.left() + px(4.), b.center().y);
        [point(px(SIZE.0 - 4.), px(4.)), at].map(|p| {
            self.pointer(p);
            let image = self.cx.capture_screenshot(self.handle).expect("a frame");
            let scale = image.width() as f32 / SIZE.0;
            let p = |v: Pixels| ((f32::from(v) + 0.5) * scale) as u32;
            let c = image.get_pixel(p(at.x), p(at.y)).0;
            [c[0], c[1], c[2]]
        })
    }
}

/// `over` at `alpha` on `under`.
fn mix(over: Rgba, under: Rgba, alpha: f32) -> [f32; 3] {
    let f = |o: f32, u: f32| (u + alpha * (o - u)) * 255.;
    [f(over.r, under.r), f(over.g, under.g), f(over.b, under.b)]
}

#[track_caller]
fn same(what: &str, got: [u8; 3], want: [f32; 3]) {
    let off = got.iter().zip(want).map(|(g, w)| (*g as f32 - w).abs());
    assert!(
        off.fold(0., f32::max) <= 2.,
        "{what}: {got:?}, not {want:?}"
    );
}

#[test]
fn the_choices_are_filled_as_on_the_web() {
    if let Err(e) = MetalHeadlessRenderer::new() {
        eprintln!("no Metal renderer ({e}): skipped");
        return;
    }
    let p = Tokens::of(ThemeName::Dark).palette;
    let solid = |c: Rgba| mix(c, c, 1.);
    let mut s = Stage::open();

    s.search("Link target");
    // "Link target" and the chips like it: `bg-[var(--panel-2)]` chosen, else
    // `bg-[var(--panel)] hover:bg-[var(--panel-2)]`.
    let [chosen, over] = s.fills("link-target-0");
    same("chosen", chosen, solid(p.panel_2));
    same("chosen, hovered", over, solid(p.panel_2));
    let [other, over] = s.fills("link-target-1");
    same("not chosen", other, solid(p.panel));
    same("not chosen, hovered", over, solid(p.panel_2));

    // "Tab placement" (LayoutSection.tsx:78-81): `bg-[var(--accent)]/10`
    // chosen, else `bg-[var(--panel-2)]/40 hover:bg-[var(--panel-2)]`, on the
    // card's panel.
    s.search("Tab placement");
    let [chosen, over] = s.fills("tab-placement-top");
    same("the top", chosen, mix(p.accent, p.panel, 0.1));
    same("the top, hovered", over, mix(p.accent, p.panel, 0.1));
    let [other, over] = s.fills("tab-placement-left");
    same("the left", other, mix(p.panel_2, p.panel, 0.4));
    same("the left, hovered", over, solid(p.panel_2));
}
