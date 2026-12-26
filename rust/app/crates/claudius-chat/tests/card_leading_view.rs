//! The cards' small text on screen (U21p11g), in a headless GPUI window
//! (`TestAppContext`, CoreText): each card laid out as
//! `rust/scripts/tool-cards-layout.test.mjs` measures the TS one in
//! Chromium, at 1000 px (28px lines) and at 2xl (1600 px, 32px lines).
//!
//! In the TS a `text-[10px]` / `text-[11px]` / `text-[9px]` element sets a
//! font size and no line height, so below a card's header it takes the
//! message column's (`leading-7 2xl:leading-8`): the section labels, the
//! field labels and notes, the `<summary>`s, the subagent's messages, the
//! workflow's texts, each line of TaskBlock's, WorkflowBlock's and
//! JsonBlock's `<pre>`s, and the `<button>` / `<a>` boxes that inherit it
//! (the "Open" link, Resume, the file preview's toggle row).
//!
//! Each expectation is the script's `BASE` table at `l = 28` and its `XL`
//! table at `l = 32`, as `[y, height]` from the card's top (a ToolCall) or
//! its body's top (TaskBlock, WorkflowBlock, ProposeGoalBlock, whose
//! headers hold `text-xs`-relative 19.33px pills).
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_chat::TranscriptView;
use claudius_chat::cards::FileLink;
use claudius_chat::fixture::{CARDS_ROOT, DEMO_START_MS, EventLine, FixtureTranscripts};
use claudius_chat::script::Script;
use claudius_gpui_theme::ThemeName;
use gpui::{
    Bounds, Modifiers, Pixels, TestAppContext, TestDispatcher, VisualTestContext, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Light, cx);
    });
    cx
}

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

/// The session in a `width` px window (1400 px tall), its files in the
/// fixture's workspace.
fn open<'a>(
    app: &'a mut TestAppContext,
    lines: &[EventLine],
    width: f32,
) -> &'a mut VisualTestContext {
    let src = FixtureTranscripts::new();
    src.insert("s", lines);
    let source: Arc<dyn claudius_chat::TranscriptSource> = Arc::new(src);
    let (_, cx) = app.add_window_view(|_, cx| {
        let mut v = TranscriptView::new(source, "s", ThemeName::Light, cx);
        v.set_file_link(
            Some(FileLink {
                workspace_id: "ws1".into(),
                cwd: CARDS_ROOT.into(),
            }),
            cx,
        );
        v
    });
    cx.simulate_resize(size(px(width), px(1400.)));
    settle(cx);
    cx
}

fn bounds(cx: &mut VisualTestContext, selector: &str) -> Bounds<Pixels> {
    let leaked: &'static str = selector.to_owned().leak();
    cx.debug_bounds(leaked)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let b = bounds(cx, selector);
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

/// Each `(name, selector, [y, height])` against what is drawn, `y` from
/// the top of `from`; every mismatch is reported at once.
fn check(cx: &mut VisualTestContext, width: f32, from: &str, want: &[(&str, &str, [f32; 2])]) {
    let top = bounds(cx, from).origin.y;
    let mut bad = Vec::new();
    for (name, selector, expected) in want {
        let b = bounds(cx, selector);
        let got = [f32::from(b.origin.y - top), f32::from(b.size.height)];
        if got != *expected {
            bad.push(format!(
                "{name} ({selector}): {got:?}, Chromium {expected:?}"
            ));
        }
    }
    assert!(bad.is_empty(), "at {width} px:\n  {}", bad.join("\n  "));
}

/// 1000 px on 28px lines, 1600 px (2xl) on 32px.
const WIDTHS: [(f32, f32); 2] = [(1000., 28.), (1600., 32.)];

/// One turn with one call and, when given, its result.
fn single(name: &str, input: Value, result: Option<&str>) -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Go.");
    s.tool("msg_1", "toolu_1", name, input);
    if let Some(content) = result {
        s.tool_result("toolu_1", content, false);
    }
    s.lines()
}

/// A ToolCall's card, opened: `[y, height]` from its top.
fn call(width: f32, lines: &[EventLine], name: &str, want: &[(&str, &str, [f32; 2])]) {
    let mut app = app();
    let cx = open(&mut app, lines, width);
    click(cx, &format!("tool-toggle:{name}"));
    check(cx, width, &format!("tool-call:{name}"), want);
}

