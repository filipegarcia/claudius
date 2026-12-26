//! U21c2l: the composer's drag-to-resize handle (`userMaxPx`,
//! PromptInput.tsx:422-474, :836-908, :2013-2054), headless under
//! gpui-kit's `Root`.
//!
//! The handle is the 8 px strip over the frame. A drag up makes the text
//! area taller, down shorter, between 28 px and 70 % of the window; the
//! height it is released at is pinned whatever the draft holds, and
//! stored (`claudius.prompt.maxHeight`). A release at 36 px or less, or a
//! double click, gives the height back to the draft. Arrow Up / Down on
//! the focused handle move it by 24 px.
//!
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_a11y::Role;
use claudius_a11y::probe::{self, Snapshot};
use claudius_chat::fixture::FixtureTranscripts;
use claudius_composer::fixture::FixtureComposer;
use claudius_composer::resize::{self, Store};
use claudius_composer::view::{
    EDITOR_MAX_PX, editor_height, editor_line, editor_rows, pinned_rows,
};
use claudius_composer::{ComposerEvent, ComposerTarget, ComposerView};
use claudius_gpui_theme::ThemeName;
use claudius_theme::chat::ChatSize;
use gpui::{
    AppContext as _, Bounds, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    KeyDownEvent, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, ParentElement as _, Pixels,
    Render, ScrollDelta, ScrollEvent, ScrollSource, Styled as _, TestAppContext, TestDispatcher,
    TouchPhase, VisualTestContext, Window, WindowOptions, div, point, px, size,
};
use gpui_apple::AppleTextSystem;

const S1: &str = "resize-s1";
/// The window's height in every test: `hardCap` is 70 % of it.
const WINDOW_H: f32 = 600.;
const CAP: f32 = 420.;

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

type Stores = Arc<Mutex<Vec<Store>>>;
/// The keys a listener over the composer heard.
type Heard = Arc<Mutex<Vec<String>>>;

/// A parent over the composer with a `keydown` listener: the window's
/// `keydown` listeners of the TS.
struct Under {
    composer: Entity<ComposerView>,
    heard: Heard,
}

impl Render for Under {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let heard = self.heard.clone();
        div()
            .size_full()
            .on_key_down(move |e: &KeyDownEvent, _, _| {
                heard.lock().unwrap().push(e.keystroke.key.clone());
            })
            .child(self.composer.clone())
    }
}

/// The composer under gpui-kit's `Root`, bound to `S1`, its box focused,
/// with the `localStorage` writes it asks of its host.
fn open(app: &mut TestAppContext) -> (Entity<ComposerView>, Stores, VisualTestContext) {
    open_with(app, None)
}

/// [`open`], with the composer inside an [`Under`] that writes the keys
/// it hears to `heard`.
fn open_with(
    app: &mut TestAppContext,
    heard: Option<Heard>,
) -> (Entity<ComposerView>, Stores, VisualTestContext) {
    probe::enable();
    let target: Arc<dyn ComposerTarget> =
        FixtureComposer::new(Arc::new(FixtureTranscripts::new()), None);
    let (handle, view) = if let Some(heard) = heard {
        let (handle, under) = app
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    let composer =
                        cx.new(|cx| ComposerView::new(target, ThemeName::Dark, window, cx));
                    cx.new(|_| Under { composer, heard })
                })
            })
            .unwrap();
        let view = app.read(|cx| under.read(cx).composer.clone());
        (handle, view)
    } else {
        app.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| ComposerView::new(target, ThemeName::Dark, window, cx))
            })
        })
        .unwrap()
    };
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1000.), px(WINDOW_H)));
    let stores: Stores = Arc::default();
    let s = stores.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, e: &ComposerEvent, _| {
            if let ComposerEvent::Store(write) = e {
                s.lock().unwrap().push(write.clone());
            }
        })
        .detach();
    });
    view.update_in(&mut cx, |v, window, cx| v.set_session(Some(S1), window, cx));
    settle(&mut cx);
    assert!(in_box(&view, &mut cx));
    (view, stores, cx)
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

