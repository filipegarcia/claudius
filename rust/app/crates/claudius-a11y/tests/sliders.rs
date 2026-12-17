//! The probe's sliders (U22k4b): every observed element with `Role::Slider`
//! (such as a gpui-component `Slider`) drawn in a headless window is read back
//! with its accessible name, path and bounds, through gpui-base's own test
//! observation.
//! macOS (the CoreText text system, as the pages' view tests).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::probe;
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    TestAppContext, TestDispatcher, VisualTestContext, Window, WindowOptions, div,
    prelude::FluentBuilder as _, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::component::{
    input::{Input, InputState},
    slider::{Slider, SliderState},
};

struct Controls {
    volume: Entity<SliderState>,
    speed: Entity<SliderState>,
    twin_state: Entity<SliderState>,
    /// An unrelated text field: `probe::sliders` must skip it.
    note: Entity<InputState>,
    volume_label: String,
    /// A second slider with the first one's name.
    twin: bool,
    /// Whether the sliders are drawn.
    shown: bool,
}

impl Render for Controls {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(Input::new(&self.note).aria_label("Note"))
            .when(self.shown, |d| {
                d.child(
                    Slider::new(&self.volume)
                        .horizontal()
                        .accessibility_label(self.volume_label.clone()),
                )
                .child(Slider::new(&self.speed).horizontal())
                .when(self.twin, |d| {
                    d.child(
                        Slider::new(&self.twin_state)
                            .horizontal()
                            .accessibility_label(self.volume_label.clone()),
                    )
                })
            })
    }
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

fn open(app: &mut TestAppContext, twin: bool) -> (Entity<Controls>, VisualTestContext) {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    let (handle, controls) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Controls {
                    volume: cx.new(|_| SliderState::new().min(0.0).max(100.0).default_value(50.0)),
                    speed: cx.new(|_| SliderState::new().min(1.0).max(4.0).default_value(2.0)),
                    twin_state: cx
                        .new(|_| SliderState::new().min(0.0).max(100.0).default_value(25.0)),
                    note: cx.new(|cx| InputState::new(window, cx)),
                    volume_label: "Volume 50%".to_owned(),
                    twin,
                    shown: true,
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(600.), px(400.)));
    settle(&mut cx);
    (controls, cx)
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

#[test]
fn sliders_lists_every_slider_top_to_bottom_and_skips_other_roles() {
    let mut app = app();
    let (_, mut cx) = open(&mut app, false);
    let sliders = cx.update(|window, _| probe::sliders(window));
    let names: Vec<_> = sliders.iter().map(|s| s.name()).collect();
    assert_eq!(names, [Some("Volume 50%"), None], "top to bottom");
    for s in &sliders {
        assert!(!s.path.is_empty());
        assert!(s.bounds.size.width > px(0.) && s.bounds.size.height > px(0.));
    }
    assert!(sliders[0].bounds.top() < sliders[1].bounds.top());
}

#[test]
fn a_slider_is_found_by_its_name() {
    let mut app = app();
    let (_, mut cx) = open(&mut app, false);
    let (volume, missing, field_name) = cx.update(|window, _| {
        (
            probe::slider(window, "Volume 50%"),
            probe::slider(window, "Nothing"),
            probe::slider(window, "Note"),
        )
    });
    assert_eq!(
        volume.expect("the volume slider").name(),
        Some("Volume 50%")
    );
    assert!(missing.is_none());
    assert!(field_name.is_none());
}

#[test]
fn a_name_two_sliders_share_is_refused() {
    let mut app = app();
    let (_, mut cx) = open(&mut app, true);
    let (count, ambiguous) = cx.update(|window, _| {
        (
            probe::sliders(window)
                .iter()
                .filter(|s| s.name() == Some("Volume 50%"))
                .count(),
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                probe::slider(window, "Volume 50%")
            }))
            .is_err(),
        )
    });
    assert_eq!(count, 2);
    assert!(ambiguous, "slider refuses an ambiguous name");
}

#[test]
fn a_slider_updates_its_name_and_is_gone_when_no_longer_drawn() {
    let mut app = app();
    let (controls, mut cx) = open(&mut app, false);
    controls.update(&mut cx, |c, cx| {
        c.volume_label = "Volume 75%".to_owned();
        cx.notify();
    });
    settle(&mut cx);
    assert!(cx.update(|window, _| probe::slider(window, "Volume 50%").is_none()));
    assert!(cx.update(|window, _| probe::slider(window, "Volume 75%").is_some()));

    controls.update(&mut cx, |c, cx| {
        c.shown = false;
        cx.notify();
    });
    settle(&mut cx);
    assert!(cx.update(|window, _| probe::sliders(window)).is_empty());
}
