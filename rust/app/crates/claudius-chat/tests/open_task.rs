//! U28a in a headless GPUI window (`TestAppContext`, CoreText): the rail's
//! "Earlier in this session" → Open (`openTaskInTranscript`,
//! TaskBlock.tsx:88-97) opens the Task card of that Agent call and brings
//! its row into view; an open card stays open; an id with no Task card on
//! the list does nothing. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_chat::cards::Card;
use claudius_chat::fixture::{DEMO_START_MS, FixtureTranscripts, ids};
use claudius_chat::rows::{AssistantBlock, Row};
use claudius_chat::verbose::Verbose;
use claudius_chat::{TranscriptSource, TranscriptView};
use claudius_gpui_theme::ThemeName;
use gpui::{Entity, ListOffset, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;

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
fn open_opens_the_task_card_and_scrolls_its_row_to_the_top() {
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
    // Its row at the top, as far as the list scrolls: the last rows are
    // shorter than the window, so the list stops at its end.
    let at = top(&view, cx);
    assert!(at.item_ix <= ix, "{at:?}");
    let row = cx.update(|_, cx| view.read(cx).list_state().bounds_for_item(ix));
    let list = cx.update(|_, cx| view.read(cx).list_state().viewport_bounds());
    let row = row.expect("the row is laid out");
    assert!(
        row.top() >= list.top() && row.top() < list.bottom(),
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
    assert_eq!(
        top(&view, cx),
        ListOffset {
            item_ix: ix,
            offset_in_item: px(0.)
        },
        "its row at the top of the list"
    );
    assert!(
        cx.update(|_, cx| !view.read(cx).list_state().is_following_tail()),
        "the list stopped following the tail"
    );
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
