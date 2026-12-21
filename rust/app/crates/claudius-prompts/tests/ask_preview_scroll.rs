//! The preview pane's sideways scroll (U08p), headless, under GPUI Kit's
//! `Root` as the app's windows are: a `<pre>` line wider than the canvas
//! makes the pane scroll sideways (CSS Overflow 3 §3.1: the TS's
//! `overflow-y-auto` makes x `auto`), with `.scroll-thin`'s 8 px bar; a
//! horizontal wheel delta scrolls it, clamped to the overflow; the text
//! still selects and copies after scrolling, and the card's keys still
//! work. macOS (CoreText).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use claudius_prompts::view::AskView;
use claudius_prompts::{ChatPrompts, FixturePrompts, PromptTarget};
use gpui::{
    AppContext as _, Bounds, Context, Entity, FocusHandle, Font, FontFeatures, FontStyle,
    FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Render, ScrollDelta,
    ScrollEvent, SharedString, Styled as _, TestAppContext, TestDispatcher, TextRun, TouchPhase,
    VisualTestContext, Window, black, div, point, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::base::TextSelection;
use serde_json::{Value, json};

struct Host {
    prompts: ChatPrompts,
    focus: FocusHandle,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .on_key_down(
                cx.listener(|this: &mut Host, e: &KeyDownEvent, window, cx| {
                    if this.prompts.key_down(e, window, cx) {
                        cx.stop_propagation();
                    }
                }),
            )
            .child(self.prompts.banner.clone())
            .child(div().flex_1())
            .child(self.prompts.inline.clone())
            .child(self.prompts.overlays.clone())
    }
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

fn ask(previews: &[&str]) -> Value {
    let options: Vec<Value> = previews
        .iter()
        .enumerate()
        .map(|(i, p)| json!({ "label": format!("O{i}"), "description": "", "preview": p }))
        .collect();
    json!({
        "type": "ask_user_question",
        "requestId": "a1",
        "toolUseId": "toolu_a1",
        "questions": [{
            "question": "Which?",
            "header": "Pick",
            "options": options,
            "multiSelect": false
        }]
    })
}

fn open<'a>(
    app: &'a mut TestAppContext,
    previews: &[&str],
) -> (Entity<AskView>, &'a mut VisualTestContext) {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Light, cx);
    });
    let t = FixturePrompts::new("s1");
    t.event(ask(previews));
    let target: Arc<dyn PromptTarget> = t;
    let mut host = None;
    let (_, cx) = app.add_window_view(|window, cx| {
        let h = cx.new(|cx| Host {
            prompts: ChatPrompts::new(target, ThemeName::Light, cx),
            focus: cx.focus_handle(),
        });
        let focus = h.read(cx).focus.clone();
        window.focus(&focus, cx);
        host = Some(h.clone());
        gpui_kit::base::Root::new(h, window, cx)
    });
    cx.simulate_resize(size(px(1280.), px(900.)));
    settle(cx);
    let host = host.expect("the host");
    let p = cx.read(|cx| host.read(cx).prompts.clone());
    let view = cx
        .read(|cx| p.inline.read(cx).view().cloned())
        .expect("the live ask");
    (view, cx)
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

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        let _ = window.draw(cx);
    });
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn wheel(cx: &mut VisualTestContext, at: Point<Pixels>, dx: f32) {
    cx.simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(dx), px(0.))),
        modifiers: Modifiers::none(),
        touch_phase: TouchPhase::Moved,
        ..Default::default()
    });
    settle(cx);
}

fn drag(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    draw(cx);
    for k in 1..=4 {
        let at = from + (to - from) * (k as f32 / 4.);
        cx.simulate_mouse_move(at, Some(MouseButton::Left), Modifiers::none());
        draw(cx);
    }
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    settle(cx);
}

fn double_click(cx: &mut VisualTestContext, at: Point<Pixels>) {
    for click_count in 1..=2 {
        cx.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count,
            first_mouse: false,
        });
        cx.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count,
        });
        draw(cx);
    }
    settle(cx);
}

