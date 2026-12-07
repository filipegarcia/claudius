//! Screenshots of the community notifications (U16c) in the full shell,
//! over the bundled shell fixture and the community demo (opted in as
//! `linus`, the bell on), after a message in `#help` and a DM from grace:
//! the workspace rail's Community tile with its badge over the chat
//! (`chat`), and the Community page with the rooms' and the DM row's
//! badges (`community`), light and dark, drawn offscreen by gpui's
//! headless Metal renderer.
//!
//! `cargo run -p claudius-app --example community_notifications_shots --
//! <out-dir>` (from rust/app) writes `<theme>-community-notifications-<scene>.png`
//! at 2x. macOS only.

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

    use claudius_app::data::ShellData;
    use claudius_app::fixture::FixtureShellData;
    use claudius_app::route::Route;
    use claudius_app::shell::{Appearance, Shell};
    use claudius_app::store::LocalStore;
    use claudius_community::CommunityData;
    use claudius_community::fixture::{FixtureCommunityData, msg};
    use claudius_community::page::now_ms;
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, WindowBounds,
        WindowOptions, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};
    use serde_json::json;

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

    fn shoot(theme: ThemeName, scene: &str, out: &Path) -> anyhow::Result<PathBuf> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| claudius_app::init(theme, cx));
        let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
        let mut store = LocalStore::in_memory();
        store.set("claudius.community.consent", "yes");
        store.set("claudius.community.nick", "linus");
        store.set("claudius.community.notifications.enabled", "1");
        let now = now_ms();
        let community = FixtureCommunityData::demo_at(now);
        let (handle, shell): (AnyWindowHandle, Entity<Shell>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(1280.), px(820.)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    cx.new(|cx| {
                        Shell::with_store(data, Appearance::Fixed(theme), store, window, cx)
                    })
                },
            )
        })?;
        let d: Arc<dyn CommunityData> = Arc::new(community.clone());
        cx.update(|cx| {
            shell.update(cx, |s, cx| {
                s.set_community_notifications_data(d.clone(), cx);
                s.set_community_data(d, cx);
            })
        });
        draw(&mut cx, handle)?;
        // After the mount: newer than its watermark floor.
        for (i, body) in ["anyone around?", "the build is green again", "thanks!"]
            .into_iter()
            .enumerate()
        {
            let m = msg(
                &format!("n{i}"),
                "help",
                "grace",
                body,
                now + 1000. + i as f64,
            );
            community.push_frame("help", json!({"type": "message", "message": m.to_json()}));
        }
        community.push_dm_frame(
            "linus",
            json!({"type": "dm", "message": {"id": "dn1", "fromNick": "grace",
                "toNick": "linus", "body": "got a minute?", "createdAt": now + 2000.,
                "deletedAt": null}}),
        );
        draw(&mut cx, handle)?;
        if scene == "community" {
            cx.update(|cx| shell.update(cx, |s, cx| s.navigate(Route::Community, cx)));
            draw(&mut cx, handle)?;
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!(
            "{}-community-notifications-{scene}.png",
            theme.id()
        ));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: community_notifications_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for scene in ["chat", "community"] {
                let path = shoot(theme, scene, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
