//! U22e: the transcript's rows and cards as VoiceOver and the keyboard meet
//! them, through `claudius-a11y`'s probe in a headless GPUI window
//! (`TestAppContext`, CoreText).
//!
//! - Over the fixture transcripts, every message row is an Article named
//!   "You" / "Claude" with its time ("Sent …", the stamp's `aria-label`,
//!   UserMessage.tsx:186 / AssistantMessage.tsx:129) as the description,
//!   and every row control (thinking, bash, peer, image, fold, pill
//!   toggles) and card (a Group named by its tool, its toggle a Button with
//!   `expanded`) carries the role, name, description and state the React
//!   markup gives it.
//! - A card's inner disclosures (`card-more`, `json-block-fold`, the
//!   `<summary>`s, `file-preview-toggle`) flip `expanded` with a click, as
//!   do the bash, compaction-summary, task, workflow and goal toggles
//!   (and back with a second click).
//! - The catching-up line is a polite Status (MessageList.tsx:559, 567),
//!   "Jump to latest" a named Button (MessageList.tsx:765).
//! - Tab walks one card's controls in order (after its prompt's footer
//!   buttons, U22e1), and Enter / Space on a focused disclosure toggle it
//!   (GPUI's own keyboard click).
//!
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::probe::{self, Snapshot};
use claudius_a11y::{Live, Role};
use claudius_chat::TranscriptView;
use claudius_chat::cards::{Card, FileLink};
use claudius_chat::fixture::{CARDS_ROOT, DEMO_START_MS, EventLine, FixtureTranscripts, ids};
use claudius_chat::rows::{AssistantBlock, Fold, InlinePart, Pill, Row, Toggle, UserSegment};
use claudius_chat::script::{self, Script};
use claudius_chat::verbose::Verbose;
use claudius_chat::view::{content_name, message_full_stamp};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, ParentElement as _, Render, ScrollDelta,
    ScrollEvent, ScrollSource, Styled as _, TestAppContext, TestDispatcher, TouchPhase,
    VisualTestContext, Window, WindowOptions, div, point, px, size,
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
    probe::enable();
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

fn open<'a>(
    app: &'a mut TestAppContext,
    src: &Arc<FixtureTranscripts>,
    session: &str,
    height: f32,
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    let source: Arc<dyn claudius_chat::TranscriptSource> = src.clone();
    let session = session.to_owned();
    let (view, cx) = app.add_window_view(|_, cx| {
        let mut v = TranscriptView::new(source, session, ThemeName::Light, cx);
        v.set_now(DEMO_START_MS + 3_600_000.0, cx);
        v.set_file_link(
            Some(FileLink {
                workspace_id: "ws1".into(),
                cwd: CARDS_ROOT.into(),
            }),
            cx,
        );
        v
    });
    cx.simulate_resize(size(px(1000.), px(height)));
    settle(cx);
    (view, cx)
}

