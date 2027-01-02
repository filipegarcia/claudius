//! The item after the rows (`TranscriptView::set_tail`, T07b2b): the host's
//! view, the live ask in the app, drawn as the list's last item, where
//! MessageList draws `ask-user-question-inline`. It stays last while a
//! reply streams in above it, the list follows it at the bottom, and
//! `set_tail(None)` takes it out. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_chat::TranscriptView;
use claudius_chat::fixture::{DEMO_START_MS, FixtureTranscripts};
use claudius_chat::script;
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, Modifiers,
    ParentElement as _, Render, Styled as _, TestAppContext, TestDispatcher, VisualTestContext,
    Window, div, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::component::input::{Input, InputState};

/// A stand-in for the inline ask: a tall block with a probe.
struct Tail;

impl Render for Tail {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| "tail-probe".into())
            .w_full()
            .h(px(160.))
            .child("tail")
    }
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

/// (rows, list items, following)
fn counts(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> (usize, usize, bool) {
    cx.update(|_, cx| {
        let v = view.read(cx);
        (
            v.transcript().rows.len(),
            v.list_state().item_count(),
            v.following(),
        )
    })
}

#[test]
fn the_tail_is_the_lists_last_item_while_rows_land() {
    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    let src = FixtureTranscripts::new();
    let (history, stream) = script::demo("demo", DEMO_START_MS, 60.0);
    src.insert_streaming("demo", &history, stream);
    let src = Arc::new(src);
    let source: Arc<dyn claudius_chat::TranscriptSource> = src.clone();
    let (view, cx) =
        app.add_window_view(|_, cx| TranscriptView::new(source, "demo", ThemeName::Dark, cx));
    cx.simulate_resize(size(px(900.), px(500.)));
    settle(cx);
    let (rows, items, _) = counts(&view, cx);
    assert_eq!(items, rows, "no tail yet");

    let tail = cx.update(|_, cx| cx.new(|_| Tail));
    view.update(cx, |v, cx| v.set_tail(Some(tail.clone()), cx));
    settle(cx);
    // The same view again changes nothing.
    view.update(cx, |v, cx| v.set_tail(Some(tail.clone()), cx));
    let at_bottom = |cx: &mut VisualTestContext| {
        let list = cx.debug_bounds("transcript").expect("the transcript");
        let tail = cx.debug_bounds("tail-probe").expect("the tail is drawn");
        // Under the rows, over the list's 24 px bottom padding.
        assert!(
            tail.bottom() <= list.bottom() && tail.bottom() >= list.bottom() - px(25.),
            "{tail:?} in {list:?}"
        );
    };
    let (rows, items, following) = counts(&view, cx);
    assert_eq!(items, rows + 1);
    assert!(following);
    at_bottom(cx);

    // The reply streams in above it; the list follows the tail.
    let mut landed = 0;
    while src.advance("demo") {
        settle(cx);
        landed += 1;
        let (rows, items, following) = counts(&view, cx);
        assert_eq!(items, rows + 1, "after {landed} events");
        assert!(following, "after {landed} events");
    }
    assert!(landed > 10, "{landed}");
    at_bottom(cx);

    view.update(cx, |v, cx| v.set_tail(None::<Entity<Tail>>, cx));
    settle(cx);
    let (rows, items, _) = counts(&view, cx);
    assert_eq!(items, rows);
    assert!(cx.debug_bounds("tail-probe").is_none());
}

/// An ask with a text field ("Other").
struct Ask(Entity<InputState>);

impl Render for Ask {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| "ask-field".into())
            .w_full()
            .child(Input::new(&self.0))
    }
}

/// GF627, GF614: the live ask's field keeps the caret while the ask is
/// scrolled out, and after a click in the transcript the four keys scroll it.
#[test]
fn the_field_of_a_scrolled_out_ask_keeps_the_caret_and_the_keys_scroll() {
    let app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    let src = FixtureTranscripts::new();
    let (history, stream) = script::demo("demo", DEMO_START_MS, 60.0);
    src.insert_streaming("demo", &history, stream);
    let source: Arc<dyn claudius_chat::TranscriptSource> = Arc::new(src);
    // Under gpui-kit's root, which an Input needs.
    let (handle, view) = app
        .update(|cx| {
            gpui_kit::open_window(Default::default(), cx, |_, cx| {
                cx.new(|cx| TranscriptView::new(source, "demo", ThemeName::Dark, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, &app);
    let cx = &mut cx;
    cx.simulate_resize(size(px(900.), px(300.)));
    settle(cx);
    let field = cx.update(|window, cx| cx.new(|cx| InputState::new(window, cx)));
    let ask = cx.update(|_, cx| cx.new(|_| Ask(field.clone())));
    view.update(cx, |v, cx| v.set_tail(Some(ask), cx));
    settle(cx);
    cx.update(|window, cx| field.update(cx, |f, cx| f.focus(window, cx)));
    settle(cx);

    let top = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| {
            let at = v.list_state().logical_scroll_top();
            (at.item_ix, f32::from(at.offset_in_item))
        })
    };
    view.read_with(cx, |v, _| v.list_state().scroll_to(Default::default()));
    view.update(cx, |_, cx| cx.notify());
    settle(cx);
    assert_eq!(top(cx), (0, 0.), "the ask is scrolled out");
    cx.simulate_keystrokes("h i");
    settle(cx);
    assert_eq!(field.read_with(cx, |f, _| f.value().to_string()), "hi");

    // A click on the transcript's own margin, then the keys.
    let b = cx.debug_bounds("transcript").expect("the transcript");
    cx.simulate_click(b.origin + gpui::point(px(3.), px(150.)), Modifiers::none());
    settle(cx);
    let following = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.following());
    cx.simulate_keystrokes("pagedown");
    settle(cx);
    assert!(top(cx) > (0, 0.) && !following(cx));
    cx.simulate_keystrokes("pageup");
    settle(cx);
    assert_eq!(top(cx), (0, 0.));
    cx.simulate_keystrokes("end");
    settle(cx);
    assert!(following(cx));
    cx.simulate_keystrokes("home");
    settle(cx);
    assert_eq!(top(cx), (0, 0.));
}
