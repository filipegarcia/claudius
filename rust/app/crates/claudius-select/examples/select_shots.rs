//! Screenshots of the select's list placement (U37c), light and dark, drawn
//! offscreen by gpui's headless Metal renderer (no window on screen, no
//! Screen Recording grant), in a small form like Schedule's (name and cron
//! fields, the model field with the effort select beside it, Cancel and
//! Create under them):
//!
//! - `flip-above`: the effort select is the form's last field and the
//!   window ends under the buttons, so its list opens above the trigger,
//!   clear of Cancel and Create;
//! - `below`: the same form in a taller window, the list under the trigger;
//! - `capped`: a 30-option select in a short window, the list as tall as
//!   the room above it, scrolled to the selected option;
//! - `paged`: `capped` after PageDown, a page further on;
//! - `right-edge`: a narrow select by the window's right edge, its list
//!   lined up with the trigger's right edge.
//!
//! `cargo run -p claudius-select --example select_shots -- <out-dir>
//! [scene]` (from rust/app) writes `<theme>-select-<scene>.png` at 2x.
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
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use claudius_gpui_theme::{ThemeName, hsla, icons::IconAssets};
    use claudius_select::{Answer, Ids, Look, PageSelect, Spec, sync};
    use claudius_theme::Theme as Tokens;
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, IntoElement,
        ParentElement as _, Render, Styled as _, Window, WindowBounds, WindowOptions, div, px,
        size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    const EFFORTS: [&str; 6] = ["Default", "low", "medium", "high", "xhigh", "max"];

    /// Which select the form shows.
    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        /// Schedule's effort select, beside the model field.
        Effort,
        /// 30 options.
        Long,
        /// A narrow select by the window's right edge.
        Narrow,
    }

    struct Scene {
        name: &'static str,
        kind: Kind,
        size: (f32, f32),
        /// Typed once the list is open.
        keys: &'static [&'static str],
    }

    fn scenes() -> Vec<Scene> {
        vec![
            Scene {
                name: "flip-above",
                kind: Kind::Effort,
                size: (640., 370.),
                keys: &[],
            },
            Scene {
                name: "below",
                kind: Kind::Effort,
                size: (640., 540.),
                keys: &[],
            },
            Scene {
                name: "capped",
                kind: Kind::Long,
                size: (640., 370.),
                keys: &[],
            },
            Scene {
                name: "paged",
                kind: Kind::Long,
                size: (640., 370.),
                keys: &["pagedown"],
            },
            Scene {
                name: "right-edge",
                kind: Kind::Narrow,
                size: (640., 370.),
                keys: &[],
            },
        ]
    }

    struct Form {
        theme: ThemeName,
        kind: Kind,
        value: usize,
        open: bool,
        select: Option<PageSelect>,
    }

    impl Form {
        fn options(&self) -> Vec<String> {
            match self.kind {
                Kind::Effort => EFFORTS.iter().map(|s| (*s).to_owned()).collect(),
                Kind::Long => (1..=30).map(|i| format!("Option {i}")).collect(),
                Kind::Narrow => ["user", "feedback", "project", "reference"]
                    .iter()
                    .map(|s| (*s).to_owned())
                    .collect(),
            }
        }
    }

    impl Render for Form {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let p = Tokens::of(self.theme).palette;
            let look = Look {
                height: Some(34.),
                pad_x: 12.,
                fit: self.kind == Kind::Narrow,
                ..Look::default()
            };
            let spec = Spec::new(Ids::new("select"), self.options(), Some(self.value))
                .open(self.open)
                .look(look);
            sync(&mut self.select, Some(spec), cx);
            let select =
                self.select
                    .as_ref()
                    .unwrap()
                    .render(self.theme, cx, |f: &mut Form, a, _, cx| {
                        match a {
                            Answer::Open => f.open = true,
                            Answer::Close => f.open = false,
                            Answer::Pick(i) => {
                                f.value = i;
                                f.open = false;
                            }
                            Answer::Submit => {}
                        }
                        cx.notify();
                    });
            let label = |t: &'static str| {
                div()
                    .text_size(px(10.))
                    .text_color(hsla(p.muted))
                    .mb(px(4.))
                    .child(t)
            };
            let field = |text: &'static str| {
                div()
                    .h(px(34.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(hsla(p.border))
                    .bg(hsla(p.panel))
                    .text_size(px(12.))
                    .text_color(hsla(p.muted))
                    .child(text)
            };
            let button = |text: &'static str, accent: bool| {
                div()
                    .px(px(12.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .text_size(px(12.))
                    .border_1()
                    .border_color(hsla(if accent { p.accent } else { p.border }))
                    .child(text)
            };
            let (title, last_label) = match self.kind {
                Kind::Effort => ("New scheduled job", "Effort (optional)"),
                Kind::Long => ("A long select", "Option"),
                Kind::Narrow => ("A narrow select", "Type"),
            };
            let row = match self.kind {
                Kind::Narrow => div().flex().justify_end().child(
                    div()
                        .flex()
                        .flex_col()
                        .child(label(last_label))
                        .child(select),
                ),
                _ => div()
                    .flex()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .child(label("Model (optional)"))
                            .child(field("claude-sonnet-4-6")),
                    )
                    .child(
                        div()
                            .w(px(160.))
                            .flex_none()
                            .child(label(last_label))
                            .child(select),
                    ),
            };
            div()
                .size_full()
                .flex()
                .flex_col()
                .gap(px(16.))
                .p(px(24.))
                .bg(hsla(p.background))
                .text_color(hsla(p.foreground))
                .child(div().text_size(px(14.)).child(title))
                .child(
                    div()
                        .child(label("Name"))
                        .child(field("Daily build status")),
                )
                .child(
                    div()
                        .child(label("Cron expression"))
                        .child(field("*/5 * * * *")),
                )
                .child(row)
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .pt(px(12.))
                        .border_t_1()
                        .border_color(hsla(p.border))
                        .child(button("Cancel", false))
                        .child(button("Create", true)),
                )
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
        let kind = scene.kind;
        let (handle, form): (AnyWindowHandle, Entity<Form>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(scene.size.0), px(scene.size.1)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_, cx| {
                    cx.new(|_| Form {
                        theme,
                        kind,
                        value: if kind == Kind::Long { 11 } else { 0 },
                        open: false,
                        select: None,
                    })
                },
            )
        })?;
        draw(&mut cx, handle)?;
        cx.update_window(handle, |_, window, cx| {
            form.update(cx, |f, cx| {
                if let Some(s) = &f.select {
                    s.focus(window, cx);
                }
                f.open = true;
                cx.notify();
            })
        })?;
        draw(&mut cx, handle)?;
        for key in scene.keys {
            cx.update_window(handle, |_, window, cx| {
                window.dispatch_keystroke(gpui::Keystroke::parse(key).expect("a key"), cx);
            })?;
            draw(&mut cx, handle)?;
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-select-{}.png", theme.id(), scene.name));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: select_shots <out-dir> [scene]"))?;
        std::fs::create_dir_all(&out)?;
        let only = std::env::args().nth(2);
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for scene in scenes() {
                if only.as_deref().is_some_and(|o| scene.name != o) {
                    continue;
                }
                let path = shoot(theme, &scene, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
