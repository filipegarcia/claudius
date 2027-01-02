//! A control Tab focuses is scrolled into its scroll area (U22k2), in a
//! headless window under gpui-kit's `Root` (its Tab / Shift-Tab, as the
//! app's windows): only on Tab's release, by the least that shows the
//! control, through every area around it; never on a click, on a focus the
//! page moves itself, or after the mouse; and a page that scrolls on its own
//! hears of it and keeps the last word.
//! macOS (the CoreText text system, as the pages' view tests).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::{
    A11yExt as _, FocusField, FocusScroll as _, FocusScrolled, Pressable as _, Role, area_handle,
    field, probe, scroll,
};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Bounds, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, ParentElement as _, Pixels, Point, Render,
    ScrollDelta, ScrollEvent, ScrollHandle, ScrollSource, StatefulInteractiveElement as _,
    Styled as _, TestAppContext, TestDispatcher, TouchPhase, VisualTestContext, Window,
    WindowOptions, div, point, prelude::FluentBuilder as _, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::component::input::{Input, InputState};

/// The rows of the list, 30 px each in a 100 px area.
const ROWS: usize = 10;

struct Page {
    /// The page's own focus (not a tab stop), as the shell focuses a page.
    focus: FocusHandle,
    /// The list's scroll.
    list: ScrollHandle,
    /// The scroll of the area around the list, when `nested`.
    outer: ScrollHandle,
    /// The list sits 150 px down a 200 px scroll area of its own.
    nested: bool,
    /// The page pins the list to its bottom on every render (a chat).
    stick: bool,
    /// The page stops pinning when the keyboard scrolls the list.
    release: bool,
    /// The list is a plain scroll area: it doesn't follow the focus.
    plain: bool,
    /// The list scrolls both ways, not only down.
    both: bool,
    /// Row 8 is 130 px tall: more than the list's area.
    tall: bool,
    /// The list scrolls across only.
    across: bool,
    /// The focus of an element that is no control, drawn last in the list
    /// with the bare button's own id.
    twin: FocusHandle,
    /// What `on_focus_scroll` told the page.
    heard: Vec<Point<Pixels>>,
    /// Two text fields after the list's last rows (U22k2c): one wrapped in
    /// `scroll::field`, at the top of a pressable row with 30 px under it,
    /// and a bare one after it.
    fields: bool,
    wrapped: Entity<InputState>,
    bare_field: Entity<InputState>,
    /// The list scrolls through `scroll::area_handle`'s handle (kept in
    /// `list` once drawn), not through one the page keeps.
    keyed: bool,
    /// The list isn't drawn.
    hidden: bool,
    /// Top inset kept clear under a sticky header (`scroll_top_inset`).
    top_inset: Pixels,
}

