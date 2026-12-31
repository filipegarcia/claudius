//! The transcript cards' host over the live chat (U06a), in a headless
//! GPUI window over the engine in this process (a temporary HOME, the
//! fake CLI): the cards link files into the route's workspace, and the
//! workflow size follows the user settings' `workflowSizeGuideline`
//! (`useWorkflowSizeGuideline(fileLink.cwd)`, asked over the chat's
//! transport). The fixture side is `cards_host`. macOS (the CoreText text
//! system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_chat::cards::FileLink;
use claudius_gpui_theme::ThemeName;
use gpui::{Entity, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use world::world;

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

/// Settles until `f` answers, the engine working on its own threads.
fn wait<T>(
    cx: &mut VisualTestContext,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        if let Some(v) = f(cx) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The shown chat view's file link and workflow size.
fn cards(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<(Option<FileLink>, String)> {
    cx.read(|cx| {
        let s = shell.read(cx);
        let tab = s.chat_tab()?;
        let view = s.chat_view(&tab)?;
        let o = view.read(cx).options();
        Some((o.file_link.clone(), o.workflow_size.clone()))
    })
}

#[test]
fn the_cards_follow_the_workspace_and_the_user_settings() {
    let w = world(test_bins::fake_claude(), &["Alpha"]);
    // The user scope is `homedir()/.claude/settings.json`: the world's
    // temporary HOME.
    let user = w.root.path().join("home").join(".claude");
    std::fs::create_dir_all(&user).unwrap();
    std::fs::write(
        user.join("settings.json"),
        r#"{ "workflowSizeGuideline": "large", "maxProseWidth": 60 }"#,
    )
    .unwrap();

    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    let store = LocalStore::open(w.root.path().join("local-storage.json"));
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(data, Appearance::Fixed(ThemeName::Dark), store, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(900.)));

    // ── the boot's chat: its cards link into the route's workspace, and
    // the workflow size lands from the user settings
    let ws = &w.workspaces[0];
    let (link, size) = wait(cx, "the user settings' workflow size", |cx| {
        let (link, size) = cards(&shell, cx)?;
        (size == "large").then_some((link, size))
    });
    assert_eq!(
        link,
        Some(FileLink {
            workspace_id: ws.id.clone(),
            cwd: ws.root_path.clone(),
        })
    );
    assert_eq!(size, "large");

    // ── `maxProseWidth` (CC 2.1.282) from the same settings: the main
    // pane, the split beside it, then its session in a window of its own
    let cols = |view: Option<Entity<claudius_chat::TranscriptView>>, cx: &gpui::App| {
        view.and_then(|v| v.read(cx).prose_max_cols())
    };
    let bound = cx.read(|cx| {
        let s = shell.read(cx);
        let tab = s.chat_tab().unwrap();
        assert_eq!(cols(s.chat_view(&tab), cx), Some(60.));
        tab
    });
    // The only tab: the split starts a session of its own.
    cx.update(|_, cx| shell.update(cx, |s, cx| s.toggle_split(cx)));
    wait(cx, "the split's prose width", |cx| {
        cx.read(|cx| {
            let s = shell.read(cx);
            let tab = s.split_chat_tab()?;
            cols(s.split_chat_view(&tab), cx).filter(|c| *c == 60.)
        })
    });
    // A later visit reads the settings again.
    std::fs::write(user.join("settings.json"), r#"{ "maxProseWidth": 72 }"#).unwrap();
    let chat_url = cx.read(|cx| shell.read(cx).state().route().path());
    for url in [format!("/{}/settings", ws.id), chat_url] {
        cx.update(|_, cx| shell.update(cx, |s, cx| s.open_url(&url, cx)));
        settle(cx);
    }
    wait(cx, "the new prose width", |cx| {
        cx.read(|cx| {
            let s = shell.read(cx);
            let tab = s.chat_tab()?;
            cols(s.chat_view(&tab), cx).filter(|c| *c == 72.)
        })
    });
    cx.update(|window, cx| {
        shell.update(cx, |s, cx| assert!(s.pop_out_session(&bound, window, cx)));
    });
    let child = cx
        .read(|cx| shell.read(cx).detached_window(&bound).cloned())
        .unwrap();
    wait(cx, "the pop-out's prose width", |cx| {
        cx.read(|cx| cols(child.view.read(cx).transcript(), cx).filter(|c| *c == 72.))
    });

    w.shutdown();
}
