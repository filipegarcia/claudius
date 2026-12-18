//! The rail's links (U28a) in a headless GPUI window over the engine in
//! this process (a temporary HOME, the fake CLI): a turn that starts a
//! background shell, polls it with `BashOutput`, and runs a subagent to
//! the end. Then, from the rail, as ChatSurface's callbacks do:
//! - the shell row's command opens the output viewer over the live chat
//!   (its id and polled output), modal while open; Escape, the X and
//!   "Close" close it and give the focus back;
//! - "Earlier in this session" → Open opens the subagent's Task card in
//!   the transcript (`openTaskInTranscript`);
//! - the context bar opens the context overlay (`setOverlay("context")`).
//!
//! macOS (the CoreText text system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::overlays::OverlayKind;
use claudius_app::route::Route;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_chat::cards::Card;
use claudius_chat::rows::{AssistantBlock, Row};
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
            cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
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

fn assistant(id: &str, content: Value) -> Value {
    json!({"type": "assistant", "parent_tool_use_id": null,
        "message": {"id": id, "type": "message", "role": "assistant", "model": "fake-model",
            "content": content}})
}

fn tool_result(id: &str, content: &str) -> Value {
    json!({"type": "user", "parent_tool_use_id": null,
        "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": id, "content": content, "is_error": false}]}})
}

/// A background shell, its launch ack and one poll; a subagent run to the
/// end.
fn turn() -> String {
    let steps = vec![
        assistant(
            "msg_bash",
            json!([{"type": "tool_use", "id": "toolu_bg", "name": "Bash",
                "input": {"command": "npm run dev", "run_in_background": true}}]),
        ),
        tool_result("toolu_bg", "Running in the background (bash_id: bash_7)"),
        assistant(
            "msg_poll",
            json!([{"type": "tool_use", "id": "toolu_poll", "name": "BashOutput",
                "input": {"bash_id": "bash_7"}}]),
        ),
        tool_result("toolu_poll", "> dev\nready on :3000"),
        assistant(
            "msg_task",
            json!([{"type": "tool_use", "id": "toolu_T", "name": "Task",
                "input": {"description": "Look around", "prompt": "Look.", "subagent_type": "Explore"}}]),
        ),
        json!({"type": "system", "subtype": "task_started", "task_id": "task_1",
            "tool_use_id": "toolu_T", "description": "Look around", "task_type": "local_agent"}),
        json!({"type": "system", "subtype": "task_notification", "task_id": "task_1",
            "tool_use_id": "toolu_T", "status": "completed", "summary": "Looked",
            "usage": {"total_tokens": 100, "tool_uses": 1, "duration_ms": 900}}),
        tool_result("toolu_T", "Looked around."),
    ];
    format!("script:{}", json!({ "steps": steps, "result": "done" }))
}

/// The Task card of `toolu_T` on the shown chat's transcript: open?
fn task_open(s: &Shell, cx: &gpui::App) -> Option<bool> {
    let view = s.chat_view(&s.chat_tab()?)?;
    view.read(cx)
        .transcript()
        .rows
        .iter()
        .find_map(|r| match r {
            Row::Assistant(a) => a.blocks.iter().find_map(|b| match b {
                AssistantBlock::Tool(t) => match &t.card {
                    Card::Task(task) if task.tool_use_id == "toolu_T" => Some(task.open),
                    _ => None,
                },
                _ => None,
            }),
            _ => None,
        })
}