fn copied(cx: &mut VisualTestContext) -> Option<String> {
    cx.simulate_keystrokes("cmd-c");
    settle(cx);
    cx.read_from_clipboard().and_then(|c| c.text())
}

/// The `<pre>`'s line: 150 monospace characters, its last word `omega`.
fn long_line() -> String {
    let mut s = String::from("alpha");
    while s.len() < 144 {
        s.push_str(" beta");
    }
    s.push_str(" omega");
    s
}

/// The width of `text` in `size_px` Geist Mono.
fn mono_width_at(cx: &mut VisualTestContext, text: &str, size_px: f32) -> f32 {
    let font = Font {
        family: SharedString::from(claudius_gpui_theme::fonts::MONO),
        features: FontFeatures::default(),
        fallbacks: None,
        weight: FontWeight::NORMAL,
        style: FontStyle::Normal,
    };
    let run = TextRun {
        len: text.len(),
        font,
        color: black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let text = SharedString::from(text.to_owned());
    cx.update(|window, _| {
        f32::from(
            window
                .text_system()
                .shape_line(text, px(size_px), &[run], None)
                .width,
        )
    })
}

/// The width of `text` in 14 px Geist Mono.
fn mono_width(cx: &mut VisualTestContext, text: &str) -> f32 {
    mono_width_at(cx, text, 14.)
}

#[test]
fn a_too_wide_pre_scrolls_sideways_and_still_selects() {
    let line = long_line();
    let html = format!("<pre>{line}</pre><p>below the line</p>");
    let mut app = app();
    let (view, cx) = open(&mut app, &[&html, "<p>other</p>"]);
    let canvas = bounds(cx, "ask-preview-html");
    let pane = bounds(cx, "ask-preview");
    let pre = bounds(cx, "ask-preview-para-0");
    let w = mono_width(cx, &line);
    // The line's box is as wide as the line (it doesn't wrap), past the
    // canvas.
    assert!(
        (f32::from(pre.size.width) - w).abs() < 0.6,
        "{pre:?} vs {w}"
    );
    assert!(pre.origin.x + pre.size.width > canvas.origin.x + canvas.size.width);
    // The pane scrolls by what overflows: the line's end (13 px into the
    // canvas: its border and padding) past the pane's padding box (the
    // canvas and the pane's 16 px end padding; no padding after an
    // overflow, CSS Overflow 3 §2.2).
    let max = cx.read(|cx| view.read(cx).preview_scroll().max_offset());
    let want = 13. + w - f32::from(canvas.size.width) - 16.;
    assert!((f32::from(max.x) - want).abs() < 1.0, "{max:?} vs {want}");
    let extent = cx.read(|cx| {
        view.read(cx)
            .html_preview()
            .map(|p| p.scroll_extent().extent())
    });
    assert!(
        extent.is_some_and(|e| (e - (13. + w)).abs() < 1.0),
        "{extent:?}"
    );
    // `.scroll-thin`'s bar: 8 px along the pane's bottom edge, its height
    // reserved (16 px of padding + 8).
    let bar = bounds(cx, "ask-preview-scrollbar-x");
    assert!((f32::from(bar.size.height) - 8.).abs() < 0.01, "{bar:?}");
    assert!(
        (f32::from(bar.origin.y + bar.size.height) - f32::from(pane.origin.y + pane.size.height))
            .abs()
            < 0.5
    );
    assert!((f32::from(bar.size.width) - f32::from(pane.size.width)).abs() < 0.5);
    assert!(cx.debug_bounds("ask-preview-scrollbar").is_none());

    // A horizontal delta (what macOS sends for Shift + wheel too) scrolls
    // the pane, the canvas and its line together.
    let mid = point(
        canvas.origin.x + canvas.size.width / 2.,
        canvas.origin.y + px(10.),
    );
    wheel(cx, mid, -150.);
    let off = cx.read(|cx| view.read(cx).preview_scroll().offset());
    assert!((f32::from(off.x) + 150.).abs() < 0.01, "{off:?}");
    let moved = bounds(cx, "ask-preview-para-0");
    assert!(
        (f32::from(pre.origin.x - moved.origin.x) - 150.).abs() < 0.01,
        "{pre:?} -> {moved:?}"
    );
    // Past the end: clamped to the overflow.
    wheel(cx, mid, -100_000.);
    let off = cx.read(|cx| view.read(cx).preview_scroll().offset());
    assert!(
        (f32::from(-off.x) - f32::from(max.x)).abs() < 0.01,
        "{off:?} vs {max:?}"
    );
    // The last word is in view now: a double-click selects it, Cmd+C
    // copies it.
    let moved = bounds(cx, "ask-preview-para-0");
    let ow = mono_width(cx, "omega");
    let omega = point(moved.origin.x + px(w - ow / 2.), moved.origin.y + px(10.));
    assert!(omega.x < pane.origin.x + pane.size.width, "{omega:?}");
    double_click(cx, omega);
    assert_eq!(cx.update(TextSelection::selected_text), "omega");
    assert_eq!(copied(cx).as_deref(), Some("omega"));
    // A drag from the line's last word down into the paragraph below.
    let below = bounds(cx, "ask-preview-para-1");
    drag(
        cx,
        point(omega.x - px(ow / 2. - 1.), omega.y),
        point(
            below.origin.x + below.size.width - px(1.),
            below.origin.y + px(10.),
        ),
    );
    assert_eq!(copied(cx).as_deref(), Some("omega\nbelow the line"));
    // The card keeps its Cmd+V paste (U08e): into "Other".
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("pasted".into()));
    cx.simulate_keystrokes("cmd-v");
    settle(cx);
    let custom = cx.read(|cx| view.read(cx).form().working().custom.to_owned());
    assert_eq!(custom, "pasted");
    // The other preview fits: the pane neither overflows nor draws its bar.
    pick(cx, &view, 1);
    assert!(cx.debug_bounds("ask-preview-scrollbar").is_none());
    assert!(cx.debug_bounds("ask-preview-scrollbar-x").is_none());
    let max = cx.read(|cx| view.read(cx).preview_scroll().max_offset());
    assert!(max.x <= px(0.01), "{max:?}");
}

