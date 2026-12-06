//! Screenshots of the Keybindings page (U13h) over the fixture, light and
//! dark, drawn offscreen by gpui's headless Metal renderer (no window on
//! screen, no Screen Recording grant): the bindings with their key
//! warnings, a dirty form with an added row, "Saving…", the raw JSON and
//! its parse error, a refused save, and the empty (no file yet), loading
//! and error states.
//!
//! `cargo run -p claudius-keybindings --example keybindings_shots --
//! <out-dir>` (from rust/app) writes `<theme>-keybindings-<scene>.png` at
//! 2x. macOS only.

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
    use claudius_keybindings::KeybindingsData;
    use claudius_keybindings::data::Reply;
    use claudius_keybindings::fixture::{FixtureKeybindingsData, Gate};
    use claudius_keybindings::page::{KeybindingsPage, Out};
    use claudius_keybindings::types::Field;
    use claudius_keybindings::view::KeybindingsScreen;
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, Window,
        WindowBounds, WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    type Step = Box<dyn Fn(&mut KeybindingsScreen, &mut Window, &mut Context<KeybindingsScreen>)>;

    struct Scene {
        name: &'static str,
        data: fn() -> FixtureKeybindingsData,
        steps: Vec<Step>,
    }

    fn step(
        f: impl Fn(&mut KeybindingsScreen, &mut Window, &mut Context<KeybindingsScreen>) + 'static,
    ) -> Step {
        Box::new(f)
    }

    fn page(f: impl Fn(&mut KeybindingsPage) -> Vec<Out> + Clone + 'static) -> Step {
        Box::new(move |s, _, cx| s.act(f.clone(), cx))
    }

    fn scenes() -> Vec<Scene> {
        vec![
            Scene {
                name: "list",
                data: FixtureKeybindingsData::demo,
                steps: vec![],
            },
            Scene {
                name: "dirty",
                data: FixtureKeybindingsData::demo,
                steps: vec![
                    step(|s, w, cx| s.type_into(0, Field::Key, "ctrl+enter", w, cx)),
                    step(|s, w, cx| s.type_into(3, Field::Key, "ctrl+m", w, cx)),
                    page(|p| p.add()),
                ],
            },
            Scene {
                name: "saving",
                data: || {
                    let f = FixtureKeybindingsData::demo();
                    f.hold(Gate::Write);
                    f
                },
                steps: vec![
                    step(|s, w, cx| s.type_into(0, Field::Command, "send", w, cx)),
                    page(|p| p.save()),
                ],
            },
            Scene {
                name: "raw",
                data: FixtureKeybindingsData::demo,
                steps: vec![page(|p| p.toggle_raw())],
            },
            Scene {
                name: "raw-error",
                data: FixtureKeybindingsData::demo,
                steps: vec![
                    page(|p| p.toggle_raw()),
                    step(|s, w, cx| s.type_raw("{\n  \"bindings\": [\n", w, cx)),
                    page(|p| p.save()),
                ],
            },
            Scene {
                name: "save-failed",
                data: || {
                    let f = FixtureKeybindingsData::demo();
                    f.set_write_reply(Some(Reply::Failed(500)));
                    f
                },
                steps: vec![page(|p| p.remove(1)), page(|p| p.save())],
            },
            Scene {
                name: "empty",
                data: FixtureKeybindingsData::empty,
                steps: vec![],
            },
            Scene {
                name: "loading",
                data: || {
                    let f = FixtureKeybindingsData::demo();
                    f.hold(Gate::Read);
                    f
                },
                steps: vec![],
            },
            Scene {
                name: "error",
                data: || {
                    let f = FixtureKeybindingsData::demo();
                    f.fail_read(Some("HTTP 500"));
                    f
                },
                steps: vec![],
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
        let data: Arc<dyn KeybindingsData> = Arc::new((scene.data)());
        let (handle, screen): (AnyWindowHandle, Entity<KeybindingsScreen>) = cx.update(|cx| {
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
                |_window, cx| cx.new(|cx| KeybindingsScreen::new(data, cx)),
            )
        })?;
        cx.update(|cx| screen.update(cx, |s, cx| s.sync(Some("demo".into()), theme, cx)));
        draw(&mut cx, handle)?;
        for f in &scene.steps {
            cx.update_window(handle, |_, window, cx| {
                screen.update(cx, |s, cx| f(s, window, cx))
            })?;
            draw(&mut cx, handle)?;
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-keybindings-{}.png", theme.id(), scene.name));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: keybindings_shots <out-dir>"))?;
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
