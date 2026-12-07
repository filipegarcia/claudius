//! Screenshots of the Settings page's U29a / U29b parts in the shell, over
//! the bundled shell fixture and a settings fixture, light and dark, drawn
//! offscreen by gpui's headless Metal renderer (no window on screen, no
//! Screen Recording grant): the header with Refresh, "Raw JSON" and Save
//! (disabled, then enabled by an edit); Raw JSON mode (the header with
//! "Form" and no search box, and the Raw JSON card, also with its refusal);
//! and "Other" with a row of each kind, a JSON parse error and the add-key
//! row refusing a taken name.
//!
//! A header scene is the shell's window as it opens on the page; a scene
//! of the page's last card draws the page alone with its end at the
//! window's bottom (the page is taller than any window, and the shell's
//! scroll has no handle to move).
//!
//! `cargo run -p claudius-app --example settings_header_shots -- <out-dir>`
//! (from rust/app) writes `<theme>-settings-<scene>.png` at 2x. macOS only.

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
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use claudius_app::data::ShellData;
    use claudius_app::fixture::FixtureShellData;
    use claudius_app::route::Route;
    use claudius_app::settings::SettingsScreen;
    use claudius_app::shell::{Appearance, Shell};
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use claudius_settings::Scope;
    use claudius_settings::fixture::FixtureSettingsData;
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, IntoElement,
        ParentElement as _, Render, Styled as _, Window, WindowBounds, WindowOptions, div, px,
        size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
    use serde_json::json;

    /// The window's size in points (the shots are 2x).
    const WIDTH: f32 = 1280.;
    const HEIGHT: f32 = 900.;

    /// The page alone, its end at the window's bottom.
    struct End {
        screen: Entity<SettingsScreen>,
        background: gpui::Rgba,
    }

    impl Render for End {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .relative()
                .overflow_hidden()
                .bg(self.background)
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .bottom_0()
                        .w_full()
                        .child(self.screen.clone()),
                )
        }
    }

    #[derive(Clone, Copy)]
    enum Act {
        /// The page as it opens.
        Header,
        /// After an edit: Save is enabled.
        HeaderDirty,
        /// Raw JSON mode, the top of the page.
        RawHeader,
        /// Raw JSON mode, its card.
        Raw,
        /// Raw JSON mode, a save of an array refused.
        RawRefused,
        /// "Other" with a JSON error and a taken name in the add row.
        Other,
    }

    /// Which part of the page a scene keeps.
    #[derive(Clone, Copy)]
    enum Keep {
        Top,
        End,
    }

    fn scenes() -> Vec<(&'static str, Act, Keep)> {
        vec![
            ("header", Act::Header, Keep::Top),
            ("header-dirty", Act::HeaderDirty, Keep::Top),
            ("raw-header", Act::RawHeader, Keep::Top),
            ("raw", Act::Raw, Keep::End),
            ("raw-refused", Act::RawRefused, Keep::End),
            ("other", Act::Other, Keep::End),
        ]
    }

    fn data() -> FixtureSettingsData {
        FixtureSettingsData::new(HashMap::from([
            (
                Scope::User,
                json!({
                    "model": "opus",
                    "effortLevel": "high",
                    "theme": "dark",
                    "customFlag": true,
                    "customNum": 3,
                    "customStr": "a value",
                    "customObj": { "region": "eu", "retries": [1, 2, 4] },
                    "customNull": null,
                }),
            ),
            (Scope::Project, json!({})),
            (Scope::Local, json!({})),
        ]))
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

    fn shoot(
        theme: ThemeName,
        name: &str,
        act: Act,
        k: Keep,
        out: &Path,
    ) -> anyhow::Result<PathBuf> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| claudius_app::init(theme, cx));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Default::default(),
                size: size(px(WIDTH), px(HEIGHT)),
            })),
            focus: false,
            show: false,
            ..Default::default()
        };
        let settings = Arc::new(data());
        let (handle, screen): (AnyWindowHandle, Entity<SettingsScreen>) = match k {
            Keep::Top => {
                let shell_data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
                let (handle, shell): (AnyWindowHandle, Entity<Shell>) = cx.update(|cx| {
                    gpui_kit::open_window(options, cx, |window, cx| {
                        cx.new(|cx| Shell::new(shell_data, Appearance::Fixed(theme), window, cx))
                    })
                })?;
                cx.update(|cx| {
                    shell.update(cx, |s, cx| {
                        s.set_settings_data(settings, "/Users/me/claudius".into(), cx)
                    })
                });
                draw(&mut cx, handle)?;
                cx.update(|cx| shell.update(cx, |s, cx| s.navigate(Route::Settings, cx)));
                draw(&mut cx, handle)?;
                let screen = cx
                    .update(|cx| shell.read(cx).settings_screen().cloned())
                    .expect("the shell has the settings screen");
                (handle, screen)
            }
            Keep::End => {
                let p = claudius_theme::Theme::of(theme).palette.background;
                let background = gpui::Rgba {
                    r: p.r,
                    g: p.g,
                    b: p.b,
                    a: p.a,
                };
                let screen = cx.update(|cx| {
                    claudius_app::settings::new_screen(settings, "/Users/me/claudius".into(), cx)
                });
                cx.update(|cx| screen.update(cx, |s, cx| s.set_theme(theme, cx)));
                let end = screen.clone();
                let (handle, _): (AnyWindowHandle, Entity<End>) = cx.update(|cx| {
                    gpui_kit::open_window(options, cx, |_, cx| {
                        cx.new(|_| End {
                            screen: end,
                            background,
                        })
                    })
                })?;
                draw(&mut cx, handle)?;
                (handle, screen)
            }
        };
        match act {
            Act::Header => {}
            Act::HeaderDirty => {
                cx.update(|cx| {
                    screen.update(cx, |s, cx| s.remove_other_key(Scope::User, "customStr", cx))
                });
            }
            Act::RawHeader | Act::Raw => {
                cx.update(|cx| screen.update(cx, |s, cx| s.toggle_raw(cx)));
            }
            Act::RawRefused => {
                cx.update(|cx| screen.update(cx, |s, cx| s.toggle_raw(cx)));
                draw(&mut cx, handle)?;
                cx.update_window(handle, |_, window, cx| {
                    screen.update(cx, |s, cx| {
                        s.set_raw_text("[1, 2]", window, cx);
                        s.save_active(cx);
                    })
                })?;
            }
            Act::Other => {
                cx.update_window(handle, |_, window, cx| {
                    screen.update(cx, |s, cx| s.set_query("other", window, cx))
                })?;
                draw(&mut cx, handle)?;
                cx.update_window(handle, |_, window, cx| {
                    screen.update(cx, |s, cx| {
                        s.set_other_json(
                            Scope::User,
                            "customObj",
                            "{\n  \"region\": \"eu\",\n  \"retries\": [1, 2, 4],\n}",
                            window,
                            cx,
                        );
                        s.set_new_key_name(Scope::User, "customNum", window, cx);
                    })
                })?;
            }
        }
        draw(&mut cx, handle)?;
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-settings-{name}.png", theme.id()));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: settings_header_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        let only = std::env::args().nth(2);
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for (name, act, k) in scenes() {
                if only.as_deref().is_some_and(|o| o != name) {
                    continue;
                }
                let path = shoot(theme, name, act, k, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
