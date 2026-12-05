//! Screenshots of the status line in fixture mode (U09e), light and dark:
//! the shell over the bundled fixture with the fixture status target
//! `main.rs` installs, drawn offscreen by gpui's headless Metal renderer
//! (no window on screen, no Screen Recording grant).
//!
//! `cargo run -p claudius-app --example status_fixture_shots -- <out-dir>`
//! (from rust/app) writes `<theme>-fixture-<scene>.png` at 2x: the chat
//! route with the line above the transcript, its session picker open, and
//! focus mode's ultra-compact transcript. macOS only.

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
    use claudius_app::nav::FocusLevel;
    use claudius_app::shell::{Appearance, Shell};
    use claudius_app::status::FixtureShellStatus;
    use claudius_app::store::LocalStore;
    use claudius_chat::TranscriptSource;
    use claudius_chat::fixture::FixtureTranscripts;
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use claudius_status::view::Popup;
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, WindowBounds,
        WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    struct Scene {
        name: &'static str,
        open: Option<Popup>,
        /// Focus mode from the store: the transcript in ultra-compact
        /// (U09k, ChatSurface.tsx:420).
        focus: bool,
        height: f32,
    }

    fn scenes() -> Vec<Scene> {
        vec![
            Scene {
                name: "chat",
                open: None,
                focus: false,
                height: 860.,
            },
            Scene {
                name: "session-picker-open",
                open: Some(Popup::Session),
                focus: false,
                height: 860.,
            },
            // Tall enough to show the turns ultra-compact collapses, and
            // the same transcript outside focus to compare.
            Scene {
                name: "normal-tall",
                open: None,
                focus: false,
                height: 2400.,
            },
            Scene {
                name: "focus-ultra-compact",
                open: None,
                focus: true,
                height: 2400.,
            },
        ]
    }

    fn draw(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) -> anyhow::Result<()> {
        // The tab strip and the status line measure on one frame and fit
        // on the next.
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
        cx.update(|cx| claudius_app::init(theme, cx));
        let fixture = FixtureShellData::builtin();
        let status = FixtureShellStatus::new(fixture.snapshot());
        let data: Arc<dyn ShellData> = Arc::new(fixture);
        let transcripts: Arc<dyn TranscriptSource> = FixtureTranscripts::builtin();
        let mut store = LocalStore::in_memory();
        if scene.focus {
            store.set_focus(FocusLevel::Focus);
        }
        let (handle, shell): (AnyWindowHandle, Entity<Shell>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(1440.), px(scene.height)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    cx.new(|cx| {
                        let mut shell = Shell::with_parts(
                            data,
                            transcripts,
                            Appearance::Fixed(theme),
                            store,
                            window,
                            cx,
                        );
                        shell.set_status_target(status, cx);
                        shell
                    })
                },
            )
        })?;
        draw(&mut cx, handle)?;
        if let Some(popup) = scene.open {
            cx.update(|cx| {
                let view = shell.read(cx).status_view().expect("the status line");
                view.update(cx, |v, cx| v.toggle(popup, cx));
            });
            draw(&mut cx, handle)?;
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-fixture-{}.png", theme.id(), scene.name));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: status_fixture_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for scene in scenes() {
                let path = shoot(theme, &scene, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
