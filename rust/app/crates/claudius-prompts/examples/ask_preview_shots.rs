//! Screenshots of the AskUserQuestion HTML preview (U08b), light and dark,
//! drawn offscreen by gpui's headless Metal renderer: the live ask in a
//! host that stands in for the chat route (as `tests/prompts_view.rs`).
//!
//! `cargo run -p claudius-prompts --example ask_preview_shots -- <out-dir>`
//! (from rust/app) writes `<theme>-<scene>.png` at 2x. macOS only.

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

    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use claudius_prompts::target::samples;
    use claudius_prompts::{ChatPrompts, FixturePrompts, PromptTarget};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, IntoElement,
        ParentElement as _, Render, Styled as _, Window, WindowBounds, WindowOptions, div, px,
        size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    struct Host {
        prompts: ChatPrompts,
        bg: gpui::Hsla,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .relative()
                .flex()
                .flex_col()
                .bg(self.bg)
                .child(self.prompts.banner.clone())
                .child(div().flex_1())
                .child(self.prompts.inline.clone())
                .child(self.prompts.overlays.clone())
        }
    }

    struct Scene {
        name: &'static str,
        seed: &'static str,
        /// The option to pick (and focus) before the shot.
        focus: usize,
    }

    const SCENES: [Scene; 3] = [
        Scene {
            name: "ask-preview-table",
            seed: "ask-preview",
            focus: 0,
        },
        Scene {
            name: "ask-preview-cards",
            seed: "ask-preview",
            focus: 1,
        },
        Scene {
            name: "ask-preview-hostile",
            seed: "ask-hostile",
            focus: 0,
        },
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

    fn shoot(theme: ThemeName, scene: &Scene, out: &Path) -> anyhow::Result<PathBuf> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(theme, cx);
        });
        let fixture = FixturePrompts::new("s1");
        let unknown = samples::seed(&fixture, scene.seed);
        anyhow::ensure!(unknown.is_empty(), "unknown samples {unknown:?}");
        let target: Arc<dyn PromptTarget> = fixture;
        let bg = cx.update(|cx| gpui_kit::component::ActiveTheme::theme(cx).background);
        let (handle, host): (AnyWindowHandle, Entity<Host>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(1100.), px(760.)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_, cx| {
                    cx.new(|cx| Host {
                        prompts: ChatPrompts::new(target, theme, cx),
                        bg,
                    })
                },
            )
        })?;
        draw(&mut cx, handle)?;
        cx.update_window(handle, |_, _, cx| {
            let prompts = host.read(cx).prompts.clone();
            if let Some(v) = prompts.inline.read(cx).view().cloned() {
                v.update(cx, |v, cx| v.pick(scene.focus, cx));
            }
        })?;
        draw(&mut cx, handle)?;
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-{}.png", theme.id(), scene.name));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: ask_preview_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for scene in &SCENES {
                let path = shoot(theme, scene, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
