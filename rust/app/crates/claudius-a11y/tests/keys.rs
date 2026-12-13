//! Pressables in a headless window under gpui-kit's `Root` (its Tab /
//! Shift-Tab, as the app's windows): Tab reaches two pressables in order and
//! skips a raw clickable div, Shift-Tab goes back, and Space and Enter click
//! the focused one with no key handler of ours (GPUI's own keyboard click,
//! gpui-pre `div.rs` ~3077-3135). The probe finds their drawn nodes.
//! macOS (the CoreText text system, as the pages' view tests).

#![cfg(target_os = "macos")]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use claudius_a11y::{A11yExt as _, Pressable as _, Ring, Role, probe};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, BoxShadow, Context, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, KeyUpEvent, Keystroke, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, TestAppContext, TestDispatcher,
    VisualTestContext, Window, WindowOptions, canvas, div, prelude::FluentBuilder as _, px, size,
};
use gpui_apple::AppleTextSystem;

struct Page {
    /// The page's own focus (not a tab stop), as the shell focuses a page
    /// on arrival: Root's Tab binding needs a focused element under it.
    focus: FocusHandle,
    clicks: Vec<&'static str>,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let control = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .w(px(80.))
                .h(px(24.))
                .pressable(Role::Button, label, ThemeName::Dark)
                .on_click(cx.listener(move |page, _, _, _| page.clicks.push(id)))
                .child(label)
                // Drawn nodes reach the probe through the wrapper.
                .a11y()
        };
        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .gap(px(8.))
            .child(control("first", "First"))
            // A raw clickable div between them: no tab stop, so Tab skips it.
            .child(
                div()
                    .id("raw")
                    .w(px(80.))
                    .h(px(24.))
                    .on_click(cx.listener(|page, _, _, _| page.clicks.push("raw")))
                    .child("Raw"),
            )
            .child(control("second", "Second"))
    }
}

struct Ui {
    page: gpui::Entity<Page>,
    cx: VisualTestContext,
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

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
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
}

#[test]
fn tab_reaches_the_pressables_in_order_and_space_and_enter_click() {
    let mut app = app();
    let mut ui = open(&mut app);

    // The page focused, no control: the keys click nothing.
    ui.press("space");
    ui.press("enter");
    assert_eq!(ui.clicks(), Vec::<&str>::new());

    ui.keys("tab");
    ui.press("space");
    assert_eq!(ui.clicks(), ["first"]);
    ui.press("enter");
    assert_eq!(ui.clicks(), ["first", "first"]);

    // The next stop skips the raw div.
    ui.keys("tab");
    ui.press("enter");
    assert_eq!(ui.clicks(), ["first", "first", "second"]);
    ui.press("space");
    assert_eq!(ui.clicks(), ["first", "first", "second", "second"]);

    ui.keys("shift-tab");
    ui.press("space");
    assert_eq!(ui.clicks(), ["first", "first", "second", "second", "first"]);

    // A modified key isn't an activation.
    ui.press("shift-enter");
    assert_eq!(ui.clicks().len(), 5);
}

#[test]
fn the_probe_sees_the_drawn_pressables() {
    let mut app = app();
    let mut ui = open(&mut app);
    let (first, second, raw, all) = ui.cx.update(|window, _| {
        (
            probe::find(window, "first").expect("first is drawn"),
            probe::find(window, "second").expect("second is drawn"),
            probe::find(window, "raw"),
            probe::all(window),
        )
    });
    for (n, name) in [(&first, "First"), (&second, "Second")] {
        assert!(n.in_tree(), "{name} has an id and a role");
        assert_eq!(n.role(), Some(Role::Button));
        assert_eq!(n.name(), Some(name));
        assert!(n.focusable() && n.clickable());
        assert!(n.bounds.is_some_and(|b| b.size.width == px(80.)));
    }
    assert!(first.path.ends_with(&["first".to_string()]));
    // The raw div isn't wrapped: the probe never sees it.
    assert!(raw.is_none());
    assert_eq!(all.len(), 2);
    // Drawn left to right.
    assert!(first.bounds.unwrap().origin.x < second.bounds.unwrap().origin.x);
}

/// What GPUI's own style computation gives a pressable tracking `target`,
/// from a prepaint (where `compute_style` may run).
struct RingCheck {
    target: FocusHandle,
    shadows: Rc<RefCell<Vec<BoxShadow>>>,
}

impl Render for RingCheck {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (target, shadows) = (self.target.clone(), self.shadows.clone());
        div().size_full().child(
            canvas(
                move |_, window, cx| {
                    let mut el = div().id("ring").track_focus(&target).pressable(
                        Role::Button,
                        "Ring",
                        ThemeName::Dark,
                    );
                    *shadows.borrow_mut() = el
                        .interactivity()
                        .compute_style(None, None, window, cx)
                        .box_shadow;
                },
                |_, _, _, _| {},
            )
            .size_full(),
        )
    }
}

