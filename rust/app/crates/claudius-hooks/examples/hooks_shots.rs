//! Screenshots of the Hooks page (U13e) over the fixture, light and dark,
//! drawn offscreen by gpui's headless Metal renderer (no window on screen,
//! no Screen Recording grant): the project scope with its rows open (a
//! fail-closed command, an async http hook, a prompt with a model, an
//! agent hook that won't run, a legacy agent hook, an ignored `onFailure`),
//! the local and user scopes, the search and its empty result, the add form
//! for each handler type (with its hints and a refused submit), the Event
//! list open, the Handler type list opened from the keyboard with the
//! active option moved (U37) and the Event list after End, the remove
//! confirm, and the empty, loading and error states.
//!
//! `cargo run -p claudius-hooks --example hooks_shots -- <out-dir>` (from
//! rust/app) writes `<theme>-hooks-<scene>.png` at 2x. macOS only.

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
    use claudius_hooks::HooksData;
    use claudius_hooks::fixture::{DEMO_CWD, FixtureHooksData, Gate};
    use claudius_hooks::form::{Select, Toggle};
    use claudius_hooks::page::{HooksPage, Out};
    use claudius_hooks::types::{HandlerType, IaScope, SettingsScope};
    use claudius_hooks::view::{Field, HooksScreen};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext,
        KeyDownEvent, KeyUpEvent, Keystroke, PlatformInput, Window, WindowBounds, WindowOptions,
        px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    type Step = Box<dyn Fn(&mut HooksScreen, &mut Window, &mut Context<HooksScreen>)>;

    struct Scene {
        name: &'static str,
        data: fn() -> FixtureHooksData,
        height: f32,
        steps: Vec<Step>,
        /// Typed after the steps (the select's keys).
        keys: &'static [&'static str],
    }

    fn step(
        f: impl Fn(&mut HooksScreen, &mut Window, &mut Context<HooksScreen>) + 'static,
    ) -> Step {
        Box::new(f)
    }

    fn page(f: impl Fn(&mut HooksPage) -> Vec<Out> + Clone + 'static) -> Step {
        Box::new(move |s, _, cx| s.act(f.clone(), cx))
    }

    fn open_rows() -> Step {
        page(|p| {
            for e in [
                "PreToolUse",
                "PostToolUse",
                "PermissionRequest",
                "Stop",
                "SubagentStop",
                "Notification",
            ] {
                p.toggle_row(e);
            }
            Vec::new()
        })
    }

    fn add(f: impl Fn(&mut claudius_hooks::form::AddForm) + Clone + 'static) -> Step {
        page(move |p| {
            p.toggle_add();
            p.with_form(f.clone());
            Vec::new()
        })
    }

    fn scene(name: &'static str, steps: Vec<Step>) -> Scene {
        Scene {
            name,
            data: FixtureHooksData::demo,
            height: 760.,
            steps,
            keys: &[],
        }
    }

    fn scenes() -> Vec<Scene> {
        vec![
            scene("closed", vec![]),
            Scene {
                height: 1280.,
                ..scene("open", vec![open_rows()])
            },
            scene(
                "local",
                vec![page(|p| {
                    p.set_scope(SettingsScope::Local);
                    p.toggle_row("UserPromptSubmit");
                    Vec::new()
                })],
            ),
            scene(
                "account",
                vec![page(|p| {
                    p.set_ia_scope(IaScope::Account);
                    p.toggle_row("SessionStart");
                    p.toggle_row("PreToolUse");
                    Vec::new()
                })],
            ),
            scene("search", vec![step(|s, w, cx| s.search("compact", w, cx))]),
            scene(
                "search-remounts-open",
                vec![
                    step(|s, w, cx| s.search("tool", w, cx)),
                    step(|s, w, cx| s.search("", w, cx)),
                ],
            ),
            scene(
                "search-none",
                vec![step(|s, w, cx| s.search("kubernetes", w, cx))],
            ),
            scene("add-command", vec![add(|_| {})]),
            scene(
                "add-command-hint",
                vec![add(|f| {
                    f.toggle(Toggle::BlockOnFailure);
                    f.toggle(Toggle::Async);
                })],
            ),
            scene(
                "add-command-event-hint",
                vec![add(|f| {
                    f.set_event("Stop");
                    f.toggle(Toggle::BlockOnFailure);
                })],
            ),
            scene(
                "add-http",
                vec![
                    add(|f| f.set_handler(HandlerType::Http)),
                    step(|s, w, cx| s.fill(Field::Headers, "{\"Authorization\": 1", w, cx)),
                    step(|s, w, cx| s.fill(Field::Url, "https://hooks.example.com/claude", w, cx)),
                    step(|s, _, cx| s.submit(cx)),
                ],
            ),
            scene(
                "add-prompt",
                vec![add(|f| f.set_handler(HandlerType::Prompt))],
            ),
            scene(
                "add-agent-permission",
                vec![add(|f| {
                    f.set_handler(HandlerType::Agent);
                    f.set_event("PermissionRequest");
                })],
            ),
            scene(
                "add-mcp-tool",
                vec![
                    add(|f| f.set_handler(HandlerType::McpTool)),
                    step(|s, _, cx| s.submit(cx)),
                ],
            ),
            scene(
                "add-validity",
                vec![
                    add(|_| {}),
                    step(|s, w, cx| s.fill(Field::Command, "./x.sh", w, cx)),
                    step(|s, w, cx| s.fill(Field::Timeout, "1.5", w, cx)),
                    step(|s, _, cx| s.submit(cx)),
                ],
            ),
            scene(
                "add-event-list",
                vec![add(|f| f.toggle_select(Select::Event))],
            ),
            // The Handler type list opened from the keyboard, Down twice:
            // the active option (`prompt`) apart from the selected one.
            Scene {
                keys: &["space", "down", "down"],
                ..scene(
                    "add-type-keys",
                    vec![
                        add(|_| {}),
                        step(|s, w, cx| s.focus_select(Select::Type, w, cx)),
                    ],
                )
            },
            // The Event list after End: scrolled to the last event.
            Scene {
                keys: &["down", "end"],
                ..scene(
                    "add-event-end",
                    vec![
                        add(|_| {}),
                        step(|s, w, cx| s.focus_select(Select::Event, w, cx)),
                    ],
                )
            },
            Scene {
                data: || {
                    let f = FixtureHooksData::demo();
                    f.hold(Gate::Add);
                    f
                },
                ..scene(
                    "add-saving",
                    vec![
                        add(|_| {}),
                        step(|s, w, cx| s.fill(Field::Command, "./x.sh", w, cx)),
                        step(|s, _, cx| s.submit(cx)),
                    ],
                )
            },
            scene(
                "confirm",
                vec![
                    open_rows(),
                    page(|p| {
                        p.ask_remove("PreToolUse", 1);
                        Vec::new()
                    }),
                ],
            ),
            Scene {
                data: FixtureHooksData::empty,
                ..scene("empty", vec![])
            },
            Scene {
                data: || {
                    let f = FixtureHooksData::demo();
                    f.hold(Gate::List);
                    f
                },
                ..scene("loading", vec![])
            },
            Scene {
                data: || {
                    let f = FixtureHooksData::demo();
                    f.fail_list(Some("HTTP 400"));
                    f
                },
                ..scene("error", vec![])
            },
        ]
    }

    /// The keyboard-focus shots (U22j): the name, the scene it is shot
    /// over, and how many Tabs from the top of the page.
    const FOCUS: [(&str, &str, usize); 5] = [
        // The search's Clear button.
        ("focus-search-clear", "search", 5),
        // Add: the ring is the foreground's, on the accent button.
        ("focus-add", "closed", 6),
        // The disableAllHooks checkbox (its whole label).
        ("focus-disable-all", "closed", 9),
        // The first event's row.
        ("focus-row", "closed", 10),
        // The form's async checkbox.
        ("focus-toggle", "add-command", 15),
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
        let data: Arc<dyn HooksData> = Arc::new((scene.data)());
        let (handle, screen): (AnyWindowHandle, Entity<HooksScreen>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(1100.), px(scene.height)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_window, cx| cx.new(|cx| HooksScreen::new(data, cx)),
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
        for key in scene.keys {
            cx.update_window(handle, |_, window, cx| {
                window.dispatch_keystroke(gpui::Keystroke::parse(key).expect("a key"), cx);
            })?;
            draw(&mut cx, handle)?;
        }
        if let Some((_, tabs)) = focus {
            tab_to(&mut cx, handle, tabs)?;
        }
        let image = cx.capture_screenshot(handle)?;
        let name = focus.map_or(scene.name, |(name, _)| name);
        let path = out.join(format!("{}-hooks-{name}.png", theme.id()));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: hooks_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        let only = std::env::args().nth(2);
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for scene in scenes() {
                if only.as_deref().is_some_and(|o| !scene.name.starts_with(o)) {
                    continue;
                }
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
