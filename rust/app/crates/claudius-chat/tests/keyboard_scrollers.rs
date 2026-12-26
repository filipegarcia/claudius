//! U22k2d1c: Chromium's keyboard-focusable scrollers in `claudius-chat`.
//!
//! Every text-only scroll box in the transcript opts into
//! `A11yExtra::keyboard_scroll` (U22k2d1b): while it overflows on a scrollable
//! axis and holds nothing keyboard-focusable, it becomes a Tab stop
//! (`Role::Group`, focusable) whose arrow / Page / Home / End keys scroll it;
//! when its content fits (or it holds a focusable child) it is not a stop.
//!
//! Covered boxes:
//! - tool card `<pre>`s and `JsonBlock` (`pre_scroll`, ToolCall.tsx:437, :455,
//!   TaskBlock.tsx:231, :263, WorkflowBlock.tsx:268, :293, JsonBlock.tsx:44);
//! - plan & feedback previews (ToolCall.tsx:403, :413; conditional on census);
//! - `!bash` output (`UserMessage.tsx:372`);
//! - SystemPill boxes: reminder body (:290), opened hook reason (:330),
//!   compaction summary (:431);
//! - RewindFilesButton changed-files list (`RewindFilesButton.tsx:170`);
//! - `.katex-display` horizontal math scroller (`view/math_view.rs`).
//!
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use claudius_a11y::probe::{self, Snapshot};
use claudius_a11y::{Role, scroller};
use claudius_chat::TranscriptView;
use claudius_chat::fixture::{self, DEMO_START_MS, EventLine};
use claudius_chat::rows::{Pill, Row};
use claudius_chat::script::{self, Script};
use claudius_chat::source::{TranscriptChange, TranscriptSource};
use claudius_chat::verbose::Verbose;
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::state::ChatState;
use claudius_client::{DisplayBlock, DisplayMessage};
use claudius_gpui_theme::ThemeName;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::channel::oneshot;
use gpui::{
    Bounds, Entity, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, Pixels, TestAppContext,
    TestDispatcher, VisualTestContext, point, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

#[derive(Default)]
struct Source {
    state: Mutex<Option<ChatState>>,
    subscribers: Mutex<Vec<UnboundedSender<TranscriptChange>>>,
    replies: Mutex<VecDeque<FetchOutcome>>,
}

impl Source {
    fn set(&self, f: impl FnOnce(&mut ChatState)) {
        let mut s = self.state.lock().unwrap();
        f(s.get_or_insert_with(|| ChatState::new("tab")));
        drop(s);
        for tx in self.subscribers.lock().unwrap().iter() {
            let _ = tx.unbounded_send(TranscriptChange {
                session_id: "tab".into(),
            });
        }
    }

    fn reply(&self, status: u16, body: &str) {
        self.replies
            .lock()
            .unwrap()
            .push_back(FetchOutcome::Response {
                status,
                body: body.into(),
            });
    }
}

impl TranscriptSource for Source {
    fn read(&self, _: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        match &*self.state.lock().unwrap() {
            Some(s) => {
                f(s);
                true
            }
            None => false,
        }
    }

    fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
        let (tx, rx) = unbounded();
        self.subscribers.lock().unwrap().push(tx);
        rx
    }

    fn fetch(&self, _req: FetchRequest) -> Option<oneshot::Receiver<FetchOutcome>> {
        let (tx, rx) = oneshot::channel();
        if let Some(o) = self.replies.lock().unwrap().pop_front() {
            let _ = tx.send(o);
        }
        Some(rx)
    }
}

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    probe::enable();
    cx
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..4 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

fn open_lines<'a>(
    app: &'a mut TestAppContext,
    lines: &[EventLine],
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    let src = Arc::new(Source::default());
    let state = fixture::replay("tab", lines);
    *src.state.lock().unwrap() = Some(state);
    open_source(app, &src, 900., 1600.)
}

