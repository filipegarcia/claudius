//! Screenshots of the Cost page (U14a) in the shell, over the bundled
//! shell fixture and claudius-cost's demo project, light and dark, drawn
//! offscreen by gpui's headless Metal renderer (no window on screen, no
//! Screen Recording grant): the spend view and the limits panel on
//! `/<ws>/cost`.
//!
//! `cargo run -p claudius-app --example cost_page_shots -- <out-dir>` (from
//! rust/app) writes `<theme>-cost-page-<scene>.png` at 2x. macOS only.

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
    use claudius_cost::CostData;
    use claudius_cost::fixture::FixtureCostData;
    use claudius_cost::page::View;
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, WindowBounds,
        WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    const W1: &str = "wks_3f2a9c81d0e4";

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

    fn shoot(theme: ThemeName, view: View, out: &Path) -> anyhow::Result<PathBuf> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| claudius_app::init(theme, cx));
        let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
        let cost: Arc<dyn CostData> = Arc::new(FixtureCostData::demo());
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
        cx.update(|cx| shell.update(cx, |s, cx| s.set_cost_data(cost, cx)));
        draw(&mut cx, handle)?;
        cx.update(|cx| shell.update(cx, |s, cx| s.open_url(&format!("/{W1}/cost"), cx)));
        draw(&mut cx, handle)?;
        let screen = cx
            .update(|cx| shell.read(cx).cost_screen())
            .expect("the shell has the cost screen");
        cx.update(|cx| screen.update(cx, |s, cx| s.act(|p| p.set_view(view), cx)));
        draw(&mut cx, handle)?;
        let image = cx.capture_screenshot(handle)?;
        let name = match view {
            View::Spend => "spend",
            View::Limits => "limits",
        };
        let path = out.join(format!("{}-cost-page-{name}.png", theme.id()));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: cost_page_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for view in [View::Spend, View::Limits] {
                let path = shoot(theme, view, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
