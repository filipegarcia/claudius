//! Screenshots of every native page inside the full shell (U36): the
//! workspace rail (the drawer's below `lg`), the nav rail, the tab strip
//! and the page, over the bundled shell fixture and each page crate's demo
//! data, light and dark, at the default window (1280 x 820) and the
//! narrowest (800 x 600, the desktop app's minimum), drawn offscreen by
//! gpui's headless Metal renderer (no window on screen, no Screen
//! Recording grant). The scenes (`tests/support/page_scenes.rs`, shared
//! with `tests/pages_shell.rs`): the chat route with the status line and
//! composer (U36e), `/<ws>/skills`, `agents`, `hooks`,
//! `memory`, `permissions`, `keybindings`, `schedule`, `workspace`,
//! `assets`, `/usage`, `/plugins`, `/release-notes`, `/welcome`, `/doctor`,
//! `/settings`, and U24's new-workspace form and tile menu over the chat.
//!
//! `cargo run -p claudius-app --example pages_shell_shots -- <out-dir>
//! [scene]` (from rust/app) writes `<theme>-shell-<scene>-<size>.png` at
//! 2x (`<size>` is `default` or `narrow`), only `scene`'s when one is
//! named. macOS only.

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

    use claudius_app::shell::{Appearance, Shell};
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, WindowBounds,
        WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    use crate::page_scenes::{self, DEFAULT_SIZE, NARROW_SIZE, Scene};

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

    fn shoot(
        theme: ThemeName,
        scene: &Scene,
        (label, (w, h)): (&str, (f32, f32)),
        out: &Path,
    ) -> anyhow::Result<PathBuf> {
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
        let narrow = w < 1024.;
        cx.update(|cx| shell.update(cx, |s, cx| page_scenes::act(s, scene, narrow, cx)));
        draw(&mut cx, handle)?;
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-shell-{}-{label}.png", theme.id(), scene.name));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: pages_shell_shots <out-dir> [scene]"))?;
        std::fs::create_dir_all(&out)?;
        let only = std::env::args().nth(2);
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for scene in page_scenes::scenes() {
                if only.as_deref().is_some_and(|o| o != scene.name) {
                    continue;
                }
                for size in [("default", DEFAULT_SIZE), ("narrow", NARROW_SIZE)] {
                    let path = shoot(theme, &scene, size, &out)?;
                    println!("{}", path.display());
                }
            }
        }
        Ok(())
    }
}
