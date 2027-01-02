//! Read-only texts in the window's selection (GF269): several kinds in one
//! window, copied together in reading order; a text cut by its box whole; a
//! long `<pre>` past what shows. macOS (CoreText).

#![cfg(target_os = "macos")]

use std::cell::Cell;
use std::sync::Arc;

use claudius_gpui_theme::selectable::{SelectableTabText, dragged, selectable, selectable_line};
use claudius_gpui_theme::{ThemeName, fonts};
use gpui::{
    AppContext as _, Context, FocusHandle, InteractiveElement as _, IntoElement, Modifiers,
    MouseButton, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _,
    StyledText, TestAppContext, TestDispatcher, VisualTestContext, Window, WindowOptions, div,
    point, px, size,
};
use gpui_apple::AppleTextSystem;

const CUT: &str = "a path that is much too long for the box it stands in";

const HEAD: &str = "/a/folder/with/a/long/name/";
const TAIL: &str = "file.rs";

thread_local! {
    static CLICKS: Cell<usize> = const { Cell::new(0) };
}

struct Page {
    focus: FocusHandle,
    pre: String,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let head = StyledText::new(HEAD);
        let head_layout = head.layout().clone();
        div()
            .track_focus(&self.focus)
            .size_full()
            .overflow_hidden()
            .font_family(fonts::MONO)
            .text_size(px(12.))
            .line_height(px(20.))
            .child(
                div()
                    .debug_selector(|| "first".into())
                    .child(selectable("first", "one two")),
            )
            .child(
                div()
                    .debug_selector(|| "cut".into())
                    .w(px(120.))
                    .truncate()
                    .child(selectable_line("cut", CUT)),
            )
            .child(
                div()
                    .id("row")
                    .debug_selector(|| "row".into())
                    .flex()
                    .w(px(160.))
                    .on_click(|ev, window, cx| {
                        if !dragged(ev, window, cx) {
                            CLICKS.set(CLICKS.get() + 1);
                        }
                    })
                    .child(div().min_w_0().truncate().child(head))
                    .child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .child(selectable_line("tail", TAIL).after(HEAD, head_layout)),
                    ),
            )
            .child(
                div()
                    .debug_selector(|| "pre".into())
                    .whitespace_nowrap()
                    .child(SelectableTabText::new("pre", self.pre.clone())),
            )
    }
}

fn open(pre: &str) -> VisualTestContext {
    let app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    let pre = pre.to_owned();
    let (handle, _) = app
        .update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(ThemeName::Dark, cx);
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                cx.new(|_| Page { focus, pre })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, &app);
    cx.simulate_resize(size(px(600.), px(400.)));
    draw(&mut cx);
    cx
}

fn draw(cx: &mut VisualTestContext) {
    for _ in 0..2 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
}

/// Drags from `from`'s start past the end of `to`'s first line, then Cmd+C.
fn copy(cx: &mut VisualTestContext, from: &'static str, to: &'static str) -> String {
    let start = cx.debug_bounds(from).unwrap().origin + point(px(0.), px(4.));
    let end = cx.debug_bounds(to).unwrap();
    let end = point(end.right() - px(1.), end.top() + px(10.));
    let (left, none) = (MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_down(start, left, none);
    cx.simulate_mouse_move(end, left, none);
    cx.simulate_mouse_up(end, left, none);
    draw(cx);
    cx.simulate_keystrokes("cmd-c");
    cx.read_from_clipboard()
        .and_then(|c| c.text())
        .unwrap_or_default()
}

#[test]
fn a_drag_over_several_texts_copies_them_in_order() {
    let mut cx = open("x\ty\n  z");
    assert_eq!(copy(&mut cx, "first", "first"), "one two");
    assert_eq!(copy(&mut cx, "cut", "cut"), CUT);
    let all = copy(&mut cx, "first", "pre");
    assert_eq!(all, format!("one two\n{CUT}\n{HEAD}{TAIL}\nx\ty"));
}

/// A path cut in its middle inside a clickable row: a drag copies it whole
/// and is no click, a click is one.
#[test]
fn a_drag_in_a_clickable_row_selects_and_a_click_still_clicks() {
    let mut cx = open("x");
    CLICKS.set(0);
    assert_eq!(copy(&mut cx, "row", "row"), format!("{HEAD}{TAIL}"));
    assert_eq!(CLICKS.get(), 0);
    let at = cx.debug_bounds("row").unwrap().center();
    cx.simulate_click(at, Modifiers::none());
    draw(&mut cx);
    assert_eq!(CLICKS.get(), 1);
}

#[test]
fn a_long_text_is_copied_past_what_shows() {
    let lines: Vec<String> = (0..400).map(|i| format!("line {i}")).collect();
    let text = lines.join("\n");
    let mut cx = open(&text);
    let at = cx.debug_bounds("pre").unwrap().origin + point(px(0.), px(4.));
    let (left, none) = (MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_down(at, left, none);
    cx.simulate_mouse_move(at + point(px(590.), px(20. * 250.)), left, none);
    draw(&mut cx);
    cx.simulate_mouse_up(at + point(px(590.), px(20. * 250.)), left, none);
    draw(&mut cx);
    cx.simulate_keystrokes("cmd-c");
    let got = cx
        .read_from_clipboard()
        .and_then(|c| c.text())
        .unwrap_or_default();
    assert!(
        got.starts_with("line 0\nline 1\n") && got.ends_with("line 250"),
        "{} lines",
        got.lines().count()
    );
}
