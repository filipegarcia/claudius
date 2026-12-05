//! Screenshots of the AskUserQuestion HTML preview (U08b, U08g, U08h),
//! light and dark, drawn offscreen by gpui's headless Metal renderer: the
//! live ask in a host that stands in for the chat route (as
//! `tests/prompts_view.rs`).
//!
//! `cargo run -p claudius-prompts --example ask_preview_shots -- <out-dir>
//! [<chromium-dir>]` (from rust/app) writes `<theme>-<scene>.png` at 2x
//! and `<theme>-<scene>-canvas.png`, the preview box alone at
//! [`shots::CANVAS_WIDTH`] CSS px. With a `<chromium-dir>` holding
//! `<scene>.png` (the same fragment in Chromium, at 2x and that width), it
//! also writes `<theme>-<scene>-vs-chromium.png`: the native box left,
//! Chromium's right. macOS only.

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
    use claudius_prompts::ask::questions_of;
    use claudius_prompts::target::samples;
    use claudius_prompts::view::preview::HtmlPreview;
    use claudius_prompts::view::style::Colors;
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

    /// The preview box's width in the canvas-only shots (and the Chromium
    /// page's).
    pub const CANVAS_WIDTH: f32 = 480.0;
    /// The canvas-only shots' backdrop, cropped away.
    const BACKDROP: [u8; 4] = [128, 128, 128, 255];

    /// The preview box alone, on a flat backdrop.
    struct CanvasHost {
        raw: String,
        preview: Option<HtmlPreview>,
        colors: Colors,
    }

    impl Render for CanvasHost {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            HtmlPreview::sync(&mut self.preview, &self.raw, window, cx);
            let canvas = self
                .preview
                .as_ref()
                .map(|p| p.element(&self.colors))
                .unwrap_or_else(|| div().into_any_element());
            div()
                .size_full()
                .bg(gpui::rgb(0x808080))
                .p(px(20.))
                .child(div().w(px(CANVAS_WIDTH)).child(canvas))
        }
    }

    struct Scene {
        name: &'static str,
        seed: &'static str,
        /// The option to pick (and focus) before the shot.
        focus: usize,
    }

    const SCENES: [Scene; 5] = [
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
        Scene {
            name: "ask-svg-chart",
            seed: "ask-mockup",
            focus: 0,
        },
        Scene {
            name: "ask-mockup-form",
            seed: "ask-mockup",
            focus: 1,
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

    fn shoot(
        theme: ThemeName,
        scene: &Scene,
        out: &Path,
        chromium: Option<&Path>,
    ) -> anyhow::Result<PathBuf> {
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
        // The focused option's preview, alone.
        let ask = {
            let f = FixturePrompts::new("s1");
            samples::seed(&f, scene.seed);
            f.state().ask
        };
        let raw = questions_of(ask.as_ref().and_then(|a| a.get("questions")))
            .first()
            .and_then(|q| q.options.get(scene.focus))
            .and_then(|o| o.preview.clone())
            .unwrap_or_default();
        std::fs::write(out.join(format!("{}.fragment.html", scene.name)), &raw)?;
        let canvas = shoot_canvas(theme, raw)?;
        canvas.save(out.join(format!("{}-{}-canvas.png", theme.id(), scene.name)))?;
        if let Some(dir) = chromium
            && let Ok(other) = image::open(dir.join(format!("{}.png", scene.name)))
        {
            let other = other.to_rgba8();
            let gap = 24;
            let mut both = image::RgbaImage::from_pixel(
                canvas.width() + gap + other.width(),
                canvas.height().max(other.height()),
                image::Rgba(BACKDROP),
            );
            image::imageops::overlay(&mut both, &canvas, 0, 0);
            image::imageops::overlay(&mut both, &other, i64::from(canvas.width() + gap), 0);
            both.save(out.join(format!("{}-{}-vs-chromium.png", theme.id(), scene.name)))?;
        }
        Ok(path)
    }

    /// The preview box for `raw` at [`CANVAS_WIDTH`], cropped to itself.
    fn shoot_canvas(theme: ThemeName, raw: String) -> anyhow::Result<image::RgbaImage> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(theme, cx);
        });
        let handle: AnyWindowHandle = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(CANVAS_WIDTH + 40.), px(1000.)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_, cx| {
                    cx.new(|_| CanvasHost {
                        raw,
                        preview: None,
                        colors: Colors::of(theme),
                    })
                },
            )
            .map(|(h, _)| h)
        })?;
        draw(&mut cx, handle)?;
        let image = cx.capture_screenshot(handle)?;
        // The bounding box of what isn't backdrop.
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for (x, y, p) in image.enumerate_pixels() {
            if p.0 != BACKDROP {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
        anyhow::ensure!(x1 >= x0 && y1 >= y0, "nothing drawn");
        Ok(image::imageops::crop_imm(&image, x0, y0, x1 - x0 + 1, y1 - y0 + 1).to_image())
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: ask_preview_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        let chromium = std::env::args_os().nth(2).map(PathBuf::from);
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for scene in &SCENES {
                let path = shoot(theme, scene, &out, chromium.as_deref())?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
