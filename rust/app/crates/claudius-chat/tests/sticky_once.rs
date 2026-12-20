//! U22e2: while the pinned prompt sticks, it is in the window once.
//!
//! The web has one element and moves it (`sticky top-0`,
//! MessageList.tsx:687). The native list draws a copy over the list and
//! keeps the row under it for its height, so before this task the prompt's
//! Article, its buttons (Tab stops) and its text nodes were all there
//! twice. Stuck, the copy on top is the prompt: it has the Article, the
//! controls and the text nodes, and the covered row has its height and
//! nothing else. Back in the flow, the row has them again.
//!
//! Through `claudius-a11y`'s probe in a headless GPUI window. macOS (the
//! CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::Role;
use claudius_a11y::probe::{self, Snapshot};
use claudius_chat::TranscriptView;
use claudius_chat::fixture::{DEMO_START_MS, EventLine, FixtureTranscripts};
use claudius_chat::rows::Row;
use claudius_chat::script::{self, Script};
use claudius_gpui_theme::ThemeName;
use gpui::{
    Bounds, Entity, FollowMode, ListOffset, Pixels, TestAppContext, TestDispatcher,
    VisualTestContext, px, size,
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
        claudius_gpui_theme::init(ThemeName::Dark, cx);
        probe::enable();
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

fn open<'a>(
    app: &'a mut TestAppContext,
    lines: &[EventLine],
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    let src = FixtureTranscripts::new();
    src.insert("s", lines);
    let source: Arc<dyn claudius_chat::TranscriptSource> = Arc::new(src);
    let (view, cx) = app.add_window_view(|_, cx| {
        let mut v = TranscriptView::new(source, "s", ThemeName::Dark, cx);
        v.set_now(DEMO_START_MS + 3_600_000.0, cx);
        v
    });
    cx.simulate_resize(size(px(900.), px(600.)));
    settle(cx);
    (view, cx)
}

fn read<R>(
    view: &Entity<TranscriptView>,
    cx: &mut VisualTestContext,
    f: impl FnOnce(&TranscriptView) -> R,
) -> R {
    cx.update(|_, cx| f(view.read(cx)))
}

fn stuck(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> bool {
    read(view, cx, |v| v.pinned().expect("a pinned prompt").1)
}

/// The pinned prompt's row index and uuid.
fn pinned(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> (usize, String) {
    read(view, cx, |v| {
        let row = v.pinned().expect("a pinned prompt").0.row;
        match &v.transcript().rows[row] {
            Row::User(u) => (row, u.uuid.clone()),
            other => panic!("the pinned row is a prompt: {other:?}"),
        }
    })
}

/// Scrolls the pinned prompt's row 4 px past the top: stuck, with the row
/// itself still drawn under the copy (further up the list stops drawing
/// it, and there is then nothing to hide).
fn tuck(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, row: usize) {
    cx.update(|_, cx| {
        view.update(cx, |v, _| {
            v.list_state().set_follow_mode(FollowMode::Normal);
            v.list_state().scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: px(4.),
            });
        })
    });
    settle(cx);
    assert!(stuck(view, cx));
    assert!(
        cx.debug_bounds("pinned-flow").is_some(),
        "the covered row is laid out"
    );
    assert!(cx.debug_bounds("sticky-prompt").is_some());
}

/// Scrolls the pinned prompt's row 200 px under the top: back in the flow.
fn unstick(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, row: usize) {
    cx.update(|_, cx| {
        view.update(cx, |v, _| {
            v.list_state().set_follow_mode(FollowMode::Normal);
            v.list_state().scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: px(0.),
            });
        })
    });
    settle(cx);
    cx.update(|_, cx| view.read(cx).list_state().scroll_by(px(-200.)));
    settle(cx);
    assert!(!stuck(view, cx));
}

/// Every probed node under the element with the id `id`, itself included.
fn under(cx: &mut VisualTestContext, id: &str) -> Vec<Snapshot> {
    cx.update(|window, _| {
        probe::all(window)
            .into_iter()
            .filter(|s| s.path.iter().any(|p| p == id))
            .collect()
    })
}