/// The ring shows on a keyboard focus only (`focus_visible`): GPUI's style
/// for a focused pressable after a key, after a mouse move, and unfocused.
#[test]
fn the_ring_shows_on_a_keyboard_focus_only() {
    let mut app = app();
    let shadows = Rc::new(RefCell::new(Vec::new()));
    let (target, other) = app.update(|cx| (cx.focus_handle(), cx.focus_handle()));
    let (_, cx) = app.add_window_view({
        let (target, shadows) = (target.clone(), shadows.clone());
        move |_, _| RingCheck { target, shadows }
    });
    let draw = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    };
    cx.update(|window, cx| window.focus(&target, cx));
    cx.simulate_keystrokes("a");
    draw(cx);
    let keyboard = shadows.borrow().clone();
    assert_eq!(keyboard.len(), 1, "a keyboard focus draws the ring");
    assert_eq!(keyboard[0].color, Ring::of(ThemeName::Dark).color);
    assert_eq!(keyboard[0].spread_radius, px(2.));
    // The control has no background: an outer shadow would fill it (U22c3).
    assert!(keyboard[0].inset, "inside the control, not under it");

    cx.simulate_mouse_move(gpui::point(px(5.), px(5.)), None, gpui::Modifiers::none());
    draw(cx);
    assert!(shadows.borrow().is_empty(), "no ring after the mouse");

    cx.simulate_keystrokes("a");
    draw(cx);
    assert_eq!(shadows.borrow().len(), 1);
    cx.update(|window, cx| window.focus(&other, cx));
    cx.simulate_keystrokes("a");
    draw(cx);
    assert!(shadows.borrow().is_empty(), "no ring unfocused");
}

/// Two windows drawing the same ids, one with a duplicate id and one
/// element that comes and goes.
struct Twins {
    extra: bool,
}

impl Render for Twins {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let node = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .role(Role::Group)
                .aria_label(label)
                .size(px(10.))
        };
        div()
            .size_full()
            .child(div().id("left").child(probe::probed(node("twin", "Left"))))
            .child(
                div()
                    .id("right")
                    .child(probe::probed(node("twin", "Right"))),
            )
            .when(self.extra, |d| {
                d.child(probe::probed(node("extra", "Extra")))
            })
    }
}

#[test]
fn the_probe_keys_by_window_and_path_and_forgets_what_is_gone() {
    let mut app = app();
    app.update(gpui_kit::init);
    let (a, cx_a) = app.add_window_view(|_, _| Twins { extra: true });
    cx_a.update(|window, cx| window.draw(cx).clear(cx));
    let (left, right, extra) = cx_a.update(|window, _| {
        (
            probe::find_path(window, &["left", "twin"]).unwrap(),
            probe::find_path(window, &["right", "twin"]).unwrap(),
            probe::find(window, "extra"),
        )
    });
    assert_eq!(left.name(), Some("Left"));
    assert_eq!(right.name(), Some("Right"));
    assert_eq!(extra.unwrap().name(), Some("Extra"));
    assert_eq!(
        cx_a.update(|window, _| probe::find_all(window, "twin").len()),
        2
    );
    let ambiguous = cx_a.update(|window, _| {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| probe::find(window, "twin")))
            .is_err()
    });
    assert!(ambiguous, "find refuses an ambiguous id");

    // Gone from the next frame: gone from the probe.
    a.update(cx_a, |t, cx| {
        t.extra = false;
        cx.notify();
    });
    cx_a.run_until_parked();
    cx_a.update(|window, cx| window.draw(cx).clear(cx));
    assert!(
        cx_a.update(|window, _| probe::find(window, "extra"))
            .is_none()
    );
    assert_eq!(cx_a.update(|window, _| probe::all(window).len()), 2);

    // Another window's nodes are its own.
    let (_, cx_b) = app.add_window_view(|_, _| Twins { extra: true });
    cx_b.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(cx_b.update(|window, _| probe::all(window).len()), 3);
}

/// U22k3: every `App` numbers its windows from the same start, so a test
/// that opens a second app while the first is alive (as the pages' tests
/// do: `let app = &mut app();` twice) has two windows with one `WindowId`
/// on its thread. Each window's queries see its own nodes only.
#[test]
fn a_second_app_on_the_thread_has_its_own_nodes() {
    let mut first = app();
    let mut one = open(&mut first);
    let mut second = app();
    let mut two = open(&mut second);
    let id = |ui: &mut Ui| ui.cx.update(|window, _| window.window_handle().window_id());
    assert_eq!(id(&mut one), id(&mut two), "the same id in both apps");

    for ui in [&mut two, &mut one] {
        let (first, all) = ui
            .cx
            .update(|window, _| (probe::find(window, "first"), probe::all(window).len()));
        assert_eq!(first.expect("first is drawn").name(), Some("First"));
        assert_eq!(all, 2, "its own two controls");
    }

    // The first app's window goes: the second one's nodes stay.
    drop(one);
    drop(first);
    assert_eq!(two.cx.update(|window, _| probe::all(window).len()), 2);
}
