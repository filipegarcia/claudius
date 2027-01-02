//! The tool cards in a headless GPUI window (`TestAppContext`, CoreText):
//! every kind renders, a card opens and closes, a long result folds behind
//! "Show more", a running call's timer ticks once a second and stops when
//! the result lands, a failed call shows its error, and the links record
//! their action. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Duration;

use claudius_chat::TranscriptView;
use claudius_chat::cards::{CallStatus, Card, FileLink};
use claudius_chat::fixture::{CARDS_ROOT, DEMO_START_MS, EventLine, FixtureTranscripts};
use claudius_chat::rows::{AssistantBlock, Row};
use claudius_chat::script::{self, Script};
use claudius_chat::verbose::Verbose;
use claudius_chat::view::CardAction;
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Entity, Modifiers, ScrollDelta, ScrollEvent, ScrollSource, TestAppContext,
    TestDispatcher, TouchPhase, VisualTestContext, point, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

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

fn open<'a>(
    app: &'a mut TestAppContext,
    src: &Arc<FixtureTranscripts>,
    session: &str,
    height: f32,
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    let source: Arc<dyn claudius_chat::TranscriptSource> = src.clone();
    let session = session.to_owned();
    // Under the app's `Root`, which makes the selection.
    let mut view = None;
    let (_, cx) = app.add_window_view(|window, cx| {
        let v = cx.new(|cx| TranscriptView::new(source, session, ThemeName::Light, cx));
        view = Some(v.clone());
        gpui_kit::base::Root::new(v, window, cx)
    });
    cx.simulate_resize(size(px(1000.), px(height)));
    settle(cx);
    (view.expect("the transcript"), cx)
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

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

fn source(id: &str, lines: &[EventLine]) -> Arc<FixtureTranscripts> {
    let src = FixtureTranscripts::new();
    src.insert(id, lines);
    Arc::new(src)
}

fn update(
    view: &Entity<TranscriptView>,
    cx: &mut VisualTestContext,
    f: impl FnOnce(&mut TranscriptView, &mut gpui::Context<TranscriptView>),
) {
    cx.update(|_, cx| view.update(cx, f));
    settle(cx);
}

fn read<R>(
    view: &Entity<TranscriptView>,
    cx: &mut VisualTestContext,
    f: impl FnOnce(&TranscriptView) -> R,
) -> R {
    cx.update(|_, cx| f(view.read(cx)))
}

/// The first call card named `id`'s status in the view's rows.
fn status(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, id: &str) -> CallStatus {
    read(view, cx, |v| {
        v.transcript()
            .rows
            .iter()
            .find_map(|r| match r {
                Row::Assistant(a) => a.blocks.iter().find_map(|b| match b {
                    AssistantBlock::Tool(t) if t.id == id => match &t.card {
                        Card::Call(c) => Some(c.status),
                        _ => None,
                    },
                    _ => None,
                }),
                _ => None,
            })
            .expect("the card")
    })
}

/// The card key of the call `id` (its toggle).
fn card_key(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, id: &str) -> String {
    read(view, cx, |v| {
        v.transcript()
            .rows
            .iter()
            .find_map(|r| match r {
                Row::Assistant(a) => a.blocks.iter().find_map(|b| match b {
                    AssistantBlock::Tool(t) if t.id == id => Some(t.card.key().to_owned()),
                    _ => None,
                }),
                _ => None,
            })
            .expect("the card")
    })
}

