//! `tab_leaves` (U22i1) in a headless window under gpui-kit's `Root` (its
//! Tab / Shift-Tab, as the app's windows): a bare gpui-component `Textarea`
//! keeps the keyboard, forwards and backwards; one whose frame is wrapped
//! lets the whole ring be lapped both ways and is never indented; inside a
//! modal (gpui-base's focus trap) the focus stays in the modal.
//! macOS (the CoreText text system, as the pages' view tests).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::{Pressable as _, Role, tab_leaves};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _,
    TestAppContext, TestDispatcher, VisualTestContext, Window, WindowOptions, div, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::base::FocusTrapElement as _;
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};

/// What the page draws around its text area.
#[derive(Clone, Copy, PartialEq)]
enum Shape {
    /// The area as gpui-component draws it.
    Bare,
    /// The area's frame goes through `tab_leaves`.
    Wrapped,
    /// A modal holding the wrapped area and a button, with page stops
    /// before and after it in the tab order.
    Modal,
    /// A modal whose only stop is the wrapped area.
    ModalAlone,
}

struct Page {
    shape: Shape,
    /// The page's own focus (not a tab stop): Root's Tab binding needs a
    /// focused element under it.
    focus: FocusHandle,
    before: Entity<InputState>,
    area: Entity<TextareaState>,
    after: Entity<InputState>,
    button: FocusHandle,
    /// The modal's container focus.
    trap: FocusHandle,
    inner: FocusHandle,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let button = |id: &'static str, focus: &FocusHandle| {
            div()
                .id(id)
                .track_focus(&focus.clone().tab_stop(true))
                .pressable(Role::Button, id, ThemeName::Dark)
                .on_click(|_, _, _| {})
                .w(px(80.))
                .h(px(24.))
                .child(id)
        };
        let frame = || div().w(px(300.)).h(px(80.));
        let area = match self.shape {
            Shape::Bare => frame().child(Textarea::new(&self.area)),
            _ => tab_leaves(frame()).child(Textarea::new(&self.area)),
        };
        let root = div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(div().w(px(300.)).child(Input::new(&self.before)));
        let root = match self.shape {
            Shape::Bare | Shape::Wrapped => root.child(area),
            Shape::Modal => root.child(
                div()
                    .id("modal")
                    .child(area)
                    .child(button("inner", &self.inner))
                    .focus_trap("modal", &self.trap),
            ),
            Shape::ModalAlone => root.child(
                div()
                    .id("modal")
                    .child(area)
                    .focus_trap("modal", &self.trap),
            ),
        };
        root.child(div().w(px(300.)).child(Input::new(&self.after)))
            .child(button("button", &self.button))
    }
}

/// A tab stop of the page.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Stop {
    Before,
    Area,
    Inner,
    After,
    Button,
    /// The page's own handle, the modal's container, or nothing.
    Other,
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

fn open(app: &mut TestAppContext, shape: Shape) -> Ui {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    let (handle, page) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Page {
                    shape,
                    focus: cx.focus_handle(),
                    before: cx.new(|cx| InputState::new(window, cx)),
                    area: cx.new(|cx| TextareaState::new(window, cx).rows(3)),
                    after: cx.new(|cx| InputState::new(window, cx)),
                    button: cx.focus_handle(),
                    trap: cx.focus_handle(),
                    inner: cx.focus_handle(),
                })
            })
        })
        .unwrap();
    let cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(600.), px(400.)));
    let mut ui = Ui { page, cx };
    let page = ui.page.clone();
    ui.cx.update(|window, cx| {
        window.activate_window();
        let focus = page.read(cx).focus.clone();
        window.focus(&focus, cx);
    });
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

    fn keys(&mut self, keys: &str) -> Stop {
        self.cx.simulate_keystrokes(keys);
        self.settle();
        self.at()
    }

    /// The stop that holds the focus.
    fn at(&mut self) -> Stop {
        let page = self.page.clone();
        self.cx.update(|window, cx| {
            let p = page.read(cx);
            if p.before.read(cx).focus_handle(cx).is_focused(window) {
                Stop::Before
            } else if p.area.read(cx).focus_handle(cx).is_focused(window) {
                Stop::Area
            } else if p.after.read(cx).focus_handle(cx).is_focused(window) {
                Stop::After
            } else if p.inner.is_focused(window) {
                Stop::Inner
            } else if p.button.is_focused(window) {
                Stop::Button
            } else {
                Stop::Other
            }
        })
    }

    /// The focus on the text area, as a click in it gives it.
    fn focus_area(&mut self) {
        let page = self.page.clone();
        self.cx.update(|window, cx| {
            let handle = page.read(cx).area.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        });
        self.settle();
        assert_eq!(self.at(), Stop::Area);
    }

    fn text(&mut self) -> String {
        let page = self.page.clone();
        self.cx
            .read(|cx| page.read(cx).area.read(cx).value().to_string())
    }

    /// `n` presses of `key`, with the stop each one lands on.
    fn walk(&mut self, key: &str, n: usize) -> Vec<Stop> {
        (0..n).map(|_| self.keys(key)).collect()
    }
}