/// The Tab stops among `nodes`, by role and name, in drawing order.
fn stops(nodes: &[Snapshot]) -> Vec<(Role, String)> {
    nodes
        .iter()
        .filter(|s| s.focusable())
        .map(|s| {
            (
                s.role().expect("a tab stop has a role"),
                s.name().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

/// The Articles among `nodes`: name and description.
fn articles(nodes: &[Snapshot]) -> Vec<(String, Option<String>)> {
    nodes
        .iter()
        .filter(|s| s.in_tree() && s.role() == Some(Role::Article))
        .map(|s| {
            (
                s.name().unwrap_or_default().to_owned(),
                s.description().map(str::to_owned),
            )
        })
        .collect()
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

#[test]
fn stuck_the_prompt_s_article_and_tab_stops_are_the_copy_s_only() {
    let mut app = app();
    let (view, cx) = open(&mut app, &script::parity_turns("s", DEMO_START_MS));
    let (row, uuid) = pinned(&view, cx);
    tuck(&view, cx, row);
    let row_id = format!("row-m:{uuid}");

    // Stuck: the covered row puts nothing in the tree and no Tab stop.
    let covered = under(cx, &row_id);
    assert_eq!(articles(&covered), [], "the covered row is no Article");
    assert_eq!(stops(&covered), [], "the covered row has no Tab stop");
    assert!(
        covered.iter().all(|s| !s.in_tree()),
        "nothing under the covered row is in the tree: {:?}",
        covered.iter().map(|s| &s.path).collect::<Vec<_>>()
    );
    // The copy is the prompt: one Article "You" with its time, and the
    // prompt's controls (its thumbnail, Copy, Rewind here).
    let copy = under(cx, "sticky-prompt");
    let on_top = articles(&copy);
    assert_eq!(on_top.len(), 1, "{on_top:?}");
    assert_eq!(on_top[0].0, "You");
    assert!(
        on_top[0]
            .1
            .as_deref()
            .is_some_and(|d| d.starts_with("Sent ")),
        "{on_top:?}"
    );
    let on_top_stops = stops(&copy);
    let names: Vec<&str> = on_top_stops.iter().map(|(_, n)| n.as_str()).collect();
    assert!(names.contains(&"Copy"), "{names:?}");
    assert!(names.contains(&"Rewind here"), "{names:?}");
    assert!(
        on_top_stops.iter().all(|(r, _)| *r == Role::Button),
        "{on_top_stops:?}"
    );
    assert!(on_top_stops.len() >= 3, "the thumbnail too: {names:?}");
    // In the whole window each of them is there once.
    let all = cx.update(|window, _| probe::all(window));
    let you: Vec<_> = articles(&all)
        .into_iter()
        .filter(|(_, d)| *d == on_top[0].1)
        .collect();
    assert_eq!(you.len(), 1, "one Article for the pinned prompt");

    // Back in the flow: the row has the same Article and the same stops,
    // and there is no copy.
    unstick(&view, cx, row);
    assert_eq!(under(cx, "sticky-prompt").len(), 0);
    let flow = under(cx, &row_id);
    assert_eq!(articles(&flow), on_top);
    assert_eq!(stops(&flow), on_top_stops);
}

#[test]
fn the_covered_row_keeps_its_height() {
    let mut app = app();
    let (view, cx) = open(&mut app, &script::parity_turns("s", DEMO_START_MS));
    let (row, _) = pinned(&view, cx);
    tuck(&view, cx, row);
    // The row under the copy is still laid out: same width, and as tall
    // as when it shows.
    let covered = bounds(cx, "pinned-flow");
    assert!(covered.size.height > px(40.), "{covered:?}");
    unstick(&view, cx, row);
    let shown = bounds(cx, "pinned-flow");
    assert_eq!(covered.size, shown.size);
}

/// A turn whose prompt is markdown (the parity prompt is plain text around
/// an image), with a reply long enough to scroll.
fn markdown_prompt() -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Does `cargo test` cover **every** crate?");
    let mut reply = String::new();
    for i in 1..=40 {
        reply.push_str(&format!("{i}. Row {i} of the reply.\n"));
    }
    s.text("msg_S1", &reply);
    s.result();
    s.lines()
}

#[test]
fn stuck_the_prompt_s_text_nodes_are_built_for_the_copy_only() {
    let mut app = app();
    let (view, cx) = open(&mut app, &markdown_prompt());
    let (row, uuid) = pinned(&view, cx);
    tuck(&view, cx, row);
    // Turned on while stuck, so nothing is left from an earlier frame.
    cx.update(|_, cx| view.update(cx, |v, cx| v.set_a11y_always(true, cx)));
    settle(cx);
    let plans = |view: &Entity<TranscriptView>, cx: &mut VisualTestContext, kind: &str| -> usize {
        read(view, cx, |v| {
            (0..8)
                .filter(|i| v.a11y_plan(&format!("{kind}:{uuid}:{i}")).is_some())
                .count()
        })
    };
    let on_top = plans(&view, cx, "pin");
    assert!(on_top >= 1, "the copy's text has its nodes");
    assert_eq!(plans(&view, cx, "u"), 0, "the covered row's text has none");
    // Back in the flow the row's text has them.
    unstick(&view, cx, row);
    assert_eq!(plans(&view, cx, "u"), on_top);
}

/// Where a Tab stop is in the document, as the web's DOM orders the
/// transcript: in a row above the pinned prompt's, in the prompt (the sticky
/// copy), in a row below its group, or elsewhere.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Above,
    Prompt,
    Below,
    Elsewhere,
}

/// Every Tab stop drawn, by the place of the control a press on it
/// focuses: each focusable node is pressed where it is drawn (a node under
/// the copy is skipped, the press would hit the copy) and released away
/// from it, so nothing is clicked.
fn places(
    view: &Entity<TranscriptView>,
    cx: &mut VisualTestContext,
) -> Vec<(gpui::FocusHandle, Place)> {
    let (g_row, g_end) = read(view, cx, |v| {
        let g = v.pinned().expect("a pinned prompt").0;
        (g.row, g.pills_end)
    });
    let index: std::collections::HashMap<String, usize> = read(view, cx, |v| {
        v.transcript()
            .rows
            .iter()
            .enumerate()
            .map(|(i, r)| (format!("row-{}", r.key()), i))
            .collect()
    });
    let copy = bounds(cx, "sticky-prompt");
    let nodes: Vec<Snapshot> = cx.update(|window, _| {
        probe::all(window)
            .into_iter()
            .filter(|s| s.focusable() && s.in_tree() && s.bounds.is_some())
            .collect()
    });
    let mut out = Vec::new();
    for node in nodes {
        let b = node.bounds.expect("drawn");
        let at = b.center();
        let in_copy = node.path.iter().any(|p| p == "sticky-prompt");
        if !in_copy && copy.contains(&at) {
            continue;
        }
        let place = if in_copy {
            Place::Prompt
        } else {
            match node.path.iter().find_map(|p| index.get(p)) {
                Some(&i) if i < g_row => Place::Above,
                Some(&i) if i >= g_end => Place::Below,
                _ => Place::Elsewhere,
            }
        };
        cx.update(|window, cx| window.blur(cx));
        cx.simulate_event(gpui::MouseDownEvent {
            button: gpui::MouseButton::Left,
            position: at,
            modifiers: gpui::Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        });
        cx.simulate_event(gpui::MouseUpEvent {
            button: gpui::MouseButton::Left,
            position: gpui::point(px(899.), px(599.)),
            modifiers: gpui::Modifiers::none(),
            click_count: 1,
        });
        if let Some(f) = cx.update(|window, cx| window.focused(cx)) {
            out.push((f, place));
        }
    }
    settle(cx);
    out
}

/// Two turns whose replies have tool cards (Tab stops) around their text,
/// the second long enough to scroll.
fn tooled_turns() -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Where is the config read?");
    s.tool(
        "msg_A1",
        "tool_a1",
        "Read",
        json!({"file_path": "/repo/src/config.rs"}),
    );
    s.tool_result("tool_a1", "fn read() {}", false);
    s.text("msg_A2", "In `config.rs`.");
    s.result();
    s.user("And where is it written?");
    s.tool(
        "msg_B1",
        "tool_b1",
        "Grep",
        json!({"pattern": "write_config"}),
    );
    s.tool_result("tool_b1", "src/save.rs", false);
    s.tool(
        "msg_B2",
        "tool_b2",
        "Read",
        json!({"file_path": "/repo/src/save.rs"}),
    );
    s.tool_result("tool_b2", "fn write_config() {}", false);
    let mut reply = String::new();
    for i in 1..=40 {
        reply.push_str(&format!("{i}. Row {i} of the reply.\n"));
    }
    s.text("msg_B3", &reply);
    s.result();
    s.lines()
}

#[test]
fn stuck_the_prompt_s_tab_stops_come_where_its_row_is() {
    let mut app = app();
    let (view, cx) = open(&mut app, &tooled_turns());
    let (row, _) = pinned(&view, cx);
    tuck(&view, cx, row);
    let known = places(&view, cx);
    let place_of = |id: &gpui::FocusHandle| {
        known
            .iter()
            .find(|(k, _)| k == id)
            .map_or(Place::Elsewhere, |(_, p)| *p)
    };
    // Tab from no focus round the window, back to the first stop.
    let walk: Vec<Place> = cx.update(|window, cx| {
        window.blur(cx);
        window.focus_next(cx);
        let first = window.focused(cx).expect("a stop");
        let mut walk = vec![place_of(&first)];
        for _ in 0..200 {
            window.focus_next(cx);
            let id = window.focused(cx).expect("a stop");
            if id == first {
                break;
            }
            walk.push(place_of(&id));
        }
        walk
    });
    let in_document: Vec<Place> = walk
        .iter()
        .copied()
        .filter(|p| *p != Place::Elsewhere)
        .collect();
    assert!(in_document.contains(&Place::Prompt), "{walk:?}");
    assert!(in_document.contains(&Place::Below), "{walk:?}");
    // The DOM's order: the rows above, the prompt, the rows below.
    let mut sorted = in_document.clone();
    sorted.sort_by_key(|p| match p {
        Place::Above => 0,
        Place::Prompt => 1,
        _ => 2,
    });
    assert_eq!(in_document, sorted, "the Tab order: {walk:?}");
}