#[test]
fn a_tool_calls_body_texts_are_on_the_columns_lines() {
    let path = format!("{CARDS_ROOT}/src/main.rs");
    for (width, l) in WIDTHS {
        // Read: the input row with "Open" (L + 6), then the result.
        call(
            width,
            &single("Read", json!({"file_path": path}), Some("fn main() {}")),
            "Read",
            &[
                ("card", "tool-call:Read", [0., 2. * l + 165.]),
                ("head", "tool-call-input-head", [38., l + 6.]),
                ("inputLabel", "tool-call-input-label", [41., l]),
                ("open", "tool-call-open", [38., l + 6.]),
                ("inputPre", "tool-call-input", [l + 48., 64.]),
                (
                    "resultLabel",
                    "tool-call-result-label:result",
                    [l + 120., l],
                ),
                ("resultPre", "tool-call-result", [2. * l + 124., 32.]),
            ],
        );
        // Bash: no "Open", the row is one line.
        call(
            width,
            &single("Bash", json!({"command": "ls"}), Some("Cargo.toml")),
            "Bash",
            &[
                ("card", "tool-call:Bash", [0., 2. * l + 159.]),
                ("head", "tool-call-input-head", [38., l]),
                ("inputLabel", "tool-call-input-label", [38., l]),
                ("inputPre", "tool-call-input", [l + 42., 64.]),
                (
                    "resultLabel",
                    "tool-call-result-label:result",
                    [l + 114., l],
                ),
                ("resultPre", "tool-call-result", [2. * l + 118., 32.]),
            ],
        );
        // Edit: the field labels over their `text-xs` pres.
        call(
            width,
            &single(
                "Edit",
                json!({"file_path": path, "old_string": "a", "new_string": "b"}),
                Some("Updated."),
            ),
            "Edit",
            &[
                ("card", "tool-call:Edit", [0., 4. * l + 253.]),
                ("head", "tool-call-input-head", [38., l + 6.]),
                ("open", "tool-call-open", [38., l + 6.]),
                ("oldLabel", "tool-call-field-label:old_string", [l + 48., l]),
                (
                    "newLabel",
                    "tool-call-field-label:new_string",
                    [2. * l + 92., l],
                ),
                ("restPre", "tool-call-input", [3. * l + 136., 64.]),
                (
                    "resultLabel",
                    "tool-call-result-label:result",
                    [3. * l + 208., l],
                ),
            ],
        );
        // The plan's label (its preview is the column's own text).
        call(
            width,
            &single(
                "ExitPlanMode",
                json!({"plan": "Port the cards."}),
                Some("ok"),
            ),
            "ExitPlanMode",
            &[
                ("card", "tool-call:ExitPlanMode", [0., 3. * l + 111.]),
                ("planLabel", "card-label:plan", [38., l]),
                (
                    "resultLabel",
                    "tool-call-result-label:result",
                    [2. * l + 66., l],
                ),
            ],
        );
        // The drafted report's label and its note.
        call(
            width,
            &single(
                "SendFeedback",
                json!({"title": "Copy button missing"}),
                Some("ok"),
            ),
            "SendFeedback",
            &[
                ("card", "tool-call:SendFeedback", [0., 3. * l + 139.]),
                ("draftLabel", "card-label:drafted report", [38., l]),
                ("note", "tool-call-feedback-note", [l + 86., l]),
                (
                    "resultLabel",
                    "tool-call-result-label:result",
                    [2. * l + 94., l],
                ),
            ],
        );
    }
}

#[test]
fn the_files_an_mcp_call_returned_are_under_a_label_on_the_columns_line() {
    for (width, l) in WIDTHS {
        let mut s = Script::new("s", DEMO_START_MS);
        s.ready().replay_done();
        s.user("Go.");
        s.tool("msg_1", "toolu_M", "mcp__docs__fetch", json!({"q": "a"}));
        s.task_event(
            "task_started",
            json!({"task_id": "m1", "tool_use_id": "toolu_M", "description": "Fetch", "task_type": "mcp_task"}),
        );
        s.task_event(
            "task_notification",
            json!({"task_id": "m1", "tool_use_id": "toolu_M", "status": "completed",
                   "resource_links": [{"uri": "file:///tmp/a.txt", "name": "a.txt"}]}),
        );
        s.tool_result("toolu_M", "launched", false);
        call(
            width,
            &s.lines(),
            "mcp__docs__fetch",
            &[
                ("card", "tool-call:mcp__docs__fetch", [0., 3. * l + 187.]),
                (
                    "resultLabel",
                    "tool-call-result-label:result",
                    [l + 114., l],
                ),
                (
                    "filesLabel",
                    "card-label:files returned",
                    [2. * l + 158., l],
                ),
            ],
        );
    }
}

