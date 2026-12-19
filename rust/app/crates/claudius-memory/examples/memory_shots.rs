//! Screenshots of the Memory page (U13f) over the fixture, light and dark,
//! drawn offscreen by gpui's headless Metal renderer (no window on screen,
//! no Screen Recording grant): the project CLAUDE.md with a memory file
//! open, a dirty draft, the resolved view (and a segment with tabs and a
//! long path, U36c2s), the account side (and its note
//! in a 900 px window, U13f6), the AGENTS.md
//! fallback, the read-only notices and a refused save, the create forms
//! (and their errors, and the type select's list open, U37), a rule open,
//! the unparseable memory file (and a long one, at its top and turned by
//! the wheel to its end, U22k2d1a), the search, the delete confirm, the
//! empty, loading and error states, and Tab on the boxes that hold no
//! control (U22k2d1b).
//!
//! `cargo run -p claudius-memory --example memory_shots -- <out-dir>` (from
//! rust/app) writes `<theme>-memory-<scene>.png` at 2x. macOS only.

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
    use claudius_memory::MemoryData;
    use claudius_memory::data::{Kind, Reply};
    use claudius_memory::fixture::{
        DEMO_CWD, FixtureMemoryData, Gate, demo_route, missing, present,
    };
    use claudius_memory::page::{MemoryPage, Out, Section};
    use claudius_memory::types::{IaScope, MemoryType, RuleScope, Scope};
    use claudius_memory::view::{MemoryScreen, Slot, TypeSelect};
    use claudius_select::Answer;
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext,
        KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, PlatformInput, ScrollDelta, ScrollEvent,
        ScrollSource, TouchPhase, Window, WindowBounds, WindowOptions, point, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    type Step = Box<dyn Fn(&mut MemoryScreen, &mut Window, &mut Context<MemoryScreen>)>;

    struct Scene {
        name: &'static str,
        data: fn() -> FixtureMemoryData,
        steps: Vec<Step>,
    }

    fn step(
        f: impl Fn(&mut MemoryScreen, &mut Window, &mut Context<MemoryScreen>) + 'static,
    ) -> Step {
        Box::new(f)
    }

    fn page(f: impl Fn(&mut MemoryPage) -> Vec<Out> + Clone + 'static) -> Step {
        Box::new(move |s, _, cx| s.act(f.clone(), cx))
    }

    fn open(section: Section, name: &'static str) -> Step {
        page(move |p| p.select_file(section, name))
    }

    fn typed(slot: Slot, text: &'static str) -> Step {
        step(move |s, w, cx| s.type_into(slot, text, w, cx))
    }

    fn read_only() -> FixtureMemoryData {
        let f = FixtureMemoryData::demo();
        let mut scopes = f.scopes();
        for s in scopes.iter_mut() {
            if s.scope == Scope::Project || s.scope == Scope::ProjectClaude {
                s.read_only = true;
            }
        }
        f.set_scopes(scopes);
        f
    }

    /// The resolved view open, so Tab goes on past the CLAUDE.md bar (the
    /// editor is gpui-kit's `Textarea`, which keeps Tab).
    fn resolved_open() -> Step {
        page(|p| {
            p.toggle_resolved();
            Vec::new()
        })
    }

    /// The demo with `name` in auto memory, 80 lines long.
    fn long_file(name: &str, line: &str) -> FixtureMemoryData {
        let f = FixtureMemoryData::demo();
        let text: String = (1..=80).map(|i| format!("{line} {i}.\n")).collect();
        f.put_file(
            Kind::Auto,
            name,
            &text,
            claudius_memory::types::now_ms() - 120_000.0,
        );
        f
    }

    fn scenes() -> Vec<Scene> {
        vec![
            Scene {
                name: "overview",
                data: FixtureMemoryData::demo,
                steps: vec![
                    open(Section::Auto, "feedback_testing.md"),
                    open(Section::Rules, "style.md"),
                ],
            },
            Scene {
                name: "draft",
                data: FixtureMemoryData::demo,
                steps: vec![
                    typed(
                        Slot::ClaudeMd,
                        "# Claudius\n\nNext.js 16 + React 19 app that wraps the Claude Agent SDK.\n\n## Commands\n\n- `bun run dev` \u{2014} dev server on :3000\n- `bun run lint` \u{2014} ESLint\n- `bun run test:e2e` \u{2014} Playwright\n\n@docs/style.md\n",
                    ),
                    open(Section::Auto, "MEMORY.md"),
                ],
            },
            Scene {
                name: "resolved",
                data: FixtureMemoryData::demo,
                steps: vec![page(|p| {
                    p.toggle_resolved();
                    Vec::new()
                })],
            },
            Scene {
                name: "resolved-tabs",
                data: || {
                    let f = FixtureMemoryData::demo();
                    let mut scopes = f.scopes();
                    scopes[0] = present(
                        Scope::User,
                        "# Me\n\nBuild with:\n\tmake build\t# the app\n\tmake test\t# then its tests\n        (eight spaces)\n\nLogs: /Users/me/Library/Logs/claudius/node_modules/some_package/dist/node_modules/some_package/dist/index.js\n",
                    );
                    f.set_scopes(scopes);
                    f
                },
                steps: vec![page(|p| {
                    p.toggle_resolved();
                    Vec::new()
                })],
            },
            Scene {
                name: "account",
                data: FixtureMemoryData::demo,
                steps: vec![
                    page(|p| p.set_ia_scope(IaScope::Account)),
                    open(Section::Rules, "tone.md"),
                ],
            },
            Scene {
                name: "agents-fallback",
                data: || {
                    let f = FixtureMemoryData::demo();
                    let mut scopes = f.scopes();
                    scopes[1] = claudius_memory::types::ScopeFile {
                        path: Some(format!("{DEMO_CWD}/AGENTS.md")),
                        using_agents_fallback: true,
                        ..present(Scope::Project, "# Agents\n\nRead the README first.\n")
                    };
                    f.set_scopes(scopes);
                    f
                },
                steps: vec![],
            },
            Scene {
                name: "read-only",
                data: read_only,
                steps: vec![],
            },
            Scene {
                name: "read-only-folder",
                data: read_only,
                steps: vec![page(|p| {
                    p.select_scope(Scope::ProjectClaude);
                    Vec::new()
                })],
            },
            Scene {
                name: "save-error",
                data: || {
                    let f = read_only();
                    f.set_save_reply(Some(Reply::Failed {
                        status: 500,
                        error: format!(
                            "Couldn't save {DEMO_CWD}/CLAUDE.md: EACCES (permission denied)"
                        ),
                    }));
                    f
                },
                steps: vec![
                    typed(Slot::ClaudeMd, "# Claudius\n\nEdited.\n"),
                    page(MemoryPage::save_claude_md),
                ],
            },
            Scene {
                name: "create-memory",
                data: FixtureMemoryData::demo,
                steps: vec![
                    page(|p| {
                        p.toggle_create(Section::Auto);
                        p.set_create_type(MemoryType::Feedback);
                        Vec::new()
                    }),
                    typed(Slot::AutoName, "Code review style"),
                    typed(Slot::AutoDescription, "Prefer inline suggestions"),
                ],
            },
            // The create form's type list, open.
            Scene {
                name: "create-memory-type-list",
                data: FixtureMemoryData::demo,
                steps: vec![
                    page(|p| {
                        p.toggle_create(Section::Auto);
                        p.set_create_type(MemoryType::Feedback);
                        Vec::new()
                    }),
                    typed(Slot::AutoName, "Code review style"),
                    step(|s, _, cx| s.select_answer(TypeSelect::Create, Answer::Open, cx)),
                ],
            },
            Scene {
                name: "create-memory-error",
                data: || {
                    let f = FixtureMemoryData::demo();
                    f.set_create_reply(Some(Reply::Failed {
                        status: 409,
                        error: "file already exists".into(),
                    }));
                    f
                },
                steps: vec![
                    page(|p| {
                        p.toggle_create(Section::Auto);
                        Vec::new()
                    }),
                    typed(Slot::AutoName, "role"),
                    typed(Slot::AutoDescription, "senior engineer"),
                    page(|p| p.submit_create(Section::Auto)),
                ],
            },
            Scene {
                name: "create-rule",
                data: FixtureMemoryData::demo,
                steps: vec![
                    page(|p| {
                        p.toggle_create(Section::Rules);
                        Vec::new()
                    }),
                    typed(Slot::RulesFilename, "bad name"),
                ],
            },
            Scene {
                name: "unparseable",
                data: || {
                    let f = FixtureMemoryData::demo();
                    f.put_file(
                        Kind::Auto,
                        "notes.md",
                        "Just some notes without frontmatter.\n",
                        claudius_memory::types::now_ms() - 120_000.0,
                    );
                    f
                },
                steps: vec![open(Section::Auto, "notes.md")],
            },
            // A long file without frontmatter: its raw view (U22k2d1a).
            Scene {
                name: "unparseable-long",
                data: || {
                    let f = FixtureMemoryData::demo();
                    let raw: String = (1..=80)
                        .map(|i| format!("Raw line {i} of a long note without frontmatter.\n"))
                        .collect();
                    f.put_file(
                        Kind::Auto,
                        "notes.md",
                        &raw,
                        claudius_memory::types::now_ms() - 120_000.0,
                    );
                    f
                },
                steps: vec![open(Section::Auto, "notes.md")],
            },
            // Boxes that hold no control and overflow: Tab stops (U22k2d1b).
            Scene {
                name: "resolved-long",
                data: || {
                    let f = FixtureMemoryData::demo();
                    let mut scopes = f.scopes();
                    let text: String = (1..=80).map(|i| format!("Rule {i}.\n")).collect();
                    scopes[0] = present(Scope::User, &text);
                    f.set_scopes(scopes);
                    f
                },
                steps: vec![resolved_open()],
            },
            Scene {
                name: "unparseable-long-resolved",
                data: || long_file("notes.md", "Raw line of a long note without frontmatter"),
                steps: vec![resolved_open(), open(Section::Auto, "notes.md")],
            },
            Scene {
                name: "memory-md-long",
                data: || long_file("MEMORY.md", "- [Note](note.md) \u{2014} line"),
                steps: vec![resolved_open(), open(Section::Auto, "MEMORY.md")],
            },
            Scene {
                name: "edit-dirty",
                data: FixtureMemoryData::demo,
                steps: vec![
                    open(Section::Auto, "user_role.md"),
                    page(|p| {
                        p.set_edit_type(MemoryType::Reference);
                        Vec::new()
                    }),
                    typed(
                        Slot::AutoEditBody,
                        "Works mostly on the Rust port and the GPUI app.\n",
                    ),
                    open(Section::Rules, "testing.md"),
                    typed(
                        Slot::RulesEditBody,
                        "# Testing\n\nEvery route gets a Playwright spec.\nAnd a Rust parity test.\n",
                    ),
                ],
            },
            Scene {
                name: "search",
                data: FixtureMemoryData::demo,
                steps: vec![step(|s, w, cx| s.search("test", w, cx))],
            },
            Scene {
                name: "search-none",
                data: FixtureMemoryData::demo,
                steps: vec![step(|s, w, cx| s.search("kubernetes", w, cx))],
            },
            Scene {
                name: "confirm",
                data: FixtureMemoryData::demo,
                steps: vec![
                    open(Section::Rules, "style.md"),
                    page(|p| {
                        p.ask_delete(Section::Rules);
                        Vec::new()
                    }),
                ],
            },
            Scene {
                name: "empty",
                data: FixtureMemoryData::empty,
                steps: vec![],
            },
            Scene {
                name: "loading",
                data: || {
                    let f = FixtureMemoryData::demo();
                    f.hold(Gate::ClaudeMd);
                    f.hold(Gate::List);
                    f
                },
                steps: vec![],
            },
            Scene {
                name: "error",
                data: || {
                    let f = FixtureMemoryData::demo();
                    f.fail_claude_md(Some("HTTP 400"));
                    f.fail_list(Some("HTTP 400"));
                    f
                },
                steps: vec![],
            },
            Scene {
                name: "user-scope-missing",
                data: || {
                    let f = FixtureMemoryData::demo();
                    let mut scopes = f.scopes();
                    scopes[0] = missing(Scope::User);
                    f.set_scopes(scopes);
                    f.put_file(
                        Kind::Rules(RuleScope::User),
                        "commits.md",
                        "Conventional commits.\n",
                        0.0,
                    );
                    f
                },
                steps: vec![page(|p| {
                    let outs = p.set_ia_scope(IaScope::Account);
                    p.toggle_resolved();
                    outs
                })],
            },
        ]
    }

    /// The keyboard-focus shots (U22j): the name, the scene it is shot
    /// over, and how many Tabs from the top of the page.
    const FOCUS: [(&str, &str, usize); 7] = [
        // The Project (.claude) tab of the CLAUDE.md bar.
        ("focus-tab", "overview", 6),
        // The CLAUDE.md Save, enabled: the ring is the foreground's, on the accent button.
        ("focus-save", "draft", 9),
        // The auto-memory section's `+`, over the resolved view (the editor
        // is gpui-kit's `Textarea`, which keeps Tab).
        ("focus-add", "resolved", 9),
        // The first auto-memory row.
        ("focus-row", "resolved", 10),
        // The boxes that hold no control (U22k2d1b): the long resolved
        // view after its toggle, the long raw file after the five rows,
        // MEMORY.md's pane after the four.
        ("focus-resolved", "resolved-long", 9),
        ("focus-raw", "unparseable-long-resolved", 15),
        ("focus-memory-md", "memory-md-long", 14),
    ];

    /// The wheel shots (U22k2d1a): the name, the scene it is shot over,
    /// where the wheel turns (in the 1280x760 window) and by how much.
    const WHEEL: [(&str, &str, (f32, f32), f32); 1] = [
        // The long raw file turned to its end: the middle of the auto-memory
        // pane, under the banner (the pane spans x 656..896).
        (
            "unparseable-long-end",
            "unparseable-long",
            (776., 420.),
            -4000.,
        ),
    ];

    /// The narrow shots (U13f6): the name, the scene it is shot over and
    /// the window's width.
    const NARROW: [(&str, &str, f32); 1] = [
        // The account note in a 900 px window: the auto-memory section at
        // its 300 px least width, the note's first line wrapped, centered.
        ("account-narrow", "account", 900.),
    ];

    /// What a shot does after its scene's steps.
    #[derive(Clone, Copy)]
    enum Then {
        Nothing,
        /// Tab to the page's `n`-th tab stop.
        Tab(&'static str, usize),
        /// A wheel turn of `dy` px at the point.
        Wheel(&'static str, (f32, f32), f32),
        /// Nothing, in a window this wide.
        Width(&'static str, f32),
    }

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

    fn shoot(theme: ThemeName, scene: &Scene, then: Then, out: &Path) -> anyhow::Result<PathBuf> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(theme, cx);
        });
        let data: Arc<dyn MemoryData> = Arc::new((scene.data)());
        let width = match then {
            Then::Width(_, width) => width,
            _ => 1280.,
        };
        let (handle, screen): (AnyWindowHandle, Entity<MemoryScreen>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(width), px(760.)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_window, cx| cx.new(|cx| MemoryScreen::new(data, cx)),
            )
        })?;
        cx.update(|cx| screen.update(cx, |s, cx| s.sync(Some(demo_route()), theme, cx)));
        draw(&mut cx, handle)?;
        for f in &scene.steps {
            cx.update_window(handle, |_, window, cx| {
                screen.update(cx, |s, cx| f(s, window, cx))
            })?;
            draw(&mut cx, handle)?;
        }
        let name = match then {
            Then::Nothing => scene.name,
            Then::Width(name, _) => name,
            Then::Tab(name, tabs) => {
                tab_to(&mut cx, handle, tabs)?;
                name
            }
            Then::Wheel(name, (x, y), dy) => {
                cx.update_window(handle, |_, window, cx| {
                    window.dispatch_event(
                        PlatformInput::Scroll(ScrollEvent {
                            position: point(px(x), px(y)),
                            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                            modifiers: Modifiers::none(),
                            touch_phase: TouchPhase::Moved,
                            source: ScrollSource::Pointer,
                        }),
                        cx,
                    );
                })?;
                draw(&mut cx, handle)?;
                name
            }
        };
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-memory-{name}.png", theme.id()));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: memory_shots <out-dir> [scene…]"))?;
        let only: Vec<String> = std::env::args().skip(2).collect();
        std::fs::create_dir_all(&out)?;
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for scene in scenes() {
                if !only.is_empty() && !only.iter().any(|o| o == scene.name) {
                    continue;
                }
                let path = shoot(theme, &scene, Then::Nothing, &out)?;
                println!("{}", path.display());
            }
            let focus = FOCUS
                .iter()
                .map(|&(name, base, tabs)| (base, Then::Tab(name, tabs)));
            let wheel = WHEEL
                .iter()
                .map(|&(name, base, at, dy)| (base, Then::Wheel(name, at, dy)));
            let narrow = NARROW
                .iter()
                .map(|&(name, base, width)| (base, Then::Width(name, width)));
            for (base, then) in focus.chain(wheel).chain(narrow) {
                let name = match then {
                    Then::Tab(name, _) | Then::Wheel(name, _, _) | Then::Width(name, _) => name,
                    Then::Nothing => base,
                };
                if !only.is_empty() && !only.iter().any(|o| o == name) {
                    continue;
                }
                let scene = scenes()
                    .into_iter()
                    .find(|s| s.name == base)
                    .expect("the shot's scene");
                let path = shoot(theme, &scene, then, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