fn open_source<'a>(
    app: &'a mut TestAppContext,
    src: &Arc<Source>,
    width: f32,
    height: f32,
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    let source: Arc<dyn TranscriptSource> = src.clone();
    let (view, cx) = app.add_window_view(|_, cx| {
        let mut v = TranscriptView::new(source, "tab", ThemeName::Dark, cx);
        v.set_now(DEMO_START_MS + 3_600_000.0, cx);
        v.set_verbose(Verbose::Verbose, cx);
        v
    });
    cx.simulate_resize(size(px(width), px(height)));
    settle(cx);
    (view, cx)
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = bounds(cx, selector);
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

fn tab(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.focus_next(cx));
    settle(cx);
}

fn press(cx: &mut VisualTestContext, key: &'static str) {
    let keystroke = Keystroke::parse(key).unwrap();
    cx.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(KeyUpEvent { keystroke });
    // Past a keyboard scroller's motion (U22k2d1m13).
    cx.executor().advance_clock(scroller::GLIDE);
    settle(cx);
}

fn node_id(s: &Snapshot) -> &str {
    s.path.last().map(String::as_str).unwrap_or("")
}

fn find_by_prefix(cx: &mut VisualTestContext, prefix: &str) -> Snapshot {
    let all = cx.update(|window, _| probe::all(window));
    all.into_iter()
        .find(|s| node_id(s).starts_with(prefix))
        .unwrap_or_else(|| panic!("no probe node with id prefix {prefix:?}"))
}

fn assert_keyboard_scroller(node: &Snapshot, label: &str) {
    assert_eq!(node.role(), Some(Role::Group), "{label} role");
    assert!(node.focusable(), "{label} is a Tab stop");
    assert!(!node.clickable(), "{label} is not clickable");
}

fn assert_no_stop(node: &Snapshot, label: &str) {
    assert!(!node.focusable(), "{label} is not a Tab stop");
}

/// Tabs forward (up to `limit` stops) until pressing `probe_key` moves
/// `inner` relative to `outer`, then resets with `reset_key`. Returns true if
/// a Tab stop scrolled `inner`.
fn tab_until_scrolls(cx: &mut VisualTestContext, inner: &'static str, axis_y: bool, limit: usize) {
    let key = if axis_y { "down" } else { "right" };
    let reset = if axis_y { "up" } else { "left" };
    for _ in 0..limit {
        tab(cx);
        let before = bounds(cx, inner).origin;
        press(cx, key);
        let after = bounds(cx, inner).origin;
        let moved = if axis_y {
            after.y < before.y
        } else {
            after.x < before.x
        };
        if moved {
            press(cx, reset);
            return;
        }
    }
    panic!("Tab did not reach a scroller that moves {inner} on {key:?} within {limit} stops");
}

