//! Screenshots of find in file with its box focused and a match active
//! (U12e: the active match stays painted while the editor is unfocused),
//! light and dark, over the bundled fixture (`FixtureFilesData::builtin`),
//! drawn offscreen by gpui's headless Metal renderer (no window on screen,
//! no Screen Recording grant).
//!
//! `cargo run -p claudius-files --example find_mark_shots -- <out-dir> [tag]`
//! (from rust/app) writes `<theme>-find-mark[-<tag>].png` at 2x. It only
//! drives the page's public API, so the same file shoots the code before a
//! change too. macOS only.

#[cfg(target_os = "macos")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    shots::run()
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("the screenshots draw with Metal: macOS only");
}

#[cfg(target_os = "macos")]
mod shots {
    use std::error::Error;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;

    use claudius_files::fixture::FixtureFilesData;
    use claudius_files::view::RouteInfo;
    use claudius_files::{FilesData, FilesScreen};
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Focusable as _, HeadlessAppContext, WindowBounds,
        WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    type Res<T> = Result<T, Box<dyn Error>>;

    fn draw(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) -> Res<()> {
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

    fn shoot(theme: ThemeName, out: &Path, tag: Option<&str>) -> Res<PathBuf> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(theme, cx);
            claudius_files::view::bind(cx);
        });
        let data: Arc<dyn FilesData> = Arc::new(FixtureFilesData::builtin());
        let (handle, screen) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(1000.), px(560.)),
                    })),
                    focus: true,
                    show: false,
                    ..Default::default()
                },
                cx,
                |window, cx| cx.new(|cx| FilesScreen::new(data, window, cx)),
            )
        })?;
        // gpui-kit paints selections in the active window only (as macOS
        // does): the test platform activates it on the next tick.
        cx.update_window(handle, |_, window, cx| {
            window.activate_window();
            screen.update(cx, |s, cx| {
                s.sync_route(
                    RouteInfo {
                        on_files: true,
                        workspace: Some(("w1".into(), "/Users/demo/src/claudius".into())),
                        list: 0,
                        root: None,
                        path: Some("src/main.rs".into()),
                        line: None,
                        last_open: None,
                        theme,
                    },
                    window,
                    cx,
                );
                window.focus(&s.focus_handle(cx), cx);
            });
        })?;
        draw(&mut cx, handle)?;
        // ⌘F, "entry", Enter: the second of three matches, its box focused.
        cx.update_window(handle, |_, window, cx| {
            screen.update(cx, |s, cx| {
                s.type_find_in_file("entry", window, cx);
                s.act(cx, |p| {
                    p.find_step(true);
                    Vec::new()
                });
            });
        })?;
        draw(&mut cx, handle)?;
        cx.advance_clock(Duration::from_millis(300));
        draw(&mut cx, handle)?;
        let image = cx.capture_screenshot(handle)?;
        let name = match tag {
            Some(t) => format!("{}-find-mark-{t}.png", theme.id()),
            None => format!("{}-find-mark.png", theme.id()),
        };
        let path = out.join(name);
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> Res<()> {
        let mut args = std::env::args().skip(1);
        let out = args
            .next()
            .map(PathBuf::from)
            .ok_or("usage: find_mark_shots <out-dir> [tag]")?;
        let tag = args.next();
        std::fs::create_dir_all(&out)?;
        for theme in [ThemeName::Light, ThemeName::Dark] {
            let path = shoot(theme, &out, tag.as_deref())?;
            println!("{}", path.display());
        }
        Ok(())
    }
}
