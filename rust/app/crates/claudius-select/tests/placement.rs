//! Where the open list goes, in a headless window (`TestAppContext`,
//! CoreText), as Chromium places a `<select>`'s popup (U37c,
//! `picker_common.js`): under the trigger when it fits, above it when it
//! doesn't and there is more room above, no taller than the room on its
//! side (it scrolls), lined up with the trigger's right edge when it would
//! run off the right, and inside the window; it follows the window when it
//! is resized while open. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use claudius_select::{Answer, Ids, LIST_GAP, PageSelect, Spec, sync};
use gpui::{
    AppContext as _, Bounds, Context, Entity, IntoElement, Modifiers, ParentElement as _, Pixels,
    Render, Styled as _, TestAppContext, TestDispatcher, VisualTestContext, Window, WindowOptions,
    div, px, size,
};
use gpui_apple::AppleTextSystem;

/// A select at (`left`, `top`), `width` wide, with `count` options.
struct Host {
    top: f32,
    left: f32,
    width: f32,
    count: usize,
    value: usize,
    open: bool,
    select: Option<PageSelect>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let options: Vec<String> = (0..self.count).map(|i| format!("Option {i}")).collect();
        let spec = Spec::new(Ids::new("pick"), options, Some(self.value)).open(self.open);
        sync(&mut self.select, Some(spec), cx);
        let select =
            self.select
                .as_ref()
                .unwrap()
                .render(ThemeName::Dark, cx, |h: &mut Host, a, _, cx| {
                    match a {
                        Answer::Open => h.open = true,
                        Answer::Close => h.open = false,
                        Answer::Pick(i) => {
                            h.value = i;
                            h.open = false;
                        }
                        Answer::Submit => {}
                    }
                    cx.notify();
                });
        div().size_full().relative().child(
            div()
                .absolute()
                .top(px(self.top))
                .left(px(self.left))
                .w(px(self.width))
                .child(select),
        )
    }
}

struct Ui {
    host: Entity<Host>,
    cx: VisualTestContext,
}

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    cx
}

/// A `w` x `h` window with a select at `top`.
fn open(app: &mut TestAppContext, w: f32, h: f32, top: f32, count: usize) -> Ui {
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|_| Host {
                    top,
                    left: 20.,
                    width: 200.,
                    count,
                    value: 0,
                    open: false,
                    select: None,
                })
            })
        })
        .unwrap();
    let cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(w), px(h)));
    let mut ui = Ui { host, cx };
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

    fn bounds(&mut self, selector: &str) -> Bounds<Pixels> {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} not drawn"))
    }

    fn click(&mut self, selector: &str) {
        let b = self.bounds(selector);
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.settle();
    }

    fn update(&mut self, f: impl FnOnce(&mut Host)) {
        let host = self.host.clone();
        self.cx.update(|_, cx| {
            host.update(cx, |h, cx| {
                f(h);
                cx.notify();
            })
        });
        self.settle();
    }

    fn read<T>(&mut self, f: impl FnOnce(&Host) -> T) -> T {
        self.host.read_with(&self.cx, |h, _| f(h))
    }

    fn window(&mut self) -> gpui::Size<Pixels> {
        self.cx.update(|window, _| window.viewport_size())
    }

    /// The list and the trigger, with the list inside the window.
    fn list(&mut self) -> (Bounds<Pixels>, Bounds<Pixels>) {
        let list = self.bounds("pick-list");
        let trigger = self.bounds("pick");
        let w = self.window();
        assert!(list.top() >= px(0.), "{list:?} starts above the window");
        assert!(list.left() >= px(0.), "{list:?} starts left of the window");
        assert!(
            list.bottom() <= w.height,
            "{list:?} runs past the window's bottom ({:?})",
            w.height
        );
        assert!(
            list.right() <= w.width,
            "{list:?} runs past the window's right ({:?})",
            w.width
        );
        (list, trigger)
    }

    /// Whether `option` is drawn wholly inside the list.
    fn shown(&mut self, list: Bounds<Pixels>, option: usize) -> bool {
        let b = self.bounds(&format!("pick-option-Option {option}"));
        b.top() >= list.top() && b.bottom() <= list.bottom() + px(0.5)
    }
}

fn near(a: Pixels, b: Pixels) -> bool {
    (a - b).abs() <= px(0.5)
}

#[test]
fn with_room_below_the_list_opens_below_the_trigger() {
    let mut app = app();
    let mut ui = open(&mut app, 400., 300., 20., 6);
    ui.click("pick");
    let (list, trigger) = ui.list();
    assert!(
        near(list.top(), trigger.bottom() + px(LIST_GAP)),
        "{list:?} under {trigger:?}"
    );
    assert_eq!(list.left(), trigger.left());
    assert_eq!(list.size.width, trigger.size.width);
    // As tall as its options: the last one shows.
    assert!(ui.shown(list, 5));
}