impl Render for Page {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.keyed && !self.hidden {
            self.list = area_handle("list-handle", window, cx);
            // Another key: another handle (nothing scrolls through it).
            self.outer = scroll::area_handle("other-handle", window, cx);
        }
        if self.stick {
            self.list.scroll_to_bottom();
        }
        let button = |id: gpui::ElementId, label: String| {
            div().id(id).flex_none().w(px(80.)).h(px(24.)).pressable(
                Role::Button,
                label,
                ThemeName::Dark,
            )
        };
        // As wide as its rows, so an area that scrolls across has
        // somewhere to go.
        let mut rows = div().flex().flex_col().flex_none().w(px(300.));
        for i in 0..ROWS {
            // A row is a control with a control in its top-left corner.
            rows = rows.child(
                div()
                    .id(("row", i))
                    .flex_none()
                    .w(px(300.))
                    .h(px(if self.tall && i == 8 { 130. } else { 30. }))
                    .pressable(Role::ListBoxOption, format!("Row {i}"), ThemeName::Dark)
                    .when(i == 6, |row| {
                        row.child(
                            div()
                                .id("in-row")
                                // At the row's far end, past the area's.
                                .ml(px(290.))
                                .size(px(10.))
                                .pressable(Role::Button, "In row 6", ThemeName::Dark)
                                .a11y(),
                        )
                    })
                    .a11y(),
            );
        }
        // A pressable without a wrapper: the toolkit has no bounds for it.
        rows = rows.child(button("bare".into(), "Bare".into()).h(px(30.)));
        // Something focusable that is no pressable, in a wrapper whose id
        // is the bare button's.
        rows = rows.child(
            div().id("holder").child(
                div()
                    .id("bare")
                    .track_focus(&self.twin)
                    .flex_none()
                    .w(px(80.))
                    .h(px(30.))
                    .a11y(),
            ),
        );
        if self.fields {
            rows = rows
                .child(
                    div()
                        .id("field-row")
                        .flex_none()
                        .w(px(300.))
                        .pressable(Role::Group, "Field row", ThemeName::Dark)
                        .child({
                            let wrapped: FocusField = field(
                                div()
                                    .id("wrapped-frame")
                                    .w(px(200.))
                                    .child(Input::new(&self.wrapped).aria_label("Wrapped"))
                                    .a11y(),
                            );
                            wrapped
                        })
                        .child(div().flex_none().h(px(30.)))
                        .a11y(),
                )
                .child(
                    div()
                        .id("bare-frame")
                        .flex_none()
                        .w(px(200.))
                        .child(Input::new(&self.bare_field).aria_label("Bare field"))
                        .a11y(),
                );
        }
        let list = div()
            .id("list")
            .flex_none()
            .w(px(200.))
            .h(px(100.))
            .map(|d| {
                if self.both {
                    d.overflow_scroll()
                } else if self.across {
                    d.overflow_x_scroll()
                } else {
                    d.overflow_y_scroll()
                }
            });
        let list = if self.plain {
            // Wrapped, so the probe sees it, but not following the focus.
            list.track_scroll(&self.list)
                .child(rows)
                .a11y()
                .into_any_element()
        } else {
            list.scroll_focus_into_view(&self.list)
                .scroll_top_inset(self.top_inset)
                .on_focus_scroll(cx.listener(|page, event: &FocusScrolled, _, cx| {
                    page.heard.push(event.delta);
                    if page.release {
                        page.stick = false;
                    }
                    cx.notify();
                }))
                .child(rows)
                .into_any_element()
        };
        let list = if self.hidden {
            div().into_any_element()
        } else {
            list
        };
        let body = if self.nested {
            div()
                .id("outer")
                .flex_none()
                .h(px(200.))
                .overflow_y_scroll()
                .scroll_focus_into_view(&self.outer)
                .child(div().flex_none().h(px(150.)))
                .child(list)
                .child(div().flex_none().h(px(150.)))
                .into_any_element()
        } else {
            list
        };
        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .child(button("before".into(), "Before".into()).a11y())
            .child(body)
            .child(button("after".into(), "After".into()).a11y())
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

fn open(app: &mut TestAppContext, set: impl FnOnce(&mut Page)) -> Ui {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    probe::enable();
    let (handle, page) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    let mut page = Page {
                        focus: cx.focus_handle(),
                        list: ScrollHandle::new(),
                        outer: ScrollHandle::new(),
                        nested: false,
                        stick: false,
                        release: false,
                        plain: false,
                        both: false,
                        tall: false,
                        across: false,
                        twin: cx.focus_handle(),
                        heard: Vec::new(),
                        fields: false,
                        wrapped: cx.new(|cx| InputState::new(window, cx)),
                        bare_field: cx.new(|cx| InputState::new(window, cx)),
                        keyed: false,
                        hidden: false,
                        top_inset: px(0.),
                    };
                    set(&mut page);
                    page
                })
            })
        })
        .unwrap();
    let cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(600.), px(400.)));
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

    fn down(&mut self, key: &'static str) {
        self.cx.simulate_event(KeyDownEvent {
            keystroke: Keystroke::parse(key).unwrap(),
            is_held: false,
            prefer_character_input: false,
        });
        self.settle();
    }

    fn up(&mut self, key: &'static str) {
        self.cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse(key).unwrap(),
        });
        self.settle();
    }

    /// A key's press and release, `n` times, as a keyboard sends them.
    fn press(&mut self, key: &'static str, n: usize) {
        for _ in 0..n {
            self.down(key);
            self.up(key);
        }
    }

    /// How far the list is scrolled down.
    fn scrolled(&mut self) -> f32 {
        let list = self.page.read_with(&self.cx, |p, _| p.list.clone());
        f32::from(-list.offset().y)
    }

    fn outer_scrolled(&mut self) -> f32 {
        let outer = self.page.read_with(&self.cx, |p, _| p.outer.clone());
        f32::from(-outer.offset().y)
    }

    fn set_scrolled(&mut self, y: f32) {
        let list = self.page.read_with(&self.cx, |p, _| p.list.clone());
        list.set_offset(point(px(0.), px(-y)));
        self.settle();
    }

    fn heard(&mut self) -> Vec<f32> {
        self.page.read_with(&self.cx, |p, _| {
            p.heard.iter().map(|d| f32::from(d.y)).collect()
        })
    }

    fn bounds(&mut self, id: &str) -> Bounds<Pixels> {
        self.cx
            .update(|window, _| probe::find(window, id))
            .unwrap_or_else(|| panic!("{id} is drawn"))
            .bounds
            .unwrap()
    }

    /// The drawn top and bottom of `id`.
    fn span(&mut self, id: &str) -> (f32, f32) {
        let b = self.bounds(id);
        (f32::from(b.top()), f32::from(b.bottom()))
    }

    /// Whether `id` is drawn wholly inside the list's area.
    fn shown(&mut self, id: &str) -> bool {
        let (top, bottom) = self.span(id);
        let (view_top, view_bottom) = self.span("list");
        top >= view_top && bottom <= view_bottom
    }

    fn across(&mut self) -> f32 {
        let list = self.page.read_with(&self.cx, |p, _| p.list.clone());
        f32::from(-list.offset().x)
    }

    /// Whether the focus is on something other than the page itself.
    fn focus_left_the_page(&mut self) -> bool {
        let page = self.page.clone();
        self.cx.update(|window, cx| {
            let own = page.read(cx).focus.clone();
            window.focused(cx).is_some_and(|f| f != own)
        })
    }
}

