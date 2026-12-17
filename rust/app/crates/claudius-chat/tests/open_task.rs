//! U28a / U28a1 in a headless GPUI window (`TestAppContext`, CoreText): the
//! rail's "Earlier in this session" → Open (`openTaskInTranscript`,
//! TaskBlock.tsx:88-97) opens the Task card of that Agent call and centers
//! the card in the viewport (`scrollIntoView({ block: "center" })`), clamped
//! within the list's scroll bounds; an open card stays open; an id with no
//! Task card on the list does nothing. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_chat::cards::Card;
use claudius_chat::fixture::{DEMO_START_MS, EventLine, FixtureTranscripts, ids};
use claudius_chat::rows::{AssistantBlock, Row};
use claudius_chat::script::Script;
use claudius_chat::verbose::Verbose;
use claudius_chat::{TranscriptSource, TranscriptView};
use claudius_gpui_theme::ThemeName;
use gpui::{Entity, ListOffset, TestAppContext, TestDispatcher, VisualTestContext, px, size};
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
        claudius_gpui_theme::init(ThemeName::Dark, cx);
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

/// The finished tool-cards turn: an Agent call (`toolu_C10`) and a Task
/// call (`toolu_C19`) among a dozen cards, in a short window.
fn open(app: &mut TestAppContext) -> (Entity<TranscriptView>, &mut VisualTestContext) {
    let source: Arc<dyn TranscriptSource> = FixtureTranscripts::builtin();
    let (view, cx) = app.add_window_view(|_, cx| {
        let mut v = TranscriptView::new(source, ids::CARDS, ThemeName::Dark, cx);
        v.set_now(DEMO_START_MS + 3_600_000.0, cx);
        v
    });
    cx.simulate_resize(size(px(900.), px(500.)));
    settle(cx);
    (view, cx)
}

/// Opens a custom scripted transcript in a short window.
fn open_lines<'a>(
    app: &'a mut TestAppContext,
    lines: &[EventLine],
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    let src = FixtureTranscripts::new();
    src.insert("s", lines);
    let source: Arc<dyn TranscriptSource> = Arc::new(src);
    let (view, cx) = app.add_window_view(|_, cx| {
        let mut v = TranscriptView::new(source, "s", ThemeName::Dark, cx);
        v.set_now(DEMO_START_MS + 3_600_000.0, cx);
        v
    });
    cx.simulate_resize(size(px(900.), px(500.)));
    settle(cx);
    (view, cx)
}

/// The Task card of `id`: its row and whether it's open.
fn card(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, id: &str) -> (usize, bool) {
    let (ix, open, _) = card_key(view, cx, id);
    (ix, open)
}

/// [`card`], with the card's toggle key.
fn card_key(
    view: &Entity<TranscriptView>,
    cx: &mut VisualTestContext,
    id: &str,
) -> (usize, bool, String) {
    cx.update(|_, cx| {
        view.read(cx)
            .transcript()
            .rows
            .iter()
            .enumerate()
            .find_map(|(ix, r)| match r {
                Row::Assistant(a) => a.blocks.iter().find_map(|b| match b {
                    AssistantBlock::Tool(t) => match &t.card {
                        Card::Task(task) if task.tool_use_id == id => {
                            Some((ix, task.open, task.key.clone()))
                        }
                        _ => None,
                    },
                    _ => None,
                }),
                _ => None,
            })
            .unwrap_or_else(|| panic!("a Task card for {id}"))
    })
}

