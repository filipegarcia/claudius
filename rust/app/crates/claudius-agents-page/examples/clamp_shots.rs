//! Screenshots of `line-clamp-2` (U36c2) on the Chromium golden's cases
//! (`claudius-gpui-theme/tests/fixtures/clamp_golden.json`), light and
//! dark, drawn offscreen by gpui's headless Metal renderer: each case at
//! its box width in Geist 10px on 14 px lines (the Agents description's
//! size), GPUI's own clamp (`line_clamp(2)` + `text_ellipsis()`, what the
//! pages drew before) on the left and `claudius_gpui_theme::clamp::
//! clamped_text` on the right, to hold against Chromium's render of the
//! same cases (the golden recorder's `golden.png`).
//!
//! `cargo run -p claudius-agents-page --example clamp_shots -- <out-dir>`
//! (from rust/app) writes `<theme>-clamp-golden.png` at 2x. macOS only.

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
    use std::path::PathBuf;
    use std::sync::Arc;

    use claudius_gpui_theme::clamp::clamped_text;
    use claudius_gpui_theme::{ThemeName, fonts, icons::IconAssets};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, HeadlessAppContext, IntoElement,
        ParentElement as _, Render, Styled as _, Window, WindowBounds, WindowOptions, div, px,
        size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
    use gpui_kit::component::ActiveTheme as _;
    use serde_json::Value;

    const GOLDEN: &str = include_str!("../../claudius-gpui-theme/tests/fixtures/clamp_golden.json");

    struct Cases(Vec<(String, String, f32)>);

    impl Render for Cases {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let t = cx.theme().clone();
            // The 1 px border is outside the case's width (Chromium's
            // boxes had an outline).
            let boxed = |w: f32| {
                div()
                    .w(px(w + 2.))
                    .flex_none()
                    .border_1()
                    .border_color(t.border)
                    .font_family(fonts::SANS)
                    .text_size(px(10.))
                    .line_height(px(14.))
            };
            let mut col = div()
                .size_full()
                .bg(t.background)
                .text_color(t.foreground)
                .p(px(12.))
                .flex()
                .flex_col()
                .gap(px(8.));
            for (name, text, width) in &self.0 {
                col = col.child(
                    div()
                        .flex()
                        .gap(px(16.))
                        .child(
                            div()
                                .w(px(200.))
                                .flex_none()
                                .text_size(px(10.))
                                .text_color(t.muted_foreground)
                                .child(format!("{name} ({width} px)")),
                        )
                        .child(
                            boxed(*width)
                                .line_clamp(2)
                                .text_ellipsis()
                                .child(text.clone()),
                        )
                        .child(boxed(*width).child(clamped_text(text.clone(), 2))),
                );
            }
            col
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

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: clamp_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        let golden: Value = serde_json::from_str(GOLDEN)?;
        let cases: Vec<(String, String, f32)> = golden["cases"]
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("no cases"))?
            .iter()
            .map(|c| {
                (
                    c["name"].as_str().unwrap_or_default().to_owned(),
                    c["text"].as_str().unwrap_or_default().to_owned(),
                    c["width"].as_f64().unwrap_or_default() as f32,
                )
            })
            .collect();
        for theme in [ThemeName::Light, ThemeName::Dark] {
            let mut cx = HeadlessAppContext::with_platform(
                Arc::new(AppleTextSystem::new()),
                Arc::new(IconAssets),
                || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
            );
            cx.update(|cx| {
                gpui_kit::init(cx);
                claudius_gpui_theme::init(theme, cx);
            });
            let cases = cases.clone();
            // Tall enough for every case (U36c2g): the 12 px padding, each
            // row at most two 14 px lines in a 1 px border, 8 px between
            // rows, and a line's slack for a wrapped label.
            let rows = cases.len() as f32;
            let height = 2. * 12. + rows * (2. * 14. + 2.) + (rows - 1.).max(0.) * 8. + 14.;
            let (handle, _view): (AnyWindowHandle, gpui::Entity<Cases>) = cx.update(|cx| {
                gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds {
                            origin: Default::default(),
                            size: size(px(820.), px(height)),
                        })),
                        focus: false,
                        show: false,
                        ..Default::default()
                    },
                    cx,
                    move |_, cx| cx.new(|_| Cases(cases)),
                )
            })?;
            draw(&mut cx, handle)?;
            let image = cx.capture_screenshot(handle)?;
            let path = out.join(format!("{}-clamp-golden.png", theme.id()));
            image.save(&path)?;
            println!("{}", path.display());
        }
        Ok(())
    }
}