fn source(id: &str, lines: &[EventLine]) -> Arc<FixtureTranscripts> {
    let src = FixtureTranscripts::new();
    src.insert(id, lines);
    Arc::new(src)
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

fn rows(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> Vec<Row> {
    cx.update(|_, cx| view.read(cx).transcript().rows.clone())
}

/// The drawn element with the id `id` outside the pinned prompt's sticky
/// copy (stuck, the copy has the prompt's controls and the row under it
/// none: U22e2).
fn node(cx: &mut VisualTestContext, id: &str) -> Option<Snapshot> {
    cx.update(|window, _| {
        probe::find_all(window, id)
            .into_iter()
            .find(|s| !s.path.iter().any(|p| p == "sticky-prompt"))
    })
}

fn must(cx: &mut VisualTestContext, id: &str) -> Snapshot {
    node(cx, id).unwrap_or_else(|| panic!("{id} is drawn and probed"))
}

/// The drawn node with role `role` and name `name`.
fn named(cx: &mut VisualTestContext, role: Role, name: &str) -> Option<Snapshot> {
    cx.update(|window, _| {
        probe::all(window)
            .into_iter()
            .find(|s| s.role() == Some(role) && s.name() == Some(name))
    })
}

/// A keyboard control: in the tree, focusable (a tab stop's Focus action)
/// and clickable, named `name`.
fn control(n: &Snapshot, role: Role, name: &str) {
    assert!(n.in_tree(), "{:?} is in the tree", n.path);
    assert_eq!(n.role(), Some(role), "{name}");
    assert_eq!(n.name(), Some(name));
    assert!(n.focusable(), "{name} is focusable");
    assert!(n.clickable(), "{name} is clickable");
}

/// Each element kind the sweep checked, so a fixture that stops showing
/// one fails here rather than passing quietly.
#[derive(Default, Debug)]
struct Seen {
    you: usize,
    claude: usize,
    thinking: usize,
    bash: usize,
    fold: usize,
    reminder: usize,
    hook: usize,
    hook_disabled: usize,
    compaction: usize,
    call: usize,
    task: usize,
    workflow: usize,
    goal: usize,
    answer: usize,
    path: usize,
}

/// Every drawn row of `session` at `verbose` against the probe.
fn sweep(
    app: &mut TestAppContext,
    src: &Arc<FixtureTranscripts>,
    session: &str,
    verbose: Verbose,
    seen: &mut Seen,
) {
    let (view, cx) = open(app, src, session, 6000.);
    cx.update(|_, cx| view.update(cx, |v, cx| v.set_verbose(verbose, cx)));
    settle(cx);
    for row in rows(&view, cx) {
        let Some(row_node) = node(cx, &format!("row-{}", row.key())) else {
            // Not laid out (past the overdraw).
            continue;
        };
        match &row {
            Row::User(u) => {
                assert_eq!(row_node.role(), Some(Role::Article));
                assert_eq!(row_node.name(), Some("You"));
                let time = u
                    .created_at
                    .and_then(message_full_stamp)
                    .map(|t| format!("Sent {t}"));
                assert_eq!(row_node.description(), time.as_deref());
                assert!(!row_node.focusable(), "a row isn't a tab stop");
                seen.you += 1;
                for (n, seg) in u.body.iter().enumerate() {
                    match seg {
                        UserSegment::Bash { command, open, .. } => {
                            let b = must(cx, &format!("bash-{}-{n}", u.uuid));
                            control(&b, Role::Button, &format!("$ {command}"));
                            assert_eq!(b.expanded(), Some(*open));
                            assert_eq!(
                                b.description(),
                                Some(if *open {
                                    "Collapse output"
                                } else {
                                    "Expand output"
                                })
                            );
                            seen.bash += 1;
                        }
                        UserSegment::Markdown { fold, .. } => {
                            check_fold(cx, &u.uuid, n, fold, seen);
                        }
                        UserSegment::Images { parts } => {
                            for (k, part) in parts.iter().enumerate() {
                                if let InlinePart::Image(t) = part {
                                    let ord = claudius_core::js_num(t.ordinal).to_string();
                                    let b = must(cx, &format!("thumb-{}-{n}-{k}", u.uuid));
                                    control(&b, Role::Button, &format!("Image #{ord}"));
                                    assert_eq!(
                                        b.description(),
                                        Some(format!("Click to zoom \u{b7} Image #{ord}").as_str())
                                    );
                                }
                            }
                        }
                        UserSegment::Plain { .. } => {}
                    }
                }
                if let Some(peer) = &u.peer {
                    let b = must(cx, &format!("peer-{}", u.uuid));
                    control(&b, Role::Button, &peer.preview);
                    assert_eq!(b.expanded(), Some(peer.open));
                }
            }
            Row::Assistant(m) => {
                assert_eq!(row_node.role(), Some(Role::Article));
                assert_eq!(row_node.name(), Some("Claude"));
                let time = m
                    .created_at
                    .and_then(message_full_stamp)
                    .map(|t| format!("Sent {t}"));
                assert_eq!(row_node.description(), time.as_deref());
                seen.claude += 1;
                for b in &m.blocks {
                    match b {
                        AssistantBlock::Text { index, fold, .. } => {
                            check_fold(cx, &m.uuid, *index, fold, seen);
                        }
                        AssistantBlock::Thinking {
                            index, label, open, ..
                        } => {
                            let key = Toggle::Thinking(m.uuid.clone(), *index).key();
                            let t = must(cx, &format!("thinking-{key}"));
                            control(&t, Role::Button, label);
                            assert_eq!(t.expanded(), Some(*open));
                            seen.thinking += 1;
                        }
                        AssistantBlock::Tool(t) => check_card(cx, &t.card, seen),
                    }
                }
            }
            Row::System(s) => {
                assert_eq!(row_node.role(), None, "a pill row is no article");
                let id = format!("pill-{}", s.uuid);
                match &s.pill {
                    Pill::Reminder {
                        title, expanded, ..
                    } => {
                        let b = must(cx, &id);
                        control(&b, Role::Button, &format!("System reminder — {title}"));
                        assert_eq!(b.expanded(), Some(*expanded));
                        assert_eq!(
                            b.description(),
                            Some(if *expanded {
                                "Hide reminder text"
                            } else {
                                "Show reminder text"
                            })
                        );
                        seen.reminder += 1;
                    }
                    Pill::HookFailure {
                        label,
                        detail,
                        stderr,
                        expanded,
                    } => {
                        let b = must(cx, &id);
                        let name = content_name([
                            Some(label.clone()),
                            detail.clone().map(|d| format!("— {d}")),
                        ]);
                        assert_eq!(b.role(), Some(Role::Button));
                        assert_eq!(b.name(), Some(name.as_str()));
                        if stderr.as_deref().is_some_and(|s| !s.is_empty()) {
                            control(&b, Role::Button, &name);
                            assert!(!b.disabled());
                            assert_eq!(b.expanded(), Some(*expanded));
                            assert_eq!(
                                b.description(),
                                Some(if *expanded {
                                    "Show less of the hook output"
                                } else {
                                    "Show all of the hook output"
                                })
                            );
                            seen.hook += 1;
                        } else {
                            // SystemPill.tsx:315: `disabled={!hasStderr}`.
                            assert!(b.disabled());
                            assert!(!b.focusable() && !b.clickable());
                            assert_eq!(b.expanded(), None);
                            seen.hook_disabled += 1;
                        }
                    }
                    Pill::Compaction {
                        summary, expanded, ..
                    } if summary.is_some() => {
                        let b = must(cx, &id);
                        control(
                            &b,
                            Role::Button,
                            if *expanded {
                                "hide summary"
                            } else {
                                "show summary"
                            },
                        );
                        assert_eq!(b.expanded(), Some(*expanded));
                        seen.compaction += 1;
                    }
                    _ => {}
                }
            }
            _ => assert_eq!(row_node.role(), None),
        }
    }
}

fn check_fold(cx: &mut VisualTestContext, uuid: &str, index: usize, fold: &Fold, seen: &mut Seen) {
    let id = format!("fold-{uuid}-{index}");
    match fold {
        Fold::Whole => assert!(node(cx, &id).is_none()),
        Fold::Folded { hidden_bytes, .. } => {
            let b = must(cx, &id);
            let label = format!("Show more ({})", claudius_chat::view::kb(*hidden_bytes));
            control(&b, Role::Button, &label);
            assert_eq!(b.expanded(), Some(false));
            seen.fold += 1;
        }
        Fold::Expanded => {
            let b = must(cx, &id);
            control(&b, Role::Button, "Show less");
            assert_eq!(b.expanded(), Some(true));
            seen.fold += 1;
        }
    }
}

fn check_card(cx: &mut VisualTestContext, card: &Card, seen: &mut Seen) {
    let group = must(cx, &format!("card-{}", card.key()));
    assert!(group.in_tree());
    assert_eq!(group.role(), Some(Role::Group));
    assert!(!group.focusable(), "a card isn't a tab stop, its toggle is");
    match card {
        Card::Call(t) => {
            assert_eq!(group.name(), Some(t.title.as_str()));
            let toggle = must(cx, &format!("toggle-{}", t.key));
            let name = content_name([
                Some(t.title.clone()),
                t.plan_suffix.then(|| "— Plan".to_owned()),
                t.schedule_action.as_ref().map(|a| format!("— {a}")),
            ]);
            control(&toggle, Role::Button, &name);
            assert_eq!(toggle.expanded(), Some(t.open));
            seen.call += 1;
            if let Some(pill) = t.answer {
                let b = must(cx, &format!("answer-{}", t.key));
                control(&b, Role::Button, pill.label());
                assert_eq!(b.description(), Some(pill.title()));
                seen.answer += 1;
            }
            if let Some(p) = &t.path {
                let link = node(cx, &format!("path-{}", t.key));
                match &p.files {
                    Some(_) => {
                        control(&link.expect("the path link"), Role::Link, &p.full);
                        seen.path += 1;
                    }
                    // A path outside the workspace is text, not a link.
                    None => assert!(link.is_none()),
                }
            }
        }
        Card::Task(t) => {
            assert_eq!(group.name(), Some(t.agent.as_str()));
            let toggle = must(cx, &format!("task-{}", t.key));
            assert_eq!(toggle.role(), Some(Role::Button));
            assert!(toggle.focusable() && toggle.clickable());
            let name = toggle.name().unwrap_or_default();
            assert!(name.starts_with(&t.agent), "{name}");
            assert!(name.contains(&t.chip.label), "{name}");
            assert_eq!(toggle.expanded(), Some(t.open));
            seen.task += 1;
        }
        Card::Workflow(w) => {
            assert_eq!(group.name(), Some(format!("Workflow {}", w.name).as_str()));
            let toggle = must(cx, &format!("workflow-{}", w.key));
            assert_eq!(toggle.role(), Some(Role::Button));
            let name = toggle.name().unwrap_or_default();
            assert!(name.starts_with(&format!("Workflow {}", w.name)), "{name}");
            assert!(name.contains(&w.chip.label), "{name}");
            assert_eq!(toggle.expanded(), Some(w.open));
            seen.workflow += 1;
        }
        Card::Goal(g) => {
            assert_eq!(group.name(), Some("Proposed goal"));
            let toggle = must(cx, &format!("goal-{}", g.key));
            let name = content_name([
                Some("Proposed goal"),
                g.condition.as_deref(),
                Some(g.state.label()),
            ]);
            control(&toggle, Role::Button, &name);
            assert_eq!(toggle.expanded(), Some(g.open));
            seen.goal += 1;
        }
    }
}

#[test]
fn the_fixture_transcripts_rows_and_cards_carry_their_roles_names_and_states() {
    let src = FixtureTranscripts::builtin();
    src.insert("parity", &script::parity_turns("parity", DEMO_START_MS));
    let mut seen = Seen::default();
    for session in [
        "parity",
        ids::BUBBLES,
        ids::PILLS,
        ids::HOOKS,
        ids::COMPACTION,
        ids::TOOLS,
        ids::STREAMED,
        ids::CARDS,
        ids::CARDS_RUNNING,
        ids::DEMO,
    ] {
        for verbose in [Verbose::Normal, Verbose::Verbose] {
            let mut app = app();
            sweep(&mut app, &src, session, verbose, &mut seen);
        }
    }
    // A thinking block, a bash block and a fold come from their own
    // scripts below; the rest must have shown up here.
    for (kind, n) in [
        ("You", seen.you),
        ("Claude", seen.claude),
        ("reminder", seen.reminder),
        ("hook failure", seen.hook + seen.hook_disabled),
        ("compaction", seen.compaction),
        ("call", seen.call),
        ("task", seen.task),
        ("workflow", seen.workflow),
        ("goal", seen.goal),
        ("answer", seen.answer),
        ("path", seen.path),
    ] {
        assert!(n > 0, "the fixtures show a {kind}: {seen:?}");
    }
}

#[test]
fn a_prompts_fold_and_a_thinking_block_carry_their_states() {
    let mut s = Script::new("one", DEMO_START_MS);
    s.ready().replay_done();
    let long: String = (0..3000).map(|i| format!("word{i} ")).collect();
    s.user(&long);
    s.thinking("msg_1", "Weighing the options.");
    s.text("msg_1", "Done.");
    // Not the latest prompt, so not pinned (whose box clips the fold).
    s.user("Thanks.");
    s.text("msg_2", "Any time.");
    let src = source("one", &s.lines());
    let mut app = app();
    let mut seen = Seen::default();
    sweep(&mut app, &src, "one", Verbose::Verbose, &mut seen);
    assert!(seen.fold > 0 && seen.thinking > 0, "{seen:?}");

    // Opening flips `expanded`.
    let (view, cx) = open(&mut app, &src, "one", 6000.);
    cx.update(|_, cx| view.update(cx, |v, cx| v.set_verbose(Verbose::Verbose, cx)));
    settle(cx);
    let thinking = |cx: &mut VisualTestContext| {
        named(cx, Role::Button, "Thinking").expect("the thinking toggle")
    };
    assert_eq!(thinking(cx).expanded(), Some(false));
    let b = thinking(cx).bounds.unwrap();
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
    assert_eq!(thinking(cx).expanded(), Some(true));
    let more = cx.update(|window, _| {
        probe::all(window)
            .into_iter()
            .find(|s| s.name().is_some_and(|n| n.starts_with("Show more (")))
            .expect("the prompt's fold")
    });
    assert_eq!(more.expanded(), Some(false));
    cx.simulate_click(more.bounds.unwrap().center(), Modifiers::default());
    settle(cx);
    let less = named(cx, Role::Button, "Show less").expect("the fold, open");
    assert_eq!(less.expanded(), Some(true));
}

#[test]
fn a_bang_command_a_peer_message_and_an_image_are_named_buttons() {
    let mut s = Script::new("one", DEMO_START_MS);
    s.ready().replay_done();
    s.user("<bash-input>ls -la</bash-input>\n<bash-stdout>total 0</bash-stdout><bash-stderr></bash-stderr>");
    s.peer("reviewer", "Looks good to me.");
    s.user_with_image("See ", script::THUMB_PNG_B64, " please.");
    let src = source("one", &s.lines());
    let mut app = app();
    let mut seen = Seen::default();
    sweep(&mut app, &src, "one", Verbose::Normal, &mut seen);
    assert!(seen.bash > 0, "{seen:?}");
    let (_, cx) = open(&mut app, &src, "one", 1200.);
    assert!(
        named(cx, Role::Button, "Image #1").is_some(),
        "the thumbnail"
    );
    let peer = cx.update(|window, _| {
        probe::all(window)
            .into_iter()
            .find(|s| s.path.last().is_some_and(|id| id.starts_with("peer-")))
    });
    let peer = peer.expect("the peer header");
    assert_eq!(peer.role(), Some(Role::Button));
    assert_eq!(peer.expanded(), Some(false));
    assert!(peer.focusable());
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
fn a_cards_toggle_and_its_show_more_flip_expanded() {
    let long: String = (0..400)
        .map(|i| format!("line {i:04} of the build output\n"))
        .collect();
    let src = source(
        "one",
        &single("Bash", json!({"command": "make"}), Some((&long, false))),
    );
    let mut app = app();
    let (_, cx) = open(&mut app, &src, "one", 900.);
    let toggle = named(cx, Role::Button, "Bash").expect("the toggle");
    assert_eq!(toggle.expanded(), Some(false));
    assert!(named(cx, Role::Group, "Bash").is_some());
    click(cx, "tool-toggle:Bash");
    assert_eq!(
        named(cx, Role::Button, "Bash").unwrap().expanded(),
        Some(true)
    );
    let more = cx.update(|window, _| {
        probe::all(window)
            .into_iter()
            .find(|s| s.name().is_some_and(|n| n.starts_with("Show more (")))
            .expect("the result's Show more")
    });
    control(&more, Role::Button, more.name().unwrap());
    assert_eq!(more.expanded(), Some(false));
    click(cx, "card-more");
    let less = named(cx, Role::Button, "Show less").expect("Show less");
    assert_eq!(less.expanded(), Some(true));
}

#[test]
fn a_workflows_summaries_and_json_fold_are_disclosure_triangles() {
    let args: serde_json::Map<String, serde_json::Value> =
        (0..20).map(|i| (format!("key{i:02}"), json!(i))).collect();
    let src = source(
        "one",
        &single(
            "Workflow",
            json!({"script": "export default async () => 1", "args": args}),
            Some(("{\"summary\":\"ok\"}", false)),
        ),
    );
    let mut app = app();
    let (_, cx) = open(&mut app, &src, "one", 1600.);
    click(cx, "workflow-toggle");
    let args_summary = named(cx, Role::DisclosureTriangle, "Args").expect("the Args summary");
    control(&args_summary, Role::DisclosureTriangle, "Args");
    assert_eq!(args_summary.expanded(), Some(false));
    click(cx, "details:Args");
    assert_eq!(
        named(cx, Role::DisclosureTriangle, "Args")
            .unwrap()
            .expanded(),
        Some(true)
    );
    let fold = cx.update(|window, _| {
        probe::all(window)
            .into_iter()
            .find(|s| {
                s.name()
                    .is_some_and(|n| n.ends_with(" lines — click to expand"))
            })
            .expect("the JSON fold")
    });
    control(&fold, Role::DisclosureTriangle, fold.name().unwrap());
    assert_eq!(fold.name(), Some("22 lines — click to expand"));
    assert_eq!(fold.expanded(), Some(false));
    click(cx, "json-block-fold");
    assert_eq!(
        named(cx, Role::DisclosureTriangle, "22 lines — click to expand")
            .unwrap()
            .expanded(),
        Some(true)
    );
    // The script's summary starts closed.
    let script = named(cx, Role::DisclosureTriangle, "Show script").expect("Show script");
    assert_eq!(script.expanded(), Some(false));
}

#[test]
fn the_file_preview_toggle_names_the_file_and_says_whether_it_is_open() {
    let src = source(
        "one",
        &single(
            "Write",
            json!({"file_path": format!("{CARDS_ROOT}/site/index.html"), "content": "<p>hi</p>"}),
            Some(("ok", false)),
        ),
    );
    let mut app = app();
    let (_, cx) = open(&mut app, &src, "one", 900.);
    let closed = named(cx, Role::Button, "index.html render").expect("the preview toggle");
    control(&closed, Role::Button, "index.html render");
    assert_eq!(closed.expanded(), Some(false));
    click(cx, "file-preview-toggle");
    let open = named(cx, Role::Button, "index.html html preview").expect("open");
    assert_eq!(open.expanded(), Some(true));
    // Its card's Open link (ToolCall.tsx:428-434) and path link.
    click(cx, "tool-toggle:Write");
    let link = named(cx, Role::Link, "Open").expect("Open");
    control(&link, Role::Link, "Open");
    assert_eq!(link.description(), Some("Open in editor (vscode)"));
    let path = format!("{CARDS_ROOT}/site/index.html");
    control(
        &named(cx, Role::Link, &path).expect("the path"),
        Role::Link,
        &path,
    );
}

#[test]
fn the_file_preview_image_is_an_image_node_and_its_zoom_button_opens_the_lightbox() {
    // Write a real 1x1 PNG so both the inline preview and the lightbox decode it.
    let dir = std::env::temp_dir().join(format!("claudius-u22f4b-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let img_path = dir.join("shot.png");
    let png_bytes = claudius_core::asset_ingest::buffer_from_base64(script::THUMB_PNG_B64);
    std::fs::write(&img_path, &png_bytes).expect("write test png");
    let cwd = dir.to_string_lossy().into_owned();
    let full = img_path.to_string_lossy().into_owned();

    let src = source(
        "one",
        &single(
            "Write",
            json!({"file_path": full, "content": ""}),
            Some(("ok", false)),
        ),
    );

    let app = app();
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                let source: Arc<dyn claudius_chat::TranscriptSource> = src.clone();
                let view = cx.new(|cx| {
                    let mut v = TranscriptView::new(source, "one", ThemeName::Light, cx);
                    v.set_now(DEMO_START_MS + 3_600_000.0, cx);
                    v.set_file_link(
                        Some(FileLink {
                            workspace_id: "ws1".into(),
                            cwd: cwd.clone(),
                        }),
                        cx,
                    );
                    v
                });
                cx.new(|cx| Host {
                    focus: cx.focus_handle(),
                    view,
                })
            })
        })
        .unwrap();
    let mut vcx = VisualTestContext::from_window(handle, &app);
    let cx = &mut vcx;
    cx.simulate_resize(size(px(1000.), px(900.)));
    let (host_focus, view) = cx.update(|_, cx| {
        let h = host.read(cx);
        (h.focus.clone(), h.view.clone())
    });
    settle(cx);

    // Image previews open by default (`FilePreview.tsx:38`).
    let toggle = named(cx, Role::Button, "shot.png preview").expect("the preview toggle");
    control(&toggle, Role::Button, "shot.png preview");
    assert_eq!(toggle.expanded(), Some(true));

    // FilePreview.tsx:82-86: `<img alt={fileName}>` is an Image node named by its alt.
    let image = named(cx, Role::Image, "shot.png").expect("the preview image node");
    assert!(image.in_tree());
    assert_eq!(image.role(), Some(Role::Image));
    assert_eq!(image.name(), Some("shot.png"));
    assert!(!image.focusable(), "the image itself is not a tab stop");

    // FilePreview.tsx:75-87: the zoom button is a Button named by its image's alt,
    // with `title="Click to zoom"` as its description.
    let zoom = named(cx, Role::Button, "shot.png").expect("the zoom button");
    control(&zoom, Role::Button, "shot.png");
    assert_eq!(zoom.description(), Some("Click to zoom"));

    // Mouse click opens the lightbox labelled with the file name and focuses it.
    click(cx, "file-preview-zoom");
    assert_eq!(
        cx.update(|_, cx| view.read(cx).lightbox()).as_deref(),
        Some("shot.png")
    );
    assert!(cx.update(|window, cx| view.read(cx).lightbox_focus().is_focused(window)));
    let dialog = must(cx, "transcript-lightbox");
    assert_eq!(dialog.role(), Some(Role::Dialog));
    assert_eq!(dialog.name(), Some("Image preview shot.png"));
    assert!(dialog.modal());

    // Escape closes the lightbox.
    press(cx, "escape");
    assert_eq!(cx.update(|_, cx| view.read(cx).lightbox()), None);

    // Keyboard activation: Tab to the zoom button and activate with Enter, then Space.
    for key in ["enter", "space"] {
        cx.update(|window, cx| window.focus(&host_focus, cx));
        settle(cx);
        // Tab order: Copy, Rewind here, Write tool toggle, file preview toggle, zoom button.
        let mut opened = false;
        for _ in 0..8 {
            cx.update(|window, cx| window.focus_next(cx));
            settle(cx);
            press(cx, key);
            if cx.update(|_, cx| view.read(cx).lightbox()).as_deref() == Some("shot.png") {
                opened = true;
                break;
            }
            // If Enter/Space toggled a disclosure on the way, flip it back so the
            // preview stays open for the zoom button.
            if named(cx, Role::Image, "shot.png").is_none() {
                press(cx, key);
            }
        }
        assert!(
            opened,
            "{key} on the focused zoom button opens the lightbox"
        );
        press(cx, "escape");
        assert_eq!(cx.update(|_, cx| view.read(cx).lightbox()), None);
    }

    // Collapsing the preview removes both the Image node and its zoom button.
    click(cx, "file-preview-toggle");
    assert!(named(cx, Role::Image, "shot.png").is_none());
    assert!(named(cx, Role::Button, "shot.png").is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn catching_up_is_a_polite_status() {
    let mut s = Script::new("one", DEMO_START_MS);
    s.ready().replay_done();
    let src = source("one", &s.lines());
    let mut app = app();
    let (view, cx) = open(&mut app, &src, "one", 600.);
    assert!(node(cx, "transcript-catching-up").is_none(), "the splash");
    cx.update(|_, cx| view.update(cx, |v, cx| v.set_catching_up(true, cx)));
    settle(cx);
    let status = must(cx, "transcript-catching-up");
    assert!(status.in_tree());
    assert_eq!(status.role(), Some(Role::Status));
    assert_eq!(status.value(), Some("Catching up…"));
    assert_eq!(status.live(), Some(Live::Polite));
    assert!(!status.focusable());
}

#[test]
fn jump_to_latest_is_a_named_button() {
    let src = FixtureTranscripts::builtin();
    let mut app = app();
    let (_, cx) = open(&mut app, &src, ids::LONG, 700.);
    assert!(node(cx, "jump-to-latest").is_none(), "at the bottom");
    cx.simulate_event(ScrollEvent {
        position: point(px(500.), px(350.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(4000.))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    settle(cx);
    let jump = must(cx, "jump-to-latest");
    control(&jump, Role::Button, "Jump to latest");
}

/// The transcript under gpui-kit's `Root` (its Tab / Shift-Tab, as the
/// app's windows), in a page that holds the focus first.
struct Host {
    focus: FocusHandle,
    view: Entity<TranscriptView>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .child(self.view.clone())
    }
}

/// A key's press and release (GPUI clicks on the release).
fn press(cx: &mut VisualTestContext, key: &'static str) {
    let keystroke = Keystroke::parse(key).unwrap();
    cx.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(KeyUpEvent { keystroke });
    settle(cx);
}

/// The flipped cards and folds, less the folds a streamed reply seeds.
fn toggled(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> Vec<String> {
    let mut keys: Vec<String> = cx.update(|_, cx| {
        view.read(cx)
            .options()
            .toggled
            .iter()
            .filter(|k| !k.starts_with("fold:"))
            .cloned()
            .collect()
    });
    keys.sort();
    keys
}

#[test]
fn tab_walks_a_cards_controls_and_enter_and_space_toggle_them() {
    let long: String = (0..400)
        .map(|i| format!("line {i:04} of the build output\n"))
        .collect();
    let src = source(
        "one",
        &single(
            "Read",
            json!({"file_path": format!("{CARDS_ROOT}/src/main.rs")}),
            Some((&long, false)),
        ),
    );
    let app = app();
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                let source: Arc<dyn claudius_chat::TranscriptSource> = src.clone();
                let view = cx.new(|cx| {
                    let mut v = TranscriptView::new(source, "one", ThemeName::Light, cx);
                    v.set_file_link(
                        Some(FileLink {
                            workspace_id: "ws1".into(),
                            cwd: CARDS_ROOT.into(),
                        }),
                        cx,
                    );
                    v
                });
                cx.new(|cx| Host {
                    focus: cx.focus_handle(),
                    view,
                })
            })
        })
        .unwrap();
    let mut vcx = VisualTestContext::from_window(handle, &app);
    let cx = &mut vcx;
    cx.simulate_resize(size(px(1000.), px(1600.)));
    let view = cx.update(|window, cx| {
        let (focus, view) = {
            let h = host.read(cx);
            (h.focus.clone(), h.view.clone())
        };
        window.focus(&focus, cx);
        view
    });
    settle(cx);
    let card = cx.update(|_, cx| {
        view.read(cx)
            .transcript()
            .rows
            .iter()
            .find_map(|r| match r {
                Row::Assistant(a) => a.blocks.iter().find_map(|b| match b {
                    AssistantBlock::Tool(t) => Some(t.card.key().to_owned()),
                    _ => None,
                }),
                _ => None,
            })
            .expect("the card")
    });
    let actions = |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).actions().len());

    // The page focused: the keys click nothing.
    press(cx, "enter");
    assert_eq!(toggled(&view, cx), Vec::<String>::new());

    // The prompt's footer comes first (U22e1): Copy and Rewind here are
    // tab stops, as the TS's `<button>`s (UserMessage.tsx:170, :200), also
    // while the row isn't hovered.
    let footer: Vec<String> = cx.update(|window, _| {
        probe::all(window)
            .into_iter()
            .filter(|s| s.in_tree() && s.focusable() && s.role() == Some(Role::Button))
            .filter_map(|s| s.name().map(str::to_owned))
            .filter(|n| matches!(n.as_str(), "Copy" | "Restore files" | "Rewind here"))
            .collect()
    });
    assert_eq!(footer, ["Copy", "Rewind here"]);
    for _ in &footer {
        cx.simulate_keystrokes("tab");
        settle(cx);
    }
    assert_eq!(toggled(&view, cx), Vec::<String>::new());

    // 1. The card's toggle: Enter opens it, Space closes it.
    cx.simulate_keystrokes("tab");
    settle(cx);
    press(cx, "enter");
    assert_eq!(toggled(&view, cx), std::slice::from_ref(&card));
    assert_eq!(
        named(cx, Role::Button, "Read").unwrap().expanded(),
        Some(true)
    );
    press(cx, "space");
    assert_eq!(toggled(&view, cx), Vec::<String>::new());
    press(cx, "space");
    assert_eq!(toggled(&view, cx), std::slice::from_ref(&card));

    // 2. The path link, after the toggle: Enter opens the file.
    cx.simulate_keystrokes("tab");
    settle(cx);
    press(cx, "enter");
    assert_eq!(actions(cx), 1, "the path link");

    // 3. "Open" in the input, then 4. the overflowing result and 5. Show more.
    cx.simulate_keystrokes("tab");
    settle(cx);
    press(cx, "enter");
    assert_eq!(actions(cx), 2, "Open");
    cx.simulate_keystrokes("tab");
    settle(cx);
    let result_y =
        |cx: &mut VisualTestContext| cx.debug_bounds("tool-call-result-text").unwrap().origin.y;
    let top = result_y(cx);
    // Past the keyboard scroll's motion (U22k2d1m13).
    let glide = |cx: &mut VisualTestContext| {
        cx.executor().advance_clock(claudius_a11y::scroller::GLIDE);
        settle(cx);
    };
    press(cx, "down");
    glide(cx);
    assert_eq!(result_y(cx), top - px(40.));
    press(cx, "up");
    glide(cx);
    assert_eq!(result_y(cx), top);
    cx.simulate_keystrokes("tab");
    settle(cx);
    press(cx, "space");
    assert_eq!(
        toggled(&view, cx),
        [card.clone(), format!("{card}/result/more")]
    );
    assert_eq!(
        named(cx, Role::Button, "Show less").unwrap().expanded(),
        Some(true)
    );
    press(cx, "enter");
    assert_eq!(toggled(&view, cx), std::slice::from_ref(&card));

    // Back up the same way: Shift-Tab four times is the toggle again.
    for _ in 0..4 {
        cx.simulate_keystrokes("shift-tab");
        settle(cx);
    }
    press(cx, "enter");
    assert_eq!(
        toggled(&view, cx),
        Vec::<String>::new(),
        "the toggle closed it"
    );
    assert_eq!(actions(cx), 2, "no link fired on the way back");
}