fn keys(cx: &mut VisualTestContext, k: &str) {
    cx.simulate_keystrokes(k);
    settle(cx);
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

/// The text area's height.
fn input(cx: &mut VisualTestContext) -> f32 {
    f32::from(bounds(cx, "composer-input").size.height)
}

fn pin(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> Option<f64> {
    cx.update(|_, cx| view.read(cx).user_max_px())
}

fn resizing(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> bool {
    cx.update(|_, cx| view.read(cx).resizing())
}

fn in_box(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| view.read(cx).focus_handle(cx).is_focused(window))
}

fn on_handle(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| view.read(cx).resize_focus().is_focused(window))
}

fn draft(view: &Entity<ComposerView>, cx: &mut VisualTestContext, text: &str) {
    view.update_in(cx, |v, window, cx| v.inject(text, window, cx));
    settle(cx);
}

fn lines(n: usize) -> String {
    "line\n".repeat(n).trim_end().to_owned()
}

fn handle(cx: &mut VisualTestContext) -> Snapshot {
    cx.update(|window, _| probe::find(window, resize::HANDLE_ID))
        .expect("the handle is probed")
}

/// The handle's middle.
fn grip(cx: &mut VisualTestContext) -> gpui::Point<Pixels> {
    bounds(cx, resize::HANDLE_ID).center()
}

fn down(cx: &mut VisualTestContext, at: gpui::Point<Pixels>) {
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
    settle(cx);
}

/// The pointer moves to `dy` px under where the drag began, the button
/// held.
fn drag_to(cx: &mut VisualTestContext, from: gpui::Point<Pixels>, dy: f32) {
    cx.simulate_mouse_move(
        point(from.x, from.y + px(dy)),
        MouseButton::Left,
        Modifiers::default(),
    );
    settle(cx);
}

fn up(cx: &mut VisualTestContext, from: gpui::Point<Pixels>, dy: f32) {
    cx.simulate_mouse_up(
        point(from.x, from.y + px(dy)),
        MouseButton::Left,
        Modifiers::default(),
    );
    settle(cx);
}

/// A whole drag by `dy` px (up is negative): press, move, release.
fn drag(cx: &mut VisualTestContext, dy: f32) {
    let from = grip(cx);
    down(cx, from);
    drag_to(cx, from, dy);
    up(cx, from, dy);
}

/// The `n`th click of a run of clicks on the handle.
fn click_n(cx: &mut VisualTestContext, n: usize) {
    let at = grip(cx);
    cx.simulate_event(MouseDownEvent {
        position: at,
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count: n,
        first_mouse: false,
    });
    settle(cx);
    cx.simulate_event(MouseUpEvent {
        position: at,
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count: n,
    });
    settle(cx);
}

fn taken(stores: &Stores) -> Vec<Store> {
    std::mem::take(&mut *stores.lock().unwrap())
}

fn set(px: &str) -> Store {
    Store::Set(px.to_owned())
}

/// How far the text area scrolls down, in px (`scrollHeight -
/// clientHeight`); the wheel is turned back up after.
fn scroll_range(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> f32 {
    let top = |cx: &mut VisualTestContext| {
        -f32::from(cx.read(|cx| view.read(cx).editor().read(cx).scroll_offset().y))
    };
    let wheel = |cx: &mut VisualTestContext, dy: f32| {
        let at = bounds(cx, "composer-input").center();
        cx.simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        });
        settle(cx);
    };
    wheel(cx, -100_000.);
    let end = top(cx);
    wheel(cx, 100_000.);
    end
}

// ------------------------------------------------------------ the handle