fn pick(cx: &mut VisualTestContext, view: &Entity<AskView>, i: usize) {
    cx.update(|_, cx| view.update(cx, |v, cx| v.pick(i, cx)));
    settle(cx);
}

#[test]
fn a_wide_box_or_table_scrolls_and_a_fitting_preview_doesnt() {
    let mut app = app();
    let (view, cx) = open(
        &mut app,
        &[
            "<div style=\"width:1500px;height:2000px;background:#c33\"></div>",
            // A cell that can't wrap: the table's minimum is its line.
            "<table><tr><td>a</td><td style=\"white-space:nowrap\">a cell that doesn't wrap, \
             so its table is at least as wide as this whole line of text, wider than the \
             canvas</td></tr></table>",
            // Fixed cells wider than the line shrink to it (as Chromium's
            // auto table layout), and a paragraph wraps: no overflow.
            "<table><tr><td style=\"width:900px\">a</td><td style=\"width:900px\">b</td></tr></table>\
             <p>a long paragraph that wraps inside the canvas rather than overflowing it, \
             as many words as it takes to fill more than one line of the preview pane's \
             canvas at its width</p>",
        ],
    );
    let canvas = bounds(cx, "ask-preview-html");
    let max = cx.read(|cx| view.read(cx).preview_scroll().max_offset());
    let want = 13. + 1500. - f32::from(canvas.size.width) - 16.;
    assert!((f32::from(max.x) - want).abs() < 1.0, "{max:?} vs {want}");
    // It scrolls down too: past the canvas, the pane's 16 px end padding
    // and the bar's 8 px (`.scroll-thin`'s bar takes its height from the
    // pane's content box).
    let pane = bounds(cx, "ask-preview");
    let below = f32::from(canvas.origin.y + canvas.size.height - pane.origin.y - pane.size.height);
    let want = below + 16. + 8.;
    assert!((f32::from(max.y) - want).abs() < 1.0, "{max:?} vs {want}");
    assert!(cx.debug_bounds("ask-preview-scrollbar").is_some());
    assert!(cx.debug_bounds("ask-preview-scrollbar-x").is_some());
    pick(cx, &view, 1);
    // Option 1 does not overflow vertically, so the vertical scrollbar
    // disappears and the canvas regains its 8 px.
    let canvas = bounds(cx, "ask-preview-html");
    let table = bounds(cx, "ask-preview-table-0");
    assert!(table.size.width > canvas.size.width, "{table:?}");
    let max = cx.read(|cx| view.read(cx).preview_scroll().max_offset());
    let want = 13. + f32::from(table.size.width) - f32::from(canvas.size.width) - 16.;
    assert!((f32::from(max.x) - want).abs() < 1.0, "{max:?} vs {want}");
    assert!(cx.debug_bounds("ask-preview-scrollbar").is_none());
    assert!(cx.debug_bounds("ask-preview-scrollbar-x").is_some());
    pick(cx, &view, 2);
    let max = cx.read(|cx| view.read(cx).preview_scroll().max_offset());
    assert!(max.x <= px(0.01), "{max:?}");
    assert!(cx.debug_bounds("ask-preview-scrollbar").is_none());
    assert!(cx.debug_bounds("ask-preview-scrollbar-x").is_none());
}

