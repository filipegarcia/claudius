//! Screenshots of the Doctor page (U14d) over the fixture, light and dark,
//! drawn offscreen by gpui's headless Metal renderer (no window on screen,
//! no Screen Recording grant): loading, a failed run, all green, warnings,
//! failures, a fix in flight, a refused fix, the `?section=prompt-audit`
//! deep link and a narrow window.
//!
//! `cargo run -p claudius-doctor --example doctor_shots -- <out-dir>
//! [scene]` (from rust/app) writes `<theme>-doctor-<scene>.png` at 2x.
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

    use claudius_doctor::data::DoctorData;
    use claudius_doctor::fixture::{self, Answer, FixtureDoctorData};
    use claudius_doctor::page::{DoctorPage, Req};
    use claudius_doctor::view::DoctorScreen;
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, KeyDownEvent,
        KeyUpEvent, Keystroke, PlatformInput, WindowBounds, WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    type Step = Box<dyn Fn(&mut DoctorPage) -> Vec<Req>>;

    struct Scene {
        name: &'static str,
        width: f32,
        height: f32,
        section: Option<&'static str>,
        data: Box<dyn Fn() -> FixtureDoctorData>,
        steps: Vec<Step>,
    }

    fn scene(
        name: &'static str,
        height: f32,
        data: impl Fn() -> FixtureDoctorData + 'static,
    ) -> Scene {
        Scene {
            name,
            width: 1100.,
            height,
            section: None,
            data: Box::new(data),
            steps: Vec::new(),
        }
    }

    fn scenes() -> Vec<Scene> {
        vec![
            scene("loading", 320., || {
                let f = FixtureDoctorData::demo();
                f.set_report(Answer::Pending);
                f
            }),
            scene("error", 320., || {
                let f = FixtureDoctorData::demo();
                f.set_report(Answer::Ready(Err("HTTP 500".into())));
                f
            }),
            scene("all-green", 760., || {
                FixtureDoctorData::new(fixture::all_green())
            }),
            scene("warnings", 1000., FixtureDoctorData::demo),
            scene("failures", 820., || {
                FixtureDoctorData::new(fixture::failures())
            }),
            Scene {
                steps: vec![Box::new(|p| p.fix("projects-dir"))],
                ..scene("fixing", 820., || {
                    let f = FixtureDoctorData::new(fixture::failures());
                    f.set_fix(Some(Answer::Pending));
                    f
                })
            },
            Scene {
                steps: vec![Box::new(|p| p.fix("claude-dir"))],
                ..scene("fix-refused", 820., || {
                    let f = FixtureDoctorData::new(fixture::failures());
                    f.set_fix(Some(Answer::Ready(Err(
                        "EACCES: permission denied, mkdir '/Users/demo/.claude'".into(),
                    ))));
                    f
                })
            },
            Scene {
                section: Some("prompt-audit"),
                ..scene("deep-link", 520., FixtureDoctorData::demo)
            },
            Scene {
                width: 600.,
                ..scene("narrow", 1300., FixtureDoctorData::demo)
            },
        ]
    }

    /// The keyboard-focus shot (U22i2): the name, the scene it is shot over,
    /// and how many Tabs from the top of the page.
    const FOCUS: [(&str, &str, usize); 1] = [
        // The header's Re-run button.
        ("focus-rerun", "warnings", 2),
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
        let data: Arc<dyn DoctorData> = Arc::new((scene.data)());
        let (handle, screen): (AnyWindowHandle, Entity<DoctorScreen>) = cx.update(|cx| {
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
                |_window, cx| cx.new(|cx| DoctorScreen::new(data, cx)),
            )
        })?;
        let section = scene.section.map(str::to_owned);
        cx.update(|cx| screen.update(cx, |s, cx| s.sync(Some(section), theme, cx)));
        draw(&mut cx, handle)?;
        for step in &scene.steps {
            cx.update(|cx| screen.update(cx, |s, cx| s.act(|p| step(p), cx)));
            draw(&mut cx, handle)?;
        }
        if let Some((_, tabs)) = focus {
            tab_to(&mut cx, handle, tabs)?;
        }
        let image = cx.capture_screenshot(handle)?;
        let name = focus.map_or(scene.name, |(name, _)| name);
        let path = out.join(format!("{}-doctor-{name}.png", theme.id()));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: doctor_shots <out-dir> [scene]"))?;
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
