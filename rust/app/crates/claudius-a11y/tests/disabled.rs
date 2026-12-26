//! `clickable_or_disabled` in a headless window under gpui-kit's `Root`
//! (T07b2d6): a disabled control is out of the Tab order both ways and
//! takes no click, and it is a stop again once enabled, as a React
//! `<button disabled>`. A focus it held when it went disabled (or a mouse
//! press gave it) stays in its place, and Tab and Shift-Tab go on from
//! there, as from Chromium's starting point; a control without a place
//! leaves the keyboard stuck. macOS (the CoreText text system, as the
//! pages' view tests).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::{Pressable as _, Role, probe};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Context, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent,
    KeyUpEvent, Keystroke, Modifiers, MouseButton, ParentElement as _, Render, Styled as _,
    TestAppContext, TestDispatcher, VisualTestContext, Window, WindowOptions, div, px, size,
};
use gpui_apple::AppleTextSystem;

struct Page {
    /// The page's own focus (not a tab stop): Root's Tab binding needs a
    /// focused element under it.
    focus: FocusHandle,
    /// The middle control's `disabled`.
    disabled: bool,
    clicks: Vec<&'static str>,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let control = |id: &'static str, label: &'static str, disabled: bool| {
            div()
                .id(id)
                .w(px(80.))
                .h(px(24.))
                .child(label)
                .clickable_or_disabled(
                    disabled,
                    Role::Button,
                    label,
                    ThemeName::Dark,
                    cx.listener(move |page, _, _, _| page.clicks.push(id)),
                )
        };
        let first = control("first", "First", false);
        let middle = control("middle", "Middle", self.disabled);
        let last = control("last", "Last", false);
        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .gap(px(8.))
            .child(first)
            .child(middle)
            .child(last)
    }
}

struct Ui {
    page: gpui::Entity<Page>,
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
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|cx| Page {
                    focus: cx.focus_handle(),
                    disabled: false,
                    clicks: Vec::new(),
                })
            })
        })
        .unwrap();
    let cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(600.), px(200.)));
    let mut ui = Ui { page, cx };
    ui.cx.update(|window, cx| {
        let focus = ui.page.read(cx).focus.clone();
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

    fn set_disabled(&mut self, disabled: bool) {
        self.page.update(&mut self.cx, |p, cx| {
            p.disabled = disabled;
            cx.notify();
        });
        self.settle();
    }

    fn focused(&mut self) -> Option<FocusHandle> {
        self.cx.update(|window, cx| window.focused(cx))
    }

    /// The focus a middle-button press on `id` leaves: GPUI focuses a
    /// focusable element on any button's press (`div.rs`, the mouse-down
    /// focus transfer) and only a left press clicks, so this names the
    /// handle a pressable made for itself without running it.
    fn focus_of(&mut self, id: &str) -> Option<FocusHandle> {
        let bounds = self
            .cx
            .update(|window, _| probe::find(window, id))
            .and_then(|n| n.bounds)
            .unwrap_or_else(|| panic!("{id} is drawn"));
        let before = self.focused();
        self.cx
            .simulate_mouse_down(bounds.center(), MouseButton::Middle, Modifiers::none());
        self.cx
            .simulate_mouse_up(bounds.center(), MouseButton::Middle, Modifiers::none());
        self.settle();
        let after = self.focused();
        (after != before).then_some(after).flatten()
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.settle();
    }

    /// A key's press and release (GPUI clicks on the release).
    fn press(&mut self, key: &'static str) {
        let keystroke = Keystroke::parse(key).unwrap();
        self.cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        self.cx.simulate_event(KeyUpEvent { keystroke });
        self.settle();
    }

    fn clicks(&mut self) -> Vec<&'static str> {
        self.page.read_with(&self.cx, |p, _| p.clicks.clone())
    }

    /// Back to the page's own focus, as on arrival.
    fn reset_focus(&mut self) {
        self.cx.update(|window, cx| {
            let focus = self.page.read(cx).focus.clone();
            window.focus(&focus, cx);
        });
        self.settle();
    }
}