/// The page under Root: the button, the 100 px list at y 24, the button.
fn plain(app: &mut TestAppContext) -> Ui {
    open(app, |_| {})
}

#[test]
fn tab_scrolls_a_control_below_the_fold_into_view_by_the_least() {
    let mut app = app();
    let mut ui = plain(&mut app);
    assert_eq!(ui.span("list"), (24., 124.));

    // Before, then rows 0, 1 and 2: all inside, nothing moves.
    ui.press("tab", 4);
    assert_eq!(ui.scrolled(), 0.);
    assert!(ui.shown("row-2"));
    assert_eq!(ui.heard(), Vec::<f32>::new());

    // Row 3 is drawn at 114..144, 20 px past the area's end.
    assert_eq!(ui.span("row-3"), (114., 144.));
    ui.press("tab", 1);
    assert_eq!(ui.scrolled(), 20., "its end to the area's end");
    assert_eq!(ui.span("row-3"), (94., 124.));
    assert!(ui.shown("row-3"));

    // Each next row is one row further.
    ui.press("tab", 1);
    assert_eq!(ui.scrolled(), 50.);
    assert!(ui.shown("row-4"));
    assert_eq!(ui.heard(), [-20., -30.], "the area heard both, upwards");
}

#[test]
fn shift_tab_scrolls_a_control_above_the_fold_back_by_the_least() {
    let mut app = app();
    let mut ui = plain(&mut app);
    ui.press("tab", 6);
    assert_eq!(ui.scrolled(), 50.);
    // Rows 3 and 2 are inside (row 2 at 34..64); row 1 is at 4..34.
    ui.press("shift-tab", 2);
    assert_eq!(ui.scrolled(), 50.);
    ui.press("shift-tab", 1);
    assert_eq!(ui.scrolled(), 30., "its start to the area's start");
    assert_eq!(ui.span("row-1"), (24., 54.));
    assert_eq!(ui.heard(), [-20., -30., 20.]);
}

#[test]
fn the_scroll_happens_on_tabs_release_and_on_no_other_key() {
    let mut app = app();
    let mut ui = plain(&mut app);
    ui.press("tab", 4);
    // The press moves the focus to row 3; nothing scrolls yet.
    ui.down("tab");
    assert_eq!(ui.scrolled(), 0.);
    assert!(!ui.shown("row-3"));
    // Another key's release doesn't either, nor Tab's while a shortcut's
    // modifier is held.
    ui.up("a");
    ui.up("enter");
    ui.up("ctrl-tab");
    ui.up("cmd-tab");
    ui.up("alt-shift-tab");
    assert_eq!(ui.scrolled(), 0.);
    ui.up("tab");
    assert_eq!(ui.scrolled(), 20.);
}

