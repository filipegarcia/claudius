//! Screenshots of the pane-name overlay (U32) over the full shell, light
//! and dark, drawn offscreen by gpui's headless Metal renderer (no window
//! on screen, no Screen Recording grant), over the bundled shell fixture
//! and the pages' demo data (`tests/support/page_scenes.rs`): the chat
//! route with the status line and composer, and the Skills page, each with
//! the overlay closed, open with nothing hovered, and open with the pointer
//! over a region (the composer on the chat, the nav rail on Skills), 75 ms
//! into the labels' fade (`fade`, U32b) and settled (`hover`); and
//! the chat in a 900 x 700 window with the workspace drawer open and the
//! quit warning shown (U32a: both drawn after the overlay, boxed a frame
//! late, painting over their boxes), open and with the drawer hovered
//! (`chat-narrow`).
//!
//! `cargo run -p claudius-app --example pane_labels_shots -- <out-dir>`
//! (from rust/app) writes `<theme>-pane-labels-<scene>-<state>.png` at 2x.
//! macOS only.

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    shots::run()
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("the screenshots draw with Metal: macOS only");
}

#[cfg(target_os = "macos")]
#[path = "../tests/support/page_scenes.rs"]
mod page_scenes;

#[cfg(target_os = "macos")]
mod shots {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use claudius_app::menu_bar::Quit;
    use claudius_app::pane_labels::LABEL_FADE;
    use claudius_app::shell::{Appearance, Shell};
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, Modifiers,
        MouseMoveEvent, PlatformInput, Point, WindowBounds, WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    use crate::page_scenes::{self, DEFAULT_SIZE, Scene};

    /// What the overlay shows in a shot.
    #[derive(Clone, Copy)]
    enum State {
        Closed,
        Open,
        /// Halfway (75 ms) through the labels' fade after the hover (U32b).
        Fade,
        /// The fade settled.
        Hover,
    }

    impl State {
        fn label(self) -> &'static str {
            match self {
                State::Closed => "closed",
                State::Open => "open",
                State::Fade => "fade",
                State::Hover => "hover",
            }
        }
    }

    fn draw(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) -> anyhow::Result<()> {
        for _ in 0..4 {
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })?;
        }
        cx.run_until_parked();
        Ok(())
    }

    /// Where the pointer rests in the hover shot: a region's centre.
    fn hover_point(
        shell: &Entity<Shell>,
        cx: &mut HeadlessAppContext,
        name: &str,
    ) -> Point<gpui::Pixels> {
        cx.update(|cx| {
            shell
                .read(cx)
                .pane_labels_drawn()
                .into_iter()
                .find(|r| r.name == name)
                .map(|r| r.bounds.center())
                .unwrap_or_else(|| panic!("{name} isn't boxed"))
        })
    }

    fn shoot(
        theme: ThemeName,
        scene: &Scene,
        hovered: &str,
        state: State,
        narrow: bool,
        out: &Path,
    ) -> anyhow::Result<PathBuf> {
        let (w, h) = if narrow { (900., 700.) } else { DEFAULT_SIZE };
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| claudius_app::init(theme, cx));
        let fixtures = page_scenes::shell_fixtures(scene);
        let status = fixtures.status;
        let composer = fixtures.composer;
        let (handle, shell): (AnyWindowHandle, Entity<Shell>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(w), px(h)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    cx.new(|cx| {
                        Shell::with_transcripts(
                            fixtures.data,
                            fixtures.transcripts,
                            Appearance::Fixed(theme),
                            window,
                            cx,
                        )
                    })
                },
            )
        })?;
        cx.update(|cx| {
            shell.update(cx, |s, cx| {
                page_scenes::install(s, cx);
                page_scenes::install_chat(s, status, composer, cx);
            })
        });
        draw(&mut cx, handle)?;
        cx.update(|cx| shell.update(cx, |s, cx| page_scenes::open(s, scene, cx)));
        draw(&mut cx, handle)?;
        if narrow {
            cx.update(|cx| shell.update(cx, |s, cx| s.toggle_drawer(cx)));
            cx.update_window(handle, |_, window, cx| {
                window.dispatch_action(Box::new(Quit), cx)
            })?;
            draw(&mut cx, handle)?;
            anyhow::ensure!(
                cx.update(|cx| claudius_app::menu_bar::quit_hud_shown(cx)),
                "the quit warning shows"
            );
        }
        if !matches!(state, State::Closed) {
            cx.update(|cx| shell.update(cx, |s, cx| s.open_pane_labels(cx)));
            draw(&mut cx, handle)?;
        }
        if matches!(state, State::Fade | State::Hover) {
            let at = hover_point(&shell, &mut cx, hovered);
            cx.update_window(handle, |_, window, cx| {
                window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: at,
                        pressed_button: None,
                        modifiers: Modifiers::none(),
                    }),
                    cx,
                );
            })?;
            draw(&mut cx, handle)?;
            // The labels' fade runs on the test clock.
            cx.advance_clock(match state {
                State::Fade => LABEL_FADE / 2,
                _ => LABEL_FADE,
            });
            draw(&mut cx, handle)?;
            let h = cx.update(|cx| shell.read(cx).pane_labels_hover().cloned());
            anyhow::ensure!(
                h.as_ref().is_some_and(|h| h.name == hovered),
                "hovered {h:?}, not {hovered}"
            );
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!(
            "{}-pane-labels-{}{}-{}.png",
            theme.id(),
            scene.name,
            if narrow { "-narrow" } else { "" },
            state.label()
        ));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: pane_labels_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        let scenes = page_scenes::scenes();
        let pick = |name: &str| scenes.iter().find(|s| s.name == name).expect("a scene");
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for (scene, hovered) in [(pick("chat"), "composer"), (pick("skills"), "left-nav")] {
                for state in [State::Closed, State::Open, State::Fade, State::Hover] {
                    let path = shoot(theme, scene, hovered, state, false, &out)?;
                    println!("{}", path.display());
                }
            }
            for state in [State::Closed, State::Open, State::Hover] {
                let path = shoot(theme, pick("chat"), "workspace-switcher", state, true, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
