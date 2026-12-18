//! Screenshots of the session header's `RecapBanner` row (U26, U21p2) over
//! the bundled fixture, light and dark, drawn offscreen by gpui's headless
//! Metal renderer: an untitled session (the placeholder, its pencil at
//! 70 %) and a titled one, each at rest and with the pointer on the title
//! (RecapBanner.tsx:169-279: the pencil and the chord chip fade in on the
//! row's hover), and the titled row with the keyboard on its pencil (the
//! pencil's `focus:`, the chip's `group-focus-within:`). The pointer moves
//! are real events.
//!
//! `cargo run -p claudius-app --example recap_banner_shots -- <out-dir>`
//! (from rust/app) writes `<theme>-recap-<scene>.png` (the window) and
//! `<theme>-recap-<scene>-row.png` (the row, cropped) at 2x. macOS only.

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

    use claudius_a11y::probe;
    use claudius_app::data::ShellData;
    use claudius_app::fixture::FixtureShellData;
    use claudius_app::route::{Route, WorkspacePage};
    use claudius_app::shell::{Appearance, Shell};
    use claudius_chat::TranscriptSource;
    use claudius_chat::fixture::FixtureTranscripts;
    use claudius_chat::source::TranscriptChange;
    use claudius_client::state::ChatState;
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use futures::channel::mpsc;
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, Modifiers,
        MouseMoveEvent, Pixels, PlatformInput, Point, WindowBounds, WindowOptions, point, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
    use serde_json::{Value, json};

    const W1: &str = "wks_3f2a9c81d0e4";
    const SSE: &str = "e2a96d07-4b1c-4f3e-8d5a-6c7b8a9f0e1d";
    const SIZE: (f32, f32) = (1280., 800.);
    const TITLE: &str = "Refactor auth flow";

    /// The fixture's sessions, with the bound one's `sessionTitle` set by
    /// the scene.
    struct Titled {
        inner: Arc<FixtureTranscripts>,
        title: Mutex<Value>,
    }

    impl TranscriptSource for Titled {
        fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
            let title = self.title.lock().unwrap().clone();
            self.inner.read(session_id, &mut |base| {
                let mut s = base.clone();
                s.session_title = title.clone();
                f(&s);
            })
        }

        fn subscribe(&self) -> mpsc::UnboundedReceiver<TranscriptChange> {
            self.inner.subscribe()
        }
    }

    struct Stage {
        cx: HeadlessAppContext,
        handle: AnyWindowHandle,
        shell: Entity<Shell>,
        src: Arc<Titled>,
    }

    impl Stage {
        fn new(theme: ThemeName) -> anyhow::Result<Stage> {
            let mut cx = HeadlessAppContext::with_platform(
                Arc::new(AppleTextSystem::new()),
                Arc::new(IconAssets),
                || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
            );
            cx.update(|cx| claudius_app::init(theme, cx));
            probe::enable();
            let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
            let src = Arc::new(Titled {
                inner: FixtureTranscripts::builtin(),
                title: Mutex::new(Value::Null),
            });
            let transcripts: Arc<dyn TranscriptSource> = src.clone();
            let (handle, shell): (AnyWindowHandle, Entity<Shell>) = cx.update(|cx| {
                gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds {
                            origin: Default::default(),
                            size: size(px(SIZE.0), px(SIZE.1)),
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
            let mut stage = Stage {
                cx,
                handle,
                shell,
                src,
            };
            stage.draw()?;
            let shell = stage.shell.clone();
            stage.cx.update(|cx| {
                shell.update(cx, |s, cx| {
                    s.navigate(
                        Route::Workspace {
                            id: W1.into(),
                            page: WorkspacePage::Chat {
                                session: Some(SSE.into()),
                            },
                        },
                        cx,
                    )
                })
            });
            stage.draw()?;
            Ok(stage)
        }

        fn draw(&mut self) -> anyhow::Result<()> {
            for _ in 0..4 {
                self.cx.run_until_parked();
                self.cx.update_window(self.handle, |_, window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                })?;
            }
            self.cx.run_until_parked();
            Ok(())
        }

        fn title(&mut self, title: Value) -> anyhow::Result<()> {
            *self.src.title.lock().unwrap() = title;
            let shell = self.shell.clone();
            self.cx.update(|cx| shell.update(cx, |_, cx| cx.notify()));
            self.draw()
        }

        fn pointer(&mut self, position: Point<Pixels>) -> anyhow::Result<()> {
            self.cx.update_window(self.handle, |_, window, cx| {
                window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position,
                        pressed_button: None,
                        modifiers: Modifiers::none(),
                    }),
                    cx,
                );
            })?;
            self.draw()
        }

        fn bounds(&mut self, id: &str) -> anyhow::Result<Bounds<Pixels>> {
            self.cx
                .update_window(self.handle, |_, window, _| probe::find(window, id))?
                .and_then(|s| s.bounds)
                .ok_or_else(|| anyhow::anyhow!("{id} isn't drawn"))
        }

        fn focus_within(&mut self) -> anyhow::Result<bool> {
            let shell = self.shell.clone();
            self.cx.update_window(self.handle, |_, window, cx| {
                shell.read(cx).recap_focus_within(window)
            })
        }

        fn focus_next(&mut self) -> anyhow::Result<()> {
            self.cx
                .update_window(self.handle, |_, window, cx| window.focus_next(cx))?;
            self.draw()
        }

        /// Tab until the keyboard is in the row (on its title), then once
        /// more: the pencil.
        fn focus_pencil(&mut self) -> anyhow::Result<()> {
            for _ in 0..200 {
                if self.focus_within()? {
                    return self.focus_next();
                }
                self.focus_next()?;
            }
            anyhow::bail!("Tab never reached the RecapBanner row")
        }

        fn save(&mut self, out: &Path, theme: ThemeName, scene: &str) -> anyhow::Result<()> {
            self.draw()?;
            let row = self.bounds("recap-banner-button")?;
            let image = self.cx.capture_screenshot(self.handle)?;
            let path = out.join(format!("{}-recap-{scene}.png", theme.id()));
            image.save(&path)?;
            println!("{}", path.display());
            // The row: from the icon to the chip, with a margin.
            let scale = image.width() as f32 / SIZE.0;
            let x0 = (f32::from(row.left()) - 40.).max(0.);
            let x1 = (f32::from(row.right()) + 90.).min(SIZE.0);
            let y0 = (f32::from(row.top()) - 12.).max(0.);
            let y1 = (f32::from(row.bottom()) + 12.).min(SIZE.1);
            let crop = image::imageops::crop_imm(
                &image,
                (x0 * scale) as u32,
                (y0 * scale) as u32,
                ((x1 - x0) * scale) as u32,
                ((y1 - y0) * scale) as u32,
            )
            .to_image();
            let path = out.join(format!("{}-recap-{scene}-row.png", theme.id()));
            crop.save(&path)?;
            println!("{}", path.display());
            Ok(())
        }
    }

    fn shoot(theme: ThemeName, out: &Path) -> anyhow::Result<()> {
        let mut s = Stage::new(theme)?;
        let away = point(px(SIZE.0 - 40.), px(SIZE.1 / 2.));
        for (name, title) in [("placeholder", Value::Null), ("titled", json!(TITLE))] {
            s.title(title)?;
            s.pointer(away)?;
            s.save(out, theme, &format!("{name}-rest"))?;
            let over = s.bounds("recap-banner-button")?;
            s.pointer(point(over.left() + px(20.), over.center().y))?;
            s.save(out, theme, &format!("{name}-hover"))?;
        }
        s.pointer(away)?;
        s.focus_pencil()?;
        s.save(out, theme, "titled-pencil-focus")?;
        Ok(())
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: recap_banner_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        for theme in [ThemeName::Light, ThemeName::Dark] {
            shoot(theme, &out)?;
        }
        Ok(())
    }
}