#[test]
fn near_the_bottom_the_list_opens_above_the_trigger_inside_the_window() {
    let mut app = app();
    // Its natural height, measured with room below.
    let natural = {
        let mut ui = open(&mut app, 400., 300., 20., 6);
        ui.click("pick");
        ui.list().0.size.height
    };
    let mut app = self::app();
    let mut ui = open(&mut app, 400., 300., 240., 6);
    ui.click("pick");
    let (list, trigger) = ui.list();
    assert!(
        natural > ui.window().height - trigger.bottom() - px(LIST_GAP),
        "the test needs a list that doesn't fit below ({natural:?})"
    );
    assert!(
        near(list.bottom(), trigger.top() - px(LIST_GAP)),
        "{list:?} over {trigger:?}"
    );
    assert!(
        list.bottom() <= trigger.top(),
        "it doesn't cover the trigger"
    );
    assert_eq!(list.size.height, natural, "all of it: it fits above");
    assert_eq!(list.left(), trigger.left());
    for i in 0..6 {
        assert!(ui.shown(list, i), "option {i}");
    }
    // It still picks.
    ui.click("pick-option-Option 4");
    assert_eq!(ui.read(|h| (h.value, h.open)), (4, false));
}

#[test]
fn a_long_list_is_capped_to_the_room_on_its_side_and_scrolls() {
    let mut app = app();
    // Above: 236 px of room, less than the list's 280 px max.
    let mut ui = open(&mut app, 400., 300., 240., 30);
    ui.click("pick");
    let (list, trigger) = ui.list();
    assert!(near(list.bottom(), trigger.top() - px(LIST_GAP)));
    assert!(
        near(list.size.height, trigger.top() - px(LIST_GAP)),
        "{list:?}: the room above"
    );
    assert!(near(list.top(), px(0.)));
    assert!(ui.shown(list, 0));
    assert!(!ui.shown(list, 29), "it scrolls");
    ui.keys("end");
    assert!(ui.shown(list, 29), "End scrolled to the last");
    assert!(!ui.shown(list, 0));
    ui.keys("escape");
    // Neither side fits, more room below: below, down to the window's
    // bottom.
    ui.update(|h| h.top = 100.);
    ui.click("pick");
    let (list, trigger) = ui.list();
    assert!(near(list.top(), trigger.bottom() + px(LIST_GAP)));
    assert!(near(list.bottom(), px(300.)), "{list:?}");
}

/// The window's area (U37c2), through the drawn list: a client inset is
/// frame only for a client-decorated window. The test window is
/// server-decorated (gpui's default `window_decorations`, as macOS and
/// Windows), so a stale inset (a window that switched to server-side
/// decorations keeps the inset it set) takes nothing off the room: the
/// capped list still runs to the window's top. gpui's own `anchored()`
/// takes the inset off every side whatever the decorations; the rules
/// tests cover a client-decorated window's frame.
#[test]
fn a_client_inset_takes_nothing_off_a_server_decorated_windows_room() {
    let mut app = app();
    let mut ui = open(&mut app, 400., 300., 240., 30);
    ui.cx.update(|window, _| window.set_client_inset(px(30.)));
    ui.settle();
    ui.click("pick");
    let (list, trigger) = ui.list();
    assert!(near(list.bottom(), trigger.top() - px(LIST_GAP)));
    assert!(near(list.top(), px(0.)), "{list:?}");
    assert!(near(list.size.height, trigger.top() - px(LIST_GAP)));
}

#[test]
fn a_list_running_off_the_right_lines_up_with_the_triggers_right_edge() {
    let mut app = app();
    let mut ui = open(&mut app, 400., 300., 20., 6);
    // A 100 px trigger 20 px from the right edge: the 160 px list would
    // run 40 px off.
    ui.update(|h| {
        h.width = 100.;
        h.left = 280.;
    });
    ui.click("pick");
    let (list, trigger) = ui.list();
    assert_eq!(list.size.width, px(160.), "the list's least width");
    assert_eq!(list.right(), trigger.right());
    assert!(near(list.top(), trigger.bottom() + px(LIST_GAP)));
}

#[test]
fn an_open_list_follows_the_window_when_it_is_resized() {
    let mut app = app();
    let mut ui = open(&mut app, 400., 600., 240., 6);
    ui.click("pick");
    let (list, trigger) = ui.list();
    assert!(list.top() > trigger.bottom(), "below in a tall window");
    ui.cx.simulate_resize(size(px(400.), px(300.)));
    ui.settle();
    let (list, trigger) = ui.list();
    assert!(
        near(list.bottom(), trigger.top() - px(LIST_GAP)),
        "above once the window is short: {list:?}"
    );
    ui.cx.simulate_resize(size(px(400.), px(600.)));
    ui.settle();
    let (list, trigger) = ui.list();
    assert!(list.top() > trigger.bottom(), "and below again");
}