fn top(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> ListOffset {
    cx.update(|_, cx| view.read(cx).list_state().logical_scroll_top())
}

fn open_task(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, id: &str) -> bool {
    let found = cx.update(|_, cx| view.update(cx, |v, cx| v.open_task(id, cx)));
    settle(cx);
    found
}

#[test]
fn open_opens_the_task_card_and_centers_it() {
    let mut app = app();
    let (view, cx) = open(&mut app);
    // At the bottom, the cards closed (TaskBlock is collapsed by default).
    // The Task call is the fourth card of its message.
    let (ix, was_open) = card(&view, cx, "toolu_C19");
    assert!(!was_open);
    let at = top(&view, cx);
    assert!(
        at.item_ix != ix || at.offset_in_item > px(0.),
        "the Task call's row isn't at the top yet: {at:?}"
    );
    assert!(cx.debug_bounds("task-body").is_none(), "no card open");

    assert!(open_task(&view, cx, "toolu_C19"));
    let (ix, now_open) = card(&view, cx, "toolu_C19");
    assert!(now_open, "Open expands the card (setOpen(true))");
    let at = top(&view, cx);
    assert!(at.item_ix <= ix, "{at:?}");
    let row = cx.update(|_, cx| view.read(cx).list_state().bounds_for_item(ix));
    let list = cx.update(|_, cx| view.read(cx).list_state().viewport_bounds());
    let row = row.expect("the row is laid out");
    assert!(
        row.bottom() > list.top() && row.top() < list.bottom(),
        "{row:?} in {list:?}"
    );
    assert!(
        cx.debug_bounds("task-body").is_some(),
        "the open card's body is on screen"
    );
    // The other Task card is untouched.
    assert!(!card(&view, cx, "toolu_C10").1);

    // Open again: an open card stays open (a toggle would close it).
    assert!(open_task(&view, cx, "toolu_C19"));
    assert!(card(&view, cx, "toolu_C19").1);
}

#[test]
fn open_keeps_an_ultra_verbose_card_open() {
    let mut app = app();
    let (view, cx) = open(&mut app);
    cx.update(|_, cx| view.update(cx, |v, cx| v.set_verbose(Verbose::UltraVerbose, cx)));
    settle(cx);
    // `defaultOpen`: open without a click.
    assert!(card(&view, cx, "toolu_C10").1);
    assert!(open_task(&view, cx, "toolu_C10"));
    let (ix, open, key) = card_key(&view, cx, "toolu_C10");
    assert!(open, "still open");
    assert!(
        !cx.update(|_, cx| view.read(cx).options().toggled.contains(&key)),
        "no toggle recorded against the level's default"
    );
    // Centered rather than pinned to the row's top at the list's top.
    let at = top(&view, cx);
    assert_ne!(
        at,
        ListOffset {
            item_ix: ix,
            offset_in_item: px(0.),
        },
        "card should be centered, not pinned at its row's top: {at:?}"
    );
    assert!(
        cx.update(|_, cx| !view.read(cx).list_state().is_following_tail()),
        "the list stopped following the tail"
    );
}

#[test]
fn open_centers_a_task_card_partway_down_a_tall_row() {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    for i in 0..4 {
        s.user(&format!("Earlier prompt {i}"))
            .text(&format!("m_pre_{i}"), &format!("Earlier reply {i}."));
    }
    // One tall assistant row with many tool cards before and after the Task
    // card, so the Task card sits partway down a row much taller than the
    // 500 px viewport.
    s.user("Run the big batch");
    for i in 0..12 {
        let id = format!("toolu_pre_{i}");
        s.tool(
            "m_tall",
            &id,
            "Read",
            json!({"file_path": format!("/src/pre_{i}.rs")}),
        )
        .tool_result(&id, "contents", false);
    }
    s.tool(
        "m_tall",
        "toolu_mid",
        "Task",
        json!({
            "description": "Inspect middle section",
            "prompt": "Check the middle files",
            "subagent_type": "Explore"
        }),
    )
    .sub_text("toolu_mid", "sm_mid", "Checked the middle files.")
    .tool_result("toolu_mid", "Middle files look good.", false);
    for i in 0..12 {
        let id = format!("toolu_post_{i}");
        s.tool(
            "m_tall",
            &id,
            "Read",
            json!({"file_path": format!("/src/post_{i}.rs")}),
        )
        .tool_result(&id, "contents", false);
    }
    for i in 0..4 {
        s.user(&format!("Later prompt {i}"))
            .text(&format!("m_post_{i}"), &format!("Later reply {i}."));
    }
    let lines = s.lines();

    let mut app = app();
    let (view, cx) = open_lines(&mut app, &lines);
    let (ix, was_open) = card(&view, cx, "toolu_mid");
    assert!(!was_open);

    assert!(open_task(&view, cx, "toolu_mid"));
    assert!(card(&view, cx, "toolu_mid").1, "Task card opened");

    let at = top(&view, cx);
    assert_eq!(at.item_ix, ix, "scrolled inside the tall row: {at:?}");
    assert!(
        at.offset_in_item > px(100.),
        "scrolled partway down the tall row rather than stopping at its top: {at:?}"
    );
    let card_bounds = cx
        .debug_bounds("task-block")
        .expect("opened Task card is drawn");
    let list_bounds = cx.update(|_, cx| view.read(cx).list_state().viewport_bounds());
    let card_center = f32::from(card_bounds.top() + card_bounds.size.height * 0.5);
    let view_center = f32::from(list_bounds.top() + list_bounds.size.height * 0.5);
    assert!(
        (card_center - view_center).abs() <= 2.0,
        "Task card center ({card_center}) should align with viewport center ({view_center}); card={card_bounds:?}, list={list_bounds:?}"
    );
}

#[test]
fn open_clamps_near_top_and_bottom_of_list() {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    // Top Task card in the very first turn.
    s.user("First turn")
        .tool(
            "m_top",
            "toolu_top",
            "Task",
            json!({
                "description": "Top task",
                "prompt": "Run at top",
                "subagent_type": "Explore"
            }),
        )
        .sub_text("toolu_top", "sm_top", "Top result.")
        .tool_result("toolu_top", "Top done.", false);
    // Middle filler so the list is much taller than the 500 px viewport.
    for i in 0..10 {
        s.user(&format!("Middle prompt {i}")).text(
            &format!("m_mid_{i}"),
            &format!("Middle reply {i}.\n\nLine 2.\n\nLine 3."),
        );
    }
    // Bottom Task card in the very last turn.
    s.user("Last turn")
        .tool(
            "m_bot",
            "toolu_bot",
            "Task",
            json!({
                "description": "Bottom task",
                "prompt": "Run at bottom",
                "subagent_type": "Explore"
            }),
        )
        .sub_text("toolu_bot", "sm_bot", "Bottom result.")
        .tool_result("toolu_bot", "Bottom done.", false);
    let lines = s.lines();

    let mut app = app();
    let (view, cx) = open_lines(&mut app, &lines);

    // Near the top: centering wants to scroll above 0 and must clamp to 0.
    assert!(open_task(&view, cx, "toolu_top"));
    assert!(card(&view, cx, "toolu_top").1);
    assert_eq!(
        top(&view, cx),
        ListOffset {
            item_ix: 0,
            offset_in_item: px(0.),
        },
        "clamped cleanly to the top of the list"
    );
    assert!(cx.debug_bounds("task-block").is_some());

    // Near the bottom: centering wants to scroll past the end and must clamp
    // to the end of the list.
    assert!(open_task(&view, cx, "toolu_bot"));
    assert!(card(&view, cx, "toolu_bot").1);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).list_state().is_scrolled_to_end()),
        Some(true),
        "clamped cleanly to the bottom of the list"
    );
    assert!(cx.debug_bounds("task-block").is_some());
}

#[test]
fn an_id_with_no_task_card_on_the_list_does_nothing() {
    let mut app = app();
    let (view, cx) = open(&mut app);
    let before = top(&view, cx);
    let toggled = cx.update(|_, cx| view.read(cx).options().toggled.clone());
    // Unknown, and a tool call that isn't a Task (`toolu_C01` is a Read).
    for id in ["toolu_missing", "toolu_C01", ""] {
        assert!(!open_task(&view, cx, id), "{id}");
    }
    assert_eq!(top(&view, cx), before);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).options().toggled.clone()),
        toggled
    );
    assert!(cx.update(|_, cx| view.read(cx).list_state().is_following_tail()));
}