#[test]
fn the_rail_s_links_run_over_the_in_process_engine() {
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

    // ── boot, then the turn
    let sid = wait(cx, &shell, "the session ready", |s, _| {
        let st = s.live_chat()?.state();
        (st.ready && !st.pending).then_some(st.session_id.clone()?)
    });
    wait(cx, &shell, "the rail", rail);
    w.input(&ws, &sid, &turn());
    wait(cx, &shell, "the shell and the earlier subagent", |s, cx| {
        let m = rail(s, cx)?;
        let bash = m
            .running
            .as_ref()?
            .body
            .bashes
            .iter()
            .any(|b| b.tool_use_id == "toolu_bg");
        let earlier = m
            .earlier
            .as_ref()?
            .body
            .iter()
            .any(|t| t.task_id == "task_1");
        (bash && earlier).then_some(())
    });
    wait(cx, &shell, "idle after the turn", |s, _| {
        let st = s.live_chat()?.state();
        (!st.pending && st.background_bashes["toolu_bg"].bash_id.is_some()).then_some(())
    });
    assert!(cx.read(|cx| shell.read(cx).bash_viewer().is_none()));

    // ── OpenBash: the shell row's command opens the output viewer
    click(cx, "bash-command-toolu_bg");
    let viewer = wait(cx, &shell, "the output viewer", |s, _| s.bash_viewer());
    let m = cx.read(|cx| viewer.read(cx).model().clone());
    assert_eq!(m.tool_use_id, "toolu_bg");
    assert_eq!(m.title, "npm run dev");
    assert_eq!(m.status, "running");
    assert_eq!(m.id.as_deref(), Some("id bash_7"));
    assert_eq!(
        m.out,
        "Running in the background (bash_id: bash_7)\n> dev\nready on :3000"
    );
    assert!(drawn(cx, "bash-viewer"));
    assert!(drawn(cx, "bash-viewer-output"));
    // Focused while open (its frame takes Escape).
    let focused =
        cx.update(|window, cx| viewer.read(cx).focus_handle().contains_focused(window, cx));
    assert!(focused, "the viewer has the focus");
    // Escape closes it; the focus goes back.
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert!(cx.read(|cx| shell.read(cx).bash_viewer().is_none()));
    assert!(!drawn(cx, "bash-viewer"));
    // It belongs to the chat it was opened on: off the chat route it
    // isn't drawn (nor modal), and it's back with the chat.
    click(cx, "bash-command-toolu_bg");
    assert!(drawn(cx, "bash-viewer"));
    shell.update(cx, |s, cx| {
        s.update_state(cx, |st| st.navigate(Route::Settings))
    });
    settle(cx);
    assert!(cx.read(|cx| shell.read(cx).bash_viewer().is_none()));
    assert!(!drawn(cx, "bash-viewer"));
    shell.update(cx, |s, cx| s.update_state(cx, |st| st.back()));
    settle(cx);
    assert!(drawn(cx, "bash-viewer"), "back on the chat");
    click(cx, "bash-viewer-close");
    assert!(cx.read(|cx| shell.read(cx).bash_viewer().is_none()));
    // The X and "Close" close it too.
    for close in ["bash-viewer-close", "bash-viewer-close-button"] {
        click(cx, "bash-command-toolu_bg");
        assert!(drawn(cx, "bash-viewer"), "reopened for {close}");
        click(cx, close);
        assert!(
            cx.read(|cx| shell.read(cx).bash_viewer().is_none()),
            "{close}"
        );
    }

    // ── OpenTask: "Earlier in this session" → Open opens the Task card
    assert_eq!(cx.read(|cx| task_open(shell.read(cx), cx)), Some(false));
    click(cx, "earlier-subagent-open-task_1");
    wait(cx, &shell, "the Task card open", |s, cx| {
        task_open(s, cx)?.then_some(())
    });
    assert!(drawn(cx, "task-body"), "the open card is on screen");

    // ── Draft: "Earlier in this session" → Message puts a SendMessage
    // prompt for that agent in the composer, unsent (U21p,
    // cc-parity-2.1.319-earlier-subagents :193-196)
    let composer = cx.read(|cx| shell.read(cx).composer().expect("the composer"));
    let value =
        |cx: &mut VisualTestContext| cx.read(|cx| composer.read(cx).model().value().to_owned());
    assert_eq!(value(cx), "");
    click(cx, "earlier-subagent-message-task_1");
    assert_eq!(
        value(cx),
        "Use SendMessage to send agent task_1 this message: "
    );
    let pending = cx.read(|cx| shell.read(cx).live_chat().map(|c| c.state().pending));
    assert_eq!(pending, Some(false), "nothing sent");

    // ── OpenContext: the context bar opens the context overlay
    assert_eq!(cx.read(|cx| shell.read(cx).overlay_kind()), None);
    click(cx, "context-bar");
    assert_eq!(
        cx.read(|cx| shell.read(cx).overlay_kind()),
        Some(OverlayKind::Context)
    );
    assert!(cx.read(|cx| shell.read(cx).context_overlay().is_some()));
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(cx.read(|cx| shell.read(cx).overlay_kind()), None);

    // ── OpenCost (U28b): the rail's session-card cost row opens the cost overlay
    click(cx, "session-card-cost");
    assert_eq!(
        cx.read(|cx| shell.read(cx).overlay_kind()),
        Some(OverlayKind::Cost)
    );
    assert!(cx.read(|cx| shell.read(cx).cost_overlay().is_some()));
    assert!(drawn(cx, "cost-overlay"));

    w.shutdown();
}
