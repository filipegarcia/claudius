//! Screenshots of the rail's output viewer (U28a, `BashViewer.tsx`) over a
//! fixture chat, light and dark, drawn offscreen by gpui's headless Metal
//! renderer (no window on screen, no Screen Recording grant): a running
//! shell with its id and polled output, a long output opened at its
//! bottom after "Copy output", and a killed shell with nothing captured.
//!
//! `cargo run -p claudius-panels --example bash_viewer_shots -- <out-dir>
//! [scene]` (from rust/app) writes `<theme>-bash-viewer-<scene>.png` at
//! 2x. macOS only.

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

    use claudius_client::types::{BackgroundBash, DisplayMessage};
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use claudius_panels::BashViewerView;
    use claudius_status::{FixtureStatus, StatusTarget};
    use claudius_theme::Theme as Tokens;
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, IntoElement,
        ParentElement as _, Render, Styled as _, Window, WindowBounds, WindowOptions, div, px,
        size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
    use serde_json::{Value, json};

    /// The fixture's clock: the shell started 2m 14s before.
    const T0: f64 = 1_795_683_600_000.0;

    struct Scene {
        name: &'static str,
        chat: fn() -> Arc<FixtureStatus>,
        killed: bool,
        copy: bool,
    }

    fn shell(killed: bool) -> BackgroundBash {
        BackgroundBash {
            tool_use_id: "toolu_bg".into(),
            bash_id: (!killed).then(|| "bash_7".into()),
            command: "npm run dev -- --port 3000 --hostname 127.0.0.1 --experimental-https --turbo"
                .into(),
            started_at: T0 - 134_000.,
            killed: killed.then_some(true),
            timed_out_after_ms: None,
            ends_with_agent_final_response: None,
        }
    }

    fn call(id: &str, name: &str, input: Value, result: &str) -> Arc<DisplayMessage> {
        Arc::new(
            serde_json::from_value(json!({
                "uuid": format!("m-{id}"),
                "role": "assistant",
                "blocks": [{"kind": "tool_use", "id": id, "name": name, "input": input,
                    "result": {"content": result}}]
            }))
            .expect("a DisplayMessage"),
        )
    }

    fn running() -> Arc<FixtureStatus> {
        let chat = FixtureStatus::new("s1");
        chat.update(|s| {
            s.background_bashes.insert("toolu_bg".into(), shell(false));
            s.messages = vec![
                call(
                    "toolu_bg",
                    "Bash",
                    json!({"command": "npm run dev", "run_in_background": true}),
                    "Command running in background (bash_id: bash_7)",
                ),
                call(
                    "toolu_p1",
                    "BashOutput",
                    json!({"bash_id": "bash_7"}),
                    "> claudius@0.9.0 dev\n> next dev --port 3000\n\n   \u{25b2} Next.js 16.0.0 (Turbopack)\n   - Local:        https://127.0.0.1:3000\n   - Network:      https://192.168.1.20:3000\n\n \u{2713} Starting...\n \u{2713} Ready in 1873ms",
                ),
                call(
                    "toolu_p2",
                    "BashOutput",
                    json!({"bash_id": "bash_7"}),
                    " \u{25cb} Compiling / ...\n \u{2713} Compiled / in 2.4s\n GET / 200 in 2611ms\n GET /api/sessions 200 in 41ms",
                ),
            ];
        });
        chat
    }

    fn long() -> Arc<FixtureStatus> {
        let chat = running();
        let lines: Vec<String> = (1..=120)
            .map(|i| format!(" GET /api/sessions/{i:04}/stream 200 in {}ms", 10 + i % 37))
            .collect();
        chat.update(|s| {
            s.messages.push(call(
                "toolu_p3",
                "BashOutput",
                json!({"bash_id": "bash_7"}),
                &lines.join("\n"),
            ));
        });
        chat
    }

    fn killed() -> Arc<FixtureStatus> {
        let chat = FixtureStatus::new("s1");
        chat.update(|s| {
            s.background_bashes.insert("toolu_bg".into(), shell(true));
        });
        chat
    }

    fn scenes() -> Vec<Scene> {
        vec![
            Scene {
                name: "running",
                chat: running,
                killed: false,
                copy: false,
            },
            Scene {
                name: "long-copied",
                chat: long,
                killed: false,
                copy: true,
            },
            Scene {
                name: "killed-empty",
                chat: killed,
                killed: true,
                copy: false,
            },
        ]
    }

    /// The page under the viewer.
    struct Host {
        theme: ThemeName,
        viewer: Option<Entity<BashViewerView>>,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let p = Tokens::of(self.theme).palette;
            div()
                .size_full()
                .relative()
                .bg(claudius_gpui_theme::hsla(p.background))
                .children(self.viewer.clone())
        }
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
        let (handle, host): (AnyWindowHandle, Entity<Host>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(1000.), px(760.)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_window, cx| {
                    cx.new(|_| Host {
                        theme,
                        viewer: None,
                    })
                },
            )
        })?;
        draw(&mut cx, handle)?;
        let target: Arc<dyn StatusTarget> = (scene.chat)();
        let opened = shell(scene.killed);
        let copy = scene.copy;
        cx.update(|cx| {
            host.update(cx, |h, cx| {
                let v = cx.new(|cx| {
                    let mut v = BashViewerView::new(target, opened, theme, cx);
                    v.set_now(T0, cx);
                    if copy {
                        v.copy(cx);
                    }
                    v
                });
                h.viewer = Some(v);
                cx.notify();
            })
        });
        draw(&mut cx, handle)?;
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-bash-viewer-{}.png", theme.id(), scene.name));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: bash_viewer_shots <out-dir> [scene]"))?;
        std::fs::create_dir_all(&out)?;
        let only = std::env::args().nth(2);
        for theme in [ThemeName::Dark, ThemeName::Light] {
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
