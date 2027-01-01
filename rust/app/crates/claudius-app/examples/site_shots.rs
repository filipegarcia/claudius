//! The marketing gallery's shots: the page shots (T07b1: sessions, agents,
//! skills, mcp, plugins, cost, git, files, workspace and community), as
//! `tests/e2e/site-screenshots.spec.ts` takes them from the React app (the
//! same routes, `localStorage` seeds, stubbed responses and clicks), and
//! the chat shots (T07b2: chat, todos, ask-user-question, peer-message,
//! workflow, focus-mode and goal-states), the chat states
//! `chat-screenshots.spec.ts`, `focus-mode.spec.ts` and
//! `goal-showcase.spec.ts` snap, here from the real chat surface over
//! replayed event logs (no CLI, no API key), and the Customize shots
//! (T07b3: site-screenshots.spec.ts's customize block and the
//! customizations gallery, of which the native app draws the closed
//! drawer's tile; the Customize UI stays web-only, U17). All from the
//! native shell over the bundled fixtures, in the default (dark) theme,
//! drawn offscreen by gpui's headless Metal renderer (no window on screen,
//! no Screen Recording grant). The scenes are
//! `tests/support/site_scenes.rs`, shared with `tests/site_shots.rs`.
//!
//! `cargo run -p claudius-app --example site_shots -- <out-dir> [scene]`
//! (from rust/app) writes `<name>.png` under `site/index.html`'s names at
//! the spec's viewport and scale (1280 x 720 at 1x; goal-states.png is the
//! spec's composite of two session-header snaps under captions), every
//! scene or only those whose name starts with `scene`. It refuses an out
//! dir under `site/screenshots` (the React app's shots, until T07c). A
//! scene the native app has no page for yet is skipped with a message.
//! Every clock is pinned and read in UTC (T07b2e1: the time zone is set
//! here, first), so a run draws the same bytes on any machine and any day;
//! `rust/scripts/site-shots-zones.sh` runs it under two zones and compares.
//! macOS only.

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    // The shots' zone, whatever the machine's: chrono and jiff read `TZ`
    // when they first need the local zone, which nothing has yet.
    // SAFETY: main's first statement, so no other thread runs yet.
    unsafe { std::env::set_var("TZ", site_scenes::SHOT_TZ) };
    shots::run()
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("the screenshots draw with Metal: macOS only");
}

#[cfg(target_os = "macos")]
#[path = "../tests/support/site_scenes.rs"]
mod site_scenes;

#[cfg(target_os = "macos")]
mod shots {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;

    use claudius_app::shell::{Appearance, Shell};
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, Entity, FontWeight, HeadlessAppContext,
        IntoElement, ParentElement as _, Pixels, Render, Styled as _, Window, WindowBounds,
        WindowOptions, div, px, rgb, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    use crate::site_scenes::{self, Fixtures, Frame, Held, Scene, VIEWPORT};

    /// The spec's fresh HOME draws the default theme.
    const THEME: ThemeName = ThemeName::DEFAULT;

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