/// PageUp / PageDown in a list capped to the room: a page is the options
/// it shows whole, inside its border and padding, less one. The room is
/// set to 8 rows and 5 px: 7 rows show whole once the list's 10 px of
/// border and padding are taken off (8 if they weren't).
#[test]
fn page_keys_page_by_what_a_capped_list_shows() {
    let mut app = app();
    let mut ui = open(&mut app, 400., 300., 20., 30);
    ui.click("pick");
    let row = ui.bounds("pick-option-Option 0").size.height;
    ui.keys("escape");
    // The room above: `top` less the gap is 8 rows and 5 px; little below.
    let top = row * 8. + px(5. + LIST_GAP);
    ui.update(|h| h.top = top.as_f32());
    ui.cx.simulate_resize(size(px(400.), top + px(60.)));
    ui.settle();
    ui.click("pick");
    let (list, trigger) = ui.list();
    assert!(list.bottom() <= trigger.top(), "above, capped: {list:?}");
    assert!(near(list.size.height, row * 8. + px(5.)), "{list:?}");
    ui.keys("pagedown");
    assert_eq!(ui.read(|h| h.select.as_ref().unwrap().active()), 6);
    let (list, _) = ui.list();
    assert!(ui.shown(list, 6), "the list scrolled to it");
    ui.keys("pagedown pagedown pagedown pagedown pagedown");
    assert_eq!(ui.read(|h| h.select.as_ref().unwrap().active()), 29);
    ui.keys("pageup");
    assert_eq!(ui.read(|h| h.select.as_ref().unwrap().active()), 23);
    let (list, _) = ui.list();
    assert!(ui.shown(list, 23), "and back up to it");
}

/// The list opens scrolled to its selected option (Chromium's
/// `applyInitialLayout_`: `selectedOption.scrollIntoView(false)`), the
/// first time too, below the trigger or above it.
#[test]
fn a_list_opens_on_its_selected_option_below_or_above() {
    for top in [20., 240.] {
        let mut app = app();
        let mut ui = open(&mut app, 400., 300., top, 30);
        ui.update(|h| h.value = 20);
        ui.click("pick");
        let (list, trigger) = ui.list();
        assert_eq!(list.top() < trigger.top(), top > 100., "top {top}");
        assert!(ui.shown(list, 20), "top {top}: {list:?}");
        assert!(!ui.shown(list, 0), "top {top}: scrolled");
    }
}

/// The first time it opens, the list asks for one more frame, in which it
/// scrolls to the selected option (the scroll handle only scrolls once it
/// has drawn the list), and then no more frames.
#[test]
fn a_first_open_asks_for_one_frame_to_scroll_in_and_no_more() {
    let mut app = app();
    let mut ui = open(&mut app, 900., 700., 20., 30);
    let host = ui.host.clone();
    ui.cx.update(|window, cx| {
        host.update(cx, |h, cx| {
            h.value = 20;
            h.open = true;
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    let (list, _) = ui.list();
    assert!(!ui.shown(list, 20), "not on the first frame");
    let frames = ui.cx.update(|window, cx| window.simulate_next_frame(cx));
    assert_eq!(frames, 1, "it asked for the next frame");
    ui.cx.update(|window, cx| window.draw(cx).clear(cx));
    let (list, _) = ui.list();
    assert!(ui.shown(list, 20), "scrolled on the next one");
    let frames = ui.cx.update(|window, cx| window.simulate_next_frame(cx));
    assert_eq!(frames, 0, "and asked for no more");
    // Closed and opened again: scrolled on its first frame.
    ui.update(|h| h.open = false);
    ui.update(|h| h.value = 3);
    ui.cx.update(|window, cx| {
        host.update(cx, |h, cx| {
            h.value = 25;
            h.open = true;
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    let (list, _) = ui.list();
    assert!(ui.shown(list, 25));
    let frames = ui.cx.update(|window, cx| window.simulate_next_frame(cx));
    assert_eq!(frames, 0);
}

/// A list with no options has nothing to scroll to: it asks for no frame
/// (it would ask on every frame, as the handle never sees a child).
#[test]
fn an_empty_list_asks_for_no_frames() {
    let mut app = app();
    let mut ui = open(&mut app, 400., 300., 20., 0);
    ui.click("pick");
    assert!(ui.read(|h| h.open));
    for _ in 0..2 {
        let frames = ui.cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            window.simulate_next_frame(cx)
        });
        assert_eq!(frames, 0);
    }
}
