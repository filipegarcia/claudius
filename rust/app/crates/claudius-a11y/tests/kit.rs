//! gpui-kit's own test queries see the toolkit's controls (U21b1): with the
//! crate's `test-support` feature, a pressable whose chain ends in an
//! `A11yExtra` is registered with gpui-base's test observation, so
//! `find_by_label` / `find_all_by_role` / `find` return it with its role,
//! name, description and state, and `click` presses it. The probe sees the
//! same element, with what `A11yExtra` adds.
//! macOS (the CoreText text system, as the pages' view tests).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::{A11yExt as _, Pressable as _, Role, probe};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, StatefulInteractiveElement as _, Styled as _, TestAppContext, TestDispatcher,
    VisualTestContext, Window, WindowOptions, div, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};

struct Panel {
    saves: usize,
    on: bool,
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sized = |id: &'static str| div().id(id).w(px(80.)).h(px(24.));
        div()
            .size_full()
            .flex()
            .gap(px(8.))
            .child(
                // The builder goes on after the wrapper, as on the pages.
                sized("save")
                    .pressable(Role::Button, "Save", ThemeName::Dark)
                    .aria_description("Save the file")
                    .a11y_disabled(false)
                    .on_click(cx.listener(|p, _, _, cx| {
                        p.saves += 1;
                        cx.notify();
                    })),
            )
            .child(
                sized("wrap")
                    .pressable(Role::Switch, "Wrap lines", ThemeName::Dark)
                    .toggle(self.on)
                    .on_click(cx.listener(|p, _, _, cx| {
                        p.on = !p.on;
                        cx.notify();
                    }))
                    .a11y(),
            )
            // A wrapper around a wrapper: one registration, the inner one.
            .child(
                sized("busy")
                    .pressable(Role::Button, "Busy", ThemeName::Dark)
                    .a11y_disabled(true)
                    .a11y(),
            )
            // No wrapper: gpui-kit's queries never see it.
            .child(sized("bare").pressable(Role::Button, "Bare", ThemeName::Dark))
            // A wrapped element that is no control.
            .child(
                div()
                    .id("status")
                    .role(Role::Status)
                    .aria_label(format!("Saved {}", self.saves))
                    .a11y(),
            )
    }
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

fn open(app: &mut TestAppContext) -> (Entity<Panel>, VisualTestContext) {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    probe::enable();
    let (handle, panel) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|_| Panel {
                    saves: 0,
                    on: false,
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(600.), px(200.)));
    cx.run_until_parked();
    cx.update(|window, cx| window.render_frame(cx));
    (panel, cx)
}

#[test]
fn kits_queries_find_a_wrapped_pressable_by_name_and_by_role() {
    let mut app = app();
    let (_, mut cx) = open(&mut app);
    cx.update(|window, _| {
        let save = window.find_by_label("Save");
        assert_eq!(save.role(), Some(Role::Button));
        assert_eq!(save.description(), Some("Save the file"));
        assert_eq!(save.bounds().size.width, px(80.));
        assert!(save.visible());
        assert_eq!(
            save.path().last().map(ToString::to_string).as_deref(),
            Some("save")
        );

        let wrap = window.find_by_label("Wrap lines");
        assert_eq!(wrap.role(), Some(Role::Switch));
        assert_eq!(wrap.checked(), Some(false));

        // The two wrapped buttons, left to right; not the bare one.
        let buttons: Vec<_> = window
            .find_all_by_role(Role::Button)
            .iter()
            .map(|b| b.label().map(str::to_owned))
            .collect();
        assert_eq!(buttons, [Some("Save".to_owned()), Some("Busy".to_owned())]);
        assert!(window.try_find_by_label("Bare").is_none());
        assert!(window.try_find("bare").is_none());

        // An element that is no control is seen too.
        assert_eq!(window.find("status").label(), Some("Saved 0"));
        assert_eq!(window.find_all_by_role(Role::Status).len(), 1);
    });
}

#[test]
fn kits_click_presses_a_pressable_and_the_next_frame_shows_it() {
    let mut app = app();
    let (panel, mut cx) = open(&mut app);
    cx.update(|window, cx| {
        window.click("save", cx);
        window.click("save", cx);
        assert_eq!(window.find("status").label(), Some("Saved 2"));
        window.click("wrap", cx);
        assert_eq!(window.find_by_label("Wrap lines").checked(), Some(true));
    });
    assert_eq!(panel.read_with(&cx, |p, _| (p.saves, p.on)), (2, true));
}

#[test]
fn the_probe_still_sees_the_same_elements_with_their_extras() {
    let mut app = app();
    let (_, mut cx) = open(&mut app);
    cx.update(|window, _| {
        let save = probe::find(window, "save").expect("save is probed");
        assert_eq!(
            (save.role(), save.name(), save.description()),
            (Some(Role::Button), Some("Save"), Some("Save the file"))
        );
        assert!(save.focusable() && save.clickable() && !save.disabled());
        let busy = probe::find(window, "busy").expect("busy is probed");
        assert!(
            busy.disabled(),
            "the inner wrapper's extra, through the outer"
        );
        // gpui-kit's snapshot reads the bare element: it has no disabled.
        assert_eq!(window.find("busy").disabled(), None);
        let wrap = probe::find(window, "wrap").expect("wrap is probed");
        assert_eq!(wrap.toggled(), Some(claudius_a11y::Toggled::False));
        // One node each: the status and the three wrapped controls.
        assert_eq!(probe::all(window).len(), 4);
        assert_eq!(window.elements().len(), 4);
    });
}
