//! Screenshots of the Schedule page (U14c) over the fixture, light and
//! dark, drawn offscreen by gpui's headless Metal renderer (no window on
//! screen, no Screen Recording grant): the jobs with a finished run open,
//! a job with its skip banner and a live run streaming, the new-job form
//! (a preset, an effort, a bad cron), the delete confirm, the empty,
//! loading and error states, (U14c2) a short window whose aside has
//! scrolled the "Durable jobs" header to its sticky place at the top, and
//! (U36c2a) a loop whose long prompt is clamped to two lines.
//!
//! `cargo run -p claudius-schedule --example schedule_shots -- <out-dir>`
//! (from rust/app) writes `<theme>-schedule-<scene>.png` at 2x. macOS
//! only.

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
    use claudius_schedule::ScheduleData;
    use claudius_schedule::fixture::{DEMO_NOW, DEMO_WORKSPACE, FixtureScheduleData, Gate};
    use claudius_schedule::page::{FieldId, SchedulePage};
    use claudius_schedule::view::{Field, ScheduleScreen};
    use claudius_select::Answer;
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext,
        KeyDownEvent, KeyUpEvent, Keystroke, PlatformInput, Window, WindowBounds, WindowOptions,
        point, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    type Step = Box<dyn Fn(&mut ScheduleScreen, &mut Window, &mut Context<ScheduleScreen>)>;

    struct Scene {
        name: &'static str,
        data: fn() -> FixtureScheduleData,
        steps: Vec<Step>,
        /// Pushed on the run streams after the steps.
        push: Vec<&'static str>,
    }

    fn step(
        f: impl Fn(&mut ScheduleScreen, &mut Window, &mut Context<ScheduleScreen>) + 'static,
    ) -> Step {
        Box::new(f)
    }

    fn page(
        f: impl Fn(&mut SchedulePage) -> Vec<claudius_schedule::page::Out> + Clone + 'static,
    ) -> Step {
        Box::new(move |s, _, cx| s.act(f.clone(), cx))
    }

    fn scenes() -> Vec<Scene> {
        vec![
            Scene {
                name: "jobs",
                data: FixtureScheduleData::demo,
                steps: vec![page(|p| p.select_run("run-d3"))],
                push: vec![],
            },
            Scene {
                name: "live-run",
                data: FixtureScheduleData::demo,
                steps: vec![
                    page(|p| p.select("job-deps")),
                    page(|p| p.select_run("run-p2")),
                ],
                push: vec![
                    r#"{"type":"ready","sessionId":"9b1e0c44-3a2f-4d8e-b6c1-7f0a2d5e8c93"}"#,
                    r#"{"type":"tool_use","name":"Bash","input":{"command":"npm audit --json"}}"#,
                    r#"{"type":"text","text":"2 moderate advisories in transitive deps."}"#,
                ],
            },
            Scene {
                name: "form",
                data: FixtureScheduleData::demo,
                steps: vec![
                    page(|p| p.toggle_new()),
                    step(|s, w, cx| {
                        s.fill(Field::Name, "Standup notes", w, cx);
                        s.fill(Field::Cron, "0 9 * * 1-5", w, cx);
                        s.fill(
                            Field::Prompt,
                            "Write today's standup from yesterday's commits.",
                            w,
                            cx,
                        );
                        s.fill(Field::Cwd, "/Users/demo/src/claudius", w, cx);
                        s.act(
                            |p| {
                                p.set_field(FieldId::Effort, "high");
                                Vec::new()
                            },
                            cx,
                        );
                    }),
                ],
                push: vec![],
            },
            Scene {
                name: "form-effort-list",
                data: FixtureScheduleData::demo,
                steps: vec![
                    page(|p| p.toggle_new()),
                    step(|s, w, cx| {
                        s.fill(Field::Name, "Standup notes", w, cx);
                        s.fill(Field::Model, "claude-opus-4-6", w, cx);
                        s.act(
                            |p| {
                                p.set_field(FieldId::Effort, "high");
                                Vec::new()
                            },
                            cx,
                        );
                        s.effort_answer(Answer::Open, cx);
                    }),
                ],
                push: vec![],
            },
            Scene {
                name: "form-bad-cron",
                data: FixtureScheduleData::demo,
                steps: vec![
                    page(|p| p.toggle_new()),
                    step(|s, w, cx| {
                        s.fill(Field::Name, "Every second", w, cx);
                        s.fill(Field::Cron, "* * * * * *", w, cx);
                    }),
                ],
                push: vec![],
            },
            Scene {
                name: "saving",
                data: || {
                    let f = FixtureScheduleData::empty();
                    f.hold(Gate::Create);
                    f
                },
                steps: vec![
                    page(|p| p.toggle_new()),
                    step(|s, w, cx| {
                        s.fill(Field::Name, "Nightly tests", w, cx);
                        s.fill(Field::Prompt, "/test", w, cx);
                        s.submit(cx);
                    }),
                ],
                push: vec![],
            },
            Scene {
                name: "discard",
                data: FixtureScheduleData::demo,
                steps: vec![
                    page(|p| p.toggle_new()),
                    step(|s, w, cx| s.fill(Field::Name, "half typed", w, cx)),
                    page(|p| p.toggle_new()),
                ],
                push: vec![],
            },
            Scene {
                name: "confirm-delete",
                data: FixtureScheduleData::demo,
                steps: vec![page(|p| p.ask_delete())],
                push: vec![],
            },
            Scene {
                name: "sticky",
                data: FixtureScheduleData::demo,
                steps: vec![
                    page(|p| p.select("job-deps")),
                    // 20 px past the header's place (under the loops).
                    step(|s, _, cx| {
                        let scroll = s.aside_scroll().clone();
                        let loops = scroll.bounds_for_item(0).map_or(px(0.), |b| b.size.height);
                        scroll.set_offset(point(px(0.), -(loops + px(20.))));
                        cx.notify();
                    }),
                ],
                push: vec![],
            },
            // U36c2a: the first loop's prompt runs past two lines
            // (`line-clamp-2`, page.tsx:1002): Chromium's second line,
            // "…with a shor…" (the Schedule case of
            // claudius-gpui-theme's `clamp_golden.json`).
            Scene {
                name: "long-loop-prompt",
                data: || {
                    let f = FixtureScheduleData::demo();
                    f.set_loops(vec![
                        serde_json::json!({"kind": "cron", "id": "c7f2", "toolUseId": "toolu_1",
                            "cron": "*/10 * * * *", "humanSchedule": "Every 10 minutes",
                            "delaySeconds": null,
                            "prompt": "Check CI on the open PR, rerun the flaky e2e jobs, fix whatever broke, push the fix and report back with a short summary of every change.\nThen stop.",
                            "recurring": true, "durable": false, "startedAt": DEMO_NOW - 2_520_000.0,
                            "cancelled": false, "sessionId": "5f0c2a7e-91b4-4d0e-8a3c-2e6f1d9b7c40",
                            "sessionTitle": "Fix the flaky e2e"}),
                        serde_json::json!({"kind": "wakeup", "id": "toolu_3", "toolUseId": "toolu_3",
                            "cron": null, "humanSchedule": null, "delaySeconds": 1200,
                            "prompt": "Poll the queue", "recurring": false, "durable": false,
                            "startedAt": DEMO_NOW - 180_000.0, "cancelled": false,
                            "sessionId": "a41d9c02-77e3-4b8f-9d10-3c5e8f2a6b11",
                            "sessionTitle": "Release watch"}),
                    ]);
                    f
                },
                steps: vec![],
                push: vec![],
            },
            Scene {
                name: "empty",
                data: FixtureScheduleData::empty,
                steps: vec![],
                push: vec![],
            },
            Scene {
                name: "loading",
                data: || {
                    let f = FixtureScheduleData::demo();
                    f.hold(Gate::Jobs);
                    f
                },
                steps: vec![],
                push: vec![],
            },
            Scene {
                name: "error",
                data: || {
                    let f = FixtureScheduleData::demo();
                    f.fail_jobs(Some("HTTP 500"));
                    f.fail_loops(Some("HTTP 502"));
                    f
                },
                steps: vec![],
                push: vec![],
            },
        ]
    }

    /// The keyboard-focus shot (U22i2): the name, the scene it is shot over,
    /// and how many Tabs from the top of the page.
    const FOCUS: [(&str, &str, usize); 1] = [
        // The header's New job button: accent fill, so the ring is the
        // foreground's.
        ("focus-new-job", "jobs", 3),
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
        let fixture = (scene.data)();
        let data: Arc<dyn ScheduleData> = Arc::new(fixture.clone());
        let (handle, screen): (AnyWindowHandle, Entity<ScheduleScreen>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        // The sticky scene's aside must scroll.
                        size: size(
                            px(1280.),
                            px(if scene.name == "sticky" { 200. } else { 800. }),
                        ),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_window, cx| {
                    cx.new(|cx| {
                        let mut s = ScheduleScreen::new(data, cx);
                        s.set_clock(Arc::new(|| DEMO_NOW));
                        s
                    })
                },
            )
        })?;
        cx.update(|cx| screen.update(cx, |s, cx| s.sync(Some(DEMO_WORKSPACE), theme, cx)));
        draw(&mut cx, handle)?;
        for f in &scene.steps {
            cx.update_window(handle, |_, window, cx| {
                screen.update(cx, |s, cx| f(s, window, cx))
            })?;
            draw(&mut cx, handle)?;
        }
        for msg in &scene.push {
            fixture.push(msg);
            draw(&mut cx, handle)?;
        }
        if let Some((_, tabs)) = focus {
            tab_to(&mut cx, handle, tabs)?;
        }
        let image = cx.capture_screenshot(handle)?;
        let name = focus.map_or(scene.name, |(name, _)| name);
        let path = out.join(format!("{}-schedule-{name}.png", theme.id()));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: schedule_shots <out-dir>"))?;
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
