//! A scroll area's `held_row`s keep their place while the content above
//! them changes (GF633), in a headless window: in the very frame that draws
//! the change (every frame drawn is recorded), whatever the rows' heights,
//! with a wheel, a keyboard scroll or the page moving the area in between,
//! and with no frame of its own. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use claudius_a11y::{FocusScroll as _, held_row};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, KeyDownEvent,
    Keystroke, Modifiers, ParentElement as _, Render, ScrollDelta, ScrollEvent, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, TestAppContext, TestDispatcher,
    VisualTestContext, Window, WindowOptions, canvas, div, point, prelude::FluentBuilder as _, px,
    size,
};
use gpui_apple::AppleTextSystem;

/// The area's height.
const VIEW: f32 = 100.;

/// Where each frame drew the row named `at`: one entry a frame.
type Drawn = Rc<RefCell<Vec<(&'static str, f32)>>>;

struct Page {
    list: ScrollHandle,
    outer: ScrollHandle,
    /// The list's rows: `(key, height)`.
    rows: Vec<(&'static str, f32)>,
    /// Rows of an area around the list, over it.
    over: Vec<(&'static str, f32)>,
    /// A line above the list's box.
    line: f32,
    in_window: bool,
    owner: &'static str,
    /// The rows are drawn, but not as `held_row`s.
    loose: bool,
    clicked: Vec<&'static str>,
    drawn: Drawn,
    renders: usize,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        let mut list = div()
            .id("list")
            .flex_none()
            .w(px(200.))
            .h(px(VIEW))
            .overflow_y_scroll()
            .scroll_focus_into_view(&self.list)
            .keyboard_scroll(ThemeName::Dark)
            .held_rows_of(self.owner)
            .when(self.in_window, |l| l.hold_in_window());
        for (key, height) in self.rows.clone() {
            let drawn = self.drawn.clone();
            let row = div()
                .id(key)
                .relative()
                .flex_none()
                .h(px(height))
                .child(
                    canvas(
                        move |b, _, _| drawn.borrow_mut().push((key, b.top().into())),
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
                .on_click(cx.listener(move |this, _, _, _| this.clicked.push(key)));
            list = match self.loose {
                true => list.child(row),
                false => list.child(held_row(key, row)),
            };
        }
        let mut outer = div()
            .id("outer")
            .flex()
            .flex_col()
            .w(px(200.))
            .h(px(150.))
            .overflow_y_scroll()
            .scroll_focus_into_view(&self.outer);
        for (key, height) in self.over.clone() {
            outer = outer.child(held_row(key, div().flex_none().h(px(height))));
        }
        div()
            .flex()
            .flex_col()
            .child(div().flex_none().h(px(self.line)))
            .child(outer.child(list).child(div().flex_none().h(px(300.))))
    }
}

struct Ui {
    page: Entity<Page>,
    drawn: Drawn,
    cx: VisualTestContext,
}

/// Twelve rows, 20 and 30 px by turns: 300 px in 100.
const ROWS: [(&str, f32); 12] = [
    ("r0", 20.),
    ("r1", 30.),
    ("r2", 20.),
    ("r3", 30.),
    ("r4", 20.),
    ("r5", 30.),
    ("r6", 20.),
    ("r7", 30.),
    ("r8", 20.),
    ("r9", 30.),
    ("r10", 20.),
    ("r11", 30.),
];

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

fn open(app: &mut TestAppContext, set: impl FnOnce(&mut Page)) -> Ui {
    let drawn = Drawn::default();
    let d = drawn.clone();
    let (handle, page) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|_| {
                    let mut page = Page {
                        list: ScrollHandle::new(),
                        outer: ScrollHandle::new(),
                        rows: ROWS.to_vec(),
                        over: Vec::new(),
                        line: 0.,
                        in_window: false,
                        owner: "one",
                        loose: false,
                        clicked: Vec::new(),
                        drawn: d,
                        renders: 0,
                    };
                    set(&mut page);
                    page
                })
            })
        })
        .unwrap();
    let cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(400.), px(400.)));
    cx.run_until_parked();
    Ui { page, drawn, cx }
}

impl Ui {
    /// Changes the page and lets the app draw it: every place the frames
    /// since then drew the row `key` at.
    fn change(&mut self, key: &str, f: impl FnOnce(&mut Page)) -> Vec<f32> {
        self.drawn.borrow_mut().clear();
        self.page.update(&mut self.cx, |p, cx| {
            f(p);
            cx.notify();
        });
        self.cx.run_until_parked();
        self.places(key)
    }

    fn places(&self, key: &str) -> Vec<f32> {
        let drawn = self.drawn.borrow();
        drawn
            .iter()
            .filter(|(k, _)| *k == key)
            .map(|(_, y)| *y)
            .collect()
    }

    /// Where the row `key` is.
    fn at(&mut self, key: &str) -> f32 {
        *self.places(key).last().expect("the row is drawn")
    }

