//! Screenshots of the composer's attachments (U07c) over the shell's chat
//! route, over the bundled fixtures, light and dark, drawn offscreen by
//! gpui's headless Metal renderer (no window on screen, no Screen Recording
//! grant): two attached images (their chips over the box, their tokens in
//! it), the first one open in the lightbox, then a large text paste in
//! the box (it stays inline, as the TS keeps it, marked for
//! `inline_pastes`).
//!
//! `cargo run -p claudius-app --example attach_shots -- <out-dir>` (from
//! rust/app) writes `<theme>-attach-<scene>.png` at 2x. macOS only.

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
    use claudius_chat::fixture::FixtureTranscripts;
    use claudius_composer::fixture::FixtureComposer;
    use claudius_composer::intake;
    use claudius_composer::model::Incoming;
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, ClipboardItem, Entity, HeadlessAppContext,
        WindowBounds, WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    #[derive(Clone, Copy, PartialEq)]
    enum Scene {
        Images,
        Zoom,
        Paste,
    }

    impl Scene {
        fn name(self) -> &'static str {
            match self {
                Scene::Images => "images",
                Scene::Zoom => "zoom",
                Scene::Paste => "paste",
            }
        }
    }

    const PASTE: &str = "error[E0308]: mismatched types\n  --> src/main.rs:4:18\n   |\n 4 |     let n: u32 = \"42\";\n   |            ---   ^^^^ expected `u32`, found `&str`\n   |            |\n   |            expected due to this";

    /// A `w` x `h` PNG: a diagonal gradient between two colours.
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

    fn incoming(name: &str, data: String) -> Incoming {
        Incoming::Image {
            name: name.into(),
            media_type: "image/png".into(),
            size: data.len() as u64,
            data: Some(data),
        }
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

    fn shoot(theme: ThemeName, scene: Scene, out: &Path) -> anyhow::Result<PathBuf> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| claudius_app::init(theme, cx));
        let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
        let src = FixtureTranscripts::builtin();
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
        cx.update_window(handle, |_, window, cx| {
            let composer = shell.read(cx).composer().expect("the composer");
            composer.update(cx, |v, cx| match scene {
                Scene::Images | Scene::Zoom => {
                    v.inject("Which of these two mockups reads better? ", window, cx);
                    let at = v.model().value().len();
                    v.editor()
                        .update(cx, |s, cx| s.set_selected_range(at..at, cx));
                    v.ingest(
                        vec![
                            incoming("dawn.png", png(160, 120, [251, 146, 60], [236, 72, 153])),
                            incoming("dusk.png", png(160, 120, [56, 189, 248], [99, 102, 241])),
                        ],
                        window,
                        cx,
                    );
                }
                Scene::Paste => {
                    v.inject("Why does this fail?\n", window, cx);
                    let at = v.model().value().len();
                    v.editor()
                        .update(cx, |s, cx| s.set_selected_range(at..at, cx));
                    let item = ClipboardItem::new_string(PASTE.into());
                    if !v.paste(&item, window, cx) {
                        // The editor's own paste: the text over the selection.
                        v.editor().update(cx, |s, cx| s.replace(PASTE, window, cx));
                    }
                }
            });
        })?;
        draw(&mut cx, handle)?;
        if scene == Scene::Zoom {
            cx.update(|cx| {
                let composer = shell.read(cx).composer().expect("the composer");
                composer.update(cx, |v, cx| {
                    let id = v.model().images()[0].id.clone();
                    v.open_lightbox(&id, cx);
                });
            });
            draw(&mut cx, handle)?;
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-attach-{}.png", theme.id(), scene.name()));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: attach_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for scene in [Scene::Images, Scene::Zoom, Scene::Paste] {
                let path = shoot(theme, scene, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
