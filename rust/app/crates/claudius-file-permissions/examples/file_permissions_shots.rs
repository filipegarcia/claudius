//! Screenshots of the file-permission priming modal (U18f) over the
//! in-memory priming (nothing on disk is touched), light and dark, drawn
//! offscreen by gpui's headless Metal renderer (no window on screen, no
//! Screen Recording grant): the intro, the scan, the results with a
//! refused folder, an empty scan (off macOS) and the desktop-only note.
//!
//! `cargo run -p claudius-file-permissions --example file_permissions_shots
//! -- <out-dir> [scene]` (from rust/app) writes
//! `<theme>-file-permissions-<scene>.png` at 2x. macOS only.

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    shots::run()
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("the screenshots draw with Metal: macOS only");
}

#[cfg(target_os = "macos")]
mod shots {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use claudius_file_permissions::fixture::{FixturePriming, demo_results};
    use claudius_file_permissions::priming::Priming;
    use claudius_file_permissions::view::FilePermissionsModal;
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, WindowBounds,
        WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    struct Scene {
        name: &'static str,
        priming: fn() -> Option<Arc<dyn Priming>>,
        step: Option<fn(&mut claudius_file_permissions::ModalModel)>,
    }

    fn first_run() -> Option<Arc<dyn Priming>> {
        Some(FixturePriming::first_run())
    }

    fn scenes() -> Vec<Scene> {
        vec![
            Scene {
                name: "intro",
                priming: first_run,
                step: None,
            },
            Scene {
                name: "scanning",
                priming: first_run,
                step: Some(|m| {
                    m.allow();
                }),
            },
            Scene {
                name: "done",
                priming: first_run,
                step: Some(|m| {
                    m.allow();
                    m.scanned(demo_results());
                }),
            },
            Scene {
                name: "empty",
                priming: || Some(FixturePriming::linux()),
                step: Some(|m| {
                    m.allow();
                    m.scanned(Vec::new());
                }),
            },
            Scene {
                name: "no-bridge",
                priming: || None,
                step: None,
            },
        ]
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

    fn shoot(theme: ThemeName, scene: &Scene, out: &Path) -> anyhow::Result<PathBuf> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(theme, cx);
        });
        let priming = (scene.priming)();
        let (handle, modal): (AnyWindowHandle, Entity<FilePermissionsModal>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(900.), px(860.)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_window, cx| cx.new(|cx| FilePermissionsModal::new(priming, theme, cx)),
            )
        })?;
        draw(&mut cx, handle)?;
        if let Some(step) = scene.step {
            cx.update(|cx| modal.update(cx, |m, cx| m.act(step, cx)));
            draw(&mut cx, handle)?;
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!(
            "{}-file-permissions-{}.png",
            theme.id(),
            scene.name
        ));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: file_permissions_shots <out-dir> [scene]"))?;
        std::fs::create_dir_all(&out)?;
        let only = std::env::args().nth(2);
        for theme in [ThemeName::Dark, ThemeName::Light] {
            for scene in scenes() {
                if only.as_deref().is_some_and(|o| o != scene.name) {
                    continue;
                }
                let path = shoot(theme, &scene, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