/// Every disclosure the fixtures start in one state: a click flips its
/// `expanded`, a second click flips it back.
#[test]
fn a_click_flips_each_disclosures_expanded_and_a_second_click_flips_it_back() {
    let src = FixtureTranscripts::builtin();
    src.insert("parity", &script::parity_turns("parity", DEMO_START_MS));
    let mut s = Script::new("bash", DEMO_START_MS);
    s.ready().replay_done();
    s.user("<bash-input>ls -la</bash-input>\n<bash-stdout>total 0</bash-stdout><bash-stderr></bash-stderr>");
    // Not the latest prompt, so not pinned.
    s.user("Thanks.");
    s.text("msg_1", "Any time.");
    src.insert("bash", &s.lines());
    let src = Arc::new(src);
    let mut flipped: Vec<&'static str> = Vec::new();
    for session in ["bash", "parity", ids::CARDS] {
        let mut app = app();
        let (view, cx) = open(&mut app, &src, session, 6000.);
        let mut ids: Vec<(&'static str, String)> = Vec::new();
        for row in rows(&view, cx) {
            match &row {
                Row::User(u) => {
                    for (n, seg) in u.body.iter().enumerate() {
                        if matches!(seg, UserSegment::Bash { .. }) {
                            ids.push(("bash", format!("bash-{}-{n}", u.uuid)));
                        }
                    }
                }
                Row::System(p) => {
                    if matches!(&p.pill, Pill::Compaction { summary, .. } if summary.is_some()) {
                        ids.push(("compaction", format!("pill-{}", p.uuid)));
                    }
                }
                Row::Assistant(m) => {
                    for b in &m.blocks {
                        if let AssistantBlock::Tool(t) = b {
                            match &t.card {
                                Card::Task(t) => ids.push(("task", format!("task-{}", t.key))),
                                Card::Workflow(w) => {
                                    ids.push(("workflow", format!("workflow-{}", w.key)));
                                }
                                Card::Goal(g) => ids.push(("goal", format!("goal-{}", g.key))),
                                Card::Call(_) => {}
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        for (kind, id) in ids {
            let Some(before) = node(cx, &id) else {
                continue;
            };
            let was = before
                .expanded()
                .unwrap_or_else(|| panic!("{id} is a disclosure"));
            for want in [!was, was] {
                let b = must(cx, &id).bounds.expect("drawn");
                cx.simulate_click(b.center(), Modifiers::default());
                settle(cx);
                assert_eq!(must(cx, &id).expanded(), Some(want), "{id}");
            }
            flipped.push(kind);
        }
    }
    for kind in ["bash", "compaction", "task", "workflow", "goal"] {
        assert!(flipped.contains(&kind), "a {kind} flipped: {flipped:?}");
    }
}

#[test]
fn a_content_name_skips_missing_and_blank_parts() {
    assert_eq!(
        content_name([Some("Read"), None, Some("  "), Some(""), Some(" a.rs ")]),
        "Read a.rs"
    );
}
