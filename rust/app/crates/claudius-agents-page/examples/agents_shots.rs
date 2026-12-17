//! Screenshots of the Agents page (U13d) over the fixture, light and dark,
//! drawn offscreen by gpui's headless Metal renderer (no window on screen,
//! no Screen Recording grant): the list, an agent open in the editor (a
//! dirty draft), the isolation toggle on, the SDK banner open, the user
//! scope, the search, the create prompt, its refused-name alert, the delete
//! confirm, a refused save, and the empty, loading and error states.
//!
//! `cargo run -p claudius-agents-page --example agents_shots -- <out-dir>`
//! (from rust/app) writes `<theme>-agents-<scene>.png` at 2x. macOS only.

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

    use claudius_agents_page::AgentsData;
    use claudius_agents_page::data::{LoadedReply, Reply};
    use claudius_agents_page::fixture::{DEMO_CWD, FixtureAgentsData, Gate};
    use claudius_agents_page::page::{AgentsPage, Out};
    use claudius_agents_page::types::{AgentScope, IaScope};
    use claudius_agents_page::view::AgentsScreen;
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext,
        KeyDownEvent, KeyUpEvent, Keystroke, PlatformInput, Window, WindowBounds, WindowOptions,
        px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
    use serde_json::json;

    type Step = Box<dyn Fn(&mut AgentsScreen, &mut Window, &mut Context<AgentsScreen>)>;

    struct Scene {
        name: &'static str,
        data: fn() -> FixtureAgentsData,
        steps: Vec<Step>,
    }

    fn step(
        f: impl Fn(&mut AgentsScreen, &mut Window, &mut Context<AgentsScreen>) + 'static,
    ) -> Step {
        Box::new(f)
    }

    fn page(f: impl Fn(&mut AgentsPage) -> Vec<Out> + Clone + 'static) -> Step {
        Box::new(move |s, _, cx| s.act(f.clone(), cx))
    }

    fn open(name: &'static str) -> Step {
        page(move |p| {
            p.select(AgentScope::Project, name);
            Vec::new()
        })
    }

    fn scenes() -> Vec<Scene> {
        vec![
            Scene {
                name: "list",
                data: FixtureAgentsData::demo,
                steps: vec![],
            },
            Scene {
                name: "editor",
                data: FixtureAgentsData::demo,
                steps: vec![
                    open("code-reviewer"),
                    step(|s, w, cx| {
                        s.edit(
                            "---\nname: code-reviewer\ndescription: Independent code review on the current branch: reads the diff, surfaces correctness, performance and API-contract risks.\ntools: [Read, Grep, Glob, Bash]\nmodel: claude-opus-4-7\neffort: high\nmaxTurns: 20\n---\n\nYou review the diff on the current branch. Read every changed file in full,\nthen report correctness bugs first, risks second, style last.\nNever approve a change you haven't run.\n",
                            w,
                            cx,
                        )
                    }),
                ],
            },
            Scene {
                name: "isolated",
                data: FixtureAgentsData::demo,
                steps: vec![
                    open("test-runner"),
                    page(|p| {
                        p.set_isolated(true);
                        Vec::new()
                    }),
                ],
            },
            Scene {
                name: "sdk-open",
                data: FixtureAgentsData::demo,
                steps: vec![
                    page(|p| {
                        p.toggle_loaded();
                        Vec::new()
                    }),
                    open("migration-engineer"),
                ],
            },
            Scene {
                name: "account",
                data: FixtureAgentsData::demo,
                steps: vec![page(|p| {
                    p.set_ia_scope(IaScope::Account);
                    p.select(AgentScope::User, "docs-writer");
                    Vec::new()
                })],
            },
            Scene {
                name: "search",
                data: FixtureAgentsData::demo,
                steps: vec![step(|s, w, cx| s.search("migration", w, cx))],
            },
            Scene {
                name: "search-none",
                data: FixtureAgentsData::demo,
                steps: vec![step(|s, w, cx| s.search("kubernetes", w, cx))],
            },
            Scene {
                name: "create",
                data: FixtureAgentsData::demo,
                steps: vec![page(|p| {
                    p.start_create(AgentScope::Project);
                    Vec::new()
                })],
            },
            Scene {
                name: "create-name-error",
                data: FixtureAgentsData::demo,
                steps: vec![
                    page(|p| {
                        p.start_create(AgentScope::Project);
                        Vec::new()
                    }),
                    step(|s, w, cx| s.fill_prompt("my new agent", w, cx)),
                    step(|s, _, cx| s.submit_prompt(cx)),
                ],
            },
            Scene {
                name: "confirm",
                data: FixtureAgentsData::demo,
                steps: vec![
                    open("test-runner"),
                    page(|p| {
                        p.ask_delete();
                        Vec::new()
                    }),
                ],
            },
            Scene {
                name: "save-refused",
                data: || {
                    let f = FixtureAgentsData::demo();
                    f.set_put_reply(Some(Reply::Failed {
                        status: 400,
                        error: Some(json!(
                            "agent name cannot contain ':' \u{2014} reserved for plugin namespacing"
                        )),
                    }));
                    f
                },
                steps: vec![
                    open("test-runner"),
                    step(|s, w, cx| {
                        s.edit(
                            "---\nname: qa:test-runner\ndescription: Run the test suite and triage failures.\n---\n\nRun the suite.\n",
                            w,
                            cx,
                        )
                    }),
                    page(AgentsPage::save),
                ],
            },
            Scene {
                name: "sdk-error",
                data: || {
                    let f = FixtureAgentsData::demo();
                    f.set_session_agents(LoadedReply::Error("session not active".into()));
                    f
                },
                steps: vec![],
            },
            Scene {
                name: "empty",
                data: FixtureAgentsData::empty,
                steps: vec![],
            },
            Scene {
                name: "loading",
                data: || {
                    let f = FixtureAgentsData::demo();
                    f.hold(Gate::List);
                    f.hold(Gate::SessionAgents);
                    f
                },
                steps: vec![],
            },
            Scene {
                name: "error",
                data: || {
                    let f = FixtureAgentsData::demo();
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
        let data: Arc<dyn AgentsData> = Arc::new((scene.data)());
        let (handle, screen): (AnyWindowHandle, Entity<AgentsScreen>) = cx.update(|cx| {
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
                |_window, cx| cx.new(|cx| AgentsScreen::new(data, cx)),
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
        let path = out.join(format!("{}-agents-{name}.png", theme.id()));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: agents_shots <out-dir>"))?;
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
