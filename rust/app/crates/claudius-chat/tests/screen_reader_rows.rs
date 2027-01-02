//! A connected screen reader walks the whole chat (GF926): the message above
//! the shown ones is in the tree, asked for it comes into view, and so the
//! first one is reached from the last. The stuck prompt, whose own row makes
//! no nodes, is there once, where its row is (GF935), and doesn't end the
//! walk.

#![cfg(target_os = "macos")]

use std::collections::BTreeSet;
use std::sync::Arc;

use claudius_a11y::Role;
use claudius_a11y::tree::Tree;
use claudius_chat::TranscriptView;
use claudius_chat::fixture::{DEMO_START_MS, FixtureTranscripts};
use claudius_chat::script::Script;
use claudius_gpui_theme::ThemeName;
use gpui::{TestAppContext, TestDispatcher, px, size};
use gpui_apple::AppleTextSystem;
use gpui_kit::accesskit::{Action, ActionRequest, TreeId};

const TURNS: usize = 25;

#[test]
fn the_first_message_is_reached_from_the_last() {
    let app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    let mut script = Script::new("s", DEMO_START_MS);
    script.ready().replay_done();
    for i in 1..=TURNS {
        script.user(&format!("Prompt {i}."));
        let mut reply = format!("Reply {i}.");
        if i == TURNS {
            reply.push_str(&"\n\nA paragraph of a long reply.".repeat(60));
        }
        script.text(&format!("msg_{i}"), &reply).result();
    }
    let source = FixtureTranscripts::new();
    source.insert("s", &script.lines());
    let mut app = app;
    let (view, cx) = app.add_window_view(|_, cx| {
        let mut v = TranscriptView::new(Arc::new(source), "s", ThemeName::Dark, cx);
        v.set_now(DEMO_START_MS + 3_600_000.0, cx);
        v
    });
    cx.simulate_resize(size(px(900.), px(600.)));
    cx.run_until_parked();
    assert!(cx.simulate_a11y_activation());
    cx.run_until_parked();

    let last = format!("Prompt {TURNS}.");
    let mut seen = BTreeSet::new();
    let mut stuck = false;
    for _ in 0..TURNS * 4 {
        let tree = cx.update(|window, _| Tree::of(window)).expect("a tree");
        let text = tree.text();
        for i in 1..=TURNS {
            for said in [format!("Prompt {i}."), format!("Reply {i}.")] {
                if text.contains(&said) {
                    seen.insert(said);
                }
            }
        }
        let (is_stuck, top) = cx.update(|_, cx| {
            let v = view.read(cx);
            let top = v.list_state().logical_scroll_top();
            (v.pinned().is_some_and(|(_, stuck)| stuck), top)
        });
        if is_stuck {
            stuck = true;
            let runs = tree.find_all(|n| {
                n.role() == Role::TextRun && n.value().is_some_and(|v| v.contains(&last))
            });
            assert_eq!(runs.len(), 1, "the stuck prompt once:\n{text}");
            let order: Vec<_> = text.match_indices("Reply ").map(|(at, _)| at).collect();
            let prompt = text.find(&last).unwrap();
            let own = text.find(&format!("Reply {TURNS}.")).unwrap();
            assert!(prompt < own, "before its reply:\n{text}");
            let before = order.iter().filter(|at| **at < own);
            assert!(before.copied().all(|at| at < prompt), "{text}");
        }
        if top.item_ix == 0 && top.offset_in_item == px(0.) {
            break;
        }
        // The topmost message, above the view or cut by its top.
        let topmost = tree
            .find_all(|n| n.role() == Role::Article)
            .into_iter()
            .min_by(|a, b| {
                let y = |id| tree.node(id).and_then(|n| n.bounds()).map_or(0., |b| b.y0);
                y(*a).total_cmp(&y(*b))
            })
            .expect("a message");
        cx.simulate_a11y_action(ActionRequest {
            action: Action::ScrollIntoView,
            target_tree: TreeId::ROOT,
            target_node: topmost,
            data: None,
        });
        cx.run_until_parked();
    }
    assert!(stuck, "the last prompt was stuck on the way");
    assert_eq!(seen.len(), TURNS * 2, "{seen:?}");
}
