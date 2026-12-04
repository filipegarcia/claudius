//! Screenshots of the chat route's notice panels (U04m) and the session
//! cost cap's banner (U07g) over the engine in this process, light and
//! dark, drawn offscreen by gpui's headless Metal renderer.
//!
//! A throwaway world (a temporary HOME and config dir, the fake CLI
//! `claudius-fake-claude`; never `~/.claude` or the real `claude`): a
//! project whose session gets four notices as the hook raises them (a
//! fast-mode cooldown, a `/model` switch with its unrecognized-model
//! warning, a cleared advisor, a refused mode change), and one project per
//! theme with a $0.50 session cap whose session spends $0.75 in a turn.
//!
//! `cargo run -p claudius-app --example notices_shots -- <out-dir>` (from
//! rust/app) writes `<theme>-notices-{panels,cap}.png` at 2x. macOS only.

#[cfg(target_os = "macos")]
#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[cfg(target_os = "macos")]
#[path = "../tests/support/world.rs"]
mod world;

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
    use std::time::{Duration, Instant};

    use claudius_app::chat::LiveChat;
    use claudius_app::data::ShellData;
    use claudius_app::shell::{Appearance, Shell};
    use claudius_app::store::LocalStore;
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use claudius_transport::Request;
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, WindowBounds,
        WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
    use serde_json::json;

    use super::test_bins;
    use super::world::{World, world};

    const LIMIT: Duration = Duration::from_secs(60);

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

    fn wait<T>(
        cx: &mut HeadlessAppContext,
        handle: AnyWindowHandle,
        shell: &Entity<Shell>,
        what: &str,
        f: impl Fn(&Shell, &gpui::App) -> Option<T>,
    ) -> anyhow::Result<T> {
        let t0 = Instant::now();
        loop {
            draw(cx, handle)?;
            if let Some(v) = cx.update(|cx| f(shell.read(cx), cx)) {
                return Ok(v);
            }
            anyhow::ensure!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    /// The mounted chat once it is in `ws`, bound, booted, replayed and
    /// idle.
    fn mounted(s: &Shell, ws: &str) -> Option<(LiveChat, String)> {
        let chat = s.live_chat()?;
        let st = chat.state();
        let id = st.session_id.clone().filter(|id| !id.is_empty())?;
        (chat.workspace_id() == ws && st.ready && !st.replaying && !st.pending)
            .then(|| (chat.clone(), id))
    }

    /// Selects `ws` until its chat is mounted, booted and idle (the shell
    /// opens on the workspace the server last had active, and drops a
    /// selection made before its list loads).
    fn enter(
        cx: &mut HeadlessAppContext,
        handle: AnyWindowHandle,
        shell: &Entity<Shell>,
        ws: &str,
    ) -> anyhow::Result<(LiveChat, String)> {
        let t0 = Instant::now();
        loop {
            cx.update(|cx| {
                shell.update(cx, |s, cx| {
                    if s.live_chat().is_none_or(|c| c.workspace_id() != ws) {
                        s.update_state(cx, |st| st.select_workspace(ws));
                    }
                })
            });
            draw(cx, handle)?;
            if let Some(m) = cx.update(|cx| mounted(shell.read(cx), ws)) {
                return Ok(m);
            }
            anyhow::ensure!(t0.elapsed() < LIMIT, "timed out waiting for {ws}'s session");
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    fn save(
        cx: &mut HeadlessAppContext,
        handle: AnyWindowHandle,
        out: &Path,
        theme: ThemeName,
        scene: &str,
    ) -> anyhow::Result<()> {
        draw(cx, handle)?;
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-notices-{scene}.png", theme.id()));
        image.save(&path)?;
        println!("{}", path.display());
        Ok(())
    }

    fn shoot(w: &World, theme: ThemeName, cap_ws: &str, out: &Path) -> anyhow::Result<()> {
        let ws = w.workspaces[0].id.clone();
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| claudius_app::init(theme, cx));
        let data: Arc<dyn ShellData> = w.data.clone();
        let (handle, shell): (AnyWindowHandle, Entity<Shell>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(1280.), px(800.)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    cx.new(|cx| {
                        Shell::with_store(
                            data,
                            Appearance::Fixed(theme),
                            LocalStore::in_memory(),
                            window,
                            cx,
                        )
                    })
                },
            )
        })?;
        let (chat, sid) = enter(&mut cx, handle, &shell, &ws)?;
        w.input(&ws, &sid, "Switch this session to the gateway model");
        wait(&mut cx, handle, &shell, "the turn's end", |s, _| {
            let st = s.live_chat()?.state();
            (!st.pending && format!("{:?}", st.messages).contains("echo:Switch")).then_some(())
        })?;

        // ── four notices, as the hook raises them.
        chat.act(|s, _| {
            s.fast_mode_notice = json!({"uuid": "n1", "kind": "cooldown", "reason": "pending"});
            s.chat_command_model_notice = json!({
                "uuid": "n2", "model": "claude-gateway-x-20261101", "reason": "chat_command",
                "unrecognizedModelWarning": "Claude Code doesn't recognize the model \"claude-gateway-x-20261101\", so it assumes a context window of 200K tokens. Update Claudius, or set the window."
            });
            s.advisor_disabled_notice = json!({"uuid": "n3", "previousAdvisor": "claude-opus-4-8",
                                               "newModel": "claude-gateway-x-20261101"});
            s.mode_change_refused_notice = json!({"uuid": "n4", "requested": "bypassPermissions",
                "mode": "default", "reason": "bypassPermissions is disabled by managed settings"});
            Vec::new()
        });
        wait(&mut cx, handle, &shell, "the panels", |s, _| {
            let st = s.live_chat()?.state();
            (!st.mode_change_refused_notice.is_null()).then_some(())
        })?;
        save(&mut cx, handle, out, theme, "panels")?;
        chat.act(|s, _| {
            s.fast_mode_notice = serde_json::Value::Null;
            s.chat_command_model_notice = serde_json::Value::Null;
            s.advisor_disabled_notice = serde_json::Value::Null;
            s.mode_change_refused_notice = serde_json::Value::Null;
            Vec::new()
        });

        // ── the cap: a $0.75 turn under a $0.50 session cap.
        let (_, sid) = enter(&mut cx, handle, &shell, cap_ws)?;
        wait(
            &mut cx,
            handle,
            &shell,
            "the capped project's limits",
            |s, _| {
                let (st, _) = s.limits_state();
                (st["limits"]["sessionUsd"] == json!(0.5)).then_some(())
            },
        )?;
        w.input(
            cap_ws,
            &sid,
            r#"script:{"steps":[{"$text":"Ported the cost cap's banner."}],"result":{"total_cost_usd":0.75}}"#,
        );
        wait(&mut cx, handle, &shell, "the cap's banner", |s, _| {
            s.cap_facts().filter(|f| f.breached).map(|_| ())
        })?;
        save(&mut cx, handle, out, theme, "cap")?;
        Ok(())
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: notices_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        let w = world(
            test_bins::fake_claude(),
            &["Claudius", "Cap light", "Cap dark"],
        );
        // Each cap project's session cap, as Settings → Limits sets it.
        for ws in &w.workspaces[1..] {
            let url = claudius_app::limits::limits_url(&ws.root_path).unwrap();
            let page = w.data.page(&ws.id);
            let res = w.backend.handle().block_on(async move {
                page.fetch(Request::new("PUT", url).json(r#"{"sessionUsd":0.5}"#))
                    .await
            })?;
            anyhow::ensure!(res.status == 200, "PUT /api/limits: {}", res.text());
        }
        let (light, dark) = (w.workspaces[1].id.clone(), w.workspaces[2].id.clone());
        let result = shoot(&w, ThemeName::Light, &light, &out)
            .and_then(|()| shoot(&w, ThemeName::Dark, &dark, &out));
        w.shutdown();
        result
    }
}
