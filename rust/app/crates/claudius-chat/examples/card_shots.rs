//! Screenshots of the tool-call states U06b and U06d added, light and dark,
//! drawn offscreen by gpui's headless Metal renderer (as `transcript_shots`):
//! a rejected call next to one auto mode skipped, a running call at the
//! dimmest frame of its pulse, and a long-line result scrolled sideways.
//!
//! `cargo run -p claudius-chat --example card_shots -- <out-dir>` (from
//! rust/app) writes `<theme>-<scene>.png` at 2x. macOS only.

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
    use std::time::Duration;

    use claudius_chat::TranscriptView;
    use claudius_chat::cards::{CallStatus, Card};
    use claudius_chat::fixture::{DEMO_START_MS, EventLine, FixtureTranscripts};
    use claudius_chat::rows::{AssistantBlock, Row};
    use claudius_chat::script::Script;
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, Modifiers,
        PlatformInput, ScrollDelta, ScrollEvent, ScrollSource, TouchPhase, WindowBounds,
        WindowOptions, point, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
    use serde_json::json;

    const WIDTH: f32 = 900.;

    fn rejected(t: f64) -> Vec<EventLine> {
        let mut s = Script::new("rejected", t);
        s.ready().replay_done();
        s.user("Clean the build, then try the bench.");
        s.tool(
            "msg_1",
            "toolu_1",
            "Bash",
            json!({"command": "rm -rf target", "description": "Clean the build"}),
        );
        s.tool_result_with(
            "toolu_1",
            "The user doesn't want to proceed with this tool use. The tool use was rejected.",
            true,
            json!({"tool_result_meta": [{"id": "toolu_1", "non_execution_kind": "user-rejected"}]}),
        );
        s.tool(
            "msg_1",
            "toolu_2",
            "Bash",
            json!({"command": "cargo bench -p claudius-chat", "description": "Run the bench"}),
        );
        s.tool_result_with(
            "toolu_2",
            "Auto mode could not check this command, so it was not run.",
            true,
            json!({"tool_result_meta": [{"id": "toolu_2", "non_execution_kind": "automode-unavailable"}]}),
        );
        s.lines()
    }

    fn running(t: f64) -> Vec<EventLine> {
        let mut s = Script::new("running", t);
        s.ready().replay_done();
        s.user("Run every test.");
        s.running(true);
        s.tool(
            "msg_1",
            "toolu_1",
            "Bash",
            json!({"command": "cargo test --workspace", "description": "Run every test"}),
        );
        s.lines()
    }

    fn long(t: f64) -> Vec<EventLine> {
        let flags: String = (1..=24)
            .map(|i| format!(" --exact cards::tests::case_{i:02}"))
            .collect();
        let command = format!("cargo test -p claudius-chat --lib --{flags}");
        let result: String = (1..=24)
            .map(|i| format!("test cards::tests::case_{i:02} ... ok; "))
            .collect();
        let mut s = Script::new("long", t);
        s.ready().replay_done();
        s.user("Run the card cases.");
        s.tool(
            "msg_1",
            "toolu_1",
            "Bash",
            json!({"command": command, "description": "Run the card cases"}),
        );
        s.tool_result("toolu_1", result.trim_end(), false);
        s.lines()
    }

    fn source() -> Arc<FixtureTranscripts> {
        let src = FixtureTranscripts::new();
        let t = DEMO_START_MS;
        src.insert("rejected", &rejected(t));
        src.insert("running", &running(t));
        src.insert("long", &long(t));
        Arc::new(src)
    }

    fn open_all(view: &mut TranscriptView, cx: &mut gpui::Context<TranscriptView>) {
        let keys: Vec<String> = view
            .transcript()
            .rows
            .iter()
            .filter_map(|r| match r {
                Row::Assistant(a) => Some(a.blocks.iter().filter_map(|b| match b {
                    AssistantBlock::Tool(t) => Some(t.card.key().to_owned()),
                    _ => None,
                })),
                _ => None,
            })
            .flatten()
            .collect();
        for k in keys {
            view.toggle(k, cx);
        }
    }

    fn running_at_83s(view: &mut TranscriptView, cx: &mut gpui::Context<TranscriptView>) {
        let since = view.transcript().rows.iter().find_map(|r| match r {
            Row::Assistant(a) => a.blocks.iter().find_map(|b| match b {
                AssistantBlock::Tool(t) => match &t.card {
                    Card::Call(c) => match c.status {
                        CallStatus::Running { since, .. } => since,
                        _ => None,
                    },
                    _ => None,
                },
                _ => None,
            }),
            _ => None,
        });
        if let Some(since) = since {
            view.set_now(since + 83_000.0, cx);
        }
    }

    fn draw(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) -> anyhow::Result<()> {
        for _ in 0..6 {
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })?;
        }
        cx.run_until_parked();
        Ok(())
    }

    /// A sideways wheel down the card's column: whichever `<pre>` sits under
    /// a step scrolls (the transcript list itself only scrolls down).
    fn scroll_pres_sideways(
        cx: &mut HeadlessAppContext,
        handle: AnyWindowHandle,
        height: f32,
    ) -> anyhow::Result<()> {
        let mut y = 8.;
        while y < height {
            cx.update_window(handle, |_, window, cx| {
                window.dispatch_event(
                    PlatformInput::Scroll(ScrollEvent {
                        position: point(px(WIDTH / 2.), px(y)),
                        delta: ScrollDelta::Pixels(point(px(-40.), px(0.))),
                        modifiers: Modifiers::default(),
                        touch_phase: TouchPhase::Moved,
                        source: ScrollSource::Pointer,
                    }),
                    cx,
                );
            })?;
            y += 8.;
        }
        draw(cx, handle)
    }

    fn shoot(
        theme: ThemeName,
        scene: &str,
        src: &Arc<FixtureTranscripts>,
        out: &Path,
    ) -> anyhow::Result<PathBuf> {
        let (session, height) = match scene {
            "cards-rejected" => ("rejected", 760.),
            "cards-pulse" => ("running", 260.),
            _ => ("long", 420.),
        };
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(theme, cx);
        });
        let source: Arc<dyn claudius_chat::TranscriptSource> = src.clone();
        let (handle, view): (AnyWindowHandle, Entity<TranscriptView>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(WIDTH), px(height)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_, cx| {
                    cx.new(|cx| {
                        let mut v = TranscriptView::new(source, session, theme, cx);
                        v.set_now(DEMO_START_MS + 3_600_000.0, cx);
                        v
                    })
                },
            )
        })?;
        draw(&mut cx, handle)?;
        match scene {
            "cards-pulse" => {
                cx.update(|cx| view.update(cx, running_at_83s));
                draw(&mut cx, handle)?;
                // A second in, the 2 s pulse is at its dimmest (opacity .5).
                cx.advance_clock(Duration::from_millis(1000));
                draw(&mut cx, handle)?;
            }
            "cards-long-line" => {
                cx.update(|cx| view.update(cx, open_all));
                draw(&mut cx, handle)?;
                scroll_pres_sideways(&mut cx, handle, height)?;
            }
            _ => {
                cx.update(|cx| view.update(cx, open_all));
                draw(&mut cx, handle)?;
            }
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-{scene}.png", theme.id()));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: card_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        let src = source();
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for scene in ["cards-rejected", "cards-pulse", "cards-long-line"] {
                let path = shoot(theme, scene, &src, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