#[test]
fn a_disabled_control_is_out_of_the_tab_order_until_enabled() {
    let mut app = app();
    let mut ui = open(&mut app);
    let first = ui.focus_of("first").expect("first is focusable");
    let middle = ui.focus_of("middle").expect("middle is focusable");
    let last = ui.focus_of("last").expect("last is focusable");
    ui.reset_focus();

    // Enabled: Tab visits all three, Shift-Tab goes back through it.
    ui.keys("tab");
    assert_eq!(ui.focused(), Some(first.clone()));
    ui.keys("tab");
    assert_eq!(ui.focused(), Some(middle.clone()));
    ui.press("enter");
    assert_eq!(ui.clicks(), ["middle"]);
    ui.keys("tab");
    assert_eq!(ui.focused(), Some(last.clone()));
    ui.keys("shift-tab");
    assert_eq!(ui.focused(), Some(middle.clone()));

    // Disabled: Tab and Shift-Tab pass it by, a left press doesn't click
    // it, and the probe reads `<button disabled>`.
    ui.reset_focus();
    ui.set_disabled(true);
    ui.keys("tab");
    assert_eq!(ui.focused(), Some(first.clone()));
    ui.keys("tab");
    assert_eq!(ui.focused(), Some(last.clone()), "Tab skips it");
    ui.keys("shift-tab");
    assert_eq!(ui.focused(), Some(first.clone()), "Shift-Tab skips it");
    ui.keys("shift-tab");
    assert_eq!(ui.focused(), Some(last.clone()), "round the ring");
    ui.keys("shift-tab");
    assert_eq!(ui.focused(), Some(first.clone()), "and still skips it");
    let bounds = ui
        .cx
        .update(|window, _| probe::find(window, "middle"))
        .and_then(|n| n.bounds)
        .unwrap();
    ui.cx.simulate_click(bounds.center(), Modifiers::none());
    ui.settle();
    assert_eq!(ui.clicks(), ["middle"], "no click while disabled");
    ui.press("enter");
    ui.press("space");
    assert_eq!(ui.clicks(), ["middle"], "nor a keyboard one");
    let n = ui
        .cx
        .update(|window, _| probe::find(window, "middle"))
        .unwrap();
    assert_eq!(n.role(), Some(Role::Button));
    assert_eq!(n.name(), Some("Middle"));
    assert!(n.disabled());
    assert!(!n.focusable(), "no AccessKit Focus action");
    assert!(!n.clickable());

    // Enabled again: a stop again, with the handle it had.
    ui.set_disabled(false);
    ui.cx.update(|window, cx| window.focus(&first, cx));
    ui.settle();
    ui.keys("tab");
    assert_eq!(ui.focused(), Some(middle.clone()));
    ui.press("space");
    assert_eq!(ui.clicks(), ["middle", "middle"]);
    let n = ui
        .cx
        .update(|window, _| probe::find(window, "middle"))
        .unwrap();
    assert!(!n.disabled() && n.focusable() && n.clickable());
}

/// Chromium blurs a focused button that goes disabled and keeps its
/// sequential focus starting point there: Tab goes on to the next control,
/// Shift-Tab to the one before. The disabled control keeps its handle as no
/// Tab stop, so GPUI's focus keeps that place.
#[test]
fn a_focused_control_that_goes_disabled_keeps_its_place() {
    let mut app = app();
    let mut ui = open(&mut app);
    let first = ui.focus_of("first").expect("first is focusable");
    let middle = ui.focus_of("middle").expect("middle is focusable");
    let last = ui.focus_of("last").expect("last is focusable");

    for (key, next) in [("tab", &last), ("shift-tab", &first)] {
        ui.set_disabled(false);
        ui.cx.update(|window, cx| window.focus(&middle, cx));
        ui.settle();
        ui.set_disabled(true);
        assert_eq!(ui.focused(), Some(middle.clone()), "it keeps the focus");
        ui.press("enter");
        assert_eq!(ui.clicks(), Vec::<&str>::new(), "which clicks nothing");
        ui.keys(key);
        assert_eq!(ui.focused(), Some(next.clone()), "{key} goes on from it");
    }

    // A mouse press on it, disabled, puts the place there too (Chromium's
    // starting point moves to the button a press lands on).
    ui.cx.update(|window, cx| window.focus(&last, cx));
    ui.settle();
    assert_eq!(ui.focus_of("middle"), Some(middle.clone()));
    ui.keys("tab");
    assert_eq!(ui.focused(), Some(last.clone()));

    // What differs: enabled again, a control that kept the focus has it.
    ui.cx.update(|window, cx| window.focus(&middle, cx));
    ui.settle();
    ui.set_disabled(false);
    assert_eq!(ui.focused(), Some(middle), "focused again once enabled");
}

/// Why the disabled control keeps a handle: a focus on a handle no frame
/// paints has no place. `focus_next` (gpui-kit `Root`'s Tab action) starts
/// again from the window's first stop, and the Tab key itself does nothing,
/// because a key dispatched from a focus outside the frame never reaches
/// `Root`'s key context.
#[test]
fn a_focus_without_a_place_strands_the_tab_key() {
    let mut app = app();
    let mut ui = open(&mut app);
    let first = ui.focus_of("first").expect("first is focusable");
    let lost = ui.cx.update(|_, cx| cx.focus_handle());
    ui.cx.update(|window, cx| window.focus(&lost, cx));
    ui.settle();
    ui.keys("tab");
    assert_eq!(ui.focused(), Some(lost.clone()), "the Tab key is stranded");
    ui.keys("shift-tab");
    assert_eq!(ui.focused(), Some(lost), "so is Shift-Tab");
    ui.cx.update(|window, cx| window.focus_next(cx));
    ui.settle();
    assert_eq!(ui.focused(), Some(first), "focus_next starts over");
}
