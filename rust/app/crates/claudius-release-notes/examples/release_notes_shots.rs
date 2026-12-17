//! Screenshots of the Release notes page (U14e) over the demo fixture,
//! light and dark, drawn offscreen by gpui's headless Metal renderer (no
//! window on screen, no Screen Recording grant): the history, its end
//! after "Show older releases", the maintenance releases shown, the
//! loading state, a build without notes and no user-facing changes.
//!
//! `cargo run -p claudius-release-notes --example release_notes_shots --
//! <out-dir> [scene]` (from rust/app) writes `<theme>-release-notes-<scene>.png`
//! at 2x. Dates print in UTC. macOS only.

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
    use claudius_release_notes::data::ReleaseNotesData;
    use claudius_release_notes::fixture::{Answer, DEMO_CURRENT, FixtureReleaseNotesData};
    use claudius_release_notes::page::{ReleasesPage, format_release_date_at};
    use claudius_release_notes::view::ReleaseNotesScreen;
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, KeyDownEvent,
        KeyUpEvent, Keystroke, PlatformInput, WindowBounds, WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    struct Scene {
        name: &'static str,
        height: f32,
        data: fn() -> FixtureReleaseNotesData,
        step: Option<fn(&mut ReleasesPage)>,
        /// Scroll the body this far down (px) before the shot.
        scroll: f32,
    }

    fn scenes() -> Vec<Scene> {
        vec![
            Scene {
                name: "history",
                height: 1100.,
                data: FixtureReleaseNotesData::demo,
                step: None,
                scroll: 0.,
            },
            Scene {
                name: "older",
                height: 900.,
                data: FixtureReleaseNotesData::demo,
                step: None,
                scroll: 100_000.,
            },
            Scene {
                name: "older-shown",
                height: 900.,
                data: FixtureReleaseNotesData::demo,
                step: Some(ReleasesPage::show_more),
                scroll: 100_000.,
            },
            Scene {
                name: "maintenance",
                height: 1100.,
                data: FixtureReleaseNotesData::demo,
                step: Some(|p| p.set_show_maintenance(true)),
                scroll: 0.,
            },
            Scene {
                name: "loading",
                height: 700.,
                data: || FixtureReleaseNotesData::with(Answer::Pending),
                step: None,
                scroll: 0.,
            },
            Scene {
                name: "unavailable",
                height: 700.,
                data: FixtureReleaseNotesData::unavailable,
                step: None,
                scroll: 0.,
            },
            Scene {
                name: "empty",
                height: 700.,
                data: FixtureReleaseNotesData::empty,
                step: None,
                scroll: 0.,
            },
        ]
    }

    fn utc(iso: &str) -> String {
        format_release_date_at(iso, 0)
    }

    /// The keyboard-focus shot (U22i2): the name, the scene it is shot over,
    /// and how many Tabs from the top of the page.
    const FOCUS: [(&str, &str, usize); 1] = [
        // The "Open What's new" button in the summary bar.
        ("focus-whats-new", "history", 3),
    ];

    /// A key's press and release, as the keyboard sends them (so a focus it
    /// moves is a keyboard focus, and draws its ring).
    fn press(
        cx: &mut HeadlessAppContext,
        handle: AnyWindowHandle,
        key: &'static str,
    ) -> anyhow::Result<()> {
        let keystroke = Keystroke::parse(key)?;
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

    /// The keyboard focus on the page's `tabs`-th tab stop (from 2: the
    /// first comes from `focus_next`, since gpui-kit's Tab binding needs a
    /// focused element, and the rest from the Tab key).
    fn tab_to(
        cx: &mut HeadlessAppContext,
        handle: AnyWindowHandle,
        tabs: usize,
    ) -> anyhow::Result<()> {
        cx.update_window(handle, |_, window, cx| window.focus_next(cx))?;
        draw(cx, handle)?;
        for _ in 1..tabs {
            press(cx, handle, "tab")?;
        }
        Ok(())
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
        scene: &Scene,
        focus: Option<(&str, usize)>,
        out: &Path,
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
        let data: Arc<dyn ReleaseNotesData> = Arc::new((scene.data)());
        let (handle, screen): (AnyWindowHandle, Entity<ReleaseNotesScreen>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(1280.), px(scene.height)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_window, cx| {
                    cx.new(|cx| {
                        let mut s = ReleaseNotesScreen::new(data, DEMO_CURRENT, cx);
                        s.set_date_format(utc);
                        s
                    })
                },
            )
        })?;
        cx.update(|cx| screen.update(cx, |s, cx| s.sync(true, theme, cx)));
        draw(&mut cx, handle)?;
        if let Some(step) = scene.step {
            cx.update(|cx| screen.update(cx, |s, cx| s.act(step, cx)));
            draw(&mut cx, handle)?;
        }
        if scene.scroll > 0. {
            cx.update(|cx| screen.update(cx, |s, _| s.scroll_to(scene.scroll)));
            draw(&mut cx, handle)?;
        }
        if let Some((_, tabs)) = focus {
            tab_to(&mut cx, handle, tabs)?;
        }
        let image = cx.capture_screenshot(handle)?;
        let name = focus.map_or(scene.name, |(name, _)| name);
        let path = out.join(format!("{}-release-notes-{name}.png", theme.id()));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: release_notes_shots <out-dir> [scene]"))?;
        std::fs::create_dir_all(&out)?;
        let only = std::env::args().nth(2);
        for theme in [ThemeName::Dark, ThemeName::Light] {
            for scene in scenes() {
                if only.as_deref().is_some_and(|o| o != scene.name) {
                    continue;
                }
                let path = shoot(theme, &scene, None, &out)?;
                println!("{}", path.display());
            }
            for (name, base, tabs) in FOCUS {
                if only.as_deref().is_some_and(|o| o != name) {
                    continue;
                }
                let scene = scenes()
                    .into_iter()
                    .find(|s| s.name == base)
                    .expect("the focus shot's scene");
                let path = shoot(theme, &scene, Some((name, tabs)), &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
