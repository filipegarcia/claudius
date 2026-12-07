//! Deep links (U18b) over the live chat, in a headless GPUI window over the
//! engine in this process (a temporary HOME, the fake CLI): a workspace
//! link with the mounted chat's workspace and another session switches
//! that chat in place (ChatSurface's `?session=` watcher); a session link
//! goes through the root, so the chat mounts anew and boots it; a link to
//! another workspace mounts that workspace's chat. macOS (the CoreText
//! text system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::chat::LiveChat;
use claudius_app::data::ShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_gpui_theme::ThemeName;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;

const LIMIT: Duration = Duration::from_secs(30);

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

fn wait<T>(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    what: &str,
    mut f: impl FnMut(&Shell) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        if let Some(v) = cx.read(|cx| f(shell.read(cx))) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn mounted(shell: &Shell) -> Option<LiveChat> {
    shell.live_chat().cloned()
}

/// The mounted chat's workspace and session, once it is ready.
fn ready(shell: &Shell) -> Option<(String, String)> {
    let chat = shell.live_chat()?;
    let st = chat.state();
    (st.ready && !st.pending).then_some(())?;
    Some((chat.workspace_id().to_owned(), chat.session_id()?))
}

fn bound(shell: &Shell, ws: &str) -> Option<String> {
    shell.state().strip(ws)?.bound().map(str::to_owned)
}

fn deep_link(shell: &Entity<Shell>, cx: &mut VisualTestContext, url: &str) {
    let urls = vec![url.to_owned()];
    shell.update(cx, |s, cx| s.open_deep_links(urls, cx));
    settle(cx);
}

#[test]
fn deep_links_drive_the_live_chat() {
    let w = world::world(test_bins::fake_claude(), &["Alpha", "Beta"]);
    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::new(data, Appearance::Fixed(ThemeName::Dark), window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(900.)));

    // ── boot, then "+": two sessions in the first workspace, on the second
    let (wa, s1) = wait(cx, &shell, "the boot's session", ready);
    let wb = w
        .workspaces
        .iter()
        .map(|ws| ws.id.clone())
        .find(|id| *id != wa)
        .unwrap();
    let b = cx.debug_bounds("tabs-new").expect("the + button");
    cx.simulate_click(b.center(), Modifiers::none());
    let s2 = wait(cx, &shell, "a second session", |s| {
        let (ws, id) = ready(s)?;
        (ws == wa && id != s1 && bound(s, &wa).as_deref() == Some(id.as_str())).then_some(id)
    });
    let chat = cx.read(|cx| mounted(shell.read(cx))).unwrap();

    // ── the same workspace, the other session: the mounted chat switches
    deep_link(
        &shell,
        cx,
        &format!("claudius://workspace/{wa}?session={s1}"),
    );
    wait(cx, &shell, "the chat on the first session", |s| {
        let (ws, id) = ready(s)?;
        (ws == wa && id == s1 && bound(s, &wa).as_deref() == Some(s1.as_str())).then_some(())
    });
    cx.read(|cx| {
        assert!(
            mounted(shell.read(cx)).unwrap().ptr_eq(&chat),
            "switched in place"
        )
    });
    // The URL names it. The chat's `?session=` writer runs 500 ms after
    // each bind (real time, on the engine's runtime): under load the one
    // for the second session can land after the link's push, and the
    // first session's own then writes it back.
    wait(cx, &shell, "the URL on the first session", |s| {
        matches!(
            s.state().route(),
            Route::Workspace { id, page: WorkspacePage::Chat { session: Some(id2) } }
                if *id == wa && *id2 == s1
        )
        .then_some(())
    });

    // ── a session link: through the root, the chat mounts anew on it
    deep_link(&shell, cx, &format!("claudius://session/{s2}"));
    wait(cx, &shell, "a new chat on the second session", |s| {
        let (ws, id) = ready(s)?;
        let fresh = !mounted(s)?.ptr_eq(&chat);
        (fresh && ws == wa && id == s2).then_some(())
    });

    // ── another workspace: its chat mounts and boots
    deep_link(&shell, cx, &format!("claudius://workspace/{wb}"));
    let (ws, s3) = wait(cx, &shell, "the other workspace's chat", ready);
    assert_eq!(ws, wb);
    assert!(s3 != s1 && s3 != s2);
    cx.read(|cx| {
        assert_eq!(
            shell
                .read(cx)
                .state()
                .active_workspace()
                .map(|w| w.id.clone()),
            Some(wb.clone())
        )
    });
    w.shutdown();
}