/// Why the helper exists: gpui-base's multi-line editor takes Tab and
/// Shift-Tab for itself, so the ring ends in the field.
#[test]
fn a_bare_textarea_keeps_the_keyboard_both_ways() {
    let mut app = app();
    let mut ui = open(&mut app, Shape::Bare);
    assert_eq!(ui.walk("tab", 2), [Stop::Before, Stop::Area]);
    assert_eq!(ui.walk("tab", 3), [Stop::Area; 3], "Tab stays in the field");
    assert!(
        !ui.text().is_empty() && ui.text().trim().is_empty(),
        "Tab indented it: {:?}",
        ui.text()
    );
    assert_eq!(
        ui.walk("shift-tab", 4),
        [Stop::Area; 4],
        "Shift-Tab stays in the field"
    );
    // Backwards from the end of the ring, too: the walk stops in it.
    let mut app = self::app();
    let mut ui = open(&mut app, Shape::Bare);
    assert_eq!(
        ui.walk("shift-tab", 5),
        [
            Stop::Button,
            Stop::After,
            Stop::Area,
            Stop::Area,
            Stop::Area
        ]
    );
}

#[test]
fn tab_laps_the_whole_ring_through_a_wrapped_textarea() {
    let mut app = app();
    let mut ui = open(&mut app, Shape::Wrapped);
    let ring = [Stop::Before, Stop::Area, Stop::After, Stop::Button];
    let twice: Vec<Stop> = ring.iter().chain(ring.iter()).copied().collect();
    assert_eq!(ui.walk("tab", 8), twice, "two laps forwards");
    assert_eq!(ui.text(), "", "Tab did not indent the field");
}

#[test]
fn shift_tab_laps_the_whole_ring_through_a_wrapped_textarea() {
    let mut app = app();
    let mut ui = open(&mut app, Shape::Wrapped);
    let ring = [Stop::Button, Stop::After, Stop::Area, Stop::Before];
    let twice: Vec<Stop> = ring.iter().chain(ring.iter()).copied().collect();
    assert_eq!(ui.walk("shift-tab", 8), twice, "two laps backwards");
    assert_eq!(ui.text(), "");
}

/// Only the two keys change: the field still takes its text, and a Tab
/// with text in it changes nothing.
#[test]
fn a_wrapped_textarea_still_takes_its_text_and_tab_leaves_it_as_it_is() {
    let mut app = app();
    let mut ui = open(&mut app, Shape::Wrapped);
    ui.focus_area();
    ui.cx.simulate_input("one");
    ui.settle();
    ui.cx.simulate_keystrokes("enter");
    // The second line is indented, so that an outdent would show.
    ui.cx.simulate_input("    two");
    ui.settle();
    assert_eq!(ui.text(), "one\n    two");
    assert_eq!(ui.keys("tab"), Stop::After);
    assert_eq!(ui.keys("shift-tab"), Stop::Area);
    assert_eq!(ui.keys("shift-tab"), Stop::Before);
    assert_eq!(ui.text(), "one\n    two", "neither indented nor outdented");
}

/// In a modal the ring is the modal's: the area and its button. A bare
/// `focus_next` from the area would land on the page's field after it, and
/// a bare `focus_prev` on the one before it.
#[test]
fn in_a_modal_tab_from_the_textarea_stays_in_the_modal() {
    let mut app = app();
    let mut ui = open(&mut app, Shape::Modal);
    ui.focus_area();
    assert_eq!(
        ui.walk("tab", 4),
        [Stop::Inner, Stop::Area, Stop::Inner, Stop::Area]
    );
    assert_eq!(
        ui.walk("shift-tab", 4),
        [Stop::Inner, Stop::Area, Stop::Inner, Stop::Area]
    );
    assert_eq!(ui.text(), "");
}

/// The area is the modal's only stop: both keys come back to it.
#[test]
fn a_textarea_alone_in_a_modal_keeps_the_focus() {
    let mut app = app();
    let mut ui = open(&mut app, Shape::ModalAlone);
    ui.focus_area();
    assert_eq!(ui.walk("tab", 2), [Stop::Area; 2]);
    assert_eq!(ui.walk("shift-tab", 2), [Stop::Area; 2]);
    assert_eq!(ui.text(), "", "kept, but not indented");
}

#[test]
fn traversal_selects_single_line_text_and_paste_spaces_each_line_break() {
    let mut app = app();
    let mut ui = open(&mut app, Shape::Wrapped);
    let field = ui.cx.read(|cx| ui.page.read(cx).before.clone());
    ui.cx.update(|window, cx| {
        field.update(cx, |state, cx| {
            state.set_value("🦀 old", window, cx);
            state.set_selected_range(0..0, cx);
        });
    });
    assert_eq!(ui.keys("tab"), Stop::Before);
    assert_eq!(
        ui.cx.read(|cx| field.read(cx).selected_range()),
        0.."🦀 old".len()
    );
    ui.cx.update(|_, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("a\r\nb\rc\n\nd".into()));
    });
    ui.keys("cmd-v");
    assert_eq!(
        ui.cx.read(|cx| field.read(cx).value().to_string()),
        "a b c  d"
    );
    assert_eq!(ui.keys("tab"), Stop::Area);
    assert_eq!(ui.keys("shift-tab"), Stop::Before);
    assert_eq!(ui.cx.read(|cx| field.read(cx).selected_range()), 0..8);

    // Direct focus after a keyboard event does not reselect the field.
    assert_eq!(ui.keys("tab"), Stop::Area);
    ui.cx.update(|window, cx| {
        field.update(cx, |state, cx| state.set_selected_range(2..2, cx));
        window.focus(&field.read(cx).focus_handle(cx), cx);
    });
    ui.settle();
    assert_eq!(ui.cx.read(|cx| field.read(cx).selected_range()), 2..2);
}
