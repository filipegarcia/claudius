//! GF134: a message that starts right to left sits at the right of the
//! message box, as in the TS's `<textarea dir="auto">` (PromptInput.tsx), and
//! a click lands on the character drawn there, on a wrapped row too.

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_chat::fixture::FixtureTranscripts;
use claudius_composer::fixture::FixtureComposer;
use claudius_composer::{ComposerTarget, ComposerView};
use claudius_gpui_theme::{ThemeName, fonts};
use gpui::{
    AppContext as _, Bounds, Context, Entity, IntoElement, Modifiers, ParentElement as _, Pixels,
    Render, Styled as _, TestAppContext, TestDispatcher, VisualTestContext, Window, div, point, px,
    size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::base::input::DisplayPoint;

/// The app's root sets the page's Geist (claudius-app's `ui.rs`).
struct Host {
    composer: Entity<ComposerView>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .font_family(fonts::SANS)
            .child(self.composer.clone())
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

fn open(app: &mut TestAppContext) -> (Entity<ComposerView>, &mut VisualTestContext) {
    let fx = FixtureComposer::new(Arc::new(FixtureTranscripts::new()), None);
    let target: Arc<dyn ComposerTarget> = fx;
    let (host, cx) = app.add_window_view(|window, cx| {
        let composer = cx.new(|cx| ComposerView::new(target, ThemeName::Dark, window, cx));
        Host { composer }
    });
    cx.simulate_resize(size(px(1400.), px(600.)));
    let view = cx.read(|cx| host.read(cx).composer.clone());
    view.update_in(cx, |v, window, cx| v.set_session(Some("s1"), window, cx));
    settle(cx);
    (view, cx)
}

fn type_text(view: &Entity<ComposerView>, cx: &mut VisualTestContext, text: &str) {
    let editor = cx.read(|cx| view.read(cx).editor().clone());
    editor.update_in(cx, |s, window, cx| {
        s.set_value("", window, cx);
        s.focus(window, cx);
    });
    settle(cx);
    cx.simulate_input(text);
    settle(cx);
}

/// The text area, and the drawn box of the bytes `range`.
fn drawn(
    view: &Entity<ComposerView>,
    cx: &mut VisualTestContext,
    range: std::ops::Range<usize>,
) -> (Bounds<Pixels>, Bounds<Pixels>) {
    cx.read(|cx| {
        let s = view.read(cx).editor().read(cx);
        (
            s.text_bounds().expect("laid out"),
            s.range_to_bounds(&range).expect("drawn"),
        )
    })
}

const HEBREW: &str = "\u{5e9}\u{5dc}\u{5d5}\u{5dd}";

#[test]
fn a_message_starts_at_the_side_it_reads_from() {
    let mut app = app();
    let (view, cx) = open(&mut app);
    type_text(&view, cx, "hello");
    let (area, text) = drawn(&view, cx, 0..5);
    assert!(text.left() - area.left() < px(2.), "{text:?} in {area:?}");

    type_text(&view, cx, HEBREW);
    let (area, text) = drawn(&view, cx, 0..HEBREW.len());
    assert!(area.right() - text.right() < px(4.), "{text:?} in {area:?}");
    assert!(text.left() - area.left() > px(100.), "{text:?} in {area:?}");

    // Back to the left with the text that made it so gone.
    type_text(&view, cx, "hello");
    let (area, text) = drawn(&view, cx, 0..5);
    assert!(text.left() - area.left() < px(2.), "{text:?} in {area:?}");
}

/// The rows after the first hold Latin text, whose characters GPUI places in
/// byte order, so each one's own place can be clicked.
#[test]
fn a_click_on_a_wrapped_row_lands_where_the_character_is_drawn() {
    let mut app = app();
    let (view, cx) = open(&mut app);
    let words = "alpha beta gamma delta epsilon zeta eta theta iota kappa ".repeat(6);
    let text = format!("{HEBREW} {}", words.trim_end());
    type_text(&view, cx, &text);
    let start = cx.read(|cx| {
        let map = view.read(cx).editor().read(cx).display_map();
        let last = map.display_row_count() - 1;
        assert!(last >= 1, "the message wraps");
        map.display_pos_to_buffer_pos(DisplayPoint::new(last, 0))
            .col
    });
    let (area, row) = drawn(&view, cx, start + 1..text.len());
    assert!(area.right() - row.right() < px(4.), "{row:?} in {area:?}");
    assert!(row.left() - area.left() > px(20.), "{row:?} in {area:?}");
    for at in [start + 1, text.len() - 3] {
        let (_, c) = drawn(&view, cx, at..at + 1);
        cx.simulate_click(point(c.left() + px(1.), c.center().y), Modifiers::default());
        settle(cx);
        let cursor = cx.read(|cx| view.read(cx).editor().read(cx).cursor());
        assert_eq!(cursor, at);
    }
}