#[test]
fn a_click_does_not_scroll() {
    let mut app = app();
    let mut ui = plain(&mut app);
    // Row 3 shows its first 10 px (114..124 of 114..144).
    let at = point(px(50.), px(119.));
    ui.cx.simulate_click(at, Modifiers::none());
    ui.settle();
    assert!(ui.focus_left_the_page(), "the click focused the row");
    assert_eq!(ui.scrolled(), 0.);
    // A later key that isn't Tab leaves it too.
    ui.press("a", 1);
    assert_eq!(ui.scrolled(), 0.);
    assert_eq!(ui.heard(), Vec::<f32>::new());
}

#[test]
fn a_focus_the_page_moves_itself_does_not_scroll() {
    let mut app = app();
    let mut ui = plain(&mut app);
    // As a page that focuses a control when it mounts, or a shortcut:
    // five stops on, to row 3, with no Tab.
    for _ in 0..5 {
        ui.cx.update(|window, cx| window.focus_next(cx));
    }
    ui.settle();
    assert!(ui.focus_left_the_page());
    assert_eq!(ui.scrolled(), 0.);
    // Also once the keyboard is the last input.
    ui.press("a", 1);
    assert_eq!(ui.scrolled(), 0.);
    assert!(!ui.shown("row-3"));
}

#[test]
fn a_tab_release_after_the_mouse_does_not_scroll() {
    let mut app = app();
    let mut ui = plain(&mut app);
    ui.press("tab", 4);
    ui.down("tab");
    // The pointer moves before the key comes up: the focus ring is gone
    // (`focus_visible`), and so is the scroll.
    ui.cx
        .simulate_mouse_move(point(px(400.), px(300.)), None, Modifiers::none());
    ui.settle();
    ui.up("tab");
    assert_eq!(ui.scrolled(), 0.);
}

#[test]
fn the_innermost_control_is_the_one_shown() {
    let mut app = app();
    let mut ui = plain(&mut app);
    // Before, rows 0..=6, then the 10 px control in row 6's corner.
    ui.press("tab", 8);
    // Row 6 (204..234 unscrolled) came into view by its end.
    assert_eq!(ui.scrolled(), 110.);
    ui.set_scrolled(60.);
    // Row 6 is now at 144..174, its control at 144..154.
    assert_eq!(ui.span("in-row"), (144., 154.));
    ui.press("tab", 1);
    assert_eq!(
        ui.scrolled(),
        90.,
        "the control's end to the area's end, not its row's (110)"
    );
    assert_eq!(ui.span("in-row"), (114., 124.));
}

#[test]
fn a_pressable_without_a_wrapper_is_not_scrolled() {
    let mut app = app();
    let mut ui = plain(&mut app);
    // Back from After: the bare button near the list's end (324..354).
    ui.press("shift-tab", 2);
    assert!(ui.focus_left_the_page());
    assert_eq!(ui.scrolled(), 0., "no bounds, no scroll");
    // And it left nothing armed for a later release: the page focuses the
    // element below it, which is no pressable but has a wrapper with the
    // bare button's id, and a Tab release arrives there.
    let twin = ui.page.read_with(&ui.cx, |p, _| p.twin.clone());
    ui.cx.update(|window, cx| window.focus(&twin, cx));
    ui.settle();
    ui.up("tab");
    assert_eq!(ui.scrolled(), 0., "the bare button's Tab is spent");
}

#[test]
fn a_bare_pressable_s_tab_does_not_show_the_area_around_it() {
    let mut app = app();
    let mut ui = open(&mut app, |p| p.nested = true);
    // Back from After to the bare button: the list it is in is itself
    // inside a scroll area (and half out of it), but it is the control
    // that would be shown, never something around it.
    ui.press("shift-tab", 2);
    assert!(ui.focus_left_the_page());
    assert_eq!((ui.scrolled(), ui.outer_scrolled()), (0., 0.));
}

#[test]
fn a_control_taller_than_the_area_shows_its_start() {
    let mut app = app();
    let mut ui = open(&mut app, |p| p.tall = true);
    // Before, rows 0..=6, row 6's control, row 7.
    ui.press("tab", 10);
    assert_eq!(ui.scrolled(), 140., "row 7's end at the area's end");
    // Row 8 is 130 px in a 100 px area: its start, not its end.
    ui.press("tab", 1);
    assert_eq!(ui.span("row-8").0, 24.);
    assert_eq!(ui.scrolled(), 240.);
    // Once it covers the area, a Tab release that reaches it again
    // moves nothing.
    ui.set_scrolled(250.);
    ui.press("shift-tab", 1);
    ui.set_scrolled(250.);
    ui.press("tab", 1);
    assert_eq!(ui.scrolled(), 250.);
}

