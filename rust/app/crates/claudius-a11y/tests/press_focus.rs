//! One rule for a mouse press on a page control (U22j2): it gives the
//! control the focus, with any button and out of a text field, as Chromium
//! focuses a pressed `<button>` (`rust/scripts/press-focus.test.mjs`
//! measures it); a press on no control focuses the page, as a press on the
//! body blurs to it. The rule is GPUI's own mouse-down focus on the
//! focusable element `pressable` makes, so a page gets it without asking.
//! macOS (the CoreText text system, as the pages' view tests).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::{A11yExt as _, Pressable as _, Role, probe};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, Focusable as _, InteractiveElement as _,
    IntoElement, Modifiers, MouseButton, ParentElement as _, Pixels, Point, Render,
    StatefulInteractiveElement as _, Styled as _, TestAppContext, TestDispatcher,
    VisualTestContext, Window, WindowOptions, div, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::component::input::{Input, InputState};

/// A page: a text field, two buttons, a row (a control) holding a button of
/// its own, a disabled button, and some text that is no control.
struct Page {
    /// The page's own focus (the body's stand-in).
    focus: FocusHandle,
    field: Entity<InputState>,
    clicks: Vec<&'static str>,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let button = |id: &'static str, label: &'static str, cx: &mut Context<Self>| {
            div()
                .id(id)
                .w(px(80.))
                .h(px(24.))
                .child(label)
                .pressable(Role::Button, label, ThemeName::Dark)
                .on_click(cx.listener(move |page, _, _, _| page.clicks.push(id)))
                .a11y()
        };
        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(div().w(px(200.)).child(Input::new(&self.field)))
            .child(button("save", "Save", cx))
            .child(button("cancel", "Cancel", cx))
            .child(
                div()
                    .id("row")
                    .flex()
                    .w(px(300.))
                    .h(px(32.))
                    .child("Row")
                    .pressable(Role::Button, "Row", ThemeName::Dark)
                    .on_click(cx.listener(|page, _, _, _| page.clicks.push("row")))
                    .child(button("row-action", "Action", cx))
                    .a11y(),
            )
            .child(
                div()
                    .id("off")
                    .w(px(80.))
                    .h(px(24.))
                    .child("Off")
                    .clickable_or_disabled(
                        true,
                        Role::Button,
                        "Off",
                        ThemeName::Dark,
                        cx.listener(|page, _, _, _| page.clicks.push("off")),
                    ),
            )
            .child(
                div()
                    .id("text")
                    .w(px(200.))
                    .h(px(24.))
                    .child("Some text")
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
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    probe::enable();
    let (handle, page) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Page {
                    focus: cx.focus_handle(),
                    field: cx.new(|cx| InputState::new(window, cx)),
                    clicks: Vec::new(),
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

    fn focused(&mut self) -> Option<FocusHandle> {
        self.cx.update(|window, cx| window.focused(cx))
    }

    fn page_focus(&mut self) -> FocusHandle {
        self.page.read_with(&self.cx, |p, _| p.focus.clone())
    }

    fn field_focus(&mut self) -> FocusHandle {
        self.cx
            .update(|_, cx| self.page.read(cx).field.focus_handle(cx))
    }

    fn at(&mut self, id: &str) -> Point<Pixels> {
        self.cx
            .update(|window, _| probe::find(window, id))
            .and_then(|n| n.bounds)
            .unwrap_or_else(|| panic!("{id} is drawn"))
            .center()
    }

    /// A press and release of `button` on `id`'s centre.
    fn press(&mut self, id: &str, button: MouseButton) {
        let at = self.at(id);
        self.cx.simulate_mouse_down(at, button, Modifiers::none());
        self.cx.simulate_mouse_up(at, button, Modifiers::none());
        self.settle();
    }

    fn click_field(&mut self) {
        let focus = self.field_focus();
        self.cx.update(|window, cx| window.focus(&focus, cx));
        self.settle();
    }

    fn clicks(&mut self) -> Vec<&'static str> {
        self.page.read_with(&self.cx, |p, _| p.clicks.clone())
    }

    /// Whether `id` is the focused element: Tab, after a focus on it,
    /// stays put while the probe's node keeps its Focus action. The probe
    /// can't name the focused node, so this compares the handle a press
    /// left with the one the next press on the same control leaves.
    fn holds(&mut self, id: &str) -> bool {
        let before = self.focused();
        self.press(id, MouseButton::Middle);
        self.focused() == before
    }
}