#[test]
fn the_handle_is_a_separator_strip_over_the_frame() {
    let mut app = app();
    let (view, _stores, mut cx) = open(&mut app);
    let cx = &mut cx;
    // `h-2 w-full` over the frame, and its `h-[2px] w-12` bar in the
    // middle of its top edge (PromptInput.tsx:2051-2053).
    let strip = bounds(cx, resize::HANDLE_ID);
    let frame = bounds(cx, "composer-frame");
    assert_eq!(strip.size.height, px(8.));
    assert_eq!(strip.bottom(), frame.top(), "flush over the frame");
    assert_eq!((strip.left(), strip.right()), (frame.left(), frame.right()));
    let bar = bounds(cx, "composer-resize-bar");
    assert_eq!((bar.size.width, bar.size.height), (px(48.), px(2.)));
    assert_eq!(bar.top(), strip.top());
    assert_eq!(bar.center().x, strip.center().x);
    // `role="separator" aria-orientation="horizontal" aria-label="Resize
    // composer"`, with its value and bounds (:2022-2027), and a Tab stop
    // (`tabIndex={0}`).
    let node = handle(cx);
    assert_eq!(node.role(), Some(Role::Splitter));
    assert_eq!(node.name(), Some("Resize composer"));
    assert!(node.in_tree() && node.focusable());
    let n = node.node();
    assert_eq!(
        n.orientation(),
        Some(gpui::accesskit::Orientation::Horizontal)
    );
    assert_eq!(n.min_numeric_value(), Some(28.));
    assert_eq!(n.max_numeric_value(), Some(420.), "70 % of the window");
    assert_eq!(n.numeric_value(), Some(320.), "no pin: DEFAULT_MAX_PX");
    // The value follows the pin, and the bound follows the window.
    view.update_in(cx, |v, _, cx| v.set_stored_max_height(Some("96"), cx));
    cx.simulate_resize(size(px(1000.), px(901.)));
    settle(cx);
    let n = handle(cx);
    assert_eq!(n.node().numeric_value(), Some(96.));
    assert_eq!(n.node().max_numeric_value(), Some(630.));
    // Its `title` (:2050) is its tooltip.
    let tip: &'static str = "tooltip: Drag to resize \u{b7} double-click to reset";
    assert!(cx.debug_bounds(tip).is_none());
    let at = grip(cx);
    cx.simulate_mouse_move(at, None, Modifiers::default());
    settle(cx);
    cx.executor().advance_clock(Duration::from_millis(600));
    settle(cx);
    assert!(cx.debug_bounds(tip).is_some());
}

#[test]
fn the_text_area_s_own_height_and_the_rows_under_a_pin() {
    // What a drag starts from (`getBoundingClientRect().height`, :860).
    assert_eq!(editor_height(0, 14.), 24., "an empty box is one row");
    assert_eq!(editor_height(1, 14.), 24.);
    assert_eq!(editor_height(3, 14.), 72.);
    assert_eq!(editor_height(13, 14.), 312.);
    assert_eq!(editor_height(14, 14.), 320.);
    assert_eq!(editor_height(400, 14.), 320.);
    assert_eq!(editor_height(2, 48.), 164.);
    assert_eq!(editor_height(4, 48.), 320.);
    // The rows the box may count under a pin: the whole ones within it.
    assert_eq!(pinned_rows(28., 14.), 1);
    assert_eq!(pinned_rows(47.9, 14.), 1);
    assert_eq!(pinned_rows(48., 14.), 2);
    assert_eq!(pinned_rows(420., 14.), 17);
    assert_eq!(pinned_rows(28., 48.), 1, "never none");
    assert_eq!(pinned_rows(f64::NAN, 14.), 1);
    assert_eq!(pinned_rows(100., 0.), 1);
}

// -------------------------------------------------------------- the drag

