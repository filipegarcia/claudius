//! Screenshots of the Files page (U12c, U22k6b) in the shell — tree,
//! find-in-file, find-in-folder, binary placeholder, context menu and
//! keyboard-focus scenes — over the bundled fixtures (claudius-files'
//! `FixtureFilesData::builtin`), light and dark, drawn offscreen by gpui's
//! headless Metal renderer (no window on screen, no Screen Recording grant).
//!
//! `cargo run -p claudius-app --example files_shots -- <out-dir>` (from
//! rust/app) writes `<theme>-files-<scene>.png` at 2x. macOS only.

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
    use std::time::Duration;

    use claudius_app::data::ShellData;
    use claudius_app::fixture::FixtureShellData;
    use claudius_app::shell::{Appearance, Shell};
    use claudius_files::fixture::FixtureFilesData;
    use claudius_files::{FilesData, FilesScreen};
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, KeyDownEvent,
        KeyUpEvent, Keystroke, PlatformInput, WindowBounds, WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    const W1: &str = "wks_3f2a9c81d0e4";
    /// Where the context-menu scenes open the menu in window coordinates:
    /// over the Files tree column inside the shell (rail 56 + nav 56 + 150,
    /// title bar 32 + 96).
    const MENU_AT: (f64, f64) = (262., 128.);
    /// Key context of `claudius-files`'s context menu panel.
    const MENU_CONTEXT: &str = "FilesMenu";

    type Step = Box<
        dyn Fn(
            &mut HeadlessAppContext,
            AnyWindowHandle,
            &Entity<FilesScreen>,
        ) -> anyhow::Result<()>,
    >;

    fn on_screen(
        f: impl Fn(&mut FilesScreen, &mut gpui::Window, &mut gpui::Context<FilesScreen>) + 'static,
    ) -> Step {
        Box::new(move |cx, handle, screen| {
            cx.update_window(handle, |_, window, cx| {
                screen.update(cx, |s, cx| f(s, window, cx));
            })?;
            draw(cx, handle)?;
            // The debounces (200 / 250 ms), on the simulated clock.
            cx.advance_clock(Duration::from_millis(300));
            draw(cx, handle)
        })
    }

    /// A scene: the URL the shell opens, then steps on the screen.
    struct Scene {
        name: &'static str,
        url: String,
        steps: Vec<Step>,
    }

    fn open_dir(dir: &'static str) -> Step {
        on_screen(move |s, _, cx| {
            s.act(cx, |p| {
                let tree = p.trees[0].id;
                p.click_row(tree, dir)
            })
        })
    }

    fn open_menu(rel: &'static str, is_dir: bool) -> Step {
        on_screen(move |s, _, cx| {
            s.act(cx, |p| {
                let tree = p.trees[0].id;
                p.open_menu(tree, rel, is_dir, MENU_AT.0, MENU_AT.1);
                Vec::new()
            });
            cx.notify();
        })
    }

    fn hold_reveal() -> Step {
        on_screen(|s, _, cx| {
            s.act(cx, |p| {
                let _ = p.reveal();
                Vec::new()
            });
            cx.notify();
        })
    }

    fn focus_screen() -> Step {
        on_screen(|s, window, cx| {
            window.focus(&gpui::Focusable::focus_handle(s, cx), cx);
        })
    }

    fn dispatch_key(
        cx: &mut HeadlessAppContext,
        handle: AnyWindowHandle,
        key: &'static str,
    ) -> anyhow::Result<()> {
        let keystroke = Keystroke::parse(key).map_err(|e| anyhow::anyhow!("bad key {key}: {e}"))?;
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

    fn press(key: &'static str, count: usize) -> Step {
        Box::new(move |cx, handle, _| {
            for _ in 0..count {
                dispatch_key(cx, handle, key)?;
            }
            Ok(())
        })
    }

    /// Shift-Tab backwards from the end of the window into the context menu
    /// (last item first, without entering the code editor).
    fn shift_tab_into_menu() -> Step {
        Box::new(|cx, handle, _| {
            for _ in 0..30 {
                dispatch_key(cx, handle, "shift-tab")?;
                let in_menu = cx.update_window(handle, |_, window, _| {
                    window
                        .context_stack()
                        .iter()
                        .any(|c| c.contains(MENU_CONTEXT))
                })?;
                if in_menu {
                    return Ok(());
                }
            }
            anyhow::bail!("Shift-Tab never reached {MENU_CONTEXT}")
        })
    }

    fn scenes() -> Vec<Scene> {
        let files = format!("/{W1}/files");
        let main_url = format!("{files}?path=src%2Fmain.rs");
        vec![
            Scene {
                name: "tree",
                url: format!("{files}?path=src%2Ftree.rs"),
                steps: vec![open_dir("web/")],
            },
            Scene {
                name: "find-in-file",
                url: main_url.clone(),
                steps: vec![on_screen(|s, w, cx| s.type_find_in_file("entry", w, cx))],
            },
            Scene {
                name: "find-in-folder",
                url: format!("{files}?path=README.md"),
                steps: vec![on_screen(|s, w, cx| s.type_find_in_folder("tree", w, cx))],
            },
            Scene {
                name: "binary",
                url: format!("{files}?path=data%2Fmetrics.parquet"),
                steps: Vec::new(),
            },
            // Context-menu and keyboard-focus scenes (U22k6b, matching
            // `claudius-files`'s standalone `files_menu_shots`).
            Scene {
                name: "menu-folder",
                url: main_url.clone(),
                steps: vec![open_menu("src/", true)],
            },
            Scene {
                name: "menu-file",
                url: main_url.clone(),
                steps: vec![open_menu("README.md", false)],
            },
            Scene {
                name: "menu-focus-find",
                url: main_url.clone(),
                steps: vec![open_menu("src/", true), shift_tab_into_menu()],
            },
            Scene {
                name: "menu-focus-reveal",
                url: main_url.clone(),
                steps: vec![
                    open_menu("src/", true),
                    shift_tab_into_menu(),
                    press("shift-tab", 1),
                ],
            },
            Scene {
                name: "menu-busy",
                url: main_url.clone(),
                steps: vec![open_menu("README.md", false), hold_reveal()],
            },
            Scene {
                name: "focus-chat-link",
                url: main_url.clone(),
                steps: vec![focus_screen(), press("tab", 1)],
            },
            Scene {
                name: "focus-tree-row",
                url: main_url,
                steps: vec![focus_screen(), press("tab", 6)],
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
        cx.update(|cx| claudius_app::init(theme, cx));
        let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
        let files: Arc<dyn FilesData> = Arc::new(FixtureFilesData::builtin());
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
                |window, cx| cx.new(|cx| Shell::new(data, Appearance::Fixed(theme), window, cx)),
            )
        })?;
        cx.update(|cx| shell.update(cx, |s, cx| s.set_files_data(files, cx)));
        draw(&mut cx, handle)?;
        cx.update(|cx| shell.update(cx, |shell, cx| shell.open_url(&scene.url, cx)));
        draw(&mut cx, handle)?;
        let screen = cx
            .update(|cx| shell.read(cx).files_screen())
            .expect("the shell has the files screen");
        for f in &scene.steps {
            f(&mut cx, handle, &screen)?;
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-files-{}.png", theme.id(), scene.name));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: files_shots <out-dir>"))?;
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
