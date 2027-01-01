//! U21c2w: the rail's Stop all confirm over the title bar, in a headless
//! GPUI window over the engine in this process (a temporary HOME, the fake
//! CLI). The TS asks with the browser's `confirm()`
//! (BackgroundTasksPanel.tsx:445), which Electron shows as a native dialog
//! over the page and its `z-index: 100` TitleBar: while it's up the title
//! bar's appearance toggle takes no click; once it's answered, it does.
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
use claudius_gpui_theme::ThemeName;
use claudius_panels::rail::RailModel;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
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

/// Settles until `f` answers, the engine working on its own threads.
fn wait<T>(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    what: &str,
    mut f: impl FnMut(&Shell, &gpui::App) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        if let Some(v) = cx.read(|cx| f(shell.read(cx), cx)) {
            settle(cx);
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn rail(s: &Shell, cx: &gpui::App) -> Option<RailModel> {
    s.rail_view()?.read(cx).model().cloned()
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

fn appearance(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Appearance {
    cx.read(|cx| shell.read(cx).appearance())
}

/// A subagent that starts and keeps running: Stop all has a task to stop.
fn turn() -> String {
    let steps: Vec<Value> = vec![
        json!({"type": "assistant", "parent_tool_use_id": null,
            "message": {"id": "msg_task", "type": "message", "role": "assistant",
                "model": "fake-model", "content": [
                    {"type": "tool_use", "id": "toolu_T", "name": "Task",
                     "input": {"description": "Look around", "prompt": "Look.",
                               "subagent_type": "Explore"}}]}}),
        json!({"type": "system", "subtype": "task_started", "task_id": "task_1",
            "tool_use_id": "toolu_T", "description": "Look around", "task_type": "local_agent"}),
    ];
    format!("script:{}", json!({ "steps": steps, "result": "done" }))
}

#[test]
fn stop_all_s_confirm_stays_over_the_bar() {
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
    cx.simulate_resize(size(px(1440.), px(1400.)));

    let sid = wait(cx, &shell, "the session ready", |s, _| {
        let st = s.live_chat()?.state();
        (st.ready && !st.pending).then_some(st.session_id.clone()?)
    });
    wait(cx, &shell, "the rail", rail);
    w.input(&ws, &sid, &turn());
    wait(cx, &shell, "Stop all", |s, cx| rail(s, cx)?.header.stop_all);
    wait(cx, &shell, "idle after the turn", |s, _| {
        (!s.live_chat()?.state().pending).then_some(())
    });

    let dark = Appearance::Fixed(ThemeName::Dark);
    assert_eq!(appearance(&shell, cx), dark);
    click(cx, "stop-all-tasks");
    assert!(drawn(cx, "stop-all-confirm"));
    click(cx, "appearance");
    assert_eq!(appearance(&shell, cx), dark, "the confirm kept the click");
    assert!(drawn(cx, "stop-all-confirm"));

    // Back from another app, the keys are still the question's (GF636).
    cx.deactivate_window();
    cx.update(|window, _| window.activate_window());
    settle(cx);
    let focused = cx.update(|window, cx| {
        let rail = shell.read(cx).rail_view().unwrap();
        let dialog = rail.read(cx).stop_all_dialog();
        dialog.is_some_and(|d| d.has_focus(window, cx))
    });
    assert!(focused, "not the message box");

    click(cx, "stop-all-no");
    assert!(!drawn(cx, "stop-all-confirm"));
    click(cx, "appearance");
    assert_eq!(appearance(&shell, cx), dark.next(), "the bar's again");

    w.shutdown();
}