#[test]
fn an_area_that_does_not_follow_the_focus_is_left_alone() {
    let mut app = app();
    let mut ui = open(&mut app, |p| p.plain = true);
    ui.press("tab", 6);
    assert_eq!(ui.scrolled(), 0.);
    assert!(!ui.shown("row-4"));
}

#[test]
fn every_area_around_the_control_scrolls() {
    let mut app = app();
    let mut ui = open(&mut app, |p| p.nested = true);
    // The outer area is at 24..224; the list starts 150 px down it.
    assert_eq!(ui.span("outer"), (24., 224.));
    assert_eq!(ui.span("list"), (174., 274.));
    // Row 0 (174..204) is inside both.
    ui.press("tab", 2);
    assert_eq!((ui.scrolled(), ui.outer_scrolled()), (0., 0.));
    // Row 1 (204..234) is inside the list, and 10 px past the outer area.
    ui.press("tab", 1);
    assert_eq!((ui.scrolled(), ui.outer_scrolled()), (0., 10.));
    // Row 3: unscrolled at 264..294, 20 px past the list's end (274); in
    // the outer area the list's end is 50 px past its own (224).
    ui.press("tab", 2);
    assert_eq!((ui.scrolled(), ui.outer_scrolled()), (20., 50.));
    assert_eq!(ui.span("row-3"), (194., 224.));
    assert_eq!(ui.heard(), [-20.], "the list heard its own share only");
}

#[test]
fn a_reveal_asks_for_a_new_frame() {
    let mut app = app();
    let mut ui = open(&mut app, |p| p.nested = true);
    ui.press("tab", 2);
    ui.down("tab");
    assert_eq!(ui.span("row-1"), (204., 234.));
    // The release alone, with no frame forced after it: only the outer
    // area moves (it has no listener, so no view is notified), and the
    // window draws again because the toolkit asked.
    ui.cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("tab").unwrap(),
    });
    ui.cx.run_until_parked();
    assert_eq!(ui.outer_scrolled(), 10.);
    assert_eq!(ui.span("row-1"), (194., 224.), "drawn where it now is");
}

#[test]
fn an_axis_the_area_cannot_scroll_stays_put() {
    let mut app = app();
    let mut ui = plain(&mut app);
    // Row 6's control is at 290..300 across, in a 200 px wide area that
    // scrolls down only.
    ui.press("tab", 9);
    assert_eq!(ui.across(), 0.);
    assert_eq!(ui.scrolled(), 110.);
}

#[test]
fn an_area_that_scrolls_both_ways_shows_the_control_both_ways() {
    let mut app = app();
    let mut ui = open(&mut app, |p| p.both = true);
    ui.press("tab", 9);
    assert_eq!(ui.across(), 100., "its far end to the area's");
    assert_eq!(ui.scrolled(), 110.);
}

#[test]
fn an_area_that_scrolls_across_only_is_not_moved_down() {
    let mut app = app();
    let mut ui = open(&mut app, |p| p.across = true);
    // Row 6's control is 100 px past the area's far end and 180 px below
    // it: the area shows it across, the only way it scrolls.
    ui.press("tab", 9);
    assert_eq!(ui.across(), 100.);
    assert_eq!(ui.scrolled(), 0.);
}

#[test]
fn the_area_around_shows_the_part_the_inner_area_shows() {
    let mut app = app();
    let mut ui = open(&mut app, |p| {
        p.nested = true;
        p.tall = true;
    });
    // Before, rows 0..=6, row 6's control, row 7, then row 8: 130 px in
    // the 100 px list, so the list shows its first 100 px, and the outer
    // area has to show those (the list's whole area: 50 px), not the 30 px
    // of the row the list itself cuts off (80).
    ui.press("tab", 11);
    assert_eq!(ui.span("row-8").0, ui.span("list").0);
    assert_eq!((ui.scrolled(), ui.outer_scrolled()), (240., 50.));
}

#[test]
fn a_page_that_pins_its_list_keeps_the_last_word() {
    let mut app = app();
    let mut ui = open(&mut app, |p| p.stick = true);
    // 10 rows, the bare button and its twin: 360 px in 100.
    assert_eq!(ui.scrolled(), 260.);
    ui.press("tab", 2);
    // The toolkit showed row 0 and said so; the page pinned the list again.
    assert_eq!(ui.heard(), [260.]);
    assert_eq!(ui.scrolled(), 260.);
}