#[test]
fn a_wide_plain_text_preview_scrolls_inside_its_box_not_the_pane() {
    let line = long_line();
    let plain = format!("{line}\nsecond short line");
    let mut app = app();
    let (view, cx) = open(&mut app, &[&plain, "short plain text"]);
    let pane = bounds(cx, "ask-preview");
    let box_b = bounds(cx, "ask-preview-text");
    let line_b = bounds(cx, "ask-preview-text-line-0");
    let w = mono_width_at(cx, &line, 12.);

    // The bordered `<pre>` box stays inside the pane's content width (16 px
    // padding on each side) rather than stretching to the long line.
    assert!(
        box_b.origin.x >= pane.origin.x
            && box_b.origin.x + box_b.size.width <= pane.origin.x + pane.size.width + px(0.5),
        "box {box_b:?} overflowed pane {pane:?}"
    );
    assert!(
        (f32::from(box_b.size.width) - (f32::from(pane.size.width) - 32.)).abs() < 1.0,
        "box {box_b:?} vs pane {pane:?}"
    );
    assert!(
        w > f32::from(box_b.size.width),
        "line width {w} should exceed box {box_b:?}"
    );

    // The outer preview pane does not overflow or scroll sideways.
    let pane_max = cx.read(|cx| view.read(cx).preview_scroll().max_offset());
    assert!(
        pane_max.x <= px(0.01),
        "outer pane overflowed: {pane_max:?}"
    );
    assert!(cx.debug_bounds("ask-preview-scrollbar-x").is_none());

    // The plain-text `<pre>` box itself overflows sideways by the line's width
    // plus its 24 px horizontal padding minus the inner box width (box minus
    // 2 px border).
    let text_max = cx.read(|cx| view.read(cx).preview_text_scroll().max_offset());
    let want = w + 24. - (f32::from(box_b.size.width) - 2.);
    assert!(
        (f32::from(text_max.x) - want).abs() < 1.0,
        "plain-text overflow {text_max:?} vs {want}"
    );

    // A horizontal wheel turn scrolls inside `ask-preview-text` while the
    // bordered box and outer pane stay put.
    wheel(cx, box_b.center(), -120.);
    let text_off = cx.read(|cx| view.read(cx).preview_text_scroll().offset());
    let pane_off = cx.read(|cx| view.read(cx).preview_scroll().offset());
    assert!((f32::from(text_off.x) + 120.).abs() < 0.5, "{text_off:?}");
    assert!(
        pane_off.x.abs() < px(0.01),
        "outer pane moved: {pane_off:?}"
    );

    let box_after = bounds(cx, "ask-preview-text");
    let line_after = bounds(cx, "ask-preview-text-line-0");
    assert!(
        (f32::from(box_after.origin.x) - f32::from(box_b.origin.x)).abs() < 0.01,
        "bordered box moved: {box_b:?} -> {box_after:?}"
    );
    assert!(
        (f32::from(line_b.origin.x - line_after.origin.x) - 120.).abs() < 0.5,
        "line did not scroll: {line_b:?} -> {line_after:?}"
    );

    // Switching to another option resets the plain-text scroll offset, and a
    // short preview does not overflow.
    pick(cx, &view, 1);
    let text_off = cx.read(|cx| view.read(cx).preview_text_scroll().offset());
    let text_max = cx.read(|cx| view.read(cx).preview_text_scroll().max_offset());
    assert!(
        text_off.x.abs() < px(0.01),
        "scroll not reset: {text_off:?}"
    );
    assert!(
        text_max.x <= px(0.01),
        "short text overflowed: {text_max:?}"
    );
}