fn numbered_lines(n: usize) -> String {
    (1..=n)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn pill_uuid(
    view: &Entity<TranscriptView>,
    cx: &mut VisualTestContext,
    pred: impl Fn(&Pill) -> bool,
) -> String {
    cx.update(|_, cx| {
        view.read(cx)
            .transcript()
            .rows
            .iter()
            .find_map(|r| match r {
                Row::System(s) if pred(&s.pill) => Some(s.uuid.clone()),
                _ => None,
            })
            .expect("matching system pill")
    })
}

fn toggle_pill(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, uuid: &str) {
    cx.update(|_, cx| view.update(cx, |v, cx| v.toggle(format!("pill:{uuid}"), cx)));
    settle(cx);
}

/// ToolCall `<pre>` (input/result) and `JsonBlock` (`pre_scroll`):
/// overflowing `<pre>` becomes a Tab stop and scrolls vertically & sideways;
/// fitting `<pre>` is not a stop.
#[test]
fn tool_call_pre_and_json_scrollers() {
    // Tall + wide Bash result `<pre>`, short Bash input `<pre>`.
    {
        let mut app = app();
        let mut s = Script::new("tab", DEMO_START_MS);
        s.ready().replay_done();
        s.user("Run it.");
        let output = format!("{}\n{}", "x".repeat(400), numbered_lines(60));
        s.tool("msg_1", "toolu_1", "Bash", json!({"command": "echo hi"}));
        s.tool_result("toolu_1", &output, false);
        s.result();
        let (_, cx) = open_lines(&mut app, &s.lines());
        click(cx, "tool-toggle:Bash");

        let all = cx.update(|window, _| probe::all(window));
        let pres: Vec<Snapshot> = all
            .into_iter()
            .filter(|n| node_id(n).starts_with("pre-"))
            .collect();
        assert_eq!(pres.len(), 2, "input and result <pre>");
        assert_no_stop(&pres[0], "short Bash input");
        assert_keyboard_scroller(&pres[1], "overflowing Bash result");

        tab_until_scrolls(cx, "tool-call-result-text", true, 12);
        let y0 = bounds(cx, "tool-call-result-text").origin.y;
        let x0 = bounds(cx, "tool-call-result-text").origin.x;

        press(cx, "down");
        assert_eq!(bounds(cx, "tool-call-result-text").origin.y, y0 - px(40.));
        let page = scroller::page_step(bounds(cx, "tool-call-result").size.height);
        press(cx, "pagedown");
        assert_eq!(
            bounds(cx, "tool-call-result-text").origin.y,
            y0 - px(40.) - page
        );
        press(cx, "end");
        assert!(bounds(cx, "tool-call-result-text").origin.y < y0 - px(40.) - page);
        press(cx, "home");
        assert_eq!(bounds(cx, "tool-call-result-text").origin.y, y0);

        press(cx, "right");
        assert_eq!(bounds(cx, "tool-call-result-text").origin.x, x0 - px(40.));
        press(cx, "left");
        assert_eq!(bounds(cx, "tool-call-result-text").origin.x, x0);
    }

    // Overflowing `JsonBlock` inside `WorkflowBlock` (`pre_scroll` via `json-*`).
    {
        let mut app = app();
        let mut s = Script::new("tab", DEMO_START_MS);
        s.ready().replay_done();
        s.user("Run workflow.");
        let args: serde_json::Map<String, serde_json::Value> = (0..30)
            .map(|i| (format!("key_{i:02}"), json!(format!("value_{i}"))))
            .collect();
        s.tool(
            "msg_1",
            "toolu_wf",
            "Workflow",
            json!({"script": "export default async () => 1", "args": args}),
        );
        s.tool_result("toolu_wf", r#"{"summary":"ok"}"#, false);
        s.result();
        let (_, cx) = open_lines(&mut app, &s.lines());
        click(cx, "workflow-toggle");
        click(cx, "details:Args");
        click(cx, "json-block-fold");

        let all = cx.update(|window, _| probe::all(window));
        let json_node = all
            .into_iter()
            .find(|s| {
                let id = node_id(s);
                id.starts_with("json-") && !id.starts_with("json-fold-")
            })
            .expect("overflowing JsonBlock scroller");
        assert_keyboard_scroller(&json_node, "overflowing JsonBlock");

        tab_until_scrolls(cx, "json-block-wrap", true, 12);
        let y0 = bounds(cx, "json-block-wrap").origin.y;
        press(cx, "down");
        assert_eq!(bounds(cx, "json-block-wrap").origin.y, y0 - px(40.));
        press(cx, "up");
        assert_eq!(bounds(cx, "json-block-wrap").origin.y, y0);
    }
}

/// Plan preview & feedback draft preview (`ToolCall.tsx:403, :413`):
/// plain overflowing preview is a Tab stop; fitting preview is not; preview
/// holding a focusable child (e.g. a wide math scroller) is not a stop.
#[test]
fn plan_and_feedback_preview_scrollers() {
    let long_md = (1..=40)
        .map(|i| format!("Paragraph {i}: split the settings loader cleanly into smaller modules."))
        .collect::<Vec<_>>()
        .join("\n\n");

    // Overflowing plain plan preview -> Tab stop, scrolls on keys.
    {
        let mut app = app();
        let mut s = Script::new("tab", DEMO_START_MS);
        s.ready().replay_done();
        s.user("Plan it.");
        s.tool(
            "msg_1",
            "toolu_plan",
            "ExitPlanMode",
            json!({"plan": long_md}),
        );
        s.tool_result("toolu_plan", "Approved.", false);
        let (_, cx) = open_lines(&mut app, &s.lines());
        click(cx, "tool-toggle:ExitPlanMode");

        let plan = find_by_prefix(cx, "plan-preview:");
        assert_keyboard_scroller(&plan, "overflowing plain plan preview");

        tab_until_scrolls(cx, "tool-call-plan-text", true, 12);
        let y0 = bounds(cx, "tool-call-plan-text").origin.y;
        press(cx, "down");
        assert_eq!(bounds(cx, "tool-call-plan-text").origin.y, y0 - px(40.));
        let page = scroller::page_step(bounds(cx, "tool-call-plan-preview").size.height);
        press(cx, "pagedown");
        assert_eq!(
            bounds(cx, "tool-call-plan-text").origin.y,
            y0 - px(40.) - page
        );
        press(cx, "end");
        assert!(bounds(cx, "tool-call-plan-text").origin.y < y0 - px(40.) - page);
        press(cx, "home");
        assert_eq!(bounds(cx, "tool-call-plan-text").origin.y, y0);
    }

    // Fitting plan preview -> NOT a stop.
    {
        let mut app = app();
        let mut s = Script::new("tab", DEMO_START_MS);
        s.ready().replay_done();
        s.user("Plan it.");
        s.tool(
            "msg_1",
            "toolu_plan_short",
            "ExitPlanMode",
            json!({"plan": "Short plan."}),
        );
        s.tool_result("toolu_plan_short", "Approved.", false);
        let (_, cx) = open_lines(&mut app, &s.lines());
        click(cx, "tool-toggle:ExitPlanMode");

        let plan = find_by_prefix(cx, "plan-preview:");
        assert_no_stop(&plan, "short plan preview");
    }

    // Overflowing plan preview containing a focusable child (a "Show more"
    // fold button past the fold cap) -> plan preview is NOT a stop.
    {
        let mut app = app();
        let huge_md = (1..=600)
            .map(|i| format!("Line {i} of a very long folded plan preview."))
            .collect::<Vec<_>>()
            .join("\n\n");
        let mut s = Script::new("tab", DEMO_START_MS);
        s.ready().replay_done();
        s.user("Plan it.");
        s.tool(
            "msg_1",
            "toolu_plan_folded",
            "ExitPlanMode",
            json!({"plan": huge_md}),
        );
        s.tool_result("toolu_plan_folded", "Approved.", false);
        let (_, cx) = open_lines(&mut app, &s.lines());
        click(cx, "tool-toggle:ExitPlanMode");

        let plan = find_by_prefix(cx, "plan-preview:");
        assert_no_stop(&plan, "plan preview holding a Show more button");
    }

    // Overflowing SendFeedback drafted report -> Tab stop, scrolls on keys.
    {
        let mut app = app();
        let mut s = Script::new("tab", DEMO_START_MS);
        s.ready().replay_done();
        s.tool(
            "msg_1",
            "toolu_fb",
            "SendFeedback",
            json!({"title": "Report", "details": long_md}),
        );
        let (_, cx) = open_lines(&mut app, &s.lines());
        click(cx, "tool-toggle:SendFeedback");

        let fb = find_by_prefix(cx, "feedback-draft:");
        assert_keyboard_scroller(&fb, "overflowing feedback draft");

        tab_until_scrolls(cx, "tool-call-feedback-text", true, 12);
        let y0 = bounds(cx, "tool-call-feedback-text").origin.y;
        press(cx, "down");
        assert_eq!(bounds(cx, "tool-call-feedback-text").origin.y, y0 - px(40.));
        press(cx, "home");
        assert_eq!(bounds(cx, "tool-call-feedback-text").origin.y, y0);
    }
}

/// `!bash` output (`UserMessage.tsx:372`, `bash-output-…`):
/// overflowing output is a Tab stop and scrolls vertically & sideways;
/// fitting output is not a stop.
#[test]
fn bang_bash_output_scroller() {
    // Overflowing vertically + horizontally.
    {
        let mut app = app();
        let mut s = Script::new("tab", DEMO_START_MS);
        s.ready().replay_done();
        let wide = format!("{}\n{}", "x".repeat(400), numbered_lines(40));
        s.user(&format!(
            "<bash-input>seq 1 40</bash-input><bash-stdout>{wide}</bash-stdout><bash-stderr></bash-stderr>"
        ));
        let (_, cx) = open_lines(&mut app, &s.lines());

        let node = find_by_prefix(cx, "bash-output-");
        assert_keyboard_scroller(&node, "overflowing !bash output");

        tab_until_scrolls(cx, "bash-stdout", true, 12);
        let y0 = bounds(cx, "bash-stdout").origin.y;
        let x0 = bounds(cx, "bash-stdout").origin.x;
        press(cx, "down");
        assert_eq!(bounds(cx, "bash-stdout").origin.y, y0 - px(40.));
        press(cx, "end");
        assert!(bounds(cx, "bash-stdout").origin.y < y0 - px(40.));
        press(cx, "home");
        assert_eq!(bounds(cx, "bash-stdout").origin.y, y0);

        press(cx, "right");
        assert_eq!(bounds(cx, "bash-stdout").origin.x, x0 - px(40.));
        press(cx, "left");
        assert_eq!(bounds(cx, "bash-stdout").origin.x, x0);
    }

    // Fitting output -> NOT a stop.
    {
        let mut app = app();
        let mut s = Script::new("tab", DEMO_START_MS);
        s.ready().replay_done();
        s.user("<bash-input>echo ok</bash-input><bash-stdout>ok</bash-stdout><bash-stderr></bash-stderr>");
        let (_, cx) = open_lines(&mut app, &s.lines());

        let node = find_by_prefix(cx, "bash-output-");
        assert_no_stop(&node, "short !bash output");
    }
}

/// SystemPill boxes (`SystemPill.tsx:290, :330, :431`):
/// reminder body, compaction summary, and opened hook failure reason.
#[test]
fn system_pill_scrollers() {
    let long = (1..=60)
        .map(|i| format!("Sentence {i} of a long system pill body that overflows its max height."))
        .collect::<Vec<_>>()
        .join("\n");

    // Reminder body: overflowing -> stop, fitting -> not a stop.
    for (body, expect_stop) in [(long.as_str(), true), ("Short reminder.", false)] {
        let mut app = app();
        let mut s = Script::new("tab", DEMO_START_MS);
        s.ready().replay_done();
        s.user(&format!(
            "<system-reminder>\n{body}\n</system-reminder>\nCarry on."
        ));
        s.text("msg_1", "Done.");
        s.result();
        let (view, cx) = open_lines(&mut app, &s.lines());
        let uuid = pill_uuid(&view, cx, |p| matches!(p, Pill::Reminder { .. }));
        toggle_pill(&view, cx, &uuid);

        let node = find_by_prefix(cx, "reminder-body-");
        if expect_stop {
            assert_keyboard_scroller(&node, "overflowing reminder body");
            tab_until_scrolls(cx, "reminder-body-text", true, 12);
            let y0 = bounds(cx, "reminder-body-text").origin.y;
            press(cx, "down");
            assert_eq!(bounds(cx, "reminder-body-text").origin.y, y0 - px(40.));
            press(cx, "home");
            assert_eq!(bounds(cx, "reminder-body-text").origin.y, y0);
        } else {
            assert_no_stop(&node, "short reminder body");
        }
    }

    // Compaction summary: overflowing -> stop, fitting -> not a stop.
    for (body, expect_stop) in [(long.as_str(), true), ("Short summary.", false)] {
        let mut app = app();
        let mut s = Script::new("tab", DEMO_START_MS);
        s.ready().replay_done();
        s.user("Carry on.");
        s.text("msg_1", "Ok.");
        s.result();
        s.compact_summary(body);
        let (view, cx) = open_lines(&mut app, &s.lines());
        let uuid = pill_uuid(&view, cx, |p| matches!(p, Pill::Compaction { .. }));
        toggle_pill(&view, cx, &uuid);

        let node = find_by_prefix(cx, "compact-body-");
        if expect_stop {
            assert_keyboard_scroller(&node, "overflowing compaction summary");
            tab_until_scrolls(cx, "compact-summary-text", true, 12);
            let y0 = bounds(cx, "compact-summary-text").origin.y;
            press(cx, "down");
            assert_eq!(bounds(cx, "compact-summary-text").origin.y, y0 - px(40.));
            press(cx, "home");
            assert_eq!(bounds(cx, "compact-summary-text").origin.y, y0);
        } else {
            assert_no_stop(&node, "short compaction summary");
        }
    }

    // Hook failure reason: opened & overflowing -> stop; opened & short -> not a stop.
    for (stderr, expect_stop) in [(long.as_str(), true), ("short error", false)] {
        let mut app = app();
        let mut s = Script::new("tab", DEMO_START_MS);
        s.ready();
        s.event(json!({"type": "sdk", "message": {
            "type": "system", "subtype": "hook_started", "uuid": "hook-started-1", "hook_id": "h1",
            "hook_name": "SessionStart", "hook_event": "SessionStart"}}));
        s.event(json!({"type": "sdk", "message": {
            "type": "system", "subtype": "hook_response", "uuid": "hook-response-1", "hook_id": "h1",
            "hook_name": "SessionStart", "hook_event": "SessionStart", "output": "", "stdout": "",
            "stderr": stderr, "exit_code": 2, "outcome": "error"}}));
        s.replay_done();
        let (_, cx) = open_lines(&mut app, &s.lines());

        // Click the hook pill header to expand the reason box.
        let pill_b = bounds(cx, "hook-failure-pill");
        cx.simulate_click(
            pill_b.origin + point(px(40.), px(10.)),
            Modifiers::default(),
        );
        settle(cx);

        let all = cx.update(|window, _| probe::all(window));
        let node = all
            .into_iter()
            .find(|n| node_id(n).ends_with("-reason"))
            .expect("opened hook failure reason node");
        if expect_stop {
            assert_keyboard_scroller(&node, "overflowing hook failure reason");
            tab_until_scrolls(cx, "hook-failure-reason-text", true, 12);
            let y0 = bounds(cx, "hook-failure-reason-text").origin.y;
            press(cx, "down");
            assert_eq!(
                bounds(cx, "hook-failure-reason-text").origin.y,
                y0 - px(40.)
            );
            press(cx, "home");
            assert_eq!(bounds(cx, "hook-failure-reason-text").origin.y, y0);
        } else {
            assert_no_stop(&node, "short hook failure reason");
        }
    }
}

/// RewindFilesButton changed-files list (`RewindFilesButton.tsx:170`):
/// overflowing list becomes a Tab stop in the modal and scrolls on keys;
/// short list is not a stop.
#[test]
fn rewind_files_list_scroller() {
    for (count, expect_stop) in [(30usize, true), (2, false)] {
        let mut app = app();
        let src = Arc::new(Source::default());
        src.set(|s| {
            s.session_id = Some("sess-1".into());
            let mut u = DisplayMessage::new(
                "u1",
                claudius_client::Role::User,
                vec![DisplayBlock::text("hello there")],
            );
            u.created_at = Some(1_700_000_000_000.0);
            let a = DisplayMessage::new(
                "a1",
                claudius_client::Role::Assistant,
                vec![DisplayBlock::text("hi")],
            );
            s.messages = vec![Arc::new(u), Arc::new(a)];
        });
        let files: Vec<String> = (1..=count)
            .map(|i| format!("src/module_{i:02}/file_{i:02}.rs"))
            .collect();
        src.reply(
            200,
            &json!({
                "result": {
                    "canRewind": true,
                    "filesChanged": files,
                    "insertions": 42,
                    "deletions": 7,
                }
            })
            .to_string(),
        );
        let (_, cx) = open_source(&mut app, &src, 900., 900.);

        // Open Restore files dialog via the prompt's footer button.
        let restore_btn = cx.update(|window, _| {
            probe::all(window)
                .into_iter()
                .find(|s| s.role() == Some(Role::Button) && s.name() == Some("Restore files"))
                .expect("Restore files button")
        });
        cx.simulate_click(restore_btn.bounds.unwrap().center(), Modifiers::default());
        settle(cx);

        let list = find_by_prefix(cx, "restore-files-list");
        if expect_stop {
            assert_keyboard_scroller(&list, "overflowing restore-files-list");
            // Tab inside the modal reaches restore-files-list and scrolls it.
            tab_until_scrolls(cx, "restore-files-first", true, 6);
            let y0 = bounds(cx, "restore-files-first").origin.y;
            press(cx, "down");
            assert_eq!(bounds(cx, "restore-files-first").origin.y, y0 - px(40.));
            let page = scroller::page_step(bounds(cx, "restore-files-list").size.height - px(2.));
            press(cx, "pagedown");
            assert_eq!(
                bounds(cx, "restore-files-first").origin.y,
                y0 - px(40.) - page
            );
            press(cx, "end");
            assert!(bounds(cx, "restore-files-first").origin.y < y0 - px(40.) - page);
            press(cx, "home");
            assert_eq!(bounds(cx, "restore-files-first").origin.y, y0);
            assert!(
                cx.debug_bounds("restore-files-dialog").is_some(),
                "dialog stays open while scrolling"
            );
        } else {
            assert_no_stop(&list, "short restore-files-list");
        }
    }
}

/// `.katex-display` horizontal scroller (`view/math_view.rs`):
/// wide display formula becomes a Tab stop and scrolls sideways on
/// ArrowRight / ArrowLeft; narrow display formula is not a stop.
#[test]
fn math_display_horizontal_scroller() {
    // Wide display formula overflowing 900 px bubble -> Tab stop, scrolls sideways.
    {
        let mut app = app();
        let wide_tex = (1..=30)
            .map(|i| format!("x_{{{i}}}"))
            .collect::<Vec<_>>()
            .join(" + ");
        let lines = script::turn(
            "tab",
            DEMO_START_MS,
            "Show it.",
            &format!("$$\n{wide_tex}\n$$"),
        );
        let (_, cx) = open_lines(&mut app, &lines);

        let node = cx.update(|window, _| {
            probe::all(window)
                .into_iter()
                .find(|s| {
                    node_id(s) == "scroll" && s.path.iter().any(|p| p.starts_with("math-block-"))
                })
                .expect("wide display math scroller")
        });
        assert_keyboard_scroller(&node, "wide display math scroller");

        let img_sel: &'static str = Box::leak(format!("math-image:{wide_tex}").into_boxed_str());
        tab_until_scrolls(cx, img_sel, false, 12);
        let x0 = bounds(cx, img_sel).origin.x;
        press(cx, "right");
        assert_eq!(bounds(cx, img_sel).origin.x, x0 - px(40.));
        press(cx, "right");
        assert_eq!(bounds(cx, img_sel).origin.x, x0 - px(80.));
        press(cx, "left");
        assert_eq!(bounds(cx, img_sel).origin.x, x0 - px(40.));
        press(cx, "left");
        assert_eq!(bounds(cx, img_sel).origin.x, x0);
    }

    // Narrow display formula fitting inside bubble -> NOT a stop.
    {
        let mut app = app();
        let narrow_tex = "a^2 + b^2 = c^2";
        let lines = script::turn(
            "tab",
            DEMO_START_MS,
            "Show it.",
            &format!("$$\n{narrow_tex}\n$$"),
        );
        let (_, cx) = open_lines(&mut app, &lines);

        let node = cx.update(|window, _| {
            probe::all(window)
                .into_iter()
                .find(|s| {
                    node_id(s) == "scroll" && s.path.iter().any(|p| p.starts_with("math-block-"))
                })
                .expect("narrow display math scroller")
        });
        assert_no_stop(&node, "narrow display math scroller");
    }
}
