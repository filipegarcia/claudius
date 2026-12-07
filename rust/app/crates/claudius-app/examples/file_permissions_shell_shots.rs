//! Screenshots of the file-permission priming (U18f) in the shell, over the
//! bundled shell fixture and the in-memory priming (nothing on disk is
//! read or written), light and dark, drawn offscreen by gpui's headless
//! Metal renderer (no window on screen, no Screen Recording grant): the
//! Settings card with its button, the first-launch modal over the chat, and
//! the modal re-opened from Settings after a scan.
//!
//! `cargo run -p claudius-app --example file_permissions_shell_shots --
//! <out-dir> [scene]` (from rust/app) writes
//! `<theme>-shell-file-permissions-<scene>.png` at 2x. macOS only.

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

    use claudius_app::data::ShellData;
    use claudius_app::fixture::FixtureShellData;
    use claudius_app::route::Route;
    use claudius_app::shell::{Appearance, Shell};
    use claudius_file_permissions::{FixturePriming, Priming};
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use claudius_settings::fixture::FixtureSettingsData;
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, WindowBounds,
        WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    #[derive(Clone, Copy, PartialEq)]
    enum Scene {
        /// Settings → "File permissions (macOS)".
        Card,
        /// The gate's modal on the first launch, over the chat.
        FirstRun,
        /// Re-opened from Settings, after "Allow & set up".
        SettingsDone,
    }

    const SCENES: [(&str, Scene); 3] = [
        ("card", Scene::Card),
        ("first-run", Scene::FirstRun),
        ("settings-done", Scene::SettingsDone),
    ];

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

    fn shoot(theme: ThemeName, name: &str, scene: Scene, out: &Path) -> anyhow::Result<PathBuf> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| claudius_app::init(theme, cx));
        let shell_data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
        let priming: Arc<dyn Priming> = match scene {
            Scene::FirstRun => FixturePriming::first_run(),
            _ => FixturePriming::demo(),
        };
        let (handle, shell): (AnyWindowHandle, Entity<Shell>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(1280.), px(900.)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    cx.new(|cx| Shell::new(shell_data, Appearance::Fixed(theme), window, cx))
                },
            )
        })?;
        cx.update(|cx| {
            shell.update(cx, |s, cx| {
                s.set_settings_data(
                    Arc::new(FixtureSettingsData::demo()),
                    "/Users/me/claudius".into(),
                    cx,
                );
                s.set_file_permissions(priming, cx);
            })
        });
        draw(&mut cx, handle)?;
        if scene != Scene::FirstRun {
            cx.update(|cx| shell.update(cx, |s, cx| s.navigate(Route::Settings, cx)));
            draw(&mut cx, handle)?;
            let screen = cx
                .update(|cx| shell.read(cx).settings_screen().cloned())
                .expect("the shell has the settings screen");
            cx.update_window(handle, |_, window, cx| {
                screen.update(cx, |s, cx| s.set_query("tcc", window, cx))
            })?;
            draw(&mut cx, handle)?;
        }
        if scene == Scene::SettingsDone {
            cx.update(|cx| shell.update(cx, |s, cx| s.open_file_permissions(cx)));
            draw(&mut cx, handle)?;
            let modal = cx
                .update(|cx| shell.read(cx).file_permissions_modal())
                .expect("the modal is open");
            cx.update(|cx| modal.update(cx, |m, cx| m.allow(cx)));
            draw(&mut cx, handle)?;
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-shell-file-permissions-{name}.png", theme.id()));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| {
                anyhow::anyhow!("usage: file_permissions_shell_shots <out-dir> [scene]")
            })?;
        std::fs::create_dir_all(&out)?;
        let only = std::env::args().nth(2);
        for theme in [ThemeName::Dark, ThemeName::Light] {
            for (name, scene) in SCENES {
                if only.as_deref().is_some_and(|o| o != name) {
                    continue;
                }
                let path = shoot(theme, name, scene, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
