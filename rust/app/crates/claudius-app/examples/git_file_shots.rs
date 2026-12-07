//! Screenshots of the Git file route (U31) in the shell, over the bundled
//! shell fixture and claudius-git's demo repository, light and dark, drawn
//! offscreen by gpui's headless Metal renderer (no window on screen, no
//! Screen Recording grant): `/<ws>/git/file?path=…&mode=…` with a staged
//! diff, an unstaged file in its Split editor, an unknown path and no path.
//!
//! `cargo run -p claudius-app --example git_file_shots -- <out-dir>` (from
//! rust/app) writes `<theme>-git-file-<scene>.png` at 2x. macOS only.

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
    use claudius_app::route::{Route, WorkspacePage};
    use claudius_app::shell::{Appearance, Shell};
    use claudius_git::data::GitData;
    use claudius_git::fixture::FixtureGitData;
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, WindowBounds,
        WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    const W1: &str = "wks_3f2a9c81d0e4";

    /// A scene: its name, `?path=` and `?mode=`.
    const SCENES: [(&str, &str, Option<&str>); 4] = [
        ("staged", "app/[workspaceId]/git/page.tsx", Some("staged")),
        ("editor", "components/git/DiffViewer.tsx", Some("worktree")),
        ("no-changes", "docs/nope.md", None),
        ("no-path", "", None),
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

    fn shoot(
        theme: ThemeName,
        (name, path, mode): (&str, &str, Option<&str>),
        out: &Path,
    ) -> anyhow::Result<PathBuf> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| claudius_app::init(theme, cx));
        let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
        let git: Arc<dyn GitData> = Arc::new(FixtureGitData::demo());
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
        cx.update(|cx| shell.update(cx, |s, cx| s.set_git_data(git, cx)));
        draw(&mut cx, handle)?;
        let route = Route::page(
            W1,
            WorkspacePage::GitFile {
                path: path.into(),
                mode: mode.map(str::to_owned),
            },
        );
        cx.update(|cx| shell.update(cx, |s, cx| s.navigate(route, cx)));
        draw(&mut cx, handle)?;
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-git-file-{name}.png", theme.id()));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: git_file_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for scene in SCENES {
                let path = shoot(theme, scene, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