#[test]
fn a_page_that_lets_go_on_a_reveal_keeps_the_control_in_view() {
    let mut app = app();
    let mut ui = open(&mut app, |p| {
        p.stick = true;
        p.release = true;
    });
    assert_eq!(ui.scrolled(), 260.);
    ui.press("tab", 2);
    assert_eq!(ui.heard(), [260.]);
    assert_eq!(ui.scrolled(), 0.);
    assert!(ui.shown("row-0"));
}

// ---- U22k2c: text fields ------------------------------------------------------

impl Ui {
    /// What the wrapped field holds.
    fn wrapped(&mut self) -> String {
        self.page
            .read_with(&self.cx, |p, cx| p.wrapped.read(cx).value().to_string())
    }

    fn bare_field(&mut self) -> String {
        self.page
            .read_with(&self.cx, |p, cx| p.bare_field.read(cx).value().to_string())
    }

    fn type_text(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.settle();
    }
}

#[test]
fn tab_scrolls_a_wrapped_text_field_into_view_and_not_a_bare_one() {
    let mut app = app();
    let mut ui = open(&mut app, |p| p.fields = true);
    let (view_top, view_bottom) = ui.span("list");
    // Both fields are below the fold: after the 10 rows and the two 30 px
    // elements, 360 px down a 100 px area.
    let (top, bottom) = ui.span("wrapped-frame");
    assert_eq!(top, view_top + 360.);
    let height = bottom - top;
    assert!(height > 0. && height + 30. < 100., "{height}");

    // Back from After: the bare field. gpui-base's editor asks the window
    // for an autoscroll, which a `div` doesn't take: nothing moves.
    ui.press("shift-tab", 2);
    ui.type_text("b");
    assert_eq!(ui.bare_field(), "b", "the bare field has the focus");
    assert_eq!(ui.scrolled(), 0.);
    assert_eq!(ui.heard(), Vec::<f32>::new());

    // Then the wrapped one: its end comes to the area's end. Its row's end
    // is 30 px further down and stays out: the field is shown, not the
    // pressable around it.
    ui.press("shift-tab", 1);
    ui.type_text("w");
    assert_eq!(ui.wrapped(), "w", "the wrapped field has the focus");
    assert_eq!(
        ui.span("wrapped-frame"),
        (view_bottom - height, view_bottom)
    );
    assert_eq!(ui.scrolled(), 360. + height - 100.);
    assert_eq!(ui.span("field-row").1, view_bottom + 30.);
    assert_eq!(ui.heard(), [100. - 360. - height]);

    // Then the row itself, a control: all of it.
    ui.press("shift-tab", 1);
    assert_eq!(ui.span("field-row").1, view_bottom);
    assert_eq!(ui.scrolled(), 360. + height - 100. + 30.);
}

#[test]
fn a_wrapped_field_already_in_view_moves_nothing() {
    let mut app = app();
    let mut ui = open(&mut app, |p| p.fields = true);
    let (_, view_bottom) = ui.span("list");
    // Forward: Before, the rows and row 6's control (12), the bare button,
    // then the field's row, a control: shown whole, the field with it.
    ui.press("tab", 14);
    assert_eq!(ui.span("field-row").1, view_bottom);
    let at = ui.scrolled();
    let frame = ui.span("wrapped-frame");
    assert!(frame.1 < view_bottom);
    // Into the field, which is inside what is shown.
    ui.press("tab", 1);
    ui.type_text("w");
    assert_eq!(ui.wrapped(), "w");
    assert_eq!(ui.scrolled(), at);
    assert_eq!(ui.span("wrapped-frame"), frame);
}