#[test]
fn a_drag_pins_the_text_area_s_height_and_stores_it_on_release() {
    let mut app = app();
    let (view, stores, mut cx) = open(&mut app);
    let cx = &mut cx;
    assert_eq!(input(cx), 24.);
    assert_eq!(pin(&view, cx), None);
    // Up 100 px from the one-row box: 124 px while the button is held,
    // nothing stored yet (:863-869).
    let from = grip(cx);
    down(cx, from);
    assert!(resizing(&view, cx));
    assert!(in_box(&view, cx), "the press leaves the focus in the box");
    assert_eq!(input(cx), 24., "a press alone moves nothing");
    drag_to(cx, from, -40.);
    assert_eq!(input(cx), 64.);
    drag_to(cx, from, -100.);
    assert_eq!(input(cx), 124.);
    assert_eq!(pin(&view, cx), Some(124.));
    assert_eq!(taken(&stores), [], "stored on release only");
    // The frame grows with it, and the strip stays flush over it.
    assert_eq!(
        bounds(cx, resize::HANDLE_ID).bottom(),
        bounds(cx, "composer-frame").top()
    );
    up(cx, from, -100.);
    assert!(!resizing(&view, cx));
    assert_eq!(pin(&view, cx), Some(124.));
    assert_eq!(taken(&stores), [set("124")]);
    assert_eq!(input(cx), 124.);
    // After the release the pointer moves the box no more.
    cx.simulate_mouse_move(point(from.x, px(10.)), None, Modifiers::default());
    settle(cx);
    assert_eq!(input(cx), 124.);
    assert_eq!(taken(&stores), []);

    // The pin holds whatever the draft is (`autosize`, :839-845): empty,
    // short, and long enough to scroll inside it.
    draft(&view, cx, &lines(3));
    assert_eq!(input(cx), 124.);
    assert_eq!(scroll_range(&view, cx), 0.);
    draft(&view, cx, &lines(10));
    assert_eq!(input(cx), 124.);
    assert_eq!(scroll_range(&view, cx), 10. * 24. - 124.);
    draft(&view, cx, &lines(40));
    assert_eq!(input(cx), 124., "not the 320 px of an unpinned box");
    assert_eq!(scroll_range(&view, cx), 40. * 24. - 124.);
    draft(&view, cx, "");
    assert_eq!(input(cx), 124., "nor one row when empty");

    // The next drag starts from the pinned height: down 50 px is 74.
    drag(cx, 50.);
    assert_eq!(input(cx), 74.);
    assert_eq!(pin(&view, cx), Some(74.));
    assert_eq!(taken(&stores), [set("74")]);
    // A pointer's fraction of a pixel is dropped, as `clientY`'s is.
    drag(cx, -10.6);
    assert_eq!(pin(&view, cx), Some(85.));
    assert_eq!(taken(&stores), [set("85")]);
}

#[test]
fn a_drag_stays_between_28_px_and_70_percent_of_the_window() {
    let mut app = app();
    let (view, stores, mut cx) = open(&mut app);
    let cx = &mut cx;
    assert_eq!(resize::hard_cap(f64::from(WINDOW_H)), f64::from(CAP));
    // Far up, past the window's top edge: the cap, and it is followed
    // outside the composer (`window`'s listeners, :895-896).
    let from = grip(cx);
    down(cx, from);
    drag_to(cx, from, -300.);
    assert_eq!(input(cx), 324., "over the unpinned 320");
    drag_to(cx, from, -5000.);
    assert_eq!(input(cx), CAP);
    up(cx, from, -5000.);
    assert_eq!(pin(&view, cx), Some(f64::from(CAP)));
    assert_eq!(taken(&stores), [set("420")]);
    // Down to just over the reset threshold: kept.
    let from = grip(cx);
    down(cx, from);
    drag_to(cx, from, 383.);
    assert_eq!(input(cx), 37.);
    up(cx, from, 383.);
    assert_eq!(pin(&view, cx), Some(37.));
    assert_eq!(taken(&stores), [set("37")]);
    // Far down: 28 px while held (`MIN_MAX_PX`), never less.
    let from = grip(cx);
    down(cx, from);
    drag_to(cx, from, 5.);
    assert_eq!(input(cx), 32.);
    drag_to(cx, from, 4000.);
    assert_eq!(input(cx), 28.);
    assert_eq!(pin(&view, cx), Some(28.));
    drag_to(cx, from, 5.);
    assert_eq!(input(cx), 32., "and back up in the same drag");
    up(cx, from, 5.);
    assert_eq!(taken(&stores), [Store::Remove], "32 is under the threshold");
    assert_eq!(pin(&view, cx), None);
}

#[test]
fn a_drag_starts_from_the_height_the_draft_has() {
    let mut app = app();
    let (view, stores, mut cx) = open(&mut app);
    let cx = &mut cx;
    // Three rows: 72 px. Up 20.
    draft(&view, cx, &lines(3));
    assert_eq!(input(cx), 72.);
    drag(cx, -20.);
    assert_eq!(pin(&view, cx), Some(92.));
    assert_eq!(input(cx), 92.);
    assert_eq!(taken(&stores), [set("92")]);
    view.update_in(cx, |v, _, cx| v.reset_max_height(cx));
    settle(cx);
    taken(&stores);
    // A draft over the cap is 320 px: down 20 from there.
    draft(&view, cx, &lines(40));
    assert_eq!(input(cx), EDITOR_MAX_PX);
    drag(cx, 20.);
    assert_eq!(pin(&view, cx), Some(300.));
    assert_eq!(input(cx), 300.);
    assert_eq!(taken(&stores), [set("300")]);
}