    fn window(w: f32, h: f32) -> WindowOptions {
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Default::default(),
                size: size(px(w), px(h)),
            })),
            focus: false,
            show: false,
            ..Default::default()
        }
    }

    /// The scene's shell, its page open, the spec's clicks and hover done.
    fn stage(scene: &Scene) -> anyhow::Result<(HeadlessAppContext, AnyWindowHandle, Held)> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        // The hover and the crops find their elements through the probe.
        claudius_a11y::probe::enable();
        cx.update(|cx| claudius_app::init(THEME, cx));
        let Fixtures {
            data,
            transcripts,
            sessions,
            store,
            pages,
            held,
        } = site_scenes::fixtures(scene);
        let (w, h) = VIEWPORT;
        let (handle, shell): (AnyWindowHandle, Entity<Shell>) = cx.update(|cx| {
            gpui_kit::open_window(window(w as f32, h as f32), cx, |window, cx| {
                cx.new(|cx| {
                    Shell::with_parts(
                        data,
                        transcripts,
                        Appearance::Fixed(THEME),
                        store,
                        window,
                        cx,
                    )
                    .with_sessions(sessions, window, cx)
                })
            })
        })?;
        cx.update(|cx| shell.update(cx, |s, cx| site_scenes::install(s, scene, pages, cx)));
        draw(&mut cx, handle)?;
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |s, cx| site_scenes::open(s, scene, window, cx))
        })?;
        draw(&mut cx, handle)?;
        cx.update(|cx| shell.update(cx, |s, cx| (scene.act)(s, cx)));
        draw(&mut cx, handle)?;
        if let Some(id) = scene.hover {
            let found =
                cx.update_window(handle, |_, window, cx| site_scenes::hover(window, cx, id))?;
            anyhow::ensure!(found, "{}: nothing to hover at `{id}`", scene.name);
            draw(&mut cx, handle)?;
            // The tooltip's delay.
            cx.advance_clock(Duration::from_millis(600));
        }
        // The pages' debounces, on the simulated clock. Nothing waits on
        // the wall clock: no scrollbar shows (`install` pins them still,
        // `site_scenes::still_scrollbars`), so runs are byte-identical.
        cx.advance_clock(Duration::from_millis(400));
        draw(&mut cx, handle)?;
        Ok((cx, handle, held))
    }

    fn shoot(scene: &Scene, out: &Path) -> anyhow::Result<PathBuf> {
        let (mut cx, handle, held) = stage(scene)?;
        let image = if scene.frames.is_empty() {
            site_scenes::to_viewport(cx.capture_screenshot(handle)?)
        } else {
            frames(scene, &mut cx, handle, held)?
        };
        let path = out.join(format!("{}.png", scene.name));
        image.save(&path)?;
        Ok(path)
    }

    /// A stacked shot: each frame's crop under its caption.
    fn frames(
        scene: &Scene,
        cx: &mut HeadlessAppContext,
        handle: AnyWindowHandle,
        mut held: Held,
    ) -> anyhow::Result<image::RgbaImage> {
        let crop = scene
            .crop
            .ok_or_else(|| anyhow::anyhow!("{}: frames without a crop", scene.name))?;
        let mut shots = Vec::new();
        for frame in scene.frames {
            anyhow::ensure!(
                held.play(frame.events),
                "{}: frame {} has no events left",
                scene.name,
                frame.badge
            );
            draw(cx, handle)?;
            cx.advance_clock(Duration::from_millis(400));
            draw(cx, handle)?;
            let at = cx
                .update_window(handle, |_, window, _| {
                    site_scenes::crop_bounds(window, crop)
                })?
                .ok_or_else(|| anyhow::anyhow!("{}: no {crop:?} drawn", scene.name))?;
            let image = cx.capture_screenshot(handle)?;
            // The capture is at the window's scale (2x); the crop's in
            // logical px, then down to the spec's 1x.
            let scale = image.width() as f32 / VIEWPORT.0 as f32;
            let px = |v: Pixels| (f32::from(v) * scale).round() as u32;
            let (x, y, w, h) = (
                px(at.origin.x),
                px(at.origin.y),
                px(at.size.width),
                px(at.size.height),
            );
            let cut = image::imageops::crop_imm(&image, x, y, w, h).to_image();
            let (w1, h1) = (
                (w as f32 / scale).round() as u32,
                (h as f32 / scale).round() as u32,
            );
            shots.push(image::imageops::resize(
                &cut,
                w1,
                h1,
                image::imageops::FilterType::CatmullRom,
            ));
        }
        let width = shots.iter().map(image::RgbaImage::width).max().unwrap_or(0);
        let mut bands = Vec::new();
        for (frame, shot) in scene.frames.iter().zip(shots) {
            bands.push((caption(cx, frame, width)?, shot));
        }
        Ok(site_scenes::stack(&bands))
    }

    /// A caption band (`caption()`): the badge in the accent, the label
    /// after it, on the composite's background.
    struct Caption {
        badge: &'static str,
        label: &'static str,
    }

    impl Render for Caption {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let label_x = 20. + self.badge.chars().count() as f32 * 10. + 12.;
            div()
                .relative()
                .size_full()
                .bg(rgb(0x0a0a0a))
                .text_size(px(15.))
                .line_height(px(20.))
                .child(
                    div()
                        .absolute()
                        .left(px(20.))
                        .top(px(15.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(site_scenes::CAPTION_BADGE))
                        .child(self.badge),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(label_x))
                        .top(px(15.))
                        .text_color(rgb(site_scenes::CAPTION_LABEL))
                        .child(self.label),
                )
        }
    }

    fn caption(
        cx: &mut HeadlessAppContext,
        frame: &Frame,
        width: u32,
    ) -> anyhow::Result<image::RgbaImage> {
        let (badge, label) = (frame.badge, frame.caption);
        let height = site_scenes::CAPTION_H;
        let (handle, _): (AnyWindowHandle, Entity<Caption>) = cx.update(|cx| {
            gpui_kit::open_window(window(width as f32, height as f32), cx, |_, cx| {
                cx.new(|_| Caption { badge, label })
            })
        })?;
        draw(cx, handle)?;
        let image = cx.capture_screenshot(handle)?;
        Ok(image::imageops::resize(
            &image,
            width,
            height,
            image::imageops::FilterType::CatmullRom,
        ))
    }

    pub fn run() -> anyhow::Result<()> {
        let cwd = std::env::current_dir()?;
        let args = site_scenes::parse_args(std::env::args_os().skip(1), &cwd.to_string_lossy())
            .map_err(anyhow::Error::msg)?;
        std::fs::create_dir_all(&args.out)?;
        let only = args.only.unwrap_or_default();
        let mut skipped = Vec::new();
        for scene in site_scenes::scenes()
            .iter()
            .filter(|s| s.name.starts_with(&only))
        {
            if let Some(why) = scene.missing {
                eprintln!("site_shots: skipping {}.png: {why}", scene.name);
                skipped.push(scene.name);
                continue;
            }
            let path = shoot(scene, &args.out)?;
            println!("{}", path.display());
        }
        if !skipped.is_empty() {
            eprintln!(
                "site_shots: {} skipped (not drawable natively yet): {}",
                skipped.len(),
                skipped.join(", ")
            );
        }
        Ok(())
    }
}
