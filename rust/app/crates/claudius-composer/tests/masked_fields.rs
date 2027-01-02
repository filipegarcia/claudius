//! What a masked field keeps to itself (GF132): the system's text services read
//! marks instead of its text, and the keys typed in it are the app's alone.

use std::cell::RefCell;
use std::rc::Rc;

use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Context, Entity, EntityInputHandler as _, IntoElement, ParentElement as _,
    Render, Styled as _, TestAppContext, VisualTestContext, Window, div,
};
use gpui_kit::component::input::{Input, InputState};

struct Fields {
    secret: Option<Entity<InputState>>,
    plain: Entity<InputState>,
}

impl Render for Fields {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .children(self.secret.as_ref().map(Input::new))
            .child(Input::new(&self.plain))
    }
}

fn fields(app: &mut TestAppContext) -> (Entity<Fields>, &mut VisualTestContext) {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    let (view, cx) = app.add_window_view(|window, cx| Fields {
        secret: Some(cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .default_value("hé\u{1F511}2")
        })),
        plain: cx.new(|cx| InputState::new(window, cx).default_value("plain")),
    });
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (view, cx)
}

#[gpui::test]
fn the_systems_text_services_read_marks(app: &mut TestAppContext) {
    let (view, cx) = fields(app);
    let secret = view.read_with(cx, |f, _| f.secret.clone().unwrap());
    let read = |cx: &mut VisualTestContext, range: std::ops::Range<usize>| {
        cx.update(|window, cx| {
            secret.update(cx, |s, cx| {
                let mut adjusted = None;
                s.text_for_range(range, &mut adjusted, window, cx).unwrap()
            })
        })
    };
    // As long as the text in UTF-16: the emoji is two units.
    assert_eq!(read(cx, 0..5), "\u{2022}".repeat(5));
    assert_eq!(read(cx, 1..2), "\u{2022}");
    cx.update(|window, cx| secret.update(cx, |s, cx| s.set_masked(false, window, cx)));
    assert_eq!(read(cx, 0..5), "hé\u{1F511}2");
}

#[gpui::test]
fn secure_entry_lasts_as_long_as_the_field_is_typed_in(app: &mut TestAppContext) {
    let told = Rc::new(RefCell::new(Vec::new()));
    let log = told.clone();
    gpui_kit::base::input::set_secure_entry(Some(Box::new(move |on| {
        log.borrow_mut().push(on);
    })));
    let (view, cx) = fields(app);
    let (secret, plain) = view.read_with(cx, |f, _| (f.secret.clone().unwrap(), f.plain.clone()));
    let focus = |cx: &mut VisualTestContext, field: &Entity<InputState>| {
        cx.update(|window, cx| field.update(cx, |s, cx| s.focus(window, cx)));
        cx.run_until_parked();
    };
    let now = || std::mem::take(&mut *told.borrow_mut());
    focus(cx, &plain);
    assert!(now().is_empty());
    focus(cx, &secret);
    assert_eq!(now(), [true]);
    focus(cx, &plain);
    assert_eq!(now(), [false]);

    // Another app in front, and back.
    focus(cx, &secret);
    // What was told when the window became active, before a frame is drawn:
    // one that was hidden has no focus event then.
    let back = Rc::new(RefCell::new(None));
    let (at, log) = (back.clone(), told.clone());
    view.update_in(cx, |_, window, cx| {
        cx.observe_window_activation(window, move |_, window, _| {
            if window.is_window_active() {
                *at.borrow_mut() = Some(log.borrow().clone());
            }
        })
        .detach();
    });
    cx.deactivate_window();
    assert_eq!(now(), [true, false]);
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert_eq!(back.take(), Some(vec![true]));
    assert_eq!(now(), [true]);

    // Shown, and hidden again.
    for masked in [false, true] {
        cx.update(|window, cx| secret.update(cx, |s, cx| s.set_masked(masked, window, cx)));
    }
    assert_eq!(now(), [false, true]);

    // No longer drawn, still there.
    view.update(cx, |f, cx| {
        f.secret = None;
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(now(), [false]);

    // Gone while it has the focus.
    view.update(cx, |f, cx| {
        f.secret = Some(secret.clone());
        cx.notify();
    });
    cx.run_until_parked();
    focus(cx, &plain);
    focus(cx, &secret);
    assert_eq!(now().last(), Some(&true));
    drop(secret);
    view.update(cx, |f, cx| {
        f.secret = None;
        cx.notify();
    });
    cx.run_until_parked();
    // The frame that drew it was the last to hold it: it goes with the app's
    // next update.
    cx.update(|_, _| {});
    assert_eq!(now(), [false]);
    gpui_kit::base::input::set_secure_entry(None);
}
