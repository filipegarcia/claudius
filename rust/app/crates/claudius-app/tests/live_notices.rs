//! The chat's notice panels over the live chat (U04m), in a headless GPUI
//! window over the engine in this process (a temporary HOME, the fake
//! CLI): a turn that takes fast mode into its cooldown raises the
//! fast-mode panel through the server's stream and its × clears it on the
//! session's state machine; the advisor panel's Re-enable sends the
//! session's advisor route, which the server then reports. macOS (the
//! CoreText text system). One test: one world per process.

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
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};
use world::world;

/// Bounds a hang only: every wait returns once its condition holds. 60 s,
/// as schedule_live.rs's: under a merge gate's load (about 125) the first
/// scripted turn took more than 30 s, where the binary alone takes 7-13 s
/// for the whole test (I43).
const LIMIT: Duration = Duration::from_secs(60);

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

fn chat(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<Arc<ChatState>> {
    cx.read(|cx| shell.read(cx).live_chat().map(|c| c.state()))
}

/// Sends `prompt` from the composer and waits for its turn's end.
fn turn(shell: &Entity<Shell>, cx: &mut VisualTestContext, prompt: &str, reply: &str) {
    cx.simulate_input(prompt);
    cx.simulate_keystrokes("enter");
    wait(cx, reply, |cx| {
        let st = chat(shell, cx)?;
        (format!("{:?}", st.messages).contains(reply) && !st.pending).then_some(())
    });
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector}"));
    cx.simulate_click(b.center(), Modifiers::none());
}

#[test]
fn the_panels_act_on_the_live_session() {
    let w = world(test_bins::fake_claude(), &["Alpha"]);
    let ws = w.workspaces[0].id.clone();
    let page = w.data.page(&ws);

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

    // ── fast mode on, then into its cooldown: the server's results raise
    // the panel.
    turn(
        &shell,
        cx,
        r#"script:{"steps":[{"$text":"fast"}],"result":{"fast_mode_state":"on"}}"#,
        "fast",
    );
    assert!(cx.debug_bounds("fast-mode-notice").is_none());
    turn(
        &shell,
        cx,
        r#"script:{"steps":[{"$text":"cooling"}],"result":{"fast_mode_state":"cooldown"}}"#,
        "cooling",
    );
    wait(cx, "the fast-mode panel", |cx| {
        cx.debug_bounds("fast-mode-notice").map(|_| ())
    });
    let notice = chat(&shell, cx).unwrap().fast_mode_notice.clone();
    assert_eq!(notice["kind"], "cooldown");
    click(cx, "fast-mode-notice-dismiss");
    wait(cx, "the fast-mode notice dismissed", |cx| {
        chat(&shell, cx)?.fast_mode_notice.is_null().then_some(())
    });
    assert!(cx.debug_bounds("fast-mode-notice").is_none());

    // ── the advisor cleared on a model change (as the event leaves it):
    // Re-enable turns it back on at the server.
    let live = cx.read(|cx| shell.read(cx).live_chat().cloned()).unwrap();
    live.act(|s, _| {
        s.advisor_disabled_notice = json!({
            "uuid": "a1", "previousAdvisor": "claude-opus-4-8", "newModel": "claude-sonnet-5"
        });
        Vec::new()
    });
    wait(cx, "the advisor panel", |cx| {
        cx.debug_bounds("advisor-disabled-notice").map(|_| ())
    });
    click(cx, "advisor-disabled-notice-re-enable");
    wait(cx, "the advisor panel gone", |cx| {
        let st = chat(&shell, cx)?;
        (st.advisor_disabled_notice.is_null()
            && cx.debug_bounds("advisor-disabled-notice").is_none())
        .then_some(())
    });
    assert_eq!(
        chat(&shell, cx).unwrap().advisor_model.as_deref(),
        Some("claude-opus-4-8")
    );
    let url = format!("/api/sessions/{sid}/advisor");
    wait(cx, "the server's advisor", |cx| {
        settle(cx);
        let t = page.clone();
        let req = Request::get(url.clone());
        let res = w
            .backend
            .handle()
            .block_on(async move { t.fetch(req).await })
            .unwrap();
        let v: Value = serde_json::from_str(&res.text()).ok()?;
        (v["model"] == "claude-opus-4-8").then_some(())
    });

    w.shutdown();
}