#[test]
fn a_field_is_scrolled_on_tab_s_release_only() {
    let mut app = app();
    let mut ui = open(&mut app, |p| p.fields = true);
    // The page focuses the field itself (as a page that does on arrival):
    // nothing scrolls, also once a key that isn't Tab comes up in it.
    let wrapped = ui.page.read_with(&ui.cx, |p, _| p.wrapped.clone());
    ui.cx
        .update(|window, cx| wrapped.update(cx, |s, cx| s.focus(window, cx)));
    ui.settle();
    ui.type_text("w");
    assert_eq!(ui.wrapped(), "w");
    ui.up("a");
    ui.up("enter");
    ui.up("ctrl-tab");
    assert_eq!(ui.scrolled(), 0.);
    assert_eq!(ui.heard(), Vec::<f32>::new());

    // Tab's press moves the focus into it; only the release scrolls, and
    // not when the pointer moved in between.
    ui.press("tab", 1);
    ui.down("shift-tab");
    assert_eq!(ui.scrolled(), 0.);
    ui.cx
        .simulate_mouse_move(point(px(400.), px(300.)), None, Modifiers::none());
    ui.settle();
    ui.up("shift-tab");
    assert_eq!(ui.scrolled(), 0.);
    ui.press("tab", 1);
    ui.down("shift-tab");
    ui.up("shift-tab");
    assert!(ui.scrolled() > 0.);
}

#[test]
fn a_wrapped_field_in_an_area_that_does_not_follow_the_focus_is_left_alone() {
    let mut app = app();
    let mut ui = open(&mut app, |p| {
        p.fields = true;
        p.plain = true;
    });
    ui.press("shift-tab", 3);
    ui.type_text("w");
    assert_eq!(ui.wrapped(), "w");
    assert_eq!(ui.scrolled(), 0.);
}

#[test]
fn a_wrapped_field_scrolls_every_area_around_it() {
    let mut app = app();
    let mut ui = open(&mut app, |p| {
        p.fields = true;
        p.nested = true;
    });
    let (_, outer_bottom) = ui.span("outer");
    ui.press("shift-tab", 3);
    let (_, list_bottom) = ui.span("list");
    assert_eq!(ui.span("wrapped-frame").1, list_bottom);
    assert_eq!(
        list_bottom, outer_bottom,
        "and the list's end in the outer area"
    );
    assert!(ui.outer_scrolled() > 0.);
}

// ---- `scroll::area_handle` -----------------------------------------------------

#[test]
fn an_area_handle_lasts_as_long_as_its_area_is_drawn() {
    let mut app = app();
    let mut ui = open(&mut app, |p| p.keyed = true);
    ui.press("tab", 5);
    assert_eq!(ui.scrolled(), 20., "it scrolls as a handle the page keeps");
    assert_eq!(ui.outer_scrolled(), 0., "each key has its own handle");
    ui.settle();
    assert_eq!(
        ui.scrolled(),
        20.,
        "and stays over the frames it is drawn in"
    );
    assert_eq!(ui.span("row-3"), (94., 124.));

    // Gone for a frame and back, as a popover closed and opened again: at
    // its start, as GPUI's own offset for an untracked `div`.
    ui.page.update(&mut ui.cx, |p, cx| {
        p.hidden = true;
        cx.notify();
    });
    ui.settle();
    ui.page.update(&mut ui.cx, |p, cx| {
        p.hidden = false;
        cx.notify();
    });
    ui.settle();
    assert_eq!(ui.scrolled(), 0.);
    assert_eq!(ui.span("row-3"), (114., 144.));
}

#[test]
fn scroll_top_inset_keeps_a_revealed_control_below_a_sticky_header() {
    let mut app = app();
    let mut ui = open(&mut app, |p| p.top_inset = px(30.));
    let (view_top, _) = ui.span("list");

    // Tab down to row 4: scrolled 50 px.
    ui.press("tab", 6);
    assert_eq!(ui.scrolled(), 50.);

    // Row 2 is at 34..64 (top 20 px behind the 30 px header at 24..54):
    // Shift-Tab to row 3 (inside), then row 2: revealed with its top at
    // view_top + 30 (54), not view_top (24).
    ui.press("shift-tab", 1);
    assert_eq!(ui.scrolled(), 50.);
    ui.press("shift-tab", 1);
    assert_eq!(ui.span("row-2").0, view_top + 30.);
    assert_eq!(ui.scrolled(), 30.);

    // Shift-Tab to row 1 (above the inset): revealed at view_top + 30 too.
    ui.press("shift-tab", 1);
    assert_eq!(ui.span("row-1").0, view_top + 30.);
    assert_eq!(ui.scrolled(), 0.);
}

