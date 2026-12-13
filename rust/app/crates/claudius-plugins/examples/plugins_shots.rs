//! Screenshots of the Plugins page (U13p) over the fixture, light and
//! dark, drawn offscreen by gpui's headless Metal renderer (no window on
//! screen, no Screen Recording grant), in a window tall enough for the
//! whole page: the demo (load errors, the installed list with a version
//! list, a configured-but-not-installed row, two rows open), the Project
//! tab, a refused toggle, a settings file that doesn't load, a sent
//! install, a ref lint, the catalog filtered, no session, the empty,
//! loading and error states, and the options form (U13p1): every kind of
//! option, the enum select open, and a refused edit; and the Marketplaces
//! section (U13p2): the lists with a name lint and the trust note, the
//! kind select open, a refused add with a ref lint, and the legacy line
//! with a refused policy remove.
//!
//! `cargo run -p claudius-plugins --example plugins_shots -- <out-dir>`
//! (from rust/app) writes `<theme>-plugins-<scene>.png` at 2x. macOS only.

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
    use claudius_plugins::PluginsData;
    use claudius_plugins::data::Reply;
    use claudius_plugins::fixture::{DEMO_CWD, FixturePluginsData, Gate, legacy_extra_view};
    use claudius_plugins::marketplaces::Policy;
    use claudius_plugins::page::{Out, PluginsPage};
    use claudius_plugins::types::Scope;
    use claudius_plugins::view::{Field, PluginsScreen};
    use claudius_select::Answer;
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext,
        KeyDownEvent, KeyUpEvent, Keystroke, PlatformInput, Window, WindowBounds, WindowOptions,
        px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    type Step = Box<dyn Fn(&mut PluginsScreen, &mut Window, &mut Context<PluginsScreen>)>;

    struct Scene {
        name: &'static str,
        data: fn() -> FixturePluginsData,
        height: f32,
        steps: Vec<Step>,
    }

    fn step(
        f: impl Fn(&mut PluginsScreen, &mut Window, &mut Context<PluginsScreen>) + 'static,
    ) -> Step {
        Box::new(f)
    }

    fn page(f: impl Fn(&mut PluginsPage) -> Vec<Out> + Clone + 'static) -> Step {
        Box::new(move |s, _, cx| s.act(f.clone(), cx))
    }

    fn open_rows() -> Step {
        page(|p| {
            p.toggle_open("frontend-design@claude-plugins-official");
            p.toggle_open("scratch-tools");
            Vec::new()
        })
    }

    const LINTER: &str = "linter@acme-tools";

    /// The linter's row open: its options form (U13p1).
    fn open_linter() -> Step {
        page(|p| {
            p.toggle_open(LINTER);
            Vec::new()
        })
    }

    fn scenes() -> Vec<Scene> {
        vec![
            Scene {
                name: "demo",
                data: FixturePluginsData::demo,
                height: 2800.,
                steps: vec![open_rows()],
            },
            Scene {
                name: "options",
                data: FixturePluginsData::demo,
                height: 2900.,
                steps: vec![
                    open_linter(),
                    step(|s, w, cx| {
                        s.fill_option(LINTER, "configPath", ".lint/strict.json", w, cx)
                    }),
                ],
            },
            Scene {
                name: "options-select-open",
                data: FixturePluginsData::demo,
                height: 2900.,
                steps: vec![
                    open_linter(),
                    step(|s, _, cx| {
                        s.option_select_answer((LINTER.into(), "severity".into()), Answer::Open, cx)
                    }),
                ],
            },
            Scene {
                name: "options-refused",
                data: || {
                    let f = FixturePluginsData::demo();
                    f.edit_scope(Scope::Project, |s| {
                        s.parse_error = Some(
                            "Expected double-quoted property name in JSON at position 87 (line 5 column 1)".into(),
                        );
                    });
                    f.set_option_reply(Some(Reply::Failed(
                        "/Users/demo/src/claudius/.claude/settings.json doesn't load (Expected double-quoted property name in JSON at position 87 (line 5 column 1)) \u{2014} fix it before Claudius can change plugins there. The file was not changed.".into(),
                    )));
                    f
                },
                height: 2800.,
                steps: vec![
                    page(|p| p.set_scope(Scope::Project)),
                    open_linter(),
                    page(|p| p.toggle_option(LINTER, "fix")),
                ],
            },
            Scene {
                name: "marketplaces",
                data: FixturePluginsData::demo,
                height: 2600.,
                steps: vec![
                    step(|s, w, cx| s.fill(Field::MarketRef, "someone/repo", w, cx)),
                    step(|s, w, cx| s.fill(Field::MarketName, "claude-plugins-official", w, cx)),
                ],
            },
            Scene {
                name: "marketplaces-select-open",
                data: FixturePluginsData::demo,
                height: 2600.,
                steps: vec![
                    step(|s, w, cx| s.fill(Field::MarketName, "my-market", w, cx)),
                    step(|s, _, cx| s.market_select_answer(Answer::Open, cx)),
                ],
            },
            Scene {
                name: "marketplaces-refused",
                data: || {
                    let f = FixturePluginsData::demo();
                    f.set_market_reply(Some(Reply::Failed(
                        "A marketplace named \"acme-tools\" already exists \u{2014} remove it first.".into(),
                    )));
                    f
                },
                height: 2600.,
                steps: vec![
                    step(|s, _, cx| s.market_select_answer(Answer::Pick(1), cx)),
                    step(|s, w, cx| s.fill(Field::MarketName, "acme-tools", w, cx)),
                    step(|s, w, cx| {
                        s.fill(Field::MarketRef, "https://acme.dev/marketplace.json", w, cx)
                    }),
                    page(PluginsPage::submit_marketplace),
                ],
            },
            Scene {
                name: "marketplaces-legacy",
                data: || {
                    let f = FixturePluginsData::demo();
                    f.edit_scope(Scope::Project, |s| {
                        s.extra_known_marketplaces = vec![
                            legacy_extra_view("acme/claude-plugins"),
                            legacy_extra_view("https://old.example/marketplace.json"),
                        ];
                        s.legacy_extra = true;
                        s.strict_known_marketplaces = vec![serde_json::json!({
                            "kind": "legacy", "label": "true", "headerKeys": [],
                            "hasHeadersHelper": false, "legacy": true
                        })];
                        s.parse_error = None;
                    });
                    f.set_market_reply(Some(Reply::Failed(
                        "/Users/demo/src/claudius/.claude/settings.json doesn't load (Expected double-quoted property name in JSON at position 87 (line 5 column 1)) \u{2014} fix it before Claudius can change plugins there. The file was not changed.".into(),
                    )));
                    f
                },
                height: 2500.,
                steps: vec![
                    page(|p| p.set_scope(Scope::Project)),
                    page(|p| p.remove_policy_marketplace(Policy::Strict, 0)),
                ],
            },
            Scene {
                name: "project",
                data: FixturePluginsData::demo,
                height: 2500.,
                steps: vec![page(|p| p.set_scope(Scope::Project))],
            },
            Scene {
                name: "toggle-refused",
                data: || {
                    let f = FixturePluginsData::demo();
                    f.edit_scope(Scope::Local, |s| {
                        s.parse_error = Some("Unexpected token } in JSON at position 41".into());
                    });
                    f.set_toggle_reply(Some(Reply::Failed(
                        "/Users/demo/src/claudius/.claude/settings.local.json doesn't load (Unexpected token } in JSON at position 41). The file was not changed.".into(),
                    )));
                    f
                },
                height: 2300.,
                steps: vec![
                    page(|p| p.set_scope(Scope::Local)),
                    page(|p| p.toggle("linter@acme-tools")),
                ],
            },
            Scene {
                name: "user-settings-invalid",
                data: || {
                    let f = FixturePluginsData::demo();
                    f.edit_scope(Scope::User, |s| {
                        s.enabled_plugins.clear();
                        s.parse_error =
                            Some("Expected property name or '}' in JSON at position 2".into());
                    });
                    f
                },
                height: 1300.,
                steps: vec![],
            },
            Scene {
                name: "sent",
                data: FixturePluginsData::demo,
                height: 1000.,
                steps: vec![
                    step(|s, w, cx| s.fill(Field::Ref, "dataviz", w, cx)),
                    step(|s, w, cx| s.fill(Field::Source, "acme/claude-plugins", w, cx)),
                    page(PluginsPage::submit_install),
                    page(|p| {
                        p.toggle_help();
                        Vec::new()
                    }),
                ],
            },
            Scene {
                name: "lint",
                data: FixturePluginsData::demo,
                height: 1000.,
                steps: vec![step(|s, w, cx| {
                    s.fill(Field::Ref, "frontend design@claude-plugins-official", w, cx)
                })],
            },
            Scene {
                name: "install-sending",
                data: || {
                    let f = FixturePluginsData::demo();
                    f.hold(Gate::Install);
                    f
                },
                height: 1300.,
                steps: vec![
                    step(|s, w, cx| s.fill(Field::Ref, "dataviz@claude-plugins-official", w, cx)),
                    page(PluginsPage::submit_install),
                    page(|p| p.install_from_catalog("dataviz@claude-plugins-official")),
                ],
            },
            Scene {
                name: "catalog-filtered",
                data: FixturePluginsData::demo,
                height: 1300.,
                steps: vec![
                    page(|p| {
                        p.pick_category(Some("development"));
                        Vec::new()
                    }),
                    step(|s, w, cx| s.fill(Field::Search, "review", w, cx)),
                ],
            },
            Scene {
                name: "no-session",
                data: || {
                    let f = FixturePluginsData::demo();
                    f.set_sessions(Some(Vec::new()));
                    f
                },
                height: 1800.,
                steps: vec![],
            },
            Scene {
                name: "empty",
                data: FixturePluginsData::empty,
                height: 1100.,
                steps: vec![],
            },
            Scene {
                name: "loading",
                data: || {
                    let f = FixturePluginsData::demo();
                    f.hold(Gate::List);
                    f.hold(Gate::Available);
                    f
                },
                height: 1100.,
                steps: vec![],
            },
            Scene {
                name: "error",
                data: || {
                    let f = FixturePluginsData::demo();
                    f.fail_list(Some("HTTP 400"));
                    f.set_installed_error(Some("reload_plugins timed out"));
                    f
                },
                height: 1100.,
                steps: vec![],
            },
            // U22j: the header's Refresh with its keyboard focus ring (the
            // accent's, inset), and Reload with the ring of an
            // accent-filled button (the foreground's).
            Scene {
                name: "focus-refresh",
                data: FixturePluginsData::demo,
                height: 300.,
                steps: vec![],
            },
            Scene {
                name: "focus-reload",
                data: FixturePluginsData::demo,
                height: 300.,
                steps: vec![],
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

    /// The scenes shot with the keyboard focus on a control (U22j), and how
    /// many Tabs each takes after the first stop.
    const FOCUS_SCENES: [(&str, usize); 2] = [("focus-refresh", 1), ("focus-reload", 2)];

    /// Moves the focus to the window's first tab stop, then presses Tab
    /// `tabs` times as the keyboard sends it (so the focus is a keyboard
    /// focus, and draws its ring).
    fn tab_to(
        cx: &mut HeadlessAppContext,
        handle: AnyWindowHandle,
        tabs: usize,
    ) -> anyhow::Result<()> {
        cx.update_window(handle, |_, window, cx| window.focus_next(cx))?;
        draw(cx, handle)?;
        for _ in 0..tabs {
            let keystroke = Keystroke::parse("tab")?;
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
            draw(cx, handle)?;
        }
        Ok(())
    }

    fn shoot(theme: ThemeName, scene: &Scene, out: &Path) -> anyhow::Result<PathBuf> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(theme, cx);
        });
        let data: Arc<dyn PluginsData> = Arc::new((scene.data)());
        let (handle, screen): (AnyWindowHandle, Entity<PluginsScreen>) = cx.update(|cx| {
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
                |_window, cx| cx.new(|cx| PluginsScreen::new(data, cx)),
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
        if let Some((_, tabs)) = FOCUS_SCENES.iter().find(|(name, _)| *name == scene.name) {
            tab_to(&mut cx, handle, *tabs)?;
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-plugins-{}.png", theme.id(), scene.name));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: plugins_shots <out-dir> [scene]"))?;
        std::fs::create_dir_all(&out)?;
        let only = std::env::args().nth(2);
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for scene in scenes() {
                if only.as_deref().is_some_and(|o| o != scene.name) {
                    continue;
                }
                let path = shoot(theme, &scene, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