#[test]
fn a_file_previews_toggle_row_is_the_columns_line_tall() {
    let path = format!("{CARDS_ROOT}/logo.png");
    for (width, l) in WIDTHS {
        let mut app = app();
        let cx = open(
            &mut app,
            &single("Read", json!({"file_path": path}), Some("(image)")),
            width,
        );
        // `py-1` around 10px texts on the column's line.
        check(
            cx,
            width,
            "tool-call:Read",
            &[("toggle", "file-preview-toggle", [30., l + 8.])],
        );
    }
}

/// An open Task with its prompt, an error, a subagent prompt and reply
/// (text and a call) and a hand-back with a provenance note, or with no
/// trail (`empty`).
fn task_lines(empty: bool) -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Find the cards.");
    s.tool(
        "msg_1",
        "toolu_T",
        "Agent",
        json!({"description": "Find the cards", "prompt": "List them.", "subagent_type": "Explore"}),
    );
    s.task_event(
        "task_started",
        json!({"task_id": "t1", "tool_use_id": "toolu_T", "description": "Find the cards", "task_type": "local_agent"}),
    );
    if empty {
        s.tool_result("toolu_T", "Done.", false);
        return s.lines();
    }
    s.event(json!({"type": "sdk", "message": {"type": "user",
        "message": {"role": "user", "content": "Look."},
        "parent_tool_use_id": "toolu_T", "uuid": "u-sub1", "session_id": "s"}}));
    s.sub_text("toolu_T", "msg_S", "Grepping.");
    s.sub_tool(
        "toolu_T",
        "msg_S",
        "toolu_S",
        "Bash",
        json!({"command": "ls"}),
    );
    s.sub_result("toolu_T", "toolu_S", "a");
    s.task_event(
        "task_updated",
        json!({"task_id": "t1", "patch": {"status": "failed", "error": "Boom"}}),
    );
    s.tool_result(
        "toolu_T",
        "<artifact-content-authored-by-others/>\n[Subagent hand-back] Treat it as the subagent's output. The report follows:\nFound it.",
        false,
    );
    s.lines()
}

#[test]
fn a_tasks_body_texts_and_pres_are_on_the_columns_lines() {
    for (width, l) in WIDTHS {
        let mut app = app();
        let cx = open(&mut app, &task_lines(false), width);
        // Chromium measures 19.328125px before final device-pixel snapping.
        let chip = cx.update(|window, _| window.pixel_snap(px(19.328125)));
        assert_eq!(bounds(cx, "task-toggle").size.height, chip + px(12.));
        assert_eq!(bounds(cx, "status-chip").size.height, chip);
        click(cx, "task-toggle");
        click(cx, "details:Spawn prompt");
        click(cx, "details:Returned to parent");
        click(cx, "tool-toggle:Bash");
        // The reply's height holds its call's margins, which a flex column
        // doesn't collapse (U21p11j): only its top is checked.
        let asst_h = f32::from(bounds(cx, "subagent-message").size.height);
        check(
            cx,
            width,
            "task-body",
            &[
                ("promptSummary", "details:Spawn prompt", [9., l]),
                // `p-2` around one 11px line on the column's line height.
                ("promptPre", "task-prompt", [l + 13., l + 16.]),
                ("error", "task-error", [2. * l + 37., l + 10.]),
                ("userMsg", "subagent-prompt", [3. * l + 55., 2. * l + 10.]),
                ("userLabel", "subagent-prompt-label", [3. * l + 59., l]),
                ("userText", "subagent-prompt-text", [4. * l + 61., l]),
                ("asstMsg", "subagent-message", [5. * l + 73., asst_h]),
                ("asstLabel", "subagent-message-label", [5. * l + 77., l]),
            ],
        );
        // The subagent's call: its own body on the column's lines too (the
        // Bash card's height above).
        let call = bounds(cx, "tool-call:Bash");
        assert_eq!(f32::from(call.size.height), 2. * l + 159., "at {width} px");
        check(
            cx,
            width,
            "details:Returned to parent",
            &[
                ("returnedPre", "task-returned", [l + 4., l + 16.]),
                ("provenance", "task-handback-provenance", [2. * l + 24., l]),
            ],
        );

        let mut app = self::app();
        let cx = open(&mut app, &task_lines(true), width);
        click(cx, "task-toggle");
        click(cx, "details:Spawn prompt");
        check(
            cx,
            width,
            "task-body",
            &[
                ("promptSummary", "details:Spawn prompt", [9., l]),
                ("empty", "task-empty", [2. * l + 37., l]),
            ],
        );
    }
}

