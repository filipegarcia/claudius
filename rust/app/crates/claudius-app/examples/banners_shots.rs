//! Screenshots of the chat route's banners over the engine in this process
//! (U04j, U07j), light and dark, drawn offscreen by gpui's headless Metal
//! renderer.
//!
//! A throwaway world (a temporary HOME and config dir, the fake CLI
//! `claudius-fake-claude`; never `~/.claude` or the real `claude`): two
//! workspaces. Each theme draws the skipped-session notice (a workspace
//! round trip within 30 minutes of an unrendered boot of the session, as
//! `markBootAttempt` leaves it) and the cleared-from banner under the
//! status line's Clear (the header Clear, confirmed).
//!
//! `cargo run -p claudius-app --example banners_shots -- <out-dir>` (from
//! rust/app) writes `<theme>-banners-<scene>.png` at 2x. macOS only.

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
    use claudius_client::boot_guard::BOOT_MARKER_KEY;
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, WindowBounds,
        WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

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
    /// idle, and not `old`.
    fn mounted(s: &Shell, ws: &str, old: Option<&LiveChat>) -> Option<(LiveChat, String)> {
        let chat = s.live_chat()?;
        let st = chat.state();
        let id = st.session_id.clone().filter(|id| !id.is_empty())?;
        let fresh = old.is_none_or(|o| !o.ptr_eq(chat));
        (fresh && chat.workspace_id() == ws && st.ready && !st.replaying && !st.pending)
            .then(|| (chat.clone(), id))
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
        let path = out.join(format!("{}-banners-{scene}.png", theme.id()));
        image.save(&path)?;
        println!("{}", path.display());
        Ok(())
    }

    fn select(cx: &mut HeadlessAppContext, shell: &Entity<Shell>, ws: &str) {
        cx.update(|cx| shell.update(cx, |s, cx| s.update_state(cx, |st| st.select_workspace(ws))));
    }

    fn shoot(w: &World, theme: ThemeName, out: &Path) -> anyhow::Result<()> {
        let (ws1, ws2) = (w.workspaces[0].id.clone(), w.workspaces[1].id.clone());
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
        let (chat, sid) = wait(&mut cx, handle, &shell, "the boot's session", |s, _| {
            mounted(s, &ws1, None)
        })?;
        // A turn, so the session has a conversation in it.
        w.input(&ws1, &sid, "Port the skipped-session notice");
        wait(&mut cx, handle, &shell, "the turn's end", |s, _| {
            let st = s.live_chat()?.state();
            (!st.pending && format!("{:?}", st.messages).contains("echo:Port")).then_some(())
        })?;

        // ── the skipped notice: away and back within 30 min of an
        // unrendered boot of `sid` (another page load's marker).
        let load = chat.state().page_load;
        select(&mut cx, &shell, &ws2);
        let (away, _) = wait(&mut cx, handle, &shell, "the other workspace", |s, _| {
            mounted(s, &ws2, None)
        })?;
        let marker = serde_json::json!({ "id": sid, "at": claudius_core::now_ms(), "load": load });
        cx.update(|cx| {
            shell
                .read(cx)
                .tab_store()
                .set(BOOT_MARKER_KEY, &marker.to_string())
        });
        select(&mut cx, &shell, &ws1);
        wait(&mut cx, handle, &shell, "the skipped boot", |s, _| {
            let (c, id) = mounted(s, &ws1, Some(&away))?;
            (id != sid && c.state().skipped_boot_session().as_deref() == Some(sid.as_str()))
                .then_some(())
        })?;
        save(&mut cx, handle, out, theme, "skipped-notice")?;
        cx.update(|cx| shell.update(cx, |s, cx| s.dismiss_skipped_boot_session(cx)));

        // ── the header Clear (confirmed): the new session's banner.
        let (_, fresh) = wait(&mut cx, handle, &shell, "the composer on it", |s, cx| {
            let c = s.composer()?;
            let id = c.read(cx).model().session_id()?.to_owned();
            let (chat, _) = mounted(s, &ws1, None)?;
            (chat.session_id().as_deref() == Some(id.as_str())).then_some((chat, id))
        })?;
        cx.update_window(handle, |_, window, cx| {
            shell.update(cx, |s, cx| s.clear_confirmed(window, cx))
        })?;
        wait(
            &mut cx,
            handle,
            &shell,
            "the cleared-from banner",
            |s, cx| {
                let (_, id) = mounted(s, &ws1, None)?;
                let m = s.composer()?.read(cx).model();
                (id != fresh
                    && m.session_id() == Some(id.as_str())
                    && m.cleared_from(&id).as_deref() == Some(fresh.as_str()))
                .then_some(())
            },
        )?;
        save(&mut cx, handle, out, theme, "cleared-from")?;
        Ok(())
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: banners_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        let w = world(test_bins::fake_claude(), &["Claudius", "Rust port"]);
        let result = [ThemeName::Light, ThemeName::Dark]
            .into_iter()
            .try_for_each(|theme| shoot(&w, theme, &out));
        w.shutdown();
        result
    }
}
