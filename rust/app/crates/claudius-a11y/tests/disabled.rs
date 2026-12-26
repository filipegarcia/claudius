//! `clickable_or_disabled` in a headless window under gpui-kit's `Root`
//! (T07b2d6): a disabled control is out of the Tab order both ways and
//! takes no click, and it is a stop again once enabled, as a React
//! `<button disabled>`. A focus it held when it went disabled (or a mouse
//! press gave it) stays in its place, and Tab and Shift-Tab go on from
//! there, as from Chromium's starting point. A control that goes away under
//! the focus leaves its place behind too (T07b2d6b, vendored GPUI). A
//! disabled gpui-component `Input` leaves the order the same way, as a
//! disabled `<input>` (T07b2d6f). macOS (the CoreText text system, as the
//! pages' view tests).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::{Pressable as _, Role, probe};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers,
    MouseButton, ParentElement as _, Render, Styled as _, Subscription, TestAppContext,
    TestDispatcher, VisualTestContext, Window, WindowOptions, div, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::component::input::{Input, InputState};

/// What the page draws, in order: a control, or a group of them in a
/// container (its id, then the controls').
#[derive(Clone)]
enum Item {
    Control(&'static str),
    Group(&'static str, Vec<&'static str>),
}

use Item::{Control, Group};

fn three() -> Vec<Item> {
    vec![Control("first"), Control("middle"), Control("last")]
}

struct Page {
    /// The page's own focus (not a tab stop): Root's Tab binding needs a
    /// focused element under it.
    focus: FocusHandle,
    items: Vec<Item>,
    /// The middle control's `disabled`.
    disabled: bool,
    clicks: Vec<&'static str>,
    /// The app shell's fallback (`claudius-app/src/overlays.rs`): when the
    /// focused element leaves the tree, the page's own focus takes it.
    _lost: Option<Subscription>,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut control = |id: &'static str| -> AnyElement {
            let label = match id {
                "first" => "First",
                "middle" => "Middle",
                "last" => "Last",
                other => other,
            };
            div()
                .id(id)
                .w(px(80.))
                .h(px(24.))
                .child(label)
                .clickable_or_disabled(
                    self.disabled && id == "middle",
                    Role::Button,
                    label,
                    ThemeName::Dark,
                    cx.listener(move |page, _, _, _| page.clicks.push(id)),
                )
                .into_any_element()
        };
        let children: Vec<AnyElement> = self
            .items
            .clone()
            .into_iter()
            .map(|item| match item {
                Control(id) => control(id),
                Group(id, ids) => div()
                    .id(id)
                    .flex()
                    .gap(px(8.))
                    .children(ids.into_iter().map(&mut control))
                    .into_any_element(),
            })
            .collect();
        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .gap(px(8.))
            .children(children)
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
    open_with(app, false)
}