/// Five short lines: no sideways scrollbar under the `whitespace-pre` box.
const SCRIPT: &str = "export const meta = {\n  name: \"port\", description: \"Port the cards\",\n  phases: [{ title: \"Read\", detail: \"the TS\" }, { title: \"Write\" }],\n};\nawait agent(\"go\");";

#[test]
fn a_failed_workflows_resume_button_and_body_are_on_the_columns_lines() {
    for (width, l) in WIDTHS {
        let mut s = Script::new("s", DEMO_START_MS);
        s.ready().replay_done();
        s.user("Port the cards.");
        s.tool(
            "msg_1",
            "toolu_W",
            "Workflow",
            json!({"script": SCRIPT, "args": {"target": "cards"}}),
        );
        s.task_event(
            "task_started",
            json!({"task_id": "w1", "tool_use_id": "toolu_W", "description": "port", "task_type": "local_workflow", "workflow_name": "port"}),
        );
        s.task_event(
            "task_updated",
            json!({"task_id": "w1", "patch": {"status": "failed"}}),
        );
        s.tool_result(
            "toolu_W",
            &json!({"error": "Boom", "runId": "r1", "transcriptDir": "/tmp/t"}).to_string(),
            true,
        );
        let mut app = app();
        let cx = open(&mut app, &s.lines(), width);
        if cx.debug_bounds("workflow-body").is_none() {
            click(cx, "workflow-toggle");
        }
        for summary in ["Args", "Raw output", "Show script"] {
            click(cx, &format!("details:{summary}"));
        }
        // The header row is Resume's height (L + 6), over the toggle.
        check(
            cx,
            width,
            "workflow-block",
            &[
                ("resume", "workflow-resume", [1., l + 6.]),
                ("body", "workflow-body", [l + 7., 24. * l + 149.]),
            ],
        );
        check(
            cx,
            width,
            "workflow-body",
            &[
                ("description", "workflow-description", [9., l]),
                ("phasesLabel", "card-label:Phases", [l + 17., l]),
                ("phase1", "workflow-phase:1", [2. * l + 21., l]),
                ("phase2", "workflow-phase:2", [3. * l + 25., l]),
                ("phasesNote", "workflow-phases-note", [4. * l + 29., l]),
                ("error", "workflow-error", [5. * l + 37., l + 10.]),
                ("run", "workflow-run", [6. * l + 55., 2. * l + 2.]),
                ("argsSummary", "details:Args", [8. * l + 65., l]),
                ("rawSummary", "details:Raw output", [12. * l + 93., l]),
                ("scriptSummary", "details:Show script", [18. * l + 121., l]),
                (
                    "scriptPre",
                    "workflow-script",
                    [19. * l + 125., 5. * l + 16.],
                ),
            ],
        );
    }
}

#[test]
fn a_finished_workflows_result_and_folded_dump_are_on_the_columns_lines() {
    let mut out = serde_json::Map::new();
    out.insert("summary".into(), json!("Ported."));
    out.insert("runId".into(), json!("r1"));
    for i in 0..14 {
        out.insert(format!("k{i}"), json!(i));
    }
    for (width, l) in WIDTHS {
        let mut s = Script::new("s", DEMO_START_MS);
        s.ready().replay_done();
        s.user("Port the cards.");
        s.tool("msg_1", "toolu_D", "Workflow", json!({"script": SCRIPT}));
        // A live call has a task (its placeholder, then the engine's), whose
        // status is the card's.
        s.task_event(
            "task_started",
            json!({"task_id": "w3", "tool_use_id": "toolu_D", "description": "port", "task_type": "local_workflow", "workflow_name": "port"}),
        );
        s.task_event(
            "task_updated",
            json!({"task_id": "w3", "patch": {"status": "completed"}}),
        );
        s.tool_result("toolu_D", &Value::Object(out.clone()).to_string(), false);
        let mut app = app();
        let cx = open(&mut app, &s.lines(), width);
        if cx.debug_bounds("workflow-body").is_none() {
            click(cx, "workflow-toggle");
        }
        click(cx, "details:Raw output");
        click(cx, "json-block-fold");
        click(cx, "details:Show script");
        check(
            cx,
            width,
            "workflow-body",
            &[
                ("body", "workflow-body", [0., 15. * l + 421.]),
                ("resultLabel", "card-label:Result", [5. * l + 37., l]),
                ("rawSummary", "details:Raw output", [7. * l + 89., l]),
                ("fold", "json-block-fold", [8. * l + 93., l]),
                // `max-h-72`: 18 lines of 28 / 32 px run past 288.
                ("rawPre", "json-block", [9. * l + 97., 288.]),
                ("scriptSummary", "details:Show script", [9. * l + 393., l]),
            ],
        );
    }
}

