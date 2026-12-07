//! Screenshots of the quit chord's HUD (U18a, `QuitWarningToast`) over the
//! shell on the bundled fixture, light and dark, drawn offscreen by gpui's
//! headless Metal renderer (no window on screen, no Screen Recording
//! grant): the first ⌘Q's "Press again to quit Claudius". The menu bar
//! itself is AppKit's and can't be drawn headless.
//!
//! `cargo run -p claudius-app --example quit_hud_shots -- <out-dir>`
//! (from rust/app) writes `<theme>-quit-hud.png` at 2x. macOS only.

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
    use claudius_app::shell::{Appearance, Shell};
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, WindowBounds,
        WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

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

    fn shoot(theme: ThemeName, out: &Path) -> anyhow::Result<PathBuf> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| claudius_app::init(theme, cx));
        let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
        let (handle, shell): (AnyWindowHandle, Entity<Shell>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(1280.), px(820.)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |window, cx| cx.new(|cx| Shell::new(data, Appearance::Fixed(theme), window, cx)),
            )
        })?;
        let _ = &shell;
        draw(&mut cx, handle)?;
        // The menu's Quit (or ⌘Q): the first press shows the HUD.
        cx.update(|cx| cx.dispatch_action(&claudius_app::menu_bar::Quit));
        draw(&mut cx, handle)?;
        anyhow::ensure!(
            cx.update(|cx| claudius_app::menu_bar::quit_hud_shown(cx)),
            "the HUD is up"
        );
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-quit-hud.png", theme.id()));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: quit_hud_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        for theme in [ThemeName::Light, ThemeName::Dark] {
            let path = shoot(theme, &out)?;
            println!("{}", path.display());
        }
        Ok(())
    }
}
