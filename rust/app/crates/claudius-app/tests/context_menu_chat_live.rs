//! End-to-end live test for context menu chat moves (U18c2):
//! "Append Selection to Current Chat" appends to the live composer, and
//! "Start New Chat With …" + Quick Actions create a new session via
//! `initialDraftText` whose composer loads the seeded draft from the server.
//! macOS (the CoreText text system). One test: one world per process.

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
use claudius_client::state::ChatState;
use claudius_context_menu::native::{AppendToComposer, StartNewChatWithText};
use claudius_context_menu::rules::EXPLAIN_TEMPLATE;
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

fn chat(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<Arc<ChatState>> {
    cx.read(|cx| shell.read(cx).live_chat().map(|c| c.state()))
}

#[test]
fn context_menu_chat_moves_work_end_to_end_over_live_server() {
    let w = world(test_bins::fake_claude(), &["Alpha"]);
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

    let s1 = wait(cx, "the boot's session, ready", |cx| {
        let st = chat(&shell, cx)?;
        (st.ready && !st.pending).then(|| st.session_id.clone())?
    });
    let composer = wait(cx, "the composer bound to s1", |cx| {
        cx.read(|cx| {
            let c = shell.read(cx).composer()?;
            (c.read(cx).model().session_id() == Some(s1.as_str())).then_some(c)
        })
    });

    // 1. Append Selection to Current Chat on empty, then non-empty draft.
    cx.update(|window, cx| {
        window.dispatch_action(
            Box::new(AppendToComposer {
                text: "alpha snippet".into(),
            }),
            cx,
        );
    });
    settle(cx);
    assert_eq!(
        cx.read(|cx| composer.read(cx).model().value().to_owned()),
        "alpha snippet"
    );

    cx.update(|window, cx| {
        window.dispatch_action(
            Box::new(AppendToComposer {
                text: "beta snippet".into(),
            }),
            cx,
        );
    });
    settle(cx);
    assert_eq!(
        cx.read(|cx| composer.read(cx).model().value().to_owned()),
        "alpha snippet\nbeta snippet"
    );

    // 2. Start New Chat With … creates a new session seeded via initialDraftText.
    cx.update(|window, cx| {
        window.dispatch_action(
            Box::new(StartNewChatWithText {
                text: "seed for new chat".into(),
            }),
            cx,
        );
    });
    let s2 = wait(cx, "new session bound", |cx| {
        let st = chat(&shell, cx)?;
        let id = st.session_id.as_deref()?;
        (st.ready && !st.pending && id != s1).then(|| id.to_owned())
    });
    wait(cx, "composer loaded initialDraftText for s2", |cx| {
        cx.read(|cx| {
            let c = shell.read(cx).composer()?;
            let m = c.read(cx).model();
            (m.session_id() == Some(s2.as_str()) && m.value() == "seed for new chat").then_some(())
        })
    });

    // 3. Quick Actions ("Explain This") creates a fresh session with EXPLAIN_TEMPLATE.
    let explain = format!("{EXPLAIN_TEMPLATE}some code");
    cx.update(|window, cx| {
        window.dispatch_action(
            Box::new(StartNewChatWithText {
                text: explain.clone(),
            }),
            cx,
        );
    });
    let s3 = wait(cx, "explain session bound", |cx| {
        let st = chat(&shell, cx)?;
        let id = st.session_id.as_deref()?;
        (st.ready && !st.pending && id != s2 && id != s1).then(|| id.to_owned())
    });
    wait(cx, "composer loaded Explain This draft for s3", |cx| {
        cx.read(|cx| {
            let c = shell.read(cx).composer()?;
            let m = c.read(cx).model();
            (m.session_id() == Some(s3.as_str()) && m.value() == explain).then_some(())
        })
    });
}