#[test]
fn a_running_workflows_live_summary_is_on_the_columns_line() {
    for (width, l) in WIDTHS {
        let mut s = Script::new("s", DEMO_START_MS);
        s.ready().replay_done();
        s.user("Port the cards.");
        s.running(true);
        s.tool("msg_1", "toolu_R", "Workflow", json!({"script": SCRIPT}));
        s.task_event(
            "task_started",
            json!({"task_id": "w2", "tool_use_id": "toolu_R", "description": "port", "task_type": "local_workflow", "workflow_name": "port"}),
        );
        s.task_event(
            "task_progress",
            json!({"task_id": "w2", "usage": {"total_tokens": 10, "tool_uses": 1, "duration_ms": 1000}, "summary": "Phase 1: reading"}),
        );
        let mut app = app();
        let cx = open(&mut app, &s.lines(), width);
        check(
            cx,
            width,
            "workflow-body",
            &[
                ("live", "workflow-live-summary", [l + 17., l + 8.]),
                ("phasesLabel", "card-label:Phases", [2. * l + 33., l]),
            ],
        );
    }
}

#[test]
fn a_proposed_goals_label_and_note_are_on_the_columns_lines() {
    for (width, l) in WIDTHS {
        let mut s = Script::new("s", DEMO_START_MS);
        s.ready().replay_done();
        s.user("Make the tests pass.");
        s.tool(
            "msg_1",
            "toolu_G",
            "ProposeGoal",
            json!({"condition": "All tests pass"}),
        );
        s.tool_result(
            "toolu_G",
            &json!({"condition": "All tests pass", "askUser": false}).to_string(),
            false,
        );
        let mut app = app();
        let cx = open(&mut app, &s.lines(), width);
        click(cx, "propose-goal-toggle");
        check(
            cx,
            width,
            "propose-goal-body",
            &[
                ("body", "propose-goal-body", [0., 2. * l + 61.]),
                ("label", "card-label:Completion condition", [9., l]),
                ("condition", "goal-condition", [l + 13., 32.]),
                ("note", "goal-note", [l + 53., l]),
            ],
        );

        // Before its result: "Proposing a goal…" on the column's line.
        let mut s = Script::new("s", DEMO_START_MS);
        s.ready().replay_done();
        s.user("Make the tests pass.");
        s.running(true);
        s.tool("msg_1", "toolu_G", "ProposeGoal", json!({}));
        let mut app = self::app();
        let cx = open(&mut app, &s.lines(), width);
        if cx.debug_bounds("propose-goal-body").is_none() {
            click(cx, "propose-goal-toggle");
        }
        check(
            cx,
            width,
            "propose-goal-body",
            &[
                ("body", "propose-goal-body", [0., 3. * l + 29.]),
                ("proposing", "goal-proposing", [l + 13., l]),
                ("note", "goal-note", [2. * l + 21., l]),
            ],
        );
    }
}

#[test]
fn three_header_lines_keep_fractional_leading_until_the_outer_edges_snap() {
    use gpui::{
        Context, InteractiveElement, IntoElement, ParentElement, Render, Styled, Window, div,
    };

    struct Stack;
    impl Render for Stack {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().child(
                div()
                    .flex()
                    .flex_col()
                    .debug_selector(|| "stack".into())
                    .children((0..3).map(|_| {
                        let mut line = div().text_size(px(10.)).line_height(px(40. / 3.));
                        line.text_style().fractional_line_height = Some(true);
                        line.border_1().py(px(2.)).child("Running")
                    })),
            )
        }
    }

    let mut app = app();
    let (_, cx) = app.add_window_view(|_, _| Stack);
    settle(cx);
    // Three 13⅓px lines plus 6px of padding and borders per pill.
    assert_eq!(bounds(cx, "stack").size.height, px(58.));
}