    fn scrolled(&mut self) -> f32 {
        self.page
            .read_with(&self.cx, |p, _| -f32::from(p.list.offset().y))
    }

    /// Moves the list's offset without a frame.
    fn set(&mut self, y: f32) {
        self.page
            .read_with(&self.cx, |p, _| p.list.set_offset(point(px(0.), px(-y))));
    }

    fn scroll_to(&mut self, y: f32) {
        self.set(y);
        self.change("r0", |_| {});
    }

    fn wheel(&mut self, y: f32) {
        self.cx.simulate_event(ScrollEvent {
            position: point(px(50.), px(50.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(-y))),
            ..Default::default()
        });
        self.cx.run_until_parked();
    }

    fn renders(&mut self) -> usize {
        self.page.read_with(&self.cx, |p, _| p.renders)
    }
}

/// `n` at the start of the rows, 24 px.
fn insert(p: &mut Page) {
    p.rows.insert(0, ("new", 24.));
}

#[test]
fn a_row_above_comes_and_goes_with_no_frame_in_another_place() {
    let mut app = app();
    let mut ui = open(&mut app, |_| {});
    ui.scroll_to(85.);
    // r3 is cut by the top edge.
    let at = ui.at("r3");
    assert_eq!(at, -15.);
    assert_eq!(ui.change("r3", insert), [at], "one frame, in place");
    assert_eq!(ui.scrolled(), 109.);
    assert_eq!(
        ui.change("r3", |p| {
            p.rows.remove(0);
        }),
        [at]
    );
    assert_eq!(ui.scrolled(), 85.);
    // A row above that grows.
    assert_eq!(ui.change("r3", |p| p.rows[1].1 = 55.5), [at]);
    // And a click lands on the row drawn there, by its hitbox.
    ui.cx
        .simulate_click(point(px(50.), px(40.)), Modifiers::none());
    let clicked = ui.page.read_with(&ui.cx, |p, _| p.clicked.clone());
    assert_eq!(clicked, ["r5"], "40 px down: 15 of r3, r4, 5 px into r5");
}

#[test]
fn a_row_that_goes_away_leaves_the_next_one_in_place() {
    let mut app = app();
    let mut ui = open(&mut app, |_| {});
    ui.scroll_to(85.);
    let at = ui.at("r5");
    // r3 and r4, on screen, go: r5 is the next one.
    let places = ui.change("r5", |p| {
        p.rows.drain(3..5);
        insert(p);
    });
    assert_eq!(places, [at]);
}

/// Rows that trade places are no change above: the others stay, whichever
/// of the two was the first on screen.
#[test]
fn rows_that_trade_places_leave_the_others() {
    for (a, b) in [(3, 4), (3, 7), (0, 3)] {
        let mut app = app();
        let mut ui = open(&mut app, |_| {});
        ui.scroll_to(85.);
        // The same heights, so that only the two move.
        ui.change("r6", |p| p.rows.iter_mut().for_each(|r| r.1 = 25.));
        let at = ui.at("r6");
        assert_eq!(ui.change("r6", |p| p.rows.swap(a, b)), [at], "{a}, {b}");
        // And with a row that comes in above in the same frame.
        let places = ui.change("r6", |p| {
            p.rows.swap(a, b);
            insert(p);
        });
        assert_eq!(places, [at], "{a}, {b} and a new one");
    }
}

#[test]
fn at_the_top_the_new_row_shows() {
    let mut app = app();
    let mut ui = open(&mut app, |_| {});
    let at = ui.at("r0");
    assert_eq!(ui.change("new", insert), [at]);
    assert_eq!(ui.at("r0"), at + 24.);
    assert_eq!(ui.scrolled(), 0.);
    // Past the top (a wheel's offset before the frame clamps it) is the
    // top too.
    ui.set(-30.);
    assert_eq!(
        ui.change("newer", |p| p.rows.insert(0, ("newer", 9.))),
        [at]
    );
}

#[test]
fn a_wheel_before_the_same_frame_counts_in_full() {
    let mut app = app();
    let mut ui = open(&mut app, |_| {});
    ui.scroll_to(85.);
    let at = ui.at("r5");
    ui.set(85. + 40.);
    assert_eq!(ui.change("r5", insert), [at - 40.]);
    // From the top: the reader left it, and what they left it to stays.
    ui.scroll_to(0.);
    let at = ui.at("r2");
    ui.set(33.);
    assert_eq!(
        ui.change("r2", |p| p.rows.insert(0, ("newer", 9.))),
        [at - 33.]
    );
    // Past the end, it ends at the old end.
    let end = 300. + 24. + 9. - VIEW;
    ui.set(5_000.);
    ui.change("r2", |p| p.rows.insert(0, ("newest", 6.)));
    assert_eq!(ui.scrolled(), end + 6.);
}

