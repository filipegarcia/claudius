//! Screenshots of the shell's chrome polish (U04c) over the bundled
//! fixture, light and dark, drawn offscreen by gpui's headless Metal
//! renderer: a tab mid-drag (its clone under the pointer, the slot it
//! would drop into open), the labels widened by their handle, the
//! workspaces drawer in a narrow window, and a side-nav tile mid-drag
//! (U21h3). The drags are real pointer events.
//!
//! `cargo run -p claudius-app --example chrome_shots -- <out-dir>` (from
//! rust/app) writes `<theme>-<scene>.png` at 2x. macOS only.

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
    use claudius_chat::TranscriptSource;
    use claudius_chat::fixture::FixtureTranscripts;
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, Modifiers,
        MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, Point,
        WindowBounds, WindowOptions, point, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    const NEEDS: &str = "b7d24f19-6c3e-4a5b-9d8e-7f6a5b4c3d2e";
    const RUNNING: &str = "3e9a7c41-0b2d-4e8f-8c6a-1d2e3f405162";
    const NO_ROW: &str = "0f4b8c2a-7e6d-4c5b-9a3f-2e1d0c9b8a7f";

    type Act = fn(&mut HeadlessAppContext, AnyWindowHandle, &Entity<Shell>) -> anyhow::Result<()>;

    struct Scene {
        name: &'static str,
        width: f32,
        height: f32,
        act: Act,
    }

    fn scenes() -> Vec<Scene> {
        vec![
            Scene {
                name: "tab-drag",
                width: 1440.,
                height: 800.,
                act: |cx, handle, shell| {
                    // Lift the needs-input tab and hold it over the last
                    // tab's right half.
                    let from = rect(cx, shell, NEEDS)?;
                    let to = rect(cx, shell, NO_ROW)?;
                    let start = point(px(from.0 + from.2 / 2.), px(from.1 + 18.));
                    input(cx, handle, down(start))?;
                    input(cx, handle, moved(start + point(px(8.), px(2.))))?;
                    input(
                        cx,
                        handle,
                        moved(point(px(to.0 + to.2 * 0.7), px(to.1 + 24.))),
                    )?;
                    Ok(())
                },
            },
            Scene {
                name: "label-width",
                width: 1280.,
                height: 800.,
                act: |cx, handle, shell| {
                    // The running tab's handle, dragged 140 px right and
                    // released: every label is 320 px wide.
                    let r = rect(cx, shell, RUNNING)?;
                    let at = point(px(r.0 + r.2 - 2.), px(r.1 + 18.));
                    input(cx, handle, down(at))?;
                    input(cx, handle, moved(at + point(px(140.), px(0.))))?;
                    input(cx, handle, up(at + point(px(140.), px(0.))))?;
                    Ok(())
                },
            },
            Scene {
                name: "drawer",
                width: 900.,
                height: 640.,
                act: |cx, _, shell| {
                    cx.update(|cx| shell.update(cx, |s, cx| s.toggle_drawer(cx)));
                    Ok(())
                },
            },
            Scene {
                name: "nav-drag",
                width: 1280.,
                height: 800.,
                act: |cx, handle, _| {
                    // The side nav's Files tile lifted (U21h3) and held over
                    // Git, then dragged on into the page: Git keeps the ring
                    // (`overId`), the tile follows the pointer. The rail's
                    // tiles: 36 px from x 65.5, the n-th from y 88 + 40 n.
                    let tile = |n: f32| point(px(83.5), px(106. + 40. * n));
                    let files = tile(3.);
                    input(cx, handle, down(files))?;
                    input(cx, handle, moved(files - point(px(0.), px(6.))))?;
                    input(cx, handle, moved(tile(1.)))?;
                    input(cx, handle, moved(point(px(150.), px(150.))))?;
                    Ok(())
                },
            },
        ]
    }

    /// A tab's box: (left, top, width, height).
    fn rect(
        cx: &mut HeadlessAppContext,
        shell: &Entity<Shell>,
        id: &str,
    ) -> anyhow::Result<(f32, f32, f32, f32)> {
        let r = cx
            .update(|cx| shell.read(cx).tab_rect(id))
            .ok_or_else(|| anyhow::anyhow!("tab {id} isn't drawn"))?;
        Ok((r.left, r.top, r.width, r.height))
    }

    fn down(position: Point<gpui::Pixels>) -> PlatformInput {
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        })
    }

    fn moved(position: Point<gpui::Pixels>) -> PlatformInput {
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::none(),
        })
    }

    fn up(position: Point<gpui::Pixels>) -> PlatformInput {
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::none(),
            click_count: 1,
        })
    }

    fn input(
        cx: &mut HeadlessAppContext,
        handle: AnyWindowHandle,
        event: PlatformInput,
    ) -> anyhow::Result<()> {
        cx.update_window(handle, |_, window, cx| {
            window.dispatch_event(event, cx);
        })?;
        draw(cx, handle)
    }

    fn draw(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) -> anyhow::Result<()> {
        // The tab strip measures on one frame and fits on the next.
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
        let transcripts: Arc<dyn TranscriptSource> = FixtureTranscripts::builtin();
        let (handle, shell): (AnyWindowHandle, Entity<Shell>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(scene.width), px(scene.height)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    cx.new(|cx| {
                        Shell::with_transcripts(
                            data,
                            transcripts,
                            Appearance::Fixed(theme),
                            window,
                            cx,
                        )
                    })
                },
            )
        })?;
        draw(&mut cx, handle)?;
        (scene.act)(&mut cx, handle, &shell)?;
        // Let the slide's spring settle (the test clock only moves here).
        cx.advance_clock(Duration::from_millis(400));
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
            .ok_or_else(|| anyhow::anyhow!("usage: chrome_shots <out-dir>"))?;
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
