//! Screenshots of dictation (U07c3) and the whole-chat drop zone (U07c4)
//! over the shell's chat route, over the bundled fixtures, light and dark,
//! drawn offscreen by gpui's headless Metal renderer (no window on screen,
//! no Screen Recording grant): the mic idle beside typed text, the mic
//! listening (red, pulsing) with an interim transcript joined onto the
//! text, the self-stop notice in the footer (CC 2.1.307) with the mic
//! amber, and a file dragged over the chat ("Drop files to attach").
//! Dictation runs over a scripted voice link and the fake microphone: no
//! device is opened, no upstream is dialled.
//!
//! `cargo run -p claudius-app --example voice_shots -- <out-dir>` (from
//! rust/app) writes `<theme>-voice-<scene>.png` at 2x. macOS only.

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
    use std::sync::{Arc, Mutex};

    use claudius_app::data::ShellData;
    use claudius_app::fixture::FixtureShellData;
    use claudius_app::shell::{Appearance, Shell};
    use claudius_chat::TranscriptSource;
    use claudius_chat::fixture::FixtureTranscripts;
    use claudius_composer::fixture::FixtureComposer;
    use claudius_composer::view::{AudioSource, FakeAudio, VoiceLink, VoiceStream};
    use claudius_composer::voice::StreamEvent;
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use futures::channel::{mpsc, oneshot};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, ExternalPaths, FileDropEvent,
        HeadlessAppContext, PlatformInput, WindowBounds, WindowOptions, point, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    #[derive(Clone, Copy, PartialEq)]
    enum Scene {
        Idle,
        Listening,
        Notice,
        Drop,
    }

    impl Scene {
        fn name(self) -> &'static str {
            match self {
                Scene::Idle => "mic-idle",
                Scene::Listening => "mic-listening",
                Scene::Notice => "stop-notice",
                Scene::Drop => "drop-overlay",
            }
        }
    }

    /// The voice routes, scripted: the test plays the stream's events.
    #[derive(Default)]
    struct Link {
        streams: Mutex<Vec<mpsc::UnboundedSender<StreamEvent>>>,
    }

    impl Link {
        fn play(&self, ev: StreamEvent) {
            if let Some(tx) = self.streams.lock().unwrap().last() {
                let _ = tx.unbounded_send(ev);
            }
        }
    }

    impl VoiceLink for Link {
        fn event_source(&self, _url: &str) -> VoiceStream {
            let (tx, rx) = mpsc::unbounded();
            self.streams.lock().unwrap().push(tx);
            VoiceStream::new(rx, || {})
        }

        fn post(&self, _url: &str, _body: Option<Vec<u8>>) -> oneshot::Receiver<Option<u16>> {
            let (tx, rx) = oneshot::channel();
            let _ = tx.send(Some(200));
            rx
        }
    }

    fn frame(event_type: &str, data: &str) -> StreamEvent {
        StreamEvent::Message {
            event_type: event_type.into(),
            data: data.into(),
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
        let link = Arc::new(Link::default());
        let audio: Arc<dyn AudioSource> = Arc::new(FakeAudio::new());
        cx.update_window(handle, |_, window, cx| {
            let composer = shell.read(cx).composer().expect("the composer");
            let l: Arc<dyn VoiceLink> = link.clone();
            composer.update(cx, |v, cx| {
                v.set_voice(l, audio, "en-US", cx);
                v.inject("Refactor the parser", window, cx);
                if scene != Scene::Idle && scene != Scene::Drop {
                    v.toggle_voice(window, cx);
                }
            });
        })?;
        draw(&mut cx, handle)?;
        match scene {
            Scene::Idle | Scene::Drop => {}
            Scene::Listening => {
                link.play(frame("ready", ""));
                link.play(frame(
                    "message",
                    r#"{"type":"TranscriptInterim","data":"so it streams tokens lazily"}"#,
                ));
            }
            Scene::Notice => {
                link.play(frame("ready", ""));
                link.play(frame(
                    "message",
                    r#"{"type":"TranscriptText","data":"so it streams tokens lazily"}"#,
                ));
                link.play(frame(
                    "close",
                    r#"{"code":1011,"reason":"upstream idle timeout"}"#,
                ));
            }
        }
        draw(&mut cx, handle)?;
        if scene == Scene::Drop {
            // A file dragged in from Finder, over the transcript.
            let at = point(px(700.), px(320.));
            cx.update_window(handle, |_, window, cx| {
                window.dispatch_event(
                    PlatformInput::FileDrop(FileDropEvent::Entered {
                        position: at,
                        paths: ExternalPaths(vec![PathBuf::from("/tmp/mockup.png")].into()),
                    }),
                    cx,
                );
                window.dispatch_event(
                    PlatformInput::FileDrop(FileDropEvent::Pending { position: at }),
                    cx,
                );
            })?;
            draw(&mut cx, handle)?;
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-voice-{}.png", theme.id(), scene.name()));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: voice_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for scene in [Scene::Idle, Scene::Listening, Scene::Notice, Scene::Drop] {
                let path = shoot(theme, scene, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
