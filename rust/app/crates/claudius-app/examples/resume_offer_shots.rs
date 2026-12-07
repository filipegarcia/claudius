//! Screenshots of the "Resume from summary" offer (U09r), light and dark:
//! the fixture shell's chat route with its session idle 2 h 15 m by the
//! status line's clock and a 140k-token context reading (at 95%, so the
//! context banner it holds back would show without it), drawn offscreen
//! by gpui's headless Metal renderer (no window on screen, no Screen
//! Recording grant).
//!
//! `cargo run -p claudius-app --example resume_offer_shots -- <out-dir>`
//! (from rust/app) writes `<theme>-resume-offer.png` at 2x, and
//! `<theme>-resume-offer-answered.png` after "Resume full session as-is"
//! (the context banner back). macOS only.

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
    use std::time::{Duration, Instant};

    use claudius_app::chat_banners::{self, resume_offer};
    use claudius_app::data::ShellData;
    use claudius_app::fixture::FixtureShellData;
    use claudius_app::shell::{Appearance, Shell};
    use claudius_app::status::FixtureShellStatus;
    use claudius_app::store::LocalStore;
    use claudius_chat::TranscriptSource;
    use claudius_chat::fixture::FixtureTranscripts;
    use claudius_client::types::DisplayMessage;
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, WindowBounds,
        WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
    use serde_json::json;

    const MIN: f64 = 60_000.0;
    const NOW: f64 = 1_795_000_000_000.0;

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

    fn message(uuid: &str, at: f64) -> Arc<DisplayMessage> {
        Arc::new(
            serde_json::from_value(json!({
                "uuid": uuid,
                "role": "assistant",
                "blocks": [{ "kind": "text", "text": "hi" }],
                "createdAt": at,
            }))
            .expect("a message"),
        )
    }

    fn shoot(theme: ThemeName, out: &Path) -> anyhow::Result<Vec<PathBuf>> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| claudius_app::init(theme, cx));
        let fixture = FixtureShellData::builtin();
        let status = FixtureShellStatus::new(fixture.snapshot());
        let chat = status.chat().clone();
        let data: Arc<dyn ShellData> = Arc::new(fixture);
        let transcripts: Arc<dyn TranscriptSource> = FixtureTranscripts::builtin();
        let (handle, shell): (AnyWindowHandle, Entity<Shell>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(1440.), px(860.)),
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
                            LocalStore::in_memory(),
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
        let tab = cx
            .update(|cx| shell.read(cx).chat_tab())
            .ok_or_else(|| anyhow::anyhow!("no chat tab"))?;
        cx.update(|cx| {
            let view = shell.read(cx).status_view().expect("the status line");
            view.update(cx, |v, cx| v.set_now(NOW, cx));
        });
        chat.update(|s| {
            s.pending = false;
            s.replaying = false;
            s.messages = vec![
                message("m1", NOW - 140. * MIN),
                message("m2", NOW - 135. * MIN),
            ];
        });
        chat.reply(
            &claudius_status::picker::context_url(&tab),
            200,
            json!({ "percentage": 95, "totalTokens": 140_000, "maxTokens": 200_000 }),
        );
        // The first context poll is 1.5 s in (the headless clock).
        let t0 = Instant::now();
        let key = loop {
            cx.advance_clock(Duration::from_millis(500));
            draw(&mut cx, handle)?;
            let offer = cx.update(|cx| {
                chat_banners::resume_inputs(shell.read(cx), cx)
                    .as_ref()
                    .and_then(resume_offer)
            });
            if let Some((_, key)) = offer {
                break key;
            }
            anyhow::ensure!(t0.elapsed() < Duration::from_secs(20), "no offer");
            std::thread::sleep(Duration::from_millis(50));
        };
        draw(&mut cx, handle)?;
        let mut paths = Vec::new();
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-resume-offer.png", theme.id()));
        image.save(&path)?;
        paths.push(path);
        cx.update(|cx| shell.update(cx, |s, cx| s.answer_resume_offer(&key, cx)));
        draw(&mut cx, handle)?;
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-resume-offer-answered.png", theme.id()));
        image.save(&path)?;
        paths.push(path);
        Ok(paths)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: resume_offer_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for path in shoot(theme, &out)? {
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