#[test]
fn a_press_on_a_control_gives_it_the_focus() {
    let mut app = app();
    let mut ui = open(&mut app);
    let page = ui.page_focus();
    ui.cx.update(|window, cx| window.focus(&page, cx));
    ui.settle();

    ui.press("save", MouseButton::Left);
    assert_eq!(ui.clicks(), ["save"]);
    let save = ui.focused().expect("a focus");
    assert_ne!(save, page, "the button, not the page");
    assert!(page.contains_focused_in(&mut ui), "inside the page");
    assert!(ui.holds("save"));

    // Out of a text field, which loses it, as in Chromium.
    ui.click_field();
    let field = ui.field_focus();
    assert_eq!(ui.focused(), Some(field.clone()));
    ui.press("cancel", MouseButton::Left);
    assert_eq!(ui.clicks(), ["save", "cancel"]);
    let cancel = ui.focused().expect("a focus");
    assert_ne!(cancel, field);
    assert_ne!(cancel, save);
    assert!(ui.holds("cancel"));
}

#[test]
fn any_button_s_press_focuses_and_only_the_left_one_clicks() {
    for button in [MouseButton::Right, MouseButton::Middle] {
        let mut app = app();
        let mut ui = open(&mut app);
        ui.click_field();
        let field = ui.field_focus();
        ui.press("save", button);
        let save = ui.focused().expect("a focus");
        assert_ne!(save, field, "{button:?}");
        assert!(ui.clicks().is_empty(), "{button:?} clicked nothing");
        ui.press("save", MouseButton::Left);
        assert_eq!(ui.focused(), Some(save), "{button:?}: the same control");
    }
}

#[test]
fn a_press_on_a_control_inside_another_focuses_the_inner_one() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.press("row", MouseButton::Left);
    let row = ui.focused().expect("the row");
    ui.press("row-action", MouseButton::Left);
    let action = ui.focused().expect("its action");
    assert_ne!(action, row);
    // The click goes on to the row, as a DOM click bubbles to the
    // button's ancestors.
    assert_eq!(ui.clicks(), ["row", "row-action", "row"]);
    assert!(row.contains_focused_in(&mut ui));
}

#[test]
fn a_press_on_no_control_focuses_the_page() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.press("save", MouseButton::Left);
    assert_ne!(ui.focused(), Some(ui.page_focus()));
    ui.press("text", MouseButton::Left);
    assert_eq!(ui.focused(), Some(ui.page_focus()), "the body's stand-in");
}

/// Chromium blurs to the body on a press on a disabled button and starts
/// the next Tab after it; the disabled control's handle holds that place
/// (T07b2d6): it takes the press's focus and no click.
#[test]
fn a_press_on_a_disabled_control_holds_its_place() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.press("cancel", MouseButton::Left);
    let cancel = ui.focused().expect("cancel");
    ui.press("off", MouseButton::Left);
    let off = ui.focused().expect("the place");
    assert_ne!(off, cancel);
    assert_eq!(ui.clicks(), ["cancel"], "no click while disabled");
    let n = ui
        .cx
        .update(|window, _| probe::find(window, "off"))
        .unwrap();
    assert!(n.disabled() && !n.focusable());
}

trait ContainsFocused {
    fn contains_focused_in(&self, ui: &mut Ui) -> bool;
}

impl ContainsFocused for FocusHandle {
    fn contains_focused_in(&self, ui: &mut Ui) -> bool {
        ui.cx.update(|window, cx| self.contains_focused(window, cx))
    }
}