#[test]
fn a_vertical_wheel_over_plain_text_preview_scrolls_the_pane_not_sideways() {
    let line = long_line();
    let mut plain = format!("{line}\n");
    for i in 1..=80 {
        plain.push_str(&format!("line {i}\n"));
    }
    let mut app = app();
    let (view, cx) = open(&mut app, &[&plain, "short"]);
    let pane = bounds(cx, "ask-preview");
    let over = point(pane.center().x, pane.top() + px(40.));

    // A vertical wheel over the wide plain-text `<pre>` leaves its horizontal
    // scroll at 0 and scrolls the outer preview pane vertically (U36c2z).
    cx.simulate_event(ScrollEvent {
        position: over,
        delta: ScrollDelta::Pixels(point(px(0.), px(-120.))),
        modifiers: Modifiers::none(),
        touch_phase: TouchPhase::Moved,
        ..Default::default()
    });
    settle(cx);
    let text_off = cx.read(|cx| view.read(cx).preview_text_scroll().offset());
    let pane_off = cx.read(|cx| view.read(cx).preview_scroll().offset());
    assert!(
        text_off.x.abs() < px(0.01),
        "vertical wheel scrolled plain-text sideways: {text_off:?}"
    );
    assert!(
        pane_off.y < px(-50.),
        "vertical wheel did not scroll outer preview pane: {pane_off:?}"
    );

    // A horizontal wheel over the same point still scrolls the `<pre>` sideways.
    wheel(cx, over, -120.);
    let text_off = cx.read(|cx| view.read(cx).preview_text_scroll().offset());
    assert!(
        (f32::from(text_off.x) + 120.).abs() < 0.5,
        "horizontal wheel did not scroll plain-text sideways: {text_off:?}"
    );
}

#[test]
fn preview_tab_stop_moves_to_the_inner_pre_when_it_overflows_sideways() {
    use claudius_a11y::probe;
    for wide in [false, true] {
        let mut app = app();
        probe::enable();
        let mut text = "line\n".repeat(80);
        if wide {
            text.push_str(&long_line());
        }
        let (view, cx) = open(&mut app, &[&text, "short"]);
        assert!(cx.read(|cx| view.read(cx).preview_scroll().max_offset().y > px(0.)));
        for (id, stop) in [("ask-preview", !wide), ("ask-preview-text-scroll", wide)] {
            let node = cx.update(|window, _| probe::find(window, id)).unwrap();
            assert_eq!(node.focusable(), stop, "{id} wide={wide}");
        }
    }
}
