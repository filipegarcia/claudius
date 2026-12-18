//! `POST /api/sessions/<id>/dev-broadcast` over the in-process engine (U21f3):
//! a headless GPUI window over a throwaway world (`EngineOptions::dev_routes`
//! enabled) POSTs an event through the server's dev route instead of calling
//! `Session::broadcast` directly, and observes it on the live session's stream.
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
use claudius_gpui_theme::ThemeName;
use claudius_transport::Request;
use gpui::{Entity, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};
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
fn dev_broadcast_route_delivers_events_to_the_live_session() {
    let w = world(test_bins::fake_claude(), &["Alpha"]);
    let ws = w.workspaces[0].id.clone();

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

    let sid = wait(cx, "the boot's session, ready", |cx| {
        let st = chat(&shell, cx)?;
        (st.ready && !st.pending).then(|| st.session_id.clone())?
    });

    // POST /api/sessions/<id>/dev-broadcast through the in-process engine.
    let reply = w.dev_broadcast(
        &ws,
        &sid,
        json!({
            "type": "sdk",
            "message": {
                "type": "assistant",
                "uuid": "u21f3-asst-1",
                "message": {
                    "id": "msg-u21f3-1",
                    "content": [{ "type": "text", "text": "hello from dev-broadcast" }]
                }
            }
        }),
    );
    assert_eq!(reply["ok"], json!(true));
    assert_eq!(reply["sessionId"], json!(sid));

    // The live session's SSE stream receives the broadcast event.
    wait(
        cx,
        "the broadcast assistant message on the live session",
        |cx| {
            let st = chat(&shell, cx)?;
            format!("{:?}", st.messages)
                .contains("hello from dev-broadcast")
                .then_some(())
        },
    );

    // The route's own validation runs in-process too (missing event -> 400).
    let page = w.data.page(&ws);
    let url = format!("/api/sessions/{sid}/dev-broadcast");
    let bad = w
        .backend
        .handle()
        .block_on(async move { page.fetch(Request::post(url).json("{}")).await })
        .unwrap();
    assert_eq!(bad.status, 400);
    assert_eq!(
        serde_json::from_slice::<Value>(&bad.body).unwrap(),
        json!({"error": "event required"})
    );

    w.shutdown();
}