/// One turn with a single call.
fn single(name: &str, input: serde_json::Value, result: Option<(&str, bool)>) -> Vec<EventLine> {
    let mut s = Script::new("one", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Go.");
    s.tool("msg_1", "toolu_1", name, input);
    if let Some((content, is_error)) = result {
        s.tool_result("toolu_1", content, is_error);
    }
    s.lines()
}

#[test]
fn every_card_kind_renders_collapsed() {
    let mut app = app();
    let src = source(
        "cards",
        &script::tool_cards("cards", DEMO_START_MS, CARDS_ROOT, true),
    );
    let (_, cx) = open(&mut app, &src, "cards", 2400.);
    for sel in [
        "tool-call:Read",
        "tool-call:Grep",
        "tool-call:Glob",
        "tool-call:Bash",
        "tool-call:Edit",
        "tool-call:Write",
        "tool-call:WebFetch",
        "tool-call:WebSearch",
        "tool-call:mcp__linear__create_issue",
        "tool-call:AskUserQuestion",
        "tool-call:ExitPlanMode",
        "task-block",
        "workflow-block",
        "propose-goal-block",
        "tool-call-ok",
        "tool-call-error",
        "tool-call-not-run",
        "tool-call-running",
        "tool-call-answer-pill",
        "tool-call-path",
    ] {
        assert!(drawn(cx, sel), "{sel}");
    }
    for sel in ["tool-call-body", "task-body", "workflow-body"] {
        assert!(!drawn(cx, sel), "{sel} starts closed");
    }
}

#[test]
fn a_card_opens_on_a_click_and_closes_on_the_next() {
    let mut app = app();
    let src = source(
        "one",
        &single(
            "WebFetch",
            json!({"url": "https://example.com", "prompt": "Title?"}),
            Some(("Example Domain", false)),
        ),
    );
    let (_, cx) = open(&mut app, &src, "one", 800.);
    assert!(!drawn(cx, "tool-call-body"));
    click(cx, "tool-toggle:WebFetch");
    for sel in ["tool-call-body", "tool-call-input", "tool-call-result"] {
        assert!(drawn(cx, sel), "{sel}");
    }
    assert!(!drawn(cx, "card-more"), "a short result doesn't fold");
    click(cx, "tool-toggle:WebFetch");
    assert!(!drawn(cx, "tool-call-body"));
}

#[test]
fn ultra_verbose_opens_the_cards() {
    let mut app = app();
    let src = source(
        "one",
        &single("Grep", json!({"pattern": "x"}), Some(("a.rs", false))),
    );
    let (view, cx) = open(&mut app, &src, "one", 800.);
    update(&view, cx, |v, cx| v.set_verbose(Verbose::UltraVerbose, cx));
    assert!(drawn(cx, "tool-call-body"));
}

#[test]
fn a_long_result_folds_behind_show_more_and_the_fold_resets_when_the_card_closes() {
    let mut app = app();
    let long: String = (0..400)
        .map(|i| format!("line {i:04} of the build output\n"))
        .collect();
    let src = source(
        "one",
        &single("Bash", json!({"command": "make"}), Some((&long, false))),
    );
    let (view, cx) = open(&mut app, &src, "one", 900.);
    click(cx, "tool-toggle:Bash");
    assert!(drawn(cx, "card-more"));
    let key = card_key(&view, cx, "toolu_1");
    let cut = claudius_chat::text::fold_cut(&long, claudius_chat::rows::FOLD_BYTES).unwrap();
    let hidden = long.len() - cut;
    let label = format!(
        "card-more-label:Show more ({})",
        claudius_chat::view::kb(hidden)
    );
    assert!(drawn(cx, Box::leak(label.into_boxed_str())));
    click(cx, "card-more");
    assert!(drawn(cx, "card-more-label:Show less"));
    assert!(read(&view, cx, |v| v
        .options()
        .toggled
        .contains(&format!("{key}/result/more"))));
    click(cx, "tool-toggle:Bash");
    click(cx, "tool-toggle:Bash");
    // React unmounts the body: a reopened card folds again.
    assert!(!read(&view, cx, |v| v
        .options()
        .toggled
        .contains(&format!("{key}/result/more"))));
    assert!(drawn(cx, "card-more"));
}

#[test]
fn a_huge_input_folds() {
    let mut app = app();
    let big = "fn main() {}\n".repeat(800);
    let src = source(
        "one",
        &single("Bash", json!({"command": big}), Some(("ok", false))),
    );
    let (_, cx) = open(&mut app, &src, "one", 900.);
    click(cx, "tool-toggle:Bash");
    assert!(drawn(cx, "tool-call-input"));
    assert!(drawn(cx, "card-more"));
}

#[test]
fn a_failed_call_shows_its_error() {
    let mut app = app();
    let src = source(
        "one",
        &single(
            "Bash",
            json!({"command": "false"}),
            Some(("exit code 1", true)),
        ),
    );
    let (_, cx) = open(&mut app, &src, "one", 800.);
    assert!(drawn(cx, "tool-call-error"));
    assert!(!drawn(cx, "tool-call-ok"));
    click(cx, "tool-toggle:Bash");
    assert!(drawn(cx, "tool-call-result-error"));
    assert!(!drawn(cx, "tool-call-result"));
}

#[test]
fn a_running_timer_ticks_each_second_and_stops_when_the_result_lands() {
    let mut app = app();
    let mut s = Script::new("run", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Run the tests.");
    s.running(true);
    s.tool("msg_1", "toolu_1", "Bash", json!({"command": "cargo test"}));
    let history = s.take();
    s.tool_result("toolu_1", "ok", false);
    s.result().running(false);
    let src = FixtureTranscripts::new();
    src.insert_streaming("run", &history, s.lines());
    let src = Arc::new(src);
    let (view, cx) = open(&mut app, &src, "run", 800.);
    let CallStatus::Running {
        since: Some(since), ..
    } = status(&view, cx, "toolu_1")
    else {
        panic!("running with a start")
    };
    assert!(read(&view, cx, |v| v.ticking()));
    update(&view, cx, |v, cx| v.set_now(since + 5_400., cx));
    assert!(drawn(cx, "tool-call-elapsed:5s"));
    update(&view, cx, |v, cx| v.set_now(since + 83_000., cx));
    assert!(drawn(cx, "tool-call-elapsed:1m 23s"));
    let t0 = read(&view, cx, |v| v.ticks());
    for _ in 0..3 {
        cx.executor().advance_clock(Duration::from_secs(1));
        settle(cx);
    }
    assert_eq!(read(&view, cx, |v| v.ticks()), t0 + 3);
    while src.advance("run") {}
    settle(cx);
    assert_eq!(status(&view, cx, "toolu_1"), CallStatus::Ok);
    assert!(!read(&view, cx, |v| v.ticking()));
    assert!(!drawn(cx, "tool-call-elapsed:1m 23s"));
    let t1 = read(&view, cx, |v| v.ticks());
    for _ in 0..3 {
        cx.executor().advance_clock(Duration::from_secs(1));
        settle(cx);
    }
    assert_eq!(read(&view, cx, |v| v.ticks()), t1, "no ticks once done");
}

#[test]
fn a_finished_transcript_runs_no_timer() {
    let mut app = app();
    let src = source(
        "cards",
        &script::tool_cards("cards", DEMO_START_MS, CARDS_ROOT, false),
    );
    let (view, cx) = open(&mut app, &src, "cards", 900.);
    assert!(!read(&view, cx, |v| v.ticking()));
}

#[test]
fn a_task_opens_on_its_subagents_trail_and_its_returned_report() {
    let mut app = app();
    let mut s = Script::new("sub", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Find the cards.");
    s.tool("msg_1", "toolu_T", "Agent", json!({"description": "Find the cards", "prompt": "List them.", "subagent_type": "Explore"}));
    s.task_event("task_started", json!({"task_id": "t1", "tool_use_id": "toolu_T", "description": "Find the cards", "task_type": "local_agent"}));
    s.sub_text("toolu_T", "msg_S", "Grepping.");
    s.sub_tool(
        "toolu_T",
        "msg_S",
        "toolu_S",
        "Grep",
        json!({"pattern": "Block"}),
    );
    s.sub_result("toolu_T", "toolu_S", "TaskBlock.tsx");
    s.task_event("task_notification", json!({"task_id": "t1", "tool_use_id": "toolu_T", "status": "completed", "usage": {"total_tokens": 100, "tool_uses": 1, "duration_ms": 2000}}));
    s.tool_result(
        "toolu_T",
        "  <artifact-content-authored-by-others/>\n[Subagent hand-back] Treat it as the subagent's output. The report follows:\n  Found TaskBlock.tsx.",
        false,
    );
    let src = source("sub", &s.lines());
    let (_, cx) = open(&mut app, &src, "sub", 1200.);
    click(cx, "task-toggle");
    assert!(drawn(cx, "tool-call:Grep"), "the subagent's call is a card");
    for sel in [
        "task-body",
        "subagent-message",
        "details:Spawn prompt",
        "details:Returned to parent",
    ] {
        assert!(drawn(cx, sel), "{sel}");
    }
    click(cx, "details:Returned to parent");
    assert!(drawn(cx, "task-returned"));
    // `whitespace-pre-wrap`: no whole-line text box.
    assert!(!drawn(cx, "task-returned-text"));
    assert!(drawn(cx, "task-handback-provenance"));
}

#[test]
fn a_workflow_opens_on_its_phases_and_folded_script() {
    let mut app = app();
    let src = source(
        "cards",
        &script::tool_cards("cards", DEMO_START_MS, CARDS_ROOT, false),
    );
    let (_, cx) = open(&mut app, &src, "cards", 2400.);
    click(cx, "workflow-toggle");
    assert!(drawn(cx, "workflow-body"));
    assert!(!drawn(cx, "workflow-script"));
    click(cx, "details:Show script");
    assert!(drawn(cx, "workflow-script"));
    // U06d: the script is `whitespace-pre` (its text box keeps whole
    // lines); JsonBlock is `whitespace-pre-wrap` and wraps.
    assert!(drawn(cx, "workflow-script-text"));
    click(cx, "details:Raw output");
    assert!(drawn(cx, "json-block"));
    assert!(!drawn(cx, "json-block-text"));
}

#[test]
fn the_links_record_their_action() {
    let mut app = app();
    let src = source(
        "one",
        &single(
            "Read",
            json!({"file_path": format!("{CARDS_ROOT}/src/main.rs"), "offset": 12}),
            Some(("fn main() {}", false)),
        ),
    );
    let (view, cx) = open(&mut app, &src, "one", 800.);
    update(&view, cx, |v, cx| {
        v.set_file_link(
            Some(FileLink {
                workspace_id: "ws1".into(),
                cwd: CARDS_ROOT.into(),
            }),
            cx,
        )
    });
    // A drag over the path copies it and opens nothing (GF269).
    let b = cx.debug_bounds("tool-call-path").unwrap();
    let (left, none) = (gpui::MouseButton::Left, gpui::Modifiers::none());
    let end = b.top_right() + point(px(-1.), px(6.));
    cx.simulate_mouse_down(b.origin + point(px(0.), px(6.)), left, none);
    cx.simulate_mouse_move(end, left, none);
    cx.simulate_mouse_up(end, left, none);
    settle(cx);
    let copied = cx.update(gpui_kit::base::TextSelection::selected_text);
    assert!(
        copied.ends_with("src/main.rs") && !copied.contains('\n'),
        "{copied}"
    );
    assert!(read(&view, cx, |v| v.actions().is_empty()));
    click(cx, "tool-call-path");
    click(cx, "tool-toggle:Read");
    click(cx, "tool-call-open");
    let actions = read(&view, cx, |v| v.actions().to_vec());
    let [CardAction::OpenFiles(f), CardAction::OpenInEditor(e)] = actions.as_slice() else {
        panic!("{actions:?}")
    };
    assert_eq!(f.href, "/ws1/files?path=src%2Fmain.rs&line=12");
    assert_eq!(e.url, format!("vscode://file/{CARDS_ROOT}/src/main.rs:12"));
}

/// U21p11 (CC 2.1.335, `cc-parity-2.1.335-file-line-link`): a reply's
/// inline code that reads as a file of the workspace is a link to the Files
/// page at the line it names (`Markdown.tsx`'s `InlineCode`): drawn in the
/// line as the code chip, titled "Open in Files at line N", and a click
/// opens `/<ws>/files?path=…&line=N` in this window. A span that is no
/// workspace file stays code, and so does every span with no workspace.
#[test]
fn an_inline_code_path_opens_the_files_page_at_its_line() {
    let mut app = app();
    let reply = format!(
        "It's covered in `README.md:84` \u{2014} not `npm run build`, nor `/elsewhere/a.ts`, but `{CARDS_ROOT}/src/main.rs#L3`."
    );
    let src = source(
        "one",
        &script::turn("one", DEMO_START_MS, "Where is the dev setup?", &reply),
    );
    // Root owns the window's drag selection and copy handlers.
    use gpui::AppContext as _;
    let mut transcript = None;
    let (_, cx) = app.add_window_view(|window, cx| {
        let v = cx.new(|cx| TranscriptView::new(src, "one", ThemeName::Light, cx));
        transcript = Some(v.clone());
        gpui_kit::base::Root::new(v, window, cx)
    });
    let view = transcript.unwrap();
    cx.simulate_resize(size(px(1000.), px(800.)));
    settle(cx);
    let link = "inline-code-link:README.md:84";
    assert!(!drawn(cx, link), "no workspace: plain code");
    update(&view, cx, |v, cx| {
        v.set_file_link(
            Some(FileLink {
                workspace_id: "ws1".into(),
                cwd: CARDS_ROOT.into(),
            }),
            cx,
        )
    });
    assert!(drawn(cx, link));
    let abs: &'static str = format!("inline-code-link:{CARDS_ROOT}/src/main.rs#L3").leak();
    assert!(drawn(cx, abs));
    assert!(!drawn(cx, "inline-code-link:npm run build"));
    assert!(!drawn(cx, "inline-code-link:/elsewhere/a.ts"));
    // In the reply's first line, after "It's covered in ", one line tall.
    let state = read(&view, cx, |v| {
        v.transcript().rows.iter().find_map(|r| match r {
            Row::Assistant(m) => v.markdown_state(&m.uuid, 0),
            _ => None,
        })
    })
    .expect("the reply's markdown");
    let block = cx.update(|_, cx| state.read(cx).bounds());
    let chip = cx.debug_bounds(link).unwrap();
    assert!(
        chip.origin.x > block.origin.x + px(60.),
        "{chip:?} in {block:?}"
    );
    assert!(chip.origin.y >= block.origin.y && chip.origin.y < block.origin.y + px(10.));
    assert!(
        chip.size.height > px(10.) && chip.size.height < px(24.),
        "{chip:?}"
    );

    // Its title shows on a hover.
    let tooltip = "tooltip: Open in Files at line 84";
    assert!(!drawn(cx, tooltip));
    cx.simulate_mouse_move(chip.center(), None, Modifiers::none());
    settle(cx);
    cx.executor().advance_clock(Duration::from_millis(600));
    settle(cx);
    assert!(drawn(cx, tooltip));

    click(cx, link);
    click(cx, abs);
    let actions = read(&view, cx, |v| v.actions().to_vec());
    let [CardAction::OpenFiles(readme), CardAction::OpenFiles(main)] = actions.as_slice() else {
        panic!("{actions:?}")
    };
    assert_eq!(readme.href, "/ws1/files?path=README.md&line=84");
    assert_eq!(
        (readme.workspace_id.as_str(), readme.rel_path.as_str()),
        ("ws1", "README.md")
    );
    assert_eq!(main.href, "/ws1/files?path=src%2Fmain.rs&line=3");
    assert_eq!(main.rel_path, "src/main.rs");

    // Drag inside the chip in both directions. The copy projection must
    // use the same byte range as the painted selection, without opening it.
    let advance = (chip.size.width - px(8.)) / 12.;
    let at = |n: f32| point(chip.left() + px(4.) + advance * n, chip.center().y);
    use gpui::MouseButton::Left;
    for (from, to, expected) in [(at(2.), at(6.), "ADME"), (at(9.), at(4.), "ME.md")] {
        cx.simulate_mouse_move(from, None, Modifiers::none());
        cx.simulate_mouse_down(from, Left, Modifiers::none());
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
        for k in 1..=4 {
            cx.simulate_mouse_move(
                from + (to - from) * (k as f32 / 4.),
                Some(Left),
                Modifiers::none(),
            );
            cx.update(|window, cx| {
                let _ = window.draw(cx);
            });
        }
        cx.simulate_mouse_up(to, Left, Modifiers::none());
        settle(cx);
        assert_eq!(
            cx.update(gpui_kit::base::TextSelection::selected_text),
            expected
        );
        assert_eq!(read(&view, cx, |v| v.actions().len()), 2);
    }
}

/// U21p11a's log: a reply that reads `lib.rs` and runs Claude's own `cd
/// packages/web` (its `cwd_changed`, `source: "cd"`), then a prompt and a
/// reply after it, and a worktree switch (the live folder only). Each turn
/// names a file in inline code. The second item: where the `cd` falls.
fn cd_log() -> (Vec<EventLine>, usize) {
    let mut s = Script::new("cd", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Where is it?").running(true);
    s.text("msg_A", "Before: `index.ts:3`.");
    s.tool(
        "msg_A",
        "toolu_read_a",
        "Read",
        json!({"file_path": "lib.rs"}),
    );
    s.tool_result("toolu_read_a", "fn a() {}", false);
    s.tool(
        "msg_A",
        "toolu_cd",
        "Bash",
        json!({"command": "cd packages/web"}),
    );
    s.tool_result("toolu_cd", "", false);
    let before = s.take();
    s.event(
        json!({"type": "cwd_changed", "cwd": format!("{CARDS_ROOT}/packages/web"), "source": "cd"}),
    );
    s.result().running(false);
    s.user("And `index.ts:5`?").running(true);
    s.text("msg_B", "After: `index.ts:4`.");
    s.tool(
        "msg_B",
        "toolu_read_b",
        "Read",
        json!({"file_path": "lib.rs"}),
    );
    s.tool_result("toolu_read_b", "fn b() {}", false);
    s.event(json!({"type": "cwd_changed", "cwd": format!("{CARDS_ROOT}/.claude/worktrees/x"), "source": "worktree"}));
    s.result().running(false);
    let mut lines = before;
    let at = lines.len();
    lines.extend(s.lines());
    (lines, at)
}

/// U21p11a (CC 2.1.337, `linkCwdByMessage`, MessageList.tsx:243-252,
/// :704-705): each row resolves its file links against the folder Claude
/// was in when it was written. The reply that ran the `cd` keeps the
/// workspace root; the prompt and the reply after it take
/// `packages/web`, in their inline code and their tool rows alike; the
/// worktree switch (the live `agentCwd`) moves none. The same whether the
/// transcript is read whole or streamed event by event (a patch).
#[test]
fn each_row_links_against_the_folder_it_was_written_in() {
    let (log, at) = cd_log();
    for streamed in [false, true] {
        let mut app = app();
        let src = FixtureTranscripts::new();
        if streamed {
            src.insert_streaming("cd", &log[..at], log[at..].to_vec());
        } else {
            src.insert("cd", &log);
        }
        let src = Arc::new(src);
        let (view, cx) = open(&mut app, &src, "cd", 1600.);
        update(&view, cx, |v, cx| {
            v.set_file_link(
                Some(FileLink {
                    workspace_id: "ws1".into(),
                    cwd: CARDS_ROOT.into(),
                }),
                cx,
            )
        });
        while streamed && src.advance("cd") {
            settle(cx);
        }
        for sel in [
            "inline-code-link:index.ts:3",
            "inline-code-link:index.ts:5",
            "inline-code-link:index.ts:4",
        ] {
            click(cx, sel);
        }
        let actions = read(&view, cx, |v| v.actions().to_vec());
        let hrefs: Vec<&str> = actions
            .iter()
            .map(|a| match a {
                CardAction::OpenFiles(f) => f.href.as_str(),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(
            hrefs,
            [
                "/ws1/files?path=index.ts&line=3",
                "/ws1/files?path=packages%2Fweb%2Findex.ts&line=5",
                "/ws1/files?path=packages%2Fweb%2Findex.ts&line=4",
            ],
            "streamed {streamed}"
        );
        let mut read_href = |id: &str| {
            read(&view, cx, |v| {
                v.transcript().rows.iter().find_map(|r| match r {
                    Row::Assistant(a) => a.blocks.iter().find_map(|b| match b {
                        AssistantBlock::Tool(t) if t.id == id => match &t.card {
                            Card::Call(c) => {
                                c.path.as_ref()?.files.as_ref().map(|f| f.href.clone())
                            }
                            _ => None,
                        },
                        _ => None,
                    }),
                    _ => None,
                })
            })
        };
        assert_eq!(
            read_href("toolu_read_a").as_deref(),
            Some("/ws1/files?path=lib.rs"),
            "streamed {streamed}"
        );
        assert_eq!(
            read_href("toolu_read_b").as_deref(),
            Some("/ws1/files?path=packages%2Fweb%2Flib.rs"),
            "streamed {streamed}"
        );
    }
}

#[test]
fn the_answer_pill_reopens_its_question() {
    let mut app = app();
    let src = source(
        "one",
        &single(
            "AskUserQuestion",
            json!({"questions": [{"question": "Which?", "header": "Pick", "options": [], "multiSelect": false}]}),
            Some(("answered", false)),
        ),
    );
    let (view, cx) = open(&mut app, &src, "one", 800.);
    click(cx, "tool-call-answer-pill");
    let actions = read(&view, cx, |v| v.actions().to_vec());
    assert!(
        matches!(actions.as_slice(), [CardAction::ReopenAsk { tool_use_id }] if tool_use_id == "toolu_1"),
        "{actions:?}"
    );
}

// ------------------------------------------------- U06b: a rejected call

/// One Bash call the user rejected: the error result `tool_result_meta`
/// tags `user-rejected`, as a real session sends it.
fn rejected() -> Vec<EventLine> {
    let mut s = Script::new("rej", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Clean the build.");
    s.tool(
        "msg_1",
        "toolu_1",
        "Bash",
        json!({"command": "rm -rf target", "description": "Clean the build"}),
    );
    s.tool_result_with(
        "toolu_1",
        "The user doesn't want to proceed with this tool use.",
        true,
        json!({"tool_result_meta": [{"id": "toolu_1", "non_execution_kind": "user-rejected"}]}),
    );
    s.lines()
}

#[test]
fn a_rejected_call_reads_not_run_rejected() {
    let mut app = app();
    let src = source("rej", &rejected());
    let (view, cx) = open(&mut app, &src, "rej", 800.);
    assert_eq!(
        status(&view, cx, "toolu_1"),
        CallStatus::NotRun { rejected: true }
    );
    assert!(drawn(cx, "tool-call-not-run"));
    assert!(drawn(cx, "tool-call-not-run:rejected:Not run · rejected"));
    assert!(!drawn(cx, "tool-call-not-run:automode-unavailable:Not run"));
    assert!(!drawn(cx, "tool-call-error"));
    click(cx, "tool-toggle:Bash");
    assert!(drawn(cx, "tool-call-result-label:rejected"));
    assert!(drawn(cx, "tool-call-result"));
    assert!(!drawn(cx, "tool-call-result-error"));
}

#[test]
fn a_call_auto_mode_skipped_reads_not_run() {
    let mut app = app();
    let src = source(
        "cards",
        &script::tool_cards("cards", DEMO_START_MS, CARDS_ROOT, false),
    );
    let (_, cx) = open(&mut app, &src, "cards", 2400.);
    assert!(drawn(cx, "tool-call-not-run:automode-unavailable:Not run"));
    assert!(!drawn(cx, "tool-call-not-run:rejected:Not run · rejected"));
}

// ------------------------------------------------ U06d: pulse and scroll

/// How often what pulses or spins moved while the clock ran `ms` in 10 ms
/// steps: a change of the finished picture, for which the view doesn't ask to
/// be drawn (GF836; its counters may, once a second).
fn moves(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, ms: u64) -> usize {
    let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let c = count.clone();
    let sub = cx.update(|_, cx| {
        cx.observe(view, move |_, _| {
            c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        })
    });
    let before = cx.update(|window, _| window.live_ticks());
    for _ in 0..ms / 10 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(10));
        settle(cx);
    }
    drop(sub);
    let redraws = count.load(std::sync::atomic::Ordering::SeqCst);
    assert!(redraws <= 1, "{redraws} redraws in {ms} ms");
    cx.update(|window, _| window.live_ticks()) - before
}

#[test]
fn a_running_call_pulses_until_its_result_lands() {
    let mut app = app();
    let mut s = Script::new("run", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Run the tests.");
    s.running(true);
    s.tool("msg_1", "toolu_1", "Bash", json!({"command": "cargo test"}));
    let history = s.take();
    s.tool_result("toolu_1", "ok", false);
    s.result().running(false);
    let src = FixtureTranscripts::new();
    src.insert_streaming("run", &history, s.lines());
    let src = Arc::new(src);
    let (view, cx) = open(&mut app, &src, "run", 800.);
    assert!(matches!(
        status(&view, cx, "toolu_1"),
        CallStatus::Running { .. }
    ));
    assert!(drawn(cx, "tool-call-pulse"));
    assert!(drawn(cx, "tool-call-running"));
    // 30 times a second at most (one lands on the 10 ms step after its
    // 33 ms): about 9 in 350 ms.
    let n = moves(&view, cx, 350);
    assert!((6..=12).contains(&n), "{n} moves while pulsing");
    // `infinite`: past a 2 s cycle it keeps going.
    cx.executor().advance_clock(Duration::from_millis(2_500));
    settle(cx);
    // About 5 in 200 ms.
    assert!(moves(&view, cx, 200) >= 4, "the pulse repeats");
    while src.advance("run") {}
    settle(cx);
    assert_eq!(status(&view, cx, "toolu_1"), CallStatus::Ok);
    assert!(!drawn(cx, "tool-call-pulse"));
    assert!(!drawn(cx, "tool-call-running"));
    assert_eq!(moves(&view, cx, 350), 0, "the pulse stops with the call");
}

#[test]
fn a_running_calls_elapsed_time_has_its_title_as_a_tooltip() {
    // ToolCall.tsx:341 (U22f4c): its `title`, which the native time
    // lacked, shows on a hover.
    let mut app = app();
    let mut s = Script::new("run", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Run the tests.");
    s.running(true);
    s.tool("msg_1", "toolu_1", "Bash", json!({"command": "cargo test"}));
    let src = source("run", &s.lines());
    let (view, cx) = open(&mut app, &src, "run", 800.);
    let CallStatus::Running {
        since: Some(since), ..
    } = status(&view, cx, "toolu_1")
    else {
        panic!("running with a start")
    };
    update(&view, cx, |v, cx| v.set_now(since + 5_400., cx));
    let tooltip = "tooltip: Time since this tool call started";
    assert!(!drawn(cx, tooltip));
    let at = bounds(cx, "tool-call-elapsed:5s");
    cx.simulate_mouse_move(at.center(), None, Modifiers::none());
    settle(cx);
    cx.executor().advance_clock(Duration::from_millis(600));
    settle(cx);
    assert!(drawn(cx, tooltip));
}

#[test]
fn the_working_rows_spinner_and_a_calls_pulse_share_one_frame_budget() {
    // U27a1: the working row mounts with the turn, the call's dot some time
    // later. Both move on the window's one clock, so two cost what one does.
    let mut app = app();
    let mut s = Script::new("run", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Run the tests.");
    s.running(true);
    let history = s.take();
    s.tool("msg_1", "toolu_1", "Bash", json!({"command": "cargo test"}));
    let src = FixtureTranscripts::new();
    src.insert_streaming("run", &history, s.lines());
    let src = Arc::new(src);
    let (view, cx) = open(&mut app, &src, "run", 800.);
    assert!(drawn(cx, "working-row-spinner"));
    assert!(!drawn(cx, "tool-call-pulse"));
    // (These windows load no icons: that it turns is `spinner_pixels.rs`'s.)
    moves(&view, cx, 350);
    cx.executor().advance_clock(Duration::from_millis(20));
    settle(cx);
    while src.advance("run") {}
    settle(cx);
    assert!(drawn(cx, "tool-call-pulse"));
    assert!(drawn(cx, "working-row-spinner"));
    let n = moves(&view, cx, 350);
    assert!((6..=12).contains(&n), "{n} moves while both animate");
}

#[test]
fn a_settled_transcript_has_no_pulse() {
    let mut app = app();
    let src = source(
        "cards",
        &script::tool_cards("cards", DEMO_START_MS, CARDS_ROOT, false),
    );
    let (view, cx) = open(&mut app, &src, "cards", 2400.);
    for sel in [
        "tool-call-pulse",
        "tool-call-answer-pulse",
        "chip-pulse",
        "workflow-live-pulse",
    ] {
        assert!(!drawn(cx, sel), "{sel}");
    }
    assert_eq!(moves(&view, cx, 200), 0);
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> gpui::Bounds<gpui::Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

#[test]
fn a_long_line_keeps_one_line_and_scrolls_sideways() {
    let mut app = app();
    let long = format!("{} end", "x".repeat(600));
    let src = source(
        "one",
        &single("Bash", json!({"command": long}), Some((&long, false))),
    );
    let (_, cx) = open(&mut app, &src, "one", 900.);
    click(cx, "tool-toggle:Bash");
    // `text-xs` (16 px lines) and `p-2`: one line is 32 px tall, over the
    // 8 px of its sideways scrollbar (`scroll-thin`, U21c2k: a browser's
    // scrollbar adds to an `auto` height the same way).
    let pre = bounds(cx, "tool-call-result");
    assert_eq!(pre.size.height, px(40.), "the result is one line");
    let bar = bounds(cx, "tool-call-result-scrollbar-x");
    assert_eq!(bar.size, gpui::size(pre.size.width, px(8.)));
    assert_eq!(bar.bottom(), pre.bottom());
    assert!(
        !drawn(cx, "tool-call-result-scrollbar"),
        "nothing to scroll down"
    );
    // The input's JSON is three lines, its long one whole, and its
    // scrollbar.
    assert_eq!(bounds(cx, "tool-call-input").size.height, px(72.));
    assert!(drawn(cx, "tool-call-input-scrollbar-x"));
    let text = bounds(cx, "tool-call-result-text");
    assert!(
        text.size.width > pre.size.width * 3.,
        "the line runs past the box: {:?} in {:?}",
        text.size.width,
        pre.size.width
    );
    assert_eq!(text.size.height, px(16.));
    let x0 = text.origin.x;
    cx.simulate_event(ScrollEvent {
        position: pre.center(),
        delta: ScrollDelta::Pixels(point(px(-300.), px(0.))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    settle(cx);
    assert_eq!(bounds(cx, "tool-call-result-text").origin.x, x0 - px(300.));
    assert_eq!(
        bounds(cx, "tool-call-result").origin,
        pre.origin,
        "the box stays"
    );
}

#[test]
fn a_wrapping_pre_still_wraps() {
    // The spawn prompt is `whitespace-pre-wrap`: a long line wraps.
    let mut app = app();
    let long = "word ".repeat(200);
    let mut s = Script::new("sub", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Go.");
    s.tool(
        "msg_1",
        "toolu_T",
        "Agent",
        json!({"description": "Look", "prompt": long, "subagent_type": "Explore"}),
    );
    s.tool_result("toolu_T", "Done.", false);
    let src = source("sub", &s.lines());
    let (_, cx) = open(&mut app, &src, "sub", 1200.);
    click(cx, "task-toggle");
    click(cx, "details:Spawn prompt");
    assert!(bounds(cx, "task-prompt").size.height > px(60.));
    assert!(!drawn(cx, "task-prompt-text"));
}

#[test]
fn a_running_workflow_pulses_its_chip_and_live_summary() {
    let mut app = app();
    let mut s = Script::new("wf", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Port the cards.");
    s.running(true);
    s.tool(
        "msg_1",
        "toolu_W",
        "Workflow",
        json!({"script": "export const meta = { name: \"port\" };\nawait agent(\"go\");"}),
    );
    s.task_event(
        "task_started",
        json!({"task_id": "wf", "tool_use_id": "toolu_W", "description": "port", "task_type": "local_workflow", "workflow_name": "port"}),
    );
    s.task_event(
        "task_progress",
        json!({"task_id": "wf", "usage": {"total_tokens": 10, "tool_uses": 1, "duration_ms": 1000}, "summary": "Phase 1: reading"}),
    );
    let src = source("wf", &s.lines());
    let (view, cx) = open(&mut app, &src, "wf", 900.);
    // A running workflow starts open: its chip and its summary's dot pulse.
    assert!(drawn(cx, "workflow-body"));
    assert!(drawn(cx, "chip-pulse"));
    assert!(drawn(cx, "workflow-live-pulse"));
    assert!(moves(&view, cx, 200) > 0);
}

/// GF586: below 640 px the counts are hidden and the rows are 8 px in from
/// the edges (`px-2 sm:px-4`).
#[test]
fn a_narrow_window_hides_the_counts_and_the_padding_halves() {
    let mut app = app();
    let src = source(
        "cards",
        &script::tool_cards("cards", DEMO_START_MS, CARDS_ROOT, false),
    );
    let (_, cx) = open(&mut app, &src, "cards", 2400.);
    let at = |cx: &mut VisualTestContext, w: f32| {
        cx.simulate_resize(size(px(w), px(2400.)));
        settle(cx);
        let chip = cx.debug_bounds("workflow-toggle").unwrap();
        (chip.left(), drawn(cx, "workflow-size"))
    };
    let (wide, _) = at(cx, 640.);
    let (narrow, size) = at(cx, 639.);
    assert_eq!(wide - narrow, px(8.));
    assert!(!size);
}