#[test]
fn a_vertical_wheel_over_a_horizontal_area_scrolls_its_vertical_parent() {
    let mut app = app();
    let mut ui = open(&mut app, |p| {
        p.across = true;
        p.nested = true;
    });
    // `list` starts at y=150 inside `outer` (height 200), so its top 50 px
    // is visible inside `outer`.
    let outer = ui.bounds("outer");
    let list = ui.bounds("list");
    let over = point(list.left() + px(20.), outer.bottom() - px(10.));
    assert!(list.contains(&over) && outer.contains(&over));

    // A vertical wheel over the horizontal-only area must not scroll it
    // sideways; it bubbles to the vertical scroll parent instead (U36c2z).
    ui.cx.simulate_event(ScrollEvent {
        position: over,
        delta: ScrollDelta::Pixels(point(px(0.), px(-60.))),
        modifiers: Modifiers::none(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    ui.settle();
    let list_x = f32::from(-ui.page.read_with(&ui.cx, |p, _| p.list.offset().x));
    assert_eq!(list_x, 0., "vertical wheel must not scroll sideways");
    assert_eq!(ui.outer_scrolled(), 60., "vertical parent scrolls instead");

    // A horizontal wheel over the same box (re-queried after `outer` scrolled)
    // still scrolls it horizontally.
    let list_after = ui.bounds("list");
    let over_after = point(list_after.left() + px(20.), list_after.top() + px(20.));
    assert!(list_after.contains(&over_after) && outer.contains(&over_after));
    ui.cx.simulate_event(ScrollEvent {
        position: over_after,
        delta: ScrollDelta::Pixels(point(px(-40.), px(0.))),
        modifiers: Modifiers::none(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    ui.settle();
    let list_x = f32::from(-ui.page.read_with(&ui.cx, |p, _| p.list.offset().x));
    assert_eq!(list_x, 40., "horizontal wheel scrolls sideways");
    assert_eq!(ui.outer_scrolled(), 60., "vertical parent stays put");
}

/// A wheel turn over an inner list moves the list while it has room, and the
/// page around it once it has none (GF615).
#[test]
fn a_wheel_over_an_inner_area_scrolls_the_page_only_at_its_end() {
    let mut app = app();
    let mut ui = open(&mut app, |p| p.nested = true);
    let turn = |ui: &mut Ui, dy: f32| {
        let (outer, list) = (ui.bounds("outer"), ui.bounds("list"));
        let over = point(
            list.left() + px(20.),
            (list.top() + px(10.)).max(outer.top() + px(10.)),
        );
        assert!(list.contains(&over) && outer.contains(&over));
        ui.cx.simulate_event(ScrollEvent {
            position: over,
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            modifiers: Modifiers::none(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        });
        ui.settle();
    };
    turn(&mut ui, -40.);
    assert_eq!((ui.scrolled(), ui.outer_scrolled()), (40., 0.));
    let end = f32::from(ui.page.read_with(&ui.cx, |p, _| p.list.max_offset().y));
    ui.set_scrolled(end);
    ui.settle();
    turn(&mut ui, -30.);
    assert_eq!((ui.scrolled(), ui.outer_scrolled()), (end, 30.));
}

/// GF617: an area with more than it shows has a scrollbar over its edge,
/// which takes no room and drags the content; one that fits, or that only
/// scrolls sideways, has none.
#[test]
fn an_area_shows_where_it_is_in_its_content() {
    let mut app = app();
    let mut ui = open(&mut app, |_| {});
    let area = ui.bounds("list");
    let bar = ui.cx.debug_bounds("scrollbar-list").expect("its scrollbar");
    assert_eq!((bar.top(), bar.right()), (area.top(), area.right()));
    assert_eq!(f32::from(bar.size.width), 8.);
    let grab = bar.origin + point(px(4.), px(4.));
    ui.cx
        .simulate_mouse_down(grab, gpui::MouseButton::Left, Modifiers::none());
    for dy in [10., 30.] {
        let to = grab + point(px(0.), px(dy));
        ui.cx
            .simulate_mouse_move(to, gpui::MouseButton::Left, Modifiers::none());
    }
    ui.cx.simulate_mouse_up(
        grab + point(px(0.), px(30.)),
        gpui::MouseButton::Left,
        Modifiers::none(),
    );
    ui.settle();
    assert!(ui.scrolled() > 30., "{}", ui.scrolled());

    let mut app = self::app();
    let mut ui = open(&mut app, |p| p.across = true);
    assert!(ui.cx.debug_bounds("scrollbar-list").is_none());
    assert!(ui.cx.debug_bounds("scrollbar-list-x").is_none());
}