/// The page, with the app shell's focus-lost fallback when `fallback`.
fn open_with(app: &mut TestAppContext, fallback: bool) -> Ui {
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
                    items: three(),
                    disabled: false,
                    clicks: Vec::new(),
                    _lost: fallback.then(|| {
                        cx.on_focus_lost(window, |page: &mut Page, window, cx| {
                            window.focus(&page.focus, cx);
                        })
                    }),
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

    fn set_items(&mut self, items: Vec<Item>) {
        self.page.update(&mut self.cx, |p, cx| {
            p.items = items;
            cx.notify();
        });
        self.settle();
    }

    fn page_focus(&mut self) -> FocusHandle {
        self.page.read_with(&self.cx, |p, _| p.focus.clone())
    }

    /// The three controls drawn again, and their handles (a control that
    /// went gets a new one when it is drawn again), the page's focus on.
    fn three(&mut self) -> [FocusHandle; 3] {
        self.set_items(three());
        self.reset_focus();
        let handles = ["first", "middle", "last"].map(|id| {
            self.focus_of(id)
                .unwrap_or_else(|| panic!("{id} is focusable"))
        });
        self.reset_focus();
        handles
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

/// T07b2d6b: a control that goes away under the focus leaves its place.
/// Chromium blurs a removed focused node to the body and keeps its
/// sequential focus navigation starting point where the node was: Tab goes
/// to the stop after that place, Shift-Tab to the one before
/// (`rust/scripts/removed-focus.test.mjs`). GPUI drops the handle it made
/// for the control with the control's state and blurs the window; the
/// window keeps the place of the nearest node before it that is still
/// drawn, and the keys still reach `Root`'s Tab binding. (Before: the Tab
/// key did nothing, the keys dispatched from the window's root view outside
/// `Root`'s key context, and `focus_next` started over at the window's
/// first stop.)
#[test]
fn a_focus_whose_control_goes_keeps_its_place() {
    let mut app = app();
    let mut ui = open(&mut app);
    // Enter clicks what has the focus.
    let lands_on = |ui: &mut Ui| {
        ui.press("enter");
        ui.clicks().last().copied()
    };
    let kept = |ids: [&'static str; 2]| ids.map(Control).to_vec();

    // [focused, still drawn, key, lands]: the middle stop, the last (round
    // to the first, as GPUI wraps where Chromium leaves the page first),
    // and the first (round to the last).
    for (focused, items, key, lands) in [
        ("middle", ["first", "last"], "tab", "last"),
        ("middle", ["first", "last"], "shift-tab", "first"),
        ("last", ["first", "middle"], "tab", "first"),
        ("last", ["first", "middle"], "shift-tab", "middle"),
        ("first", ["middle", "last"], "tab", "middle"),
        ("first", ["middle", "last"], "shift-tab", "last"),
    ] {
        ui.three();
        // GPUI's own handle for the control: nothing else keeps it.
        drop(ui.focus_of(focused).expect("focusable"));
        ui.set_items(kept(items));
        assert_eq!(ui.focused(), None, "blurred, as to Chromium's body");
        ui.keys(key);
        assert_eq!(
            lands_on(&mut ui),
            Some(lands),
            "{key} from where {focused} was"
        );
    }

    // A handle the page keeps (a view's own): the focus stays on it, and
    // Tab goes on from its place all the same.
    for (key, lands) in [("tab", 2), ("shift-tab", 0)] {
        let handles = ui.three();
        ui.cx.update(|window, cx| window.focus(&handles[1], cx));
        ui.settle();
        ui.set_items(kept(["first", "last"]));
        assert_eq!(ui.focused(), Some(handles[1].clone()), "it keeps the focus");
        ui.keys(key);
        assert_eq!(ui.focused(), Some(handles[lands].clone()), "{key}");
    }

    // `focus_next` / `focus_prev` themselves (what `Root` binds the keys to).
    for (back, lands) in [(false, "last"), (true, "first")] {
        ui.three();
        drop(ui.focus_of("middle").expect("focusable"));
        ui.set_items(kept(["first", "last"]));
        ui.cx.update(|window, cx| {
            if back {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
        });
        ui.settle();
        assert_eq!(lands_on(&mut ui), Some(lands), "back: {back}");
    }

    // The place moves back when the node it follows goes too: the last
    // control goes (after the middle one), then the middle one.
    ui.three();
    drop(ui.focus_of("last").expect("focusable"));
    ui.set_items(kept(["first", "middle"]));
    ui.set_items(vec![Control("first")]);
    ui.keys("shift-tab");
    assert_eq!(lands_on(&mut ui), Some("first"), "after the first one now");

    // A focus given anew has no place left: Tab goes on from it.
    ui.three();
    drop(ui.focus_of("middle").expect("focusable"));
    ui.set_items(kept(["first", "last"]));
    ui.reset_focus();
    ui.keys("tab");
    assert_eq!(lands_on(&mut ui), Some("first"));
}

/// A whole container replaced under the focus (React removes the old one,
/// then inserts the new one in its place): Chromium's starting point is
/// before what replaced it, so Tab goes into the new controls and
/// Shift-Tab to the stop before the container; a replacement without
/// stops (a thanks row) leaves Tab to the stop after it.
#[test]
fn a_replaced_container_leaves_the_place_before_its_replacement() {
    let mut app = app();
    let mut ui = open(&mut app);
    let old = || {
        vec![
            Control("first"),
            Group("old", vec!["a", "b"]),
            Control("last"),
        ]
    };
    // [the new container's controls, key, the control it lands on].
    for (new, key, lands) in [
        (vec!["n1", "n2"], "tab", "n1"),
        (vec!["n1", "n2"], "shift-tab", "first"),
        (vec![], "tab", "last"),
        (vec![], "shift-tab", "first"),
    ] {
        ui.set_items(old());
        drop(ui.focus_of("b").expect("b is focusable"));
        ui.set_items(vec![
            Control("first"),
            Group("new", new.clone()),
            Control("last"),
        ]);
        assert_eq!(ui.focused(), None, "blurred");
        ui.keys(key);
        // Enter clicks what has the focus.
        ui.press("enter");
        assert_eq!(ui.clicks().last(), Some(&lands), "{key} with {new:?}");
    }
}

/// The app shell moves a focus whose element went to its own root (a
/// focus-lost listener), so its chords keep answering. That ancestor
/// stands in for the departed focus as Chromium's body does: Tab and
/// Shift-Tab still go on from the departed control's place, once; a focus
/// given to the page's own focus otherwise starts from it as before.
#[test]
fn a_focus_lost_fallback_on_an_ancestor_keeps_the_place() {
    let mut app = app();
    let mut ui = open_with(&mut app, true);
    let page = ui.page_focus();
    for (key, lands) in [("tab", 2), ("shift-tab", 0)] {
        let handles = ui.three();
        ui.cx.update(|window, cx| window.focus(&handles[1], cx));
        ui.settle();
        ui.set_items(vec![Control("first"), Control("last")]);
        assert_eq!(ui.focused(), Some(page.clone()), "the fallback took it");
        ui.keys(key);
        assert_eq!(
            ui.focused(),
            Some(handles[lands].clone()),
            "{key} from the place"
        );
        // Once: from the stop it reached, Tab goes on as usual.
        ui.keys("tab");
        let after = if lands == 2 { 0 } else { 2 };
        assert_eq!(
            ui.focused(),
            Some(handles[after].clone()),
            "then on from {lands}"
        );
    }
    // The page's focus given anew, after a Tab: no place, Tab starts from it.
    let handles = ui.three();
    ui.cx.update(|window, cx| window.focus(&handles[1], cx));
    ui.settle();
    ui.set_items(vec![Control("first"), Control("last")]);
    ui.keys("tab");
    ui.reset_focus();
    ui.keys("tab");
    assert_eq!(ui.focused(), Some(handles[0].clone()));
}

// ---- a disabled text field (T07b2d6f) ------------------------------------------

/// Three gpui-component `Input`s, the middle one `disabled` while the page
/// says so (as the add-todo rows, the feedback comment, the picker's
/// new-folder name and the sudo password are while they send).
struct Fields {
    focus: FocusHandle,
    first: Entity<InputState>,
    middle: Entity<InputState>,
    last: Entity<InputState>,
    disabled: bool,
}

impl Render for Fields {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let field = |input: Input| div().w(px(200.)).child(input);
        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(field(Input::new(&self.first)))
            .child(field(Input::new(&self.middle).disabled(self.disabled)))
            .child(field(Input::new(&self.last)))
    }
}

struct FieldsUi {
    page: Entity<Fields>,
    cx: VisualTestContext,
}

impl FieldsUi {
    fn open(app: &mut TestAppContext) -> FieldsUi {
        app.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(ThemeName::Dark, cx);
        });
        let (handle, page) = app
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    cx.new(|cx| Fields {
                        focus: cx.focus_handle(),
                        first: cx.new(|cx| InputState::new(window, cx)),
                        middle: cx.new(|cx| InputState::new(window, cx)),
                        last: cx.new(|cx| InputState::new(window, cx)),
                        disabled: false,
                    })
                })
            })
            .unwrap();
        let cx = VisualTestContext::from_window(handle, app);
        cx.simulate_resize(size(px(600.), px(200.)));
        let mut ui = FieldsUi { page, cx };
        ui.reset_focus();
        ui
    }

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

    /// The fields' focus handles, top to bottom.
    fn handles(&mut self) -> [FocusHandle; 3] {
        self.page.read_with(&self.cx, |p, cx| {
            [&p.first, &p.middle, &p.last].map(|i| i.focus_handle(cx))
        })
    }

    fn set_disabled(&mut self, disabled: bool) {
        self.page.update(&mut self.cx, |p, cx| {
            p.disabled = disabled;
            cx.notify();
        });
        self.settle();
    }

    fn focus(&mut self, handle: &FocusHandle) {
        self.cx.update(|window, cx| window.focus(handle, cx));
        self.settle();
    }

    fn reset_focus(&mut self) {
        let focus = self.page.read_with(&self.cx, |p, _| p.focus.clone());
        self.focus(&focus);
    }

    fn focused(&mut self) -> Option<FocusHandle> {
        self.cx.update(|window, cx| window.focused(cx))
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.settle();
    }

    fn middle_value(&mut self) -> String {
        self.page
            .read_with(&self.cx, |p, cx| p.middle.read(cx).value().to_string())
    }
}