#[test]
fn a_keyboard_scroll_goes_on_to_where_it_was_going() {
    let mut app = app();
    let mut ui = open(&mut app, |_| {});
    ui.scroll_to(85.);
    let at = ui.at("r5");
    // A press in the list sends it the keys.
    ui.cx
        .simulate_click(point(px(50.), px(40.)), Modifiers::none());
    ui.cx.simulate_event(KeyDownEvent {
        keystroke: Keystroke::parse("down").unwrap(),
        is_held: false,
        prefer_character_input: false,
    });
    let frame = |ui: &mut Ui, ms| {
        ui.cx.executor().advance_clock(Duration::from_millis(ms));
        ui.change("r5", |_| {});
    };
    frame(&mut ui, 60);
    let midway = ui.at("r5");
    assert!(midway < at && midway > at - 40., "moving: {midway}");
    ui.change("r5", insert);
    assert_eq!(ui.at("r5"), midway, "the clock stands still");
    frame(&mut ui, 500);
    assert_eq!(ui.at("r5"), at - 40., "one key's 40 px in all");
}

#[test]
fn a_page_that_asks_for_the_bottom_or_an_item_gets_it() {
    let mut app = app();
    let mut ui = open(&mut app, |_| {});
    ui.scroll_to(85.);
    ui.change("r5", |p| {
        insert(p);
        p.list.scroll_to_bottom();
    });
    assert_eq!(ui.scrolled(), 324. - VIEW);
    ui.change("r5", |p| {
        p.rows.insert(0, ("newer", 10.));
        p.list.scroll_to_item(0);
    });
    assert_eq!(ui.scrolled(), 0.);
}

#[test]
fn an_area_in_another_one_holds_its_own_rows_only() {
    let mut app = app();
    let mut ui = open(&mut app, |p| p.over = vec![("a", 40.), ("b", 40.)]);
    ui.scroll_to(85.);
    // The one around it scrolls: the list's box moves, its rows with it.
    let at = ui.at("r5");
    ui.page
        .read_with(&ui.cx, |p, _| p.outer.set_offset(point(px(0.), px(-50.))));
    assert_eq!(ui.change("r5", |_| {}), [at - 50.]);
    assert_eq!(ui.scrolled(), 85.);
    // A row over the list, and one in it, each held in its own area.
    let places = ui.change("r5", |p| {
        p.over.insert(0, ("c", 17.));
        insert(p);
    });
    assert_eq!(places, [at - 50.]);
    assert_eq!(ui.scrolled(), 109.);
}

#[test]
fn a_line_above_the_area_moves_only_the_rows_held_in_it() {
    for in_window in [true, false] {
        let mut app = app();
        let mut ui = open(&mut app, |p| p.in_window = in_window);
        ui.scroll_to(85.);
        let at = ui.at("r5");
        let moved = if in_window { 0. } else { 23. };
        assert_eq!(ui.change("r5", |p| p.line = 23.), [at + moved]);
        // The line goes as a row comes.
        let places = ui.change("r5", |p| {
            p.line = 0.;
            insert(p);
        });
        assert_eq!(places, [at]);
        assert_eq!(ui.scrolled(), 109.);
    }
}

#[test]
fn another_owner_s_rows_and_loose_rows_are_not_held() {
    let mut app = app();
    let mut ui = open(&mut app, |_| {});
    ui.scroll_to(85.);
    ui.change("r5", |p| {
        p.owner = "two";
        insert(p);
    });
    assert_eq!(ui.scrolled(), 85.);
    ui.change("r5", |p| p.loose = true);
    ui.change("r5", |p| p.rows.insert(0, ("newer", 9.)));
    assert_eq!(ui.scrolled(), 85.);
}

#[test]
fn holding_asks_for_no_frame() {
    let mut app = app();
    let mut ui = open(&mut app, |_| {});
    ui.scroll_to(85.);
    let before = ui.renders();
    ui.change("r5", insert);
    assert_eq!(ui.renders(), before + 1, "the change's own");
    // A frame in which nothing changed moves nothing.
    ui.wheel(0.5);
    // The scrollbar fades after a scroll, and draws for it, by the real
    // clock: wait until it has stopped.
    for _ in 0..100 {
        let renders = ui.renders();
        std::thread::sleep(Duration::from_millis(100));
        ui.cx.executor().advance_clock(Duration::from_secs(5));
        ui.cx.run_until_parked();
        if ui.renders() == renders {
            break;
        }
    }
    let y = ui.scrolled();
    let renders = ui.renders();
    ui.change("r5", |_| {});
    assert_eq!(ui.scrolled(), y);
    assert_eq!(ui.renders(), renders + 1);
    ui.cx.executor().advance_clock(Duration::from_secs(5));
    ui.cx.run_until_parked();
    assert_eq!(ui.renders(), renders + 1, "and none after it");
}
