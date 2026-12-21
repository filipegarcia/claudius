//! Screenshots of the one lightbox (U05n) over the shell's chat route,
//! light and dark, drawn offscreen by gpui's headless Metal renderer (no
//! window on screen, no Screen Recording grant): the same picture opened
//! from a prompt's thumbnail in the transcript and from the composer's
//! chip. The two must look the same (claudius-chat's `image_lightbox`).
//! The composer's again with the pointer over the X (`hover:bg-black/80
//! hover:text-white`).
//!
//! `cargo run -p claudius-app --example lightbox_shots -- <out-dir>` (from
//! rust/app) writes `<theme>-lightbox-{transcript,composer,hover-x}.png`
//! at 2x.
//! macOS only.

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
    use std::io::Cursor;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use claudius_app::data::ShellData;
    use claudius_app::fixture::FixtureShellData;
    use claudius_app::shell::{Appearance, Shell};
    use claudius_chat::TranscriptSource;
    use claudius_chat::fixture::{DEMO_START_MS, FixtureTranscripts, ids};
    use claudius_chat::rows::{InlinePart, Row, UserSegment};
    use claudius_chat::script::Script;
    use claudius_composer::fixture::FixtureComposer;
    use claudius_composer::intake;
    use claudius_composer::model::Incoming;
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, WindowBounds,
        WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    #[derive(Clone, Copy, PartialEq)]
    enum Opener {
        Transcript,
        Composer,
        /// The composer's, the pointer over the X.
        HoverX,
    }

    impl Opener {
        fn name(self) -> &'static str {
            match self {
                Opener::Transcript => "transcript",
                Opener::Composer => "composer",
                Opener::HoverX => "hover-x",
            }
        }
    }

    /// A `w` x `h` PNG (base64): a diagonal gradient between two colours.
    fn png(w: u32, h: u32, from: [u8; 3], to: [u8; 3]) -> String {
        let img = image::RgbImage::from_fn(w, h, |x, y| {
            let t = (x + y) as f32 / (w + h) as f32;
            let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t) as u8;
            image::Rgb([
                mix(from[0], to[0]),
                mix(from[1], to[1]),
                mix(from[2], to[2]),
            ])
        });
        let mut bytes = Vec::new();
        img.write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .expect("the PNG encodes");
        intake::base64_encode(&bytes)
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

    fn shoot(theme: ThemeName, from: Opener, out: &Path) -> anyhow::Result<PathBuf> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| claudius_app::init(theme, cx));
        let picture = png(960, 600, [251, 146, 60], [99, 102, 241]);
        // W1's active tab holds a prompt with the picture.
        let src = FixtureTranscripts::builtin();
        let mut s = Script::new(ids::DEMO, DEMO_START_MS);
        s.ready().replay_done();
        s.user_with_image("Which way should the header go? ", &picture, " (mockup)");
        s.text("msg_1", "The left one reads better.");
        src.insert(ids::DEMO, &s.lines());
        let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
        let fx = FixtureComposer::builtin(src.clone(), None);
        let transcripts: Arc<dyn TranscriptSource> = src;
        let (handle, shell): (AnyWindowHandle, Entity<Shell>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(1280.), px(800.)),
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
                    })
                },
            )
        })?;
        cx.update(|cx| shell.update(cx, |s, cx| s.set_composer_target(fx, cx)));
        draw(&mut cx, handle)?;
        // The composer holds the same picture (its chip, `[Image #1]`).
        cx.update_window(handle, |_, window, cx| {
            let composer = shell.read(cx).composer().expect("the composer");
            composer.update(cx, |v, cx| {
                v.ingest(
                    vec![Incoming::Image {
                        path: None,
                        name: "mockup.png".into(),
                        media_type: "image/png".into(),
                        size: picture.len() as u64,
                        data: Some(picture.clone()),
                    }],
                    window,
                    cx,
                );
            });
        })?;
        draw(&mut cx, handle)?;
        cx.update(|cx| match from {
            Opener::Composer | Opener::HoverX => {
                let composer = shell.read(cx).composer().expect("the composer");
                composer.update(cx, |v, cx| {
                    let id = v.model().images()[0].id.clone();
                    v.open_lightbox(&id, cx);
                });
            }
            Opener::Transcript => {
                let tab = shell.read(cx).chat_tab().expect("the chat's tab");
                let view = shell.read(cx).chat_view(&tab).expect("its transcript");
                view.update(cx, |v, cx| {
                    let (uuid, thumb) = v
                        .transcript()
                        .rows
                        .iter()
                        .find_map(|r| match r {
                            Row::User(u) => u.body.iter().find_map(|seg| match seg {
                                UserSegment::Images { parts } => {
                                    parts.iter().find_map(|p| match p {
                                        InlinePart::Image(t) => Some((u.uuid.clone(), t.clone())),
                                        InlinePart::Text(_) => None,
                                    })
                                }
                                _ => None,
                            }),
                            _ => None,
                        })
                        .expect("the prompt's picture");
                    v.open_lightbox(&uuid, thumb, cx);
                });
            }
        });
        draw(&mut cx, handle)?;
        if from == Opener::HoverX {
            // The X: 32 px (a 20 px icon, `p-1.5`), 16 px in from the
            // top right corner of the 1280 px window.
            cx.update_window(handle, |_, window, cx| {
                window.dispatch_event(
                    gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                        position: gpui::point(px(1280. - 32.), px(32.)),
                        pressed_button: None,
                        modifiers: gpui::Modifiers::default(),
                    }),
                    cx,
                );
            })?;
            draw(&mut cx, handle)?;
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-lightbox-{}.png", theme.id(), from.name()));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: lightbox_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for from in [Opener::Transcript, Opener::Composer, Opener::HoverX] {
                let path = shoot(theme, from, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