/// A disabled `<input>` is out of the sequential focus order, both ways,
/// and back in it once enabled. gpui-component's `Input` kept its state's
/// handle a Tab stop whatever its `disabled`, so Tab and Shift-Tab landed
/// on the disabled field.
#[test]
fn a_disabled_text_field_is_out_of_the_tab_order_until_enabled() {
    let mut app = app();
    let mut ui = FieldsUi::open(&mut app);
    let [first, middle, last] = ui.handles();

    ui.keys("tab");
    assert_eq!(ui.focused(), Some(first.clone()));
    ui.keys("tab");
    assert_eq!(ui.focused(), Some(middle.clone()));
    ui.keys("tab");
    assert_eq!(ui.focused(), Some(last.clone()));
    ui.keys("shift-tab");
    assert_eq!(ui.focused(), Some(middle.clone()));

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

    // Enabled again: a stop again, with the handle it had.
    ui.set_disabled(false);
    ui.focus(&first);
    ui.keys("tab");
    assert_eq!(ui.focused(), Some(middle.clone()));
    ui.cx.simulate_input("ok");
    ui.settle();
    assert_eq!(ui.middle_value(), "ok", "and it takes text");
    ui.keys("tab");
    assert_eq!(ui.focused(), Some(last));
    ui.keys("shift-tab");
    assert_eq!(ui.focused(), Some(middle));
}

/// A field that goes disabled with the focus in it (an Enter that sends
/// the form) keeps that focus as its place: it takes no text, and Tab and
/// Shift-Tab go on from it to the next and previous fields, as from
/// Chromium's sequential focus starting point.
#[test]
fn a_focused_text_field_that_goes_disabled_keeps_its_place() {
    let mut app = app();
    let mut ui = FieldsUi::open(&mut app);
    let [first, middle, last] = ui.handles();
    for (key, next) in [("tab", &last), ("shift-tab", &first)] {
        ui.set_disabled(false);
        ui.focus(&middle);
        ui.set_disabled(true);
        assert_eq!(ui.focused(), Some(middle.clone()), "it keeps the focus");
        ui.cx.simulate_input("x");
        ui.settle();
        assert_eq!(ui.middle_value(), "", "which takes no text");
        ui.keys(key);
        assert_eq!(ui.focused(), Some(next.clone()), "{key} goes on from it");
    }
}
