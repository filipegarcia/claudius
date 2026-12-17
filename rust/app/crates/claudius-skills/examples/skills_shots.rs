//! Screenshots of the Skills page (U13c) over the fixture, light and dark,
//! drawn offscreen by gpui's headless Metal renderer (no window on screen,
//! no Screen Recording grant): the list with a skill open in the editor
//! (a dirty draft), a not-offered skill, the user scope, the search, the
//! create prompt, its refused-name alert, the delete confirm, and the
//! empty, loading and error states.
//!
//! `cargo run -p claudius-skills --example skills_shots -- <out-dir>` (from
//! rust/app) writes `<theme>-skills-<scene>.png` at 2x. macOS only.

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
    use claudius_skills::SkillsData;
    use claudius_skills::data::Reply;
    use claudius_skills::fixture::{DEMO_CWD, FixtureSkillsData, Gate};
    use claudius_skills::page::{Out, SkillsPage};
    use claudius_skills::types::{IaScope, SkillScope};
    use claudius_skills::view::SkillsScreen;
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext,
        KeyDownEvent, KeyUpEvent, Keystroke, PlatformInput, Window, WindowBounds, WindowOptions,
        px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    type Step = Box<dyn Fn(&mut SkillsScreen, &mut Window, &mut Context<SkillsScreen>)>;

    struct Scene {
        name: &'static str,
        data: fn() -> FixtureSkillsData,
        steps: Vec<Step>,
    }

    fn step(
        f: impl Fn(&mut SkillsScreen, &mut Window, &mut Context<SkillsScreen>) + 'static,
    ) -> Step {
        Box::new(f)
    }

    fn page(f: impl Fn(&mut SkillsPage) -> Vec<Out> + Clone + 'static) -> Step {
        Box::new(move |s, _, cx| s.act(f.clone(), cx))
    }

    fn scenes() -> Vec<Scene> {
        vec![
            Scene {
                name: "list",
                data: FixtureSkillsData::demo,
                steps: vec![],
            },
            Scene {
                name: "editor",
                data: FixtureSkillsData::demo,
                steps: vec![
                    page(|p| {
                        p.select(SkillScope::Project, "release-notes");
                        Vec::new()
                    }),
                    step(|s, w, cx| {
                        s.edit(
                            "---\nname: release-notes\ndescription: Draft release notes from the merged PRs since the last tag. Groups by area and links each PR.\nallowed-tools:\n  - Read\n  - Grep\n  - Bash\n---\n\n# Release notes\n\n1. List the PRs merged since the last tag (`git log --merges`).\n2. Group them by area (UI, server, docs).\n3. Link each PR and credit its author.\n4. Keep it under a page.\n",
                            w,
                            cx,
                        )
                    }),
                ],
            },
            Scene {
                name: "not-offered",
                data: FixtureSkillsData::demo,
                steps: vec![page(|p| {
                    p.select(SkillScope::Project, "deploy\u{3164}");
                    Vec::new()
                })],
            },
            Scene {
                name: "ignored-name",
                data: FixtureSkillsData::demo,
                steps: vec![page(|p| {
                    p.select(SkillScope::Project, "triage");
                    Vec::new()
                })],
            },
            Scene {
                name: "account",
                data: FixtureSkillsData::demo,
                steps: vec![page(|p| p.set_ia_scope(IaScope::Account))],
            },
            Scene {
                name: "search",
                data: FixtureSkillsData::demo,
                steps: vec![step(|s, w, cx| s.search("release", w, cx))],
            },
            Scene {
                name: "search-none",
                data: FixtureSkillsData::demo,
                steps: vec![step(|s, w, cx| s.search("kubernetes", w, cx))],
            },
            Scene {
                name: "create",
                data: FixtureSkillsData::demo,
                steps: vec![page(|p| {
                    p.start_create(SkillScope::Project);
                    Vec::new()
                })],
            },
            Scene {
                name: "create-name-error",
                data: FixtureSkillsData::demo,
                steps: vec![
                    page(|p| {
                        p.start_create(SkillScope::Project);
                        Vec::new()
                    }),
                    step(|s, w, cx| s.fill_prompt("my new skill", w, cx)),
                    step(|s, _, cx| s.submit_prompt(cx)),
                ],
            },
            Scene {
                name: "create-failed",
                data: || {
                    let f = FixtureSkillsData::demo();
                    f.set_put_reply(Some(Reply::Failed("invalid skill name".into())));
                    f
                },
                steps: vec![
                    page(|p| {
                        p.start_create(SkillScope::Project);
                        Vec::new()
                    }),
                    step(|s, w, cx| s.fill_prompt("..", w, cx)),
                    step(|s, _, cx| s.submit_prompt(cx)),
                ],
            },
            Scene {
                name: "saving",
                data: || {
                    let f = FixtureSkillsData::demo();
                    f.hold(Gate::Put);
                    f
                },
                steps: vec![
                    step(|s, w, cx| s.edit("---\nname: schema-change\n---\n\nEdited.\n", w, cx)),
                    page(SkillsPage::save),
                ],
            },
            Scene {
                name: "confirm",
                data: FixtureSkillsData::demo,
                steps: vec![page(|p| {
                    p.select(SkillScope::Project, "deploy\u{3164}");
                    p.ask_delete();
                    Vec::new()
                })],
            },
            Scene {
                name: "empty",
                data: FixtureSkillsData::empty,
                steps: vec![],
            },
            Scene {
                name: "loading",
                data: || {
                    let f = FixtureSkillsData::demo();
                    f.hold(Gate::List);
                    f
                },
                steps: vec![],
            },
            Scene {
                name: "error",
                data: || {
                    let f = FixtureSkillsData::demo();
                    f.fail_list(Some("HTTP 400"));
                    f
                },
                steps: vec![],
            },
        ]
    }

    /// The keyboard-focus shot (U22i2): the name, the scene it is shot over,
    /// and how many Tabs from the top of the page.
    const FOCUS: [(&str, &str, usize); 1] = [
        // The header's Refresh button.
        ("focus-refresh", "list", 5),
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
        let data: Arc<dyn SkillsData> = Arc::new((scene.data)());
        let (handle, screen): (AnyWindowHandle, Entity<SkillsScreen>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(1100.), px(700.)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_window, cx| cx.new(|cx| SkillsScreen::new(data, cx)),
            )
        })?;
        cx.update(|cx| screen.update(cx, |s, cx| s.sync(Some(DEMO_CWD.into()), theme, cx)));
        draw(&mut cx, handle)?;
        for f in &scene.steps {
            cx.update_window(handle, |_, window, cx| {
                screen.update(cx, |s, cx| f(s, window, cx))
            })?;
            draw(&mut cx, handle)?;
        }
        if let Some((_, tabs)) = focus {
            tab_to(&mut cx, handle, tabs)?;
        }
        let image = cx.capture_screenshot(handle)?;
        let name = focus.map_or(scene.name, |(name, _)| name);
        let path = out.join(format!("{}-skills-{name}.png", theme.id()));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: skills_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for scene in scenes() {
                let path = shoot(theme, &scene, None, &out)?;
                println!("{}", path.display());
            }
            for (name, base, tabs) in FOCUS {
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
