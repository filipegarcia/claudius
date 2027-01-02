//! GF134: text that starts right to left sits at the right, as the TS's
//! `dir="auto"` puts it (Markdown.tsx `p`, `h1`-`h6`, `ul`, `ol`, `td`, and
//! UserMessage.tsx's bubble), read from the drawn text's bounds in the
//! accessibility tree.
#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::Tree;
use claudius_chat::TranscriptView;
use claudius_chat::fixture::{DEMO_START_MS, FixtureTranscripts};
use claudius_chat::script;
use claudius_gpui_theme::ThemeName;
use gpui::{TestAppContext, VisualTestContext, px, size};
use gpui_kit::accesskit::{Rect, Role};

fn test_app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        gpui::TestDispatcher::new(0),
        None,
        Arc::new(gpui_apple::AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    cx
}

fn draw(vcx: &mut VisualTestContext) {
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.refresh();
        let _ = window.draw(cx);
    });
    vcx.run_until_parked();
}

/// The tree of a turn in a 640 px wide window.
fn tree(prompt: &str, reply: &str) -> (Tree, f64) {
    let mut cx = test_app();
    let src = Arc::new(FixtureTranscripts::new());
    src.insert("s", &script::turn("s", DEMO_START_MS, prompt, reply));
    let (_, vcx) = cx.add_window_view(|_, cx| TranscriptView::new(src, "s", ThemeName::Dark, cx));
    vcx.simulate_resize(size(px(640.), px(1000.)));
    draw(vcx);
    assert!(vcx.simulate_a11y_activation());
    draw(vcx);
    let scale = f64::from(vcx.update(|window, _| window.scale_factor()));
    let tree = vcx.update(|window, _| Tree::of(window)).expect("a tree");
    (tree, scale)
}

/// Where the one drawn run `text` is, in window px.
fn run((tree, scale): &(Tree, f64), text: &str) -> Rect {
    let found = tree
        .find_all(|n| n.role() == Role::TextRun && n.value().is_some_and(|v| v.trim_end() == text));
    assert_eq!(found.len(), 1, "{text:?}:\n{}", tree.text());
    let b = tree.node(found[0]).unwrap().bounds().unwrap();
    Rect::new(b.x0 / scale, b.y0 / scale, b.x1 / scale, b.y1 / scale)
}

const HEBREW: &str = "\u{5e9}\u{5dc}\u{5d5}\u{5dd}";
const ARABIC: &str = "\u{645}\u{631}\u{62d}\u{628}\u{627}";

#[test]
fn paragraphs_and_headings_start_at_the_side_their_text_reads_from() {
    let t = tree(
        "Hi",
        &format!("English first {HEBREW}\n\n{HEBREW} one\n\n## {ARABIC}\n\n> {ARABIC} two"),
    );
    let english = run(&t, &format!("English first {HEBREW}"));
    let hebrew = run(&t, &format!("{HEBREW} one"));
    let heading = run(&t, ARABIC);
    let quote = run(&t, &format!("{ARABIC} two"));
    assert!(english.x0 < 60., "{english:?}");
    for r in [hebrew, heading, quote] {
        assert!(r.x0 > 400., "{r:?} starts at the left");
    }
    assert!(
        (hebrew.x1 - heading.x1).abs() < 2.,
        "{hebrew:?} {heading:?}"
    );
}

/// A tight list takes one direction from its first item, its markers' side
/// with it; in a loose one each paragraph takes its own.
#[test]
fn a_tight_list_has_one_direction_and_keeps_room_for_its_markers() {
    let t = tree(
        "Hi",
        &format!(
            "{HEBREW} edge\n\n- {HEBREW} a\n- second b\n\nmiddle\n\n1. first c\n2. {HEBREW} d\n\n\
             middle two\n\n- loose e\n\n- {HEBREW} f"
        ),
    );
    let edge = run(&t, &format!("{HEBREW} edge")).x1;
    let left = run(&t, "middle").x0;
    let (a, b) = (run(&t, &format!("{HEBREW} a")), run(&t, "second b"));
    for r in [a, b] {
        let marker = edge - r.x1;
        assert!((12. ..30.).contains(&marker), "{marker} px for the marker");
    }
    let (c, d) = (run(&t, "first c"), run(&t, &format!("{HEBREW} d")));
    assert!((c.x0 - d.x0).abs() < 2., "{c:?} {d:?}");
    assert!(c.x0 - left < 30., "{c:?}");
    let (e, f) = (run(&t, "loose e"), run(&t, &format!("{HEBREW} f")));
    assert!(e.x0 - left < 30., "{e:?}");
    assert!((edge - f.x1).abs() < 2., "{f:?}");
}

#[test]
fn a_sent_prompt_reads_from_its_own_side() {
    let t = tree(&format!("a wide enough first line\n\n{HEBREW}"), "Hi");
    let (wide, hebrew) = (run(&t, "a wide enough first line"), run(&t, HEBREW));
    assert!(hebrew.x1 > wide.x1 - 2., "{wide:?} {hebrew:?}");
    // The bubble is as wide as with text that reads left to right.
    let latin = run(&tree("a wide enough first line\n\nabc", "Hi"), "abc");
    assert!((latin.x0 - wide.x0).abs() < 2., "{wide:?} {latin:?}");
}
