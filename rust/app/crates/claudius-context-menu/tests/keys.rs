//! The right-click menu from the keyboard (U22h), headless under gpui-kit's
//! `Root`: Shift-F10 on a focused element with [`MenuKeys::on_show_menu`]
//! pops up its menu at the pointer, nothing happens without one, and the
//! element's node offers VoiceOver's show-menu action (AccessKit's
//! `ShowContextMenu`). macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::{A11yExt as _, Role, probe};
use claudius_context_menu::native::{Shown, last_shown};
use claudius_context_menu::rules::{Host as MenuHost, Target, build};
use claudius_context_menu::{MenuKeys as _, SHOW_MENU_KEY, show, show_input_menu};
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement, Modifiers,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, TestAppContext,
    TestDispatcher, VisualTestContext, Window, WindowOptions, accesskit::Action, div, point, px,
    size,
};
use gpui_apple::AppleTextSystem;

const HREF: &str = "https://example.com/docs";

struct Page {
    page: FocusHandle,
    link: FocusHandle,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().track_focus(&self.page).size_full().p(px(40.)).child(
            div()
                .id("link")
                .track_focus(&self.link)
                .role(Role::Link)
                .aria_label("docs")
                .w(px(120.))
                .h(px(20.))
                .child("docs")
                .on_show_menu(|at, window, cx| {
                    show(&Target::link(HREF), at, window, cx);
                })
                .a11y(),
        )
    }
}

struct Ui {
    page: Entity<Page>,
    cx: VisualTestContext,
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

fn open(app: &mut TestAppContext) -> Ui {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_context_menu::init(cx);
    });
    probe::enable();
    let (handle, page) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|cx| Page {
                    page: cx.focus_handle(),
                    link: cx.focus_handle().tab_stop(true),
                })
            })
        })
        .unwrap();
    let cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(600.), px(400.)));
    let mut ui = Ui { page, cx };
    ui.settle();
    ui
}

impl Ui {
    fn settle(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        self.cx.run_until_parked();
    }

    fn focus(&mut self, link: bool) {
        let page = self.page.clone();
        self.cx.update(|window, cx| {
            let p = page.read(cx);
            let h = if link { p.link.clone() } else { p.page.clone() };
            window.focus(&h, cx);
        });
        self.settle();
    }

    fn shown(&mut self) -> Option<Shown> {
        self.cx.update(|_, cx| last_shown(cx))
    }
}

#[test]
fn shift_f10_opens_the_focused_element_s_menu_at_the_pointer() {
    let mut app = app();
    let mut ui = open(&mut app);
    assert_eq!(SHOW_MENU_KEY, "shift-f10");
    ui.focus(true);
    ui.cx
        .simulate_mouse_move(point(px(200.), px(150.)), None, Modifiers::none());
    ui.settle();
    ui.cx.simulate_keystrokes("shift-f10");
    ui.settle();
    let entries = build(&Target::link(HREF), MenuHost::default());
    assert_eq!(
        ui.shown(),
        Some(Shown {
            entries,
            position: point(px(200.), px(150.)),
        })
    );
}

#[test]
fn shift_f10_does_nothing_outside_an_element_with_a_menu() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.focus(false);
    ui.cx.simulate_keystrokes("shift-f10");
    ui.settle();
    assert_eq!(ui.shown(), None);
    // Plain F10 isn't the menu key.
    ui.focus(true);
    ui.cx.simulate_keystrokes("f10");
    ui.settle();
    assert_eq!(ui.shown(), None);
}

#[test]
fn the_node_offers_voiceover_s_show_menu_action() {
    let mut app = app();
    let mut ui = open(&mut app);
    let link = ui
        .cx
        .update(|window, _| probe::find(window, "link"))
        .expect("the link");
    assert_eq!(link.role(), Some(Role::Link));
    assert!(link.node().supports_action(Action::ShowContextMenu));
    assert!(link.focusable());
}

#[test]
fn shift_f10_in_a_focused_input_opens_the_editable_menu() {
    use gpui_kit::component::input::{Input, InputState};

    struct FieldPage {
        outer: FocusHandle,
        field: Entity<InputState>,
    }

    impl Render for FieldPage {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .id("field-page")
                .track_focus(&self.outer)
                .size_full()
                .p(px(24.))
                .on_show_menu(|at, window, cx| {
                    show_input_menu(at, window, cx);
                })
                .child(div().w(px(300.)).child(Input::new(&self.field)))
        }
    }

    let app = app();
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_context_menu::init(cx);
    });
    let (handle, page) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| FieldPage {
                    outer: cx.focus_handle(),
                    field: cx.new(|cx| InputState::new(window, cx)),
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, &app);
    cx.simulate_resize(size(px(600.), px(400.)));
    let settle = |cx: &mut VisualTestContext| {
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        cx.run_until_parked();
    };
    settle(&mut cx);

    // Focused outside the Input: Shift-F10 does nothing.
    cx.update(|window, cx| {
        let h = page.read(cx).outer.clone();
        window.focus(&h, cx);
    });
    settle(&mut cx);
    cx.simulate_keystrokes("shift-f10");
    settle(&mut cx);
    assert_eq!(cx.update(|_, cx| last_shown(cx)), None);

    // Focused inside the Input: Shift-F10 opens the editable Cut/Copy/Paste/Select All menu.
    let field = page.read_with(&cx, |p, _| p.field.clone());
    cx.update(|window, cx| field.update(cx, |s, cx| s.focus(window, cx)));
    settle(&mut cx);
    cx.simulate_mouse_move(point(px(100.), px(80.)), None, Modifiers::none());
    settle(&mut cx);
    cx.simulate_keystrokes("shift-f10");
    settle(&mut cx);
    let shown = cx
        .update(|_, cx| last_shown(cx))
        .expect("editable menu shown");
    assert_eq!(shown.position, point(px(100.), px(80.)));
    let labels: Vec<&str> = shown.entries.iter().map(|e| e.label()).collect();
    assert_eq!(labels, ["Cut", "Copy", "Paste", "Select All"]);
}