#[test]
fn a_move_with_the_button_up_ends_the_drag_there() {
    let mut app = app();
    let (view, stores, mut cx) = open(&mut app);
    let cx = &mut cx;
    let from = grip(cx);
    down(cx, from);
    drag_to(cx, from, -60.);
    assert_eq!(input(cx), 84.);
    // The release never reached the window: the next plain move is it.
    cx.simulate_mouse_move(point(from.x, from.y - px(70.)), None, Modifiers::default());
    settle(cx);
    assert!(!resizing(&view, cx));
    assert_eq!(pin(&view, cx), Some(94.));
    assert_eq!(taken(&stores), [set("94")]);
    cx.simulate_mouse_move(point(from.x, from.y - px(200.)), None, Modifiers::default());
    settle(cx);
    assert_eq!(input(cx), 94.);
    assert_eq!(taken(&stores), []);
}

// ------------------------------------------------------------- the resets

#[test]
fn a_drag_to_the_bottom_gives_the_height_back_to_the_draft() {
    let mut app = app();
    let (view, stores, mut cx) = open(&mut app);
    let cx = &mut cx;
    drag(cx, -176.);
    assert_eq!(input(cx), 200.);
    assert_eq!(taken(&stores), [set("200")]);
    // `final <= RESET_THRESHOLD_PX` (:876-884): 36 resets, 37 did not.
    drag(cx, 164.);
    assert_eq!(pin(&view, cx), None, "200 - 164 is 36");
    assert_eq!(taken(&stores), [Store::Remove]);
    assert_eq!(input(cx), 24., "one row again");
    // And the box follows its draft once more, up to 320 px.
    draft(&view, cx, &lines(5));
    assert_eq!(input(cx), 120.);
    draft(&view, cx, &lines(40));
    assert_eq!(input(cx), EDITOR_MAX_PX);
}

#[test]
fn a_double_click_gives_the_height_back_and_a_click_pins_the_one_it_has() {
    let mut app = app();
    let (view, stores, mut cx) = open(&mut app);
    let cx = &mut cx;
    drag(cx, -176.);
    assert_eq!(pin(&view, cx), Some(200.));
    taken(&stores);
    // `onDoubleClick` (:899-907). The first click of the two is a drag of
    // no distance, which pins the height it finds (the TS's `onUp`).
    click_n(cx, 1);
    assert_eq!(pin(&view, cx), Some(200.));
    assert_eq!(taken(&stores), [set("200")]);
    click_n(cx, 2);
    assert_eq!(pin(&view, cx), None);
    assert_eq!(taken(&stores).last(), Some(&Store::Remove));
    assert!(!resizing(&view, cx));
    assert_eq!(input(cx), 24.);
    // A third click in the run is no second double click.
    draft(&view, cx, &lines(3));
    click_n(cx, 3);
    assert_eq!(pin(&view, cx), Some(72.), "a click pins the draft's height");
    assert_eq!(taken(&stores), [set("72")]);
    // The double click must end over the handle: released elsewhere it is
    // only a drag.
    let from = grip(cx);
    cx.simulate_event(MouseDownEvent {
        position: from,
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
    });
    settle(cx);
    drag_to(cx, from, -100.);
    cx.simulate_event(MouseUpEvent {
        position: point(from.x, from.y - px(100.)),
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count: 2,
    });
    settle(cx);
    assert_eq!(pin(&view, cx), Some(172.));
    assert_eq!(taken(&stores), [set("172")]);
    // A click on a one-row box: 24 px clamps to 28, under the threshold,
    // so it resets (and removes the item again).
    view.update_in(cx, |v, _, cx| v.reset_max_height(cx));
    draft(&view, cx, "");
    taken(&stores);
    click_n(cx, 1);
    assert_eq!(pin(&view, cx), None);
    assert_eq!(taken(&stores), [Store::Remove]);
}

