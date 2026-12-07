//! List markers in the preview (U08q), headless: each `list-style-type`
//! draws its marker (CSS Lists 3 §3, CSS Counter Styles 3 §6) where
//! Chromium puts it: an outside counter's text ending at the item's
//! content edge on its first baseline, a symbol `ascent·2/3 + 8` px left
//! of it, an inside marker starting the line; `none` draws nothing.
//! macOS (CoreText).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use claudius_prompts::view::AskView;
use claudius_prompts::view::preview::DrawnText;
use claudius_prompts::{ChatPrompts, FixturePrompts, PromptTarget};
use gpui::{
    AppContext as _, Bounds, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Pixels, Render, Styled as _, TestAppContext, TestDispatcher,
    VisualTestContext, Window, div, px, size,
};
use gpui_apple::AppleTextSystem;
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

fn ask(preview: &str) -> Value {
    json!({
        "type": "ask_user_question",
        "requestId": "a1",
        "toolUseId": "toolu_a1",
        "questions": [{
            "question": "Which?",
            "header": "Pick",
            "options": [
                { "label": "A", "description": "", "preview": preview },
                { "label": "B", "description": "", "preview": "<p>other</p>" }
            ],
            "multiSelect": false
        }]
    })
}

fn open<'a>(
    app: &'a mut TestAppContext,
    preview: &str,
) -> (Entity<AskView>, &'a mut VisualTestContext) {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Light, cx);
    });
    let t = FixturePrompts::new("s1");
    t.event(ask(preview));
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

fn bounds(cx: &mut VisualTestContext, selector: String) -> Bounds<Pixels> {
    try_bounds(cx, &selector).unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn try_bounds(cx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
}

/// Every text gpui laid out in the preview.
fn texts(cx: &mut VisualTestContext, view: &Entity<AskView>) -> Vec<DrawnText> {
    cx.read(|cx| {
        view.read(cx)
            .html_preview()
            .map(|p| p.text_baselines())
            .unwrap_or_default()
    })
}

fn text<'a>(all: &'a [DrawnText], s: &str) -> &'a DrawnText {
    all.iter()
        .find(|t| t.text.trim_end() == s)
        .unwrap_or_else(|| panic!("{s:?} is laid out: {all:?}"))
}

/// Within half a pixel (the layout rounds positions to device pixels).
fn on(a: f32, b: f32, what: &str) {
    assert!((a - b).abs() <= 0.5, "{what}: {a} vs {b}");
}

/// The symbol markers drawn: their bounds.
fn symbols(cx: &mut VisualTestContext) -> Vec<Bounds<Pixels>> {
    (0..40)
        .filter_map(|i| try_bounds(cx, &format!("ask-preview-marker-{i}")))
        .collect()
}

/// The symbol marker on the line whose baseline is `y`.
fn symbol_at(all: &[Bounds<Pixels>], y: f32) -> Bounds<Pixels> {
    *all.iter()
        .find(|b| f32::from(b.origin.y) < y && f32::from(b.origin.y) >= y - 14.5)
        .unwrap_or_else(|| panic!("a symbol on the line at {y}: {all:?}"))
}

#[test]
fn each_list_style_type_draws_its_marker_in_place() {
    let html = concat!(
        r#"<ul style="list-style:disc;padding-left:40px"><li>disc</li></ul>"#,
        r#"<ul style="list-style:circle;padding-left:40px"><li>circle</li></ul>"#,
        r#"<ul style="list-style:square;padding-left:40px"><li>square</li></ul>"#,
        r#"<ol style="list-style:decimal;padding-left:40px" start="9"><li>nine</li><li>ten</li></ol>"#,
        r#"<ol style="list-style:lower-alpha;padding-left:40px"><li>alpha</li></ol>"#,
        r#"<ol style="list-style:upper-alpha;padding-left:40px" start="27"><li>double</li></ol>"#,
        r#"<ol style="list-style:lower-roman;padding-left:40px" start="4"><li>roman</li></ol>"#,
        r#"<ol style="list-style:upper-roman;padding-left:40px" reversed><li>two</li><li>one</li></ol>"#,
        r#"<ul style="list-style:none;padding-left:40px"><li>nothing</li></ul>"#,
        r#"<ol style="list-style:decimal inside"><li>inside</li></ol>"#,
        r#"<ul style="list-style:disc inside"><li>insidedisc</li></ul>"#,
    );
    let mut app = app();
    let (view, cx) = open(&mut app, html);
    let all = texts(cx, &view);
    let canvas = bounds(cx, "ask-preview-html".into());
    // The canvas's border and padding, then the lists' 40 px.
    let content = f32::from(canvas.origin.x) + 13.0;
    let item = content + 40.0;
    // Counters: the text (tabular digits) ends at the content edge, on the
    // item's first baseline.
    for (marker, label) in [
        ("9. ", "nine"),
        ("10. ", "ten"),
        ("a. ", "alpha"),
        ("AA. ", "double"),
        ("iv. ", "roman"),
        ("II. ", "two"),
        ("I. ", "one"),
    ] {
        let m = all
            .iter()
            .find(|t| t.text == marker)
            .unwrap_or_else(|| panic!("{marker:?} is drawn: {all:?}"));
        let t = text(&all, label);
        on(t.x, item, label);
        on(m.x + m.width, t.x, marker);
        on(m.first, t.first, marker);
    }
    // Symbols: Chromium's box for a 14 px Geist line (ascent 14): 16 px
    // left of the content edge, 7 px above the baseline, 5 px (a circle's
    // ring 6, half a pixel out).
    let shapes = symbols(cx);
    for (label, size, inset) in [
        ("disc", 5.0, 0.0),
        ("circle", 6.0, -0.5),
        ("square", 5.0, 0.0),
    ] {
        let t = text(&all, label);
        let s = symbol_at(&shapes, t.first);
        on(f32::from(s.origin.x), item - 16.0 + inset, label);
        on(f32::from(s.size.width), size, label);
        on(f32::from(s.size.height), size, label);
        on(f32::from(s.origin.y), t.first - 7.0 + inset, label);
    }
    // `none`: the item alone, no marker beside it.
    let t = text(&all, "nothing");
    on(t.x, item, "nothing");
    assert!(
        !shapes
            .iter()
            .any(|b| (f32::from(b.origin.y) - (t.first - 7.0)).abs() < 3.0),
        "{shapes:?}"
    );
    assert!(
        !all.iter()
            .any(|d| (d.first - t.first).abs() < 1.0 && d.x < t.x)
    );
    // Inside: the counter's text starts the line at the content edge; the
    // symbol's box (the bullet + 2 px, −1 px and 1em margins) before the
    // text.
    let t = text(&all, "1. inside");
    on(t.x, content, "inside");
    let word = text(&all, "insidedisc");
    let s = symbol_at(&shapes, word.first);
    on(f32::from(s.origin.x), content, "the inside disc");
    on(
        word.x,
        content + 5.0 + 1.0 + 14.0,
        "the text after the inside disc",
    );
    // Its box is an inline block the rounded ascent tall, on the baseline.
    on(
        f32::from(s.origin.y + s.size.height),
        word.first,
        "the inside disc's box",
    );
    on(f32::from(s.size.height), 14.0, "the inside disc's box");
}
