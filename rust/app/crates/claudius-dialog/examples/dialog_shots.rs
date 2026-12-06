//! Screenshots of the shared dialog (U35) over an empty page, light and
//! dark, drawn offscreen by gpui's headless Metal renderer: `confirm()`,
//! `prompt()` with its default text selected, `alert()`, the Files page's
//! look (mono field, drawn in place), the workspace tile menu's (framed
//! field, the workspace buttons) and a confirm after Tab (Cancel focused
//! from the keyboard: the focus border).
//!
//! `cargo run -p claudius-dialog --example dialog_shots -- <out-dir>` (from
//! rust/app) writes `<theme>-dialog-<scene>.png` at 2x. macOS only.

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

    use claudius_dialog::{Ids, Look, PageDialog, Spec, sync};
    use claudius_gpui_theme::{ThemeName, hsla, icons::IconAssets};
    use claudius_theme::Theme as Tokens;
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, HeadlessAppContext, IntoElement,
        Keystroke, ParentElement as _, Render, Styled as _, Window, WindowBounds, WindowOptions,
        div, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    struct Page {
        theme: ThemeName,
        spec: Option<Spec>,
        dialog: Option<PageDialog>,
    }

    impl Render for Page {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            sync(&mut self.dialog, self.spec.clone(), window, cx);
            let p = Tokens::of(self.theme).palette;
            let dialog = self
                .dialog
                .as_ref()
                .map(|d| d.render(self.theme, cx, |_: &mut Page, _, _, _| {}));
            div()
                .relative()
                .size_full()
                .bg(hsla(p.background))
                .text_color(hsla(p.foreground))
                .p(px(24.))
                .child("The page under the dialog")
                .children(dialog)
        }
    }

    struct Scene {
        name: &'static str,
        spec: fn() -> Spec,
        keys: &'static [&'static str],
    }

    fn scenes() -> Vec<Scene> {
        vec![
            Scene {
                name: "confirm",
                spec: || {
                    Spec::confirm(
                        "Delete skill \"deploy-notes\" from Project?",
                        Ids::page("page", "confirm"),
                    )
                },
                keys: &[],
            },
            Scene {
                name: "prompt",
                spec: || {
                    Spec::prompt(
                        "New skill name (letters, digits, - and _):",
                        "my-skill",
                        Ids::page("page", "prompt"),
                    )
                },
                keys: &[],
            },
            Scene {
                name: "alert",
                spec: || {
                    Spec::alert(
                        "Use letters, digits, - and _ only.",
                        Ids::page("page", "alert"),
                    )
                },
                keys: &[],
            },
            Scene {
                name: "files-look",
                spec: || {
                    Spec::prompt("Rename to:", "notes.md", Ids::page("files", "dialog")).look(
                        Look {
                            priority: None,
                            mono_input: true,
                            ..Look::default()
                        },
                    )
                },
                keys: &[],
            },
            Scene {
                name: "menu-look",
                spec: || {
                    Spec::prompt(
                        "Rename workspace",
                        "claudius",
                        Ids::page("ws-menu", "rename"),
                    )
                    .look(Look {
                        priority: Some(3),
                        framed_input: true,
                        form_buttons: true,
                        tight_buttons: true,
                        ..Look::default()
                    })
                },
                keys: &[],
            },
            Scene {
                name: "confirm-tab",
                spec: || Spec::confirm("Remove this server?", Ids::page("page", "confirm")),
                keys: &["tab"],
            },
        ]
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
        let spec = (scene.spec)();
        let (handle, _page): (AnyWindowHandle, _) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(640.), px(320.)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                move |_, cx| {
                    cx.new(|_| Page {
                        theme,
                        spec: Some(spec),
                        dialog: None,
                    })
                },
            )
        })?;
        draw(&mut cx, handle)?;
        for key in scene.keys {
            cx.update_window(handle, |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse(key).expect("a key"), cx);
            })?;
            draw(&mut cx, handle)?;
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-dialog-{}.png", theme.id(), scene.name));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: dialog_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for scene in scenes() {
                let path = shoot(theme, &scene, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