// --------------------------------------------------------------- the keys

#[test]
fn the_arrow_keys_on_the_focused_handle_move_the_height_by_24() {
    let mut app = app();
    let (view, stores, mut cx) = open(&mut app);
    let cx = &mut cx;
    // The handle is the stop before the paperclip (the DOM's order).
    keys(cx, "shift-tab");
    assert!(!in_box(&view, cx) && !on_handle(&view, cx), "the paperclip");
    keys(cx, "shift-tab");
    assert!(on_handle(&view, cx));
    // Arrow Up from the one-row box (:2033-2040): 24 + 24, stored.
    keys(cx, "up");
    assert_eq!(pin(&view, cx), Some(48.));
    assert_eq!(input(cx), 48.);
    assert_eq!(taken(&stores), [set("48")]);
    keys(cx, "up");
    assert_eq!(pin(&view, cx), Some(72.));
    assert_eq!(taken(&stores), [set("72")]);
    // Down to the floor: 28, kept (the keys never reset).
    keys(cx, "down");
    keys(cx, "down");
    assert_eq!(pin(&view, cx), Some(28.), "24 clamps to MIN_MAX_PX");
    assert_eq!(input(cx), 28.);
    keys(cx, "down");
    assert_eq!(pin(&view, cx), Some(28.));
    assert_eq!(taken(&stores), [set("48"), set("28"), set("28")]);
    // Up to the cap.
    for _ in 0..20 {
        keys(cx, "up");
    }
    assert_eq!(pin(&view, cx), Some(f64::from(CAP)));
    assert_eq!(input(cx), CAP);
    assert_eq!(taken(&stores).last(), Some(&set("420")));
    assert!(
        on_handle(&view, cx),
        "the keys leave the focus on the handle"
    );
    // Other keys are not the handle's; Tab goes on to the paperclip, then
    // the box.
    keys(cx, "left");
    keys(cx, "right");
    assert_eq!(pin(&view, cx), Some(f64::from(CAP)));
    assert_eq!(taken(&stores), []);
    keys(cx, "tab");
    assert!(!on_handle(&view, cx) && !in_box(&view, cx));
    keys(cx, "tab");
    assert!(in_box(&view, cx));
    // In the box the arrows are the box's.
    keys(cx, "up");
    assert_eq!(pin(&view, cx), Some(f64::from(CAP)));
    assert_eq!(taken(&stores), []);
}

#[test]
fn the_arrow_keys_go_on_past_the_handle_to_the_window_s_listeners() {
    // The handle's `e.preventDefault()` (:2034) is no `stopPropagation`:
    // the key still reaches the window's `keydown` listeners, as an open
    // question card's Up / Down (AskUserQuestionPrompt.tsx:285-293).
    let heard = Heard::default();
    let mut app = app();
    let (view, stores, mut cx) = open_with(&mut app, Some(heard.clone()));
    let cx = &mut cx;
    keys(cx, "shift-tab");
    keys(cx, "shift-tab");
    assert!(on_handle(&view, cx));
    heard.lock().unwrap().clear();
    keys(cx, "up");
    keys(cx, "down");
    assert_eq!(taken(&stores), [set("48"), set("28")]);
    assert_eq!(*heard.lock().unwrap(), ["up", "down"]);
}

// ------------------------------------------------------------ the storage

