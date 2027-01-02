//! The cursor over the composer's buttons (GF577), read through GPUI's
//! inspector as `claudius-chat/tests/cursors.rs` does: a `<button>` keeps the
//! arrow, and Send, `disabled:cursor-not-allowed`, shows that while there is
//! nothing to send. macOS (the CoreText text system).

#![cfg(all(target_os = "macos", debug_assertions))]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use claudius_chat::fixture::FixtureTranscripts;
use claudius_composer::fixture::FixtureComposer;
use claudius_composer::{ComposerTarget, ComposerView};
use claudius_gpui_theme::ThemeName;
use gpui::{
    Bounds, CursorStyle, DivInspectorState, Empty, IntoElement as _, Modifiers, ParentElement as _,
    Pixels, TestAppContext, TestDispatcher, VisualTestContext, div, point, px, size,
};
use gpui_apple::AppleTextSystem;

type Seen = Rc<RefCell<Option<(Option<CursorStyle>, Bounds<Pixels>)>>>;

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

/// The cursor of the button `selector` names, in its left padding.
fn cursor(cx: &mut VisualTestContext, seen: &Seen, selector: &'static str) -> Option<CursorStyle> {
    let b = cx.debug_bounds(selector).expect(selector);
    cx.simulate_mouse_move(point(px(1.), px(1.)), None, Modifiers::default());
    settle(cx);
    *seen.borrow_mut() = None;
    cx.simulate_mouse_move(
        point(b.left() + px(4.), b.center().y),
        None,
        Modifiers::default(),
    );
    settle(cx);
    let (style, picked) = seen.borrow_mut().take().expect("the inspector picked it");
    assert_eq!(picked, b, "the probe at {selector} picked another element");
    style
}

#[test]
fn buttons_keep_the_arrow_and_a_disabled_send_is_not_allowed() {
    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    let target: Arc<dyn ComposerTarget> =
        FixtureComposer::new(Arc::new(FixtureTranscripts::new()), None);
    let (view, cx) =
        app.add_window_view(|window, cx| ComposerView::new(target, ThemeName::Dark, window, cx));
    cx.simulate_resize(size(px(1600.), px(800.)));
    cx.update(|window, cx| view.update(cx, |v, cx| v.set_session(Some("s1"), window, cx)));
    settle(cx);
    let seen = Seen::default();
    let sink = seen.clone();
    cx.update(|window, cx| {
        cx.register_inspector_element(move |_, _| {
            let sink = sink.clone();
            move |_, state: &DivInspectorState, _, _| {
                *sink.borrow_mut() = Some((state.base_style.mouse_cursor, state.bounds));
                Empty
            }
        });
        cx.set_inspector_renderer(Box::new(|inspector, window, cx| {
            div()
                .children(inspector.render_inspector_states(window, cx))
                .into_any_element()
        }));
        window.toggle_inspector(cx);
    });
    settle(cx);
    assert_eq!(
        cursor(cx, &seen, "composer-send"),
        Some(CursorStyle::OperationNotAllowed)
    );
    assert_eq!(cursor(cx, &seen, "composer-attach"), None);
    cx.update(|window, cx| view.update(cx, |v, cx| v.append("hello", window, cx)));
    settle(cx);
    assert_eq!(cursor(cx, &seen, "composer-send"), None);
}
