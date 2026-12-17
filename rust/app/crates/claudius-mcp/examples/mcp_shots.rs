//! Screenshots of the MCP page (U13a) over the fixture, light and dark,
//! drawn offscreen by gpui's headless Metal renderer (no window on screen,
//! no Screen Recording grant): the list with every status, rows expanded
//! (tools, the UI badge, raw config, an error and a whitespace warning),
//! the add form (stdio and http, a validation error, a save in flight),
//! the confirm, and the empty, loading and error states; the scope
//! `<select>` open (U37a).
//!
//! `cargo run -p claudius-mcp --example mcp_shots -- <out-dir>` (from
//! rust/app) writes `<theme>-mcp-<scene>.png` at 2x. macOS only.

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
    use claudius_mcp::McpData;
    use claudius_mcp::fixture::{DEMO_CWD, FixtureMcpData, Gate};
    use claudius_mcp::form::Transport;
    use claudius_mcp::types::Scope;
    use claudius_mcp::view::{Field, FormSelect, McpScreen};
    use claudius_select::Answer;
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext,
        KeyDownEvent, KeyUpEvent, Keystroke, PlatformInput, Window, WindowBounds, WindowOptions,
        px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    type Step = Box<dyn Fn(&mut McpScreen, &mut Window, &mut Context<McpScreen>)>;

    struct Scene {
        name: &'static str,
        data: fn() -> FixtureMcpData,
        steps: Vec<Step>,
    }

    fn step(f: impl Fn(&mut McpScreen, &mut Window, &mut Context<McpScreen>) + 'static) -> Step {
        Box::new(f)
    }

    fn page(
        f: impl Fn(&mut claudius_mcp::page::McpPage) -> Vec<claudius_mcp::page::Out> + Clone + 'static,
    ) -> Step {
        Box::new(move |s, _, cx| s.act(f.clone(), cx))
    }

    fn scenes() -> Vec<Scene> {
        vec![
            Scene {
                name: "list",
                data: FixtureMcpData::demo,
                steps: vec![],
            },
            Scene {
                name: "expanded",
                data: FixtureMcpData::demo,
                steps: vec![page(|p| {
                    p.toggle_row("docs");
                    p.toggle_row("postgres");
                    p.toggle_row("widgets");
                    p.toggle_raw("widgets");
                    Vec::new()
                })],
            },
            Scene {
                name: "tools",
                data: FixtureMcpData::demo,
                steps: vec![page(|p| {
                    p.toggle_row("github");
                    Vec::new()
                })],
            },
            Scene {
                name: "add-stdio",
                data: FixtureMcpData::demo,
                steps: vec![
                    page(|p| {
                        let out = p.toggle_add();
                        p.set_scope(Scope::User);
                        p.toggle_always_load();
                        out
                    }),
                    step(|s, w, cx| {
                        s.fill(Field::Name, "filesystem", w, cx);
                        s.fill(Field::Command, "npx", w, cx);
                        s.fill(
                            Field::Args,
                            "-y @modelcontextprotocol/server-filesystem /Users/demo/src",
                            w,
                            cx,
                        );
                        s.fill(Field::Env, "{\"LOG_LEVEL\": \"debug\"}", w, cx);
                    }),
                ],
            },
            Scene {
                name: "add-scope-list",
                data: FixtureMcpData::demo,
                steps: vec![
                    page(|p| {
                        let out = p.toggle_add();
                        p.set_scope(Scope::User);
                        out
                    }),
                    step(|s, w, cx| {
                        s.fill(Field::Name, "filesystem", w, cx);
                        s.select_answer(FormSelect::Scope, Answer::Open, cx);
                    }),
                ],
            },
            Scene {
                name: "add-error",
                data: FixtureMcpData::demo,
                steps: vec![
                    page(|p| {
                        let out = p.toggle_add();
                        p.set_transport(Transport::Http);
                        out
                    }),
                    step(|s, w, cx| {
                        s.fill(Field::Name, "linear-2", w, cx);
                        s.fill(Field::Url, "https://mcp.linear.app/mcp", w, cx);
                        s.fill(Field::Headers, "{\"Authorization\": Bearer}", w, cx);
                        s.submit(cx);
                    }),
                ],
            },
            Scene {
                name: "saving",
                data: || {
                    let f = FixtureMcpData::demo();
                    f.hold(Gate::Upsert);
                    f
                },
                steps: vec![
                    page(|p| {
                        let out = p.toggle_add();
                        p.set_transport(Transport::Sse);
                        out
                    }),
                    step(|s, w, cx| {
                        s.fill(Field::Name, "events", w, cx);
                        s.fill(Field::Url, "https://example.com/sse", w, cx);
                        s.submit(cx);
                    }),
                ],
            },
            Scene {
                name: "confirm",
                data: FixtureMcpData::demo,
                steps: vec![page(|p| p.ask_remove("project", "linear"))],
            },
            Scene {
                name: "empty",
                data: FixtureMcpData::empty,
                steps: vec![],
            },
            Scene {
                name: "loading",
                data: || {
                    let f = FixtureMcpData::demo();
                    f.hold(Gate::List);
                    f
                },
                steps: vec![],
            },
            Scene {
                name: "error",
                data: || {
                    let f = FixtureMcpData::demo();
                    f.fail_list(Some("HTTP 500"));
                    f
                },
                steps: vec![],
            },
            Scene {
                name: "status-error",
                data: || {
                    let f = FixtureMcpData::demo();
                    f.set_status_error(Some("Query closed before response received"));
                    f
                },
                steps: vec![],
            },
        ]
    }

    /// The keyboard-focus shot (U22i2): the name, the scene it is shot over,
    /// and how many Tabs from the top of the page.
    const FOCUS: [(&str, &str, usize); 1] = [
        // The header's Add button: accent fill, so the ring is the
        // foreground's.
        ("focus-add", "list", 4),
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
        let data: Arc<dyn McpData> = Arc::new((scene.data)());
        let (handle, screen): (AnyWindowHandle, Entity<McpScreen>) = cx.update(|cx| {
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
                |_window, cx| cx.new(|cx| McpScreen::new(data, cx)),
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
        let path = out.join(format!("{}-mcp-{name}.png", theme.id()));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: mcp_shots <out-dir>"))?;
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
