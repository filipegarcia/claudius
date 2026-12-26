//! Screenshots of the splash's edit mode (T07b2d1), drawn offscreen by
//! gpui's headless Metal renderer: the view mode with its pencil, the
//! editor (customized, so Reset shows), the editor with the keyboard on
//! Save, and the editor at 12 rows.
//!
//! `cargo run -p claudius-chat --example splash_edit_shots -- <out-dir>`
//! (from rust/app) writes `<theme>-splash-<scene>.png` at 2x. macOS only.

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

    use claudius_chat::TranscriptView;
    use claudius_chat::fixture::DEMO_START_MS;
    use claudius_chat::source::{TranscriptChange, TranscriptSource};
    use claudius_client::effect::FetchOutcome;
    use claudius_client::state::ChatState;
    use claudius_gpui_theme::{ThemeName, fonts, icons::IconAssets};
    use futures::channel::mpsc::{UnboundedReceiver, unbounded};
    use futures::channel::oneshot;
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, IntoElement,
        KeyDownEvent, KeyUpEvent, Keystroke, ParentElement as _, PlatformInput, Render,
        Styled as _, Window, WindowBounds, WindowOptions, div, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    const CUSTOMIZED: &str = r#"{"examples":["Check for security vulnerabilities in the latest git commit","Improve test coverage","Find TODO comments in the codebase","Find performance bottlenecks and suggest fixes"],"customized":true,"defaults":[],"limits":{"maxLen":240,"maxCount":12,"nameMaxLen":60},"displayName":{"override":null,"fallback":"Ada"}}"#;

    struct Source;

    impl TranscriptSource for Source {
        fn read(&self, _: &str, _: &mut dyn FnMut(&ChatState)) -> bool {
            false
        }

        fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
            unbounded().1
        }

        fn splash_examples(&self) -> Option<oneshot::Receiver<FetchOutcome>> {
            let (tx, rx) = oneshot::channel();
            let _ = tx.send(FetchOutcome::Response {
                status: 200,
                body: CUSTOMIZED.into(),
            });
            Some(rx)
        }
    }

    struct Host {
        view: Entity<TranscriptView>,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .flex()
                .font_family(fonts::SANS)
                .child(self.view.clone())
        }
    }

    fn draw(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) -> anyhow::Result<()> {
        for _ in 0..6 {
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })?;
        }
        cx.run_until_parked();
        Ok(())
    }

    fn key(
        cx: &mut HeadlessAppContext,
        handle: AnyWindowHandle,
        k: &'static str,
    ) -> anyhow::Result<()> {
        let keystroke = Keystroke::parse(k).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        cx.update_window(handle, |_, window, cx| {
            window.dispatch_event(
                PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: keystroke.clone(),
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
            window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
        })?;
        draw(cx, handle)
    }

    fn tabs(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, n: usize) -> anyhow::Result<()> {
        cx.update_window(handle, |_, window, cx| {
            for _ in 0..n {
                window.focus_next(cx);
            }
        })?;
        draw(cx, handle)
    }

    fn shoot(theme: ThemeName, scene: &str, out: &Path) -> anyhow::Result<PathBuf> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(theme, cx);
        });
        let height = if scene == "full" { 900. } else { 700. };
        let (handle, _host): (AnyWindowHandle, Entity<Host>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(800.), px(height)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_, cx| {
                    let view = cx.new(|cx| {
                        let mut v = TranscriptView::new(Arc::new(Source), "tab", theme, cx);
                        v.set_now(DEMO_START_MS, cx);
                        v
                    });
                    cx.new(|_| Host { view })
                },
            )
        })?;
        draw(&mut cx, handle)?;
        if scene != "view" {
            // Tab to the pencil (after the four chips), Enter.
            tabs(&mut cx, handle, 5)?;
            key(&mut cx, handle, "enter")?;
        }
        match scene {
            "save-focus" => tabs(&mut cx, handle, 1)?,
            "full" => {
                // Tab to "Add suggestion" and press it 8 times.
                tabs(&mut cx, handle, 13)?;
                for _ in 0..8 {
                    key(&mut cx, handle, "enter")?;
                }
            }
            _ => {}
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-splash-{scene}.png", theme.id()));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: splash_edit_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        for theme in [ThemeName::Dark, ThemeName::Light] {
            for scene in ["view", "edit", "save-focus", "full"] {
                println!("{}", shoot(theme, scene, &out)?.display());
            }
        }
        Ok(())
    }
}
