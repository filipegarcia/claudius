//! The marketing gallery's page shots (T07b1): sessions, agents, skills,
//! mcp, plugins, cost, git, files, workspace and community, as
//! `tests/e2e/site-screenshots.spec.ts` takes them from the React app (the
//! same routes, `localStorage` seeds, stubbed responses and clicks), here
//! from the native shell over the bundled fixtures, in the default (dark)
//! theme, drawn offscreen by gpui's headless Metal renderer (no window on
//! screen, no Screen Recording grant). The scenes are
//! `tests/support/site_scenes.rs`, shared with `tests/site_shots.rs`.
//!
//! `cargo run -p claudius-app --example site_shots -- <out-dir> [scene]`
//! (from rust/app) writes `<name>.png` under `site/index.html`'s names at
//! the spec's viewport and scale (1280 x 720 at 1x), every scene or only
//! those whose name starts with `scene`. It refuses an out dir under
//! `site/screenshots` (the React app's shots, until T07c). A scene the
//! native app has no page for yet is skipped with a message. macOS only.

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    shots::run()
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("the screenshots draw with Metal: macOS only");
}

#[cfg(target_os = "macos")]
#[path = "../tests/support/site_scenes.rs"]
mod site_scenes;

#[cfg(target_os = "macos")]
mod shots {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;

    use claudius_app::shell::{Appearance, Shell};
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, WindowBounds,
        WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    use crate::site_scenes::{self, Fixtures, Scene, VIEWPORT};

    /// The spec's fresh HOME draws the default theme.
    const THEME: ThemeName = ThemeName::DEFAULT;

    fn draw(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) -> anyhow::Result<()> {
        // The tab strip measures on one frame and fits on the next.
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

    fn shoot(scene: &Scene, out: &Path) -> anyhow::Result<PathBuf> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| claudius_app::init(THEME, cx));
        let Fixtures {
            data,
            transcripts,
            sessions,
            store,
            pages,
        } = site_scenes::fixtures(scene);
        let (w, h) = VIEWPORT;
        let (handle, shell): (AnyWindowHandle, Entity<Shell>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(w as f32), px(h as f32)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    cx.new(|cx| {
                        Shell::with_parts(
                            data,
                            transcripts,
                            Appearance::Fixed(THEME),
                            store,
                            window,
                            cx,
                        )
                        .with_sessions(sessions, window, cx)
                    })
                },
            )
        })?;
        cx.update(|cx| shell.update(cx, |s, cx| site_scenes::install(s, scene, pages, cx)));
        draw(&mut cx, handle)?;
        cx.update(|cx| shell.update(cx, |s, cx| site_scenes::open(s, scene, cx)));
        draw(&mut cx, handle)?;
        cx.update(|cx| shell.update(cx, |s, cx| (scene.act)(s, cx)));
        draw(&mut cx, handle)?;
        // The pages' debounces, on the simulated clock.
        cx.advance_clock(Duration::from_millis(400));
        draw(&mut cx, handle)?;
        let image = site_scenes::to_viewport(cx.capture_screenshot(handle)?);
        let path = out.join(format!("{}.png", scene.name));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let cwd = std::env::current_dir()?;
        let args = site_scenes::parse_args(std::env::args_os().skip(1), &cwd.to_string_lossy())
            .map_err(anyhow::Error::msg)?;
        std::fs::create_dir_all(&args.out)?;
        let only = args.only.unwrap_or_default();
        let mut skipped = Vec::new();
        for scene in site_scenes::scenes()
            .iter()
            .filter(|s| s.name.starts_with(&only))
        {
            if let Some(why) = scene.missing {
                eprintln!("site_shots: skipping {}.png: {why}", scene.name);
                skipped.push(scene.name);
                continue;
            }
            let path = shoot(scene, &args.out)?;
            println!("{}", path.display());
        }
        if !skipped.is_empty() {
            eprintln!(
                "site_shots: {} skipped (no native page yet): {}",
                skipped.len(),
                skipped.join(", ")
            );
        }
        Ok(())
    }
}