#[test]
fn the_stored_height_is_read_at_mount_and_again_at_a_remount() {
    let mut app = app();
    let (view, stores, mut cx) = open(&mut app);
    let cx = &mut cx;
    let seed = |cx: &mut VisualTestContext, raw: Option<&str>| {
        view.update_in(cx, |v, _, cx| v.set_stored_max_height(raw, cx));
        settle(cx);
    };
    // `Number(raw)`, finite and at least 28 (:444-456).
    seed(cx, Some("200"));
    assert_eq!(pin(&view, cx), Some(200.));
    assert_eq!(input(cx), 200.);
    seed(cx, Some("27"));
    assert_eq!(pin(&view, cx), None);
    assert_eq!(input(cx), 24.);
    seed(cx, Some("abc"));
    assert_eq!(pin(&view, cx), None);
    seed(cx, Some("150.5"));
    assert_eq!(pin(&view, cx), Some(150.5));
    assert_eq!(input(cx), 150.5);
    seed(cx, None);
    assert_eq!(pin(&view, cx), None);
    assert_eq!(taken(&stores), [], "a read writes nothing");

    // A remount (the page left and come back to) is a new PromptInput: it
    // reads what the last one stored, and a drag in flight is gone.
    view.update_in(cx, |v, window, cx| {
        v.set_page(Some("ws-a"), window, cx);
        v.set_session(Some(S1), window, cx);
    });
    settle(cx);
    drag(cx, -76.);
    assert_eq!(pin(&view, cx), Some(100.));
    assert_eq!(taken(&stores), [set("100")]);
    let from = grip(cx);
    down(cx, from);
    drag_to(cx, from, -200.);
    assert_eq!(pin(&view, cx), Some(300.));
    view.update_in(cx, |v, window, cx| v.leave_page(window, cx));
    settle(cx);
    assert!(!resizing(&view, cx));
    assert_eq!(
        pin(&view, cx),
        Some(100.),
        "the stored height, not the drag's"
    );
    up(cx, from, -200.);
    assert_eq!(pin(&view, cx), Some(100.));
    assert_eq!(taken(&stores), []);
    // After a reset the next mount has no pin.
    view.update_in(cx, |v, window, cx| {
        v.set_page(Some("ws-a"), window, cx);
        v.set_session(Some(S1), window, cx);
        v.reset_max_height(cx);
        v.leave_page(window, cx);
    });
    settle(cx);
    assert_eq!(pin(&view, cx), None);
    assert_eq!(taken(&stores), [Store::Remove]);
}

// ------------------------------------------------------ with the Chat size

#[test]
fn a_pin_holds_across_the_chat_size_and_bash_mode() {
    let mut app = app();
    let (view, _stores, mut cx) = open(&mut app);
    let cx = &mut cx;
    let set_size = |cx: &mut VisualTestContext, text_px: Option<f64>| {
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.set_chat_size(
                    ChatSize {
                        col_rem: None,
                        col_full: false,
                        text_px,
                    },
                    cx,
                )
            })
        });
        settle(cx);
    };
    draft(&view, cx, &lines(6));
    assert_eq!(input(cx), 144.);
    drag(cx, -56.);
    assert_eq!(input(cx), 200.);
    // 48 px text: rows of 82 px, two of them within the pin.
    set_size(cx, Some(48.));
    assert_eq!(editor_line(48.), 82.);
    assert_eq!(input(cx), 200.);
    assert_eq!(scroll_range(&view, cx), 6. * 82. - 200.);
    set_size(cx, None);
    assert_eq!(input(cx), 200.);
    assert_eq!(scroll_range(&view, cx), 0.);
    // Bash mode's own font.
    draft(&view, cx, "!ls -la");
    assert_eq!(input(cx), 200.);
    // Without the pin the size's own cap is back.
    view.update_in(cx, |v, _, cx| v.reset_max_height(cx));
    draft(&view, cx, &lines(40));
    assert_eq!(input(cx), EDITOR_MAX_PX);
    set_size(cx, Some(48.));
    assert_eq!(editor_rows(48.), 3);
    draft(&view, cx, &lines(2));
    assert_eq!(input(cx), 164.);
    // A pin under one row of the size: the box is the pin, its row cut,
    // as in the TS. (gpui-base scrolls such a box by whole rows only: to
    // the last row's top, 82 px, where the browser would go on to its
    // bottom, 136 px.)
    view.update_in(cx, |v, _, cx| v.set_stored_max_height(Some("28"), cx));
    settle(cx);
    assert_eq!(pin(&view, cx), Some(28.));
    assert_eq!(input(cx), 28.);
    assert_eq!(scroll_range(&view, cx), 82.);
    view.update_in(cx, |v, window, cx| v.nudge_max_height(true, window, cx));
    settle(cx);
    assert_eq!(pin(&view, cx), Some(52.));
    assert_eq!(input(cx), 52.);
}
