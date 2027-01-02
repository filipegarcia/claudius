//! What the tests' windows draw by themselves: nothing while hidden, as on
//! every platform (GF658), and [`claudius_a11y::redraw`] finds a view that
//! didn't ask for its redraw (GF670). macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::redraw::{assert_shown, missed};
use claudius_gpui_theme::ThemeName;
use gpui::{
    Context, Entity, IntoElement, ParentElement as _, Render, Styled as _, TestAppContext,
    TestDispatcher, VisualTestContext, Window, WindowVisibility, div,
};
use gpui_apple::AppleTextSystem;

#[derive(Default)]
struct Counter {
    text: usize,
    renders: usize,
}

impl Render for Counter {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        div().size_full().child(format!("count {}", self.text))
    }
}

fn open(app: &mut TestAppContext) -> (Entity<Counter>, &mut VisualTestContext) {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    let (view, cx) = app.add_window_view(|_, _| Counter::default());
    cx.run_until_parked();
    (view, cx)
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

#[test]
fn a_hidden_window_draws_once_it_is_shown_again() {
    let mut app = app();
    let (view, cx) = open(&mut app);
    cx.simulate_visibility_change(WindowVisibility::Hidden);
    cx.run_until_parked();
    let before = view.read_with(cx, |v, _| v.renders);
    for _ in 0..3 {
        view.update(cx, |v, cx| {
            v.text += 1;
            cx.notify();
        });
        cx.run_until_parked();
    }
    assert_eq!(view.read_with(cx, |v, _| v.renders), before, "hidden");
    cx.simulate_visibility_change(WindowVisibility::Visible);
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, _| v.renders), before + 1, "shown");
    assert_shown(cx, "after the return");
}

#[test]
fn a_redraw_nobody_asked_for_is_found() {
    let mut app = app();
    let (view, cx) = open(&mut app);
    assert_shown(cx, "at rest");
    view.update(cx, |v, cx| {
        v.text = 7;
        cx.notify();
    });
    assert_shown(cx, "asked for");
    // The same change without its `notify`.
    view.update(cx, |v, _| v.text = 8);
    assert!(!missed(cx).is_empty());
    assert_shown(cx, "the forced draw showed it");
}
