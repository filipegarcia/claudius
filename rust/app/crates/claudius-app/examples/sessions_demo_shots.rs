//! Screenshots of the fixture demo's badges (U15a1a): the shell as
//! `main.rs` opens it with no backend (the bundled shell fixture,
//! transcripts and sessions, at its 1280 x 820, and the notifications
//! center over `FixtureSessionsData::demo_notifications()`: the demo inbox
//! plus the sessions fixture's unread rows), light and dark, drawn
//! offscreen by gpui's headless Metal renderer (no window on screen, no
//! Screen Recording grant). Scenes: `sessions` (the Sessions page's row
//! badges and "3 new", the workspace tile's 3) and `chat` (the strip's tab
//! badge). The sessions are on the demo inbox's clock. The drawer isn't
//! drawn: it sits in the live chat's right rail, which the demo has none of.
//!
//! `cargo run -p claudius-app --example sessions_demo_shots -- <out-dir>
//! [scene]` (from rust/app) writes `<theme>-demo-<scene>.png` at 2x, every
//! scene or only those whose name starts with `scene`. macOS only.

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
    use claudius_app::sessions::data::SessionsData;
    use claudius_app::sessions::fixture::FixtureSessionsData;
    use claudius_app::shell::{Appearance, Shell};
    use claudius_chat::TranscriptSource;
    use claudius_chat::fixture::FixtureTranscripts;
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use claudius_notifications::NotificationsData;
    use claudius_notifications::fixture::DEMO_NOW;
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, WindowBounds,
        WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    const W1: &str = "wks_3f2a9c81d0e4";

    /// The scenes: a name and the URL to open.
    fn scenes() -> [(&'static str, String); 2] {
        [
            ("sessions", format!("/{W1}/sessions")),
            ("chat", format!("/{W1}")),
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

    fn shoot(
        theme: ThemeName,
        (name, url): &(&str, String),
        out: &Path,
    ) -> anyhow::Result<PathBuf> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| claudius_app::init(theme, cx));
        // As main.rs over the fixture, on the demo inbox's clock.
        let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
        let transcripts: Arc<dyn TranscriptSource> = FixtureTranscripts::builtin();
        let fixture = FixtureSessionsData::builtin().rebased(DEMO_NOW);
        let notifications: Arc<dyn NotificationsData> = Arc::new(fixture.demo_notifications());
        let sessions: Arc<dyn SessionsData> = Arc::new(fixture);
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
                |window, cx| {
                    cx.new(|cx| {
                        Shell::with_transcripts(
                            data,
                            transcripts,
                            Appearance::Fixed(theme),
                            window,
                            cx,
                        )
                        .with_sessions(sessions, window, cx)
                    })
                },
            )
        })?;
        cx.update(|cx| shell.update(cx, |s, cx| s.set_notifications_data(notifications, cx)));
        draw(&mut cx, handle)?;
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |s, cx| s.make_all_pages(window, cx))
        })?;
        let screen = cx
            .update(|cx| shell.read(cx).sessions_screen().cloned())
            .expect("the shell has the sessions screen");
        cx.update(|cx| screen.update(cx, |s, cx| s.set_clock(DEMO_NOW, cx)));
        cx.update(|cx| shell.update(cx, |shell, cx| shell.open_url(url, cx)));
        draw(&mut cx, handle)?;
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-demo-{name}.png", theme.id()));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: sessions_demo_shots <out-dir> [scene]"))?;
        let only = std::env::args().nth(2).unwrap_or_default();
        std::fs::create_dir_all(&out)?;
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for scene in scenes().iter().filter(|s| s.0.starts_with(&only)) {
                let path = shoot(theme, scene, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
