//! Baseline alignment in the preview (U08j), headless: the glyph baselines
//! gpui draws on, measured from the laid-out text. Flex items under
//! `align-items: baseline` share their first baseline (CSS Flexbox §8.3,
//! §9.4 step 8), words of different sizes in a line share the line's
//! (CSS 2.1 §10.8), and an inline block sits on its last line's baseline,
//! or its bottom margin edge when it has none or clips (CSS 2.1 §10.8.1).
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

fn bottom(b: Bounds<Pixels>) -> f32 {
    f32::from(b.origin.y + b.size.height)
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

/// The boxes drawn with `w` × `h` px.
fn box_sized(cx: &mut VisualTestContext, w: f32, h: f32) -> Bounds<Pixels> {
    (0..24)
        .filter_map(|i| try_bounds(cx, &format!("ask-preview-box-{i}")))
        .find(|b| {
            (f32::from(b.size.width) - w).abs() < 0.01
                && (f32::from(b.size.height) - h).abs() < 0.01
        })
        .unwrap_or_else(|| panic!("a {w}x{h} box is drawn"))
}

/// The narrowest `prefix-N` box drawn across `x`.
fn innermost(cx: &mut VisualTestContext, prefix: &str, x: f32) -> Bounds<Pixels> {
    (0..24)
        .filter_map(|i| try_bounds(cx, &format!("{prefix}-{i}")))
        .filter(|b| f32::from(b.origin.x) <= x && f32::from(b.origin.x + b.size.width) >= x)
        .min_by(|a, b| a.size.width.partial_cmp(&b.size.width).expect("finite"))
        .unwrap_or_else(|| panic!("a {prefix} across {x}"))
}

/// Within half a pixel (the layout rounds positions to device pixels).
fn on(a: f32, b: f32, what: &str) {
    assert!((a - b).abs() <= 0.5, "{what}: {a} vs {b}");
}

#[test]
fn flex_items_aligned_on_their_baselines_share_the_first_one() {
    // CSS Flexbox §8.3, §9.4 step 8: each item's first baseline on the
    // line's; an item without one (the green box) synthesizes it from its
    // border box's bottom (CSS Align 3 §9.1). The anonymous item ("beside")
    // is as wide as its text (§9.2: its max-content size), so the gap
    // follows it.
    let html = concat!(
        r#"<div style="display:flex;align-items:baseline;gap:8px"><span style="font-size:28px;font-weight:600">$40</span>"#,
        r#"<span style="color:#666">/ month</span><span style="padding:4px 8px;border:1px solid #d8d4cc;border-radius:6px;font-size:12px">billed yearly</span></div>"#,
        r#"<div style="display:flex;align-items:baseline;gap:6px;margin-top:8px"><div style="padding:8px;border:1px solid #ccc"><b>Card</b><br>two lines</div>"#,
        r#"<span>beside</span><div style="width:20px;height:20px;background:#3a7"></div><span style="font-size:11px;color:#666">small</span></div>"#,
    );
    let mut app = app();
    let (view, cx) = open(&mut app, html);
    let all = texts(cx, &view);
    let price = text(&all, "$40").first;
    on(text(&all, "/ month").first, price, "/ month");
    on(text(&all, "billed yearly").first, price, "billed yearly");
    let card = text(&all, "Card\ntwo lines");
    // The card's first line, not its last.
    assert!(card.last - card.first > 10.0, "{card:?}");
    let base = card.first;
    let beside = text(&all, "beside");
    on(beside.first, base, "beside");
    on(text(&all, "small").first, base, "small");
    on(
        bottom(box_sized(cx, 20.0, 20.0)),
        base,
        "the green box's bottom",
    );
    // `gap: 6px` after the card (its border box ends 6 px before "beside").
    let card_box = bounds(cx, "ask-preview-box-5".into());
    on(
        beside.x - f32::from(card_box.origin.x + card_box.size.width),
        6.0,
        "the gap after the card",
    );
    let green = box_sized(cx, 20.0, 20.0);
    let beside_box = innermost(cx, "ask-preview-para", beside.x + 1.0);
    on(
        f32::from(green.origin.x - (beside_box.origin.x + beside_box.size.width)),
        6.0,
        "the gap after beside",
    );
}

#[test]
fn words_of_different_sizes_share_their_line_baseline() {
    // CSS 2.1 §10.8.1: every inline box in a line box sits on the line's
    // baseline (`vertical-align: baseline`), whatever its font size.
    let html = concat!(
        r#"<p>Tags: <span style="font-size:22px">big</span> text <code>code</code> "#,
        r#"<span style="font-size:11px">tiny</span> <b>bold</b></p>"#,
        r#"<p>a <span style="font-size:8px">small</span> word</p>"#,
    );
    let mut app = app();
    let (view, cx) = open(&mut app, html);
    let all = texts(cx, &view);
    let base = text(&all, "Tags:").first;
    for w in ["big", "text", "code", "tiny", "bold"] {
        on(text(&all, w).first, base, w);
    }
    // The line box is the union of the inline boxes (§10.8.1): the 22 px
    // word's half-leading box sets its top, so the line is taller than the
    // 20 px strut.
    let p = bounds(cx, "ask-preview-para-0".into());
    assert!(f32::from(p.size.height) > 30.0, "{p:?}");
    // A smaller word's box lies inside the strut's: the line stays the
    // strut's 20 px, the word lowered onto its baseline.
    let small = text(&all, "small").first;
    on(small, text(&all, "a").first, "small");
    on(small, text(&all, "word").first, "word");
    let p = bounds(cx, "ask-preview-para-1".into());
    on(f32::from(p.size.height), 20.0, "the line's height");
}

#[test]
fn an_inline_block_sits_on_its_last_line_baseline() {
    // CSS 2.1 §10.8.1: an inline-block's baseline is its last line box's in
    // normal flow: the wrapped chip's last line, and the last block's last
    // line under its margin, padding and border.
    let html = concat!(
        r#"<p>before <span style="display:inline-block;padding:4px 8px;width:90px;background:#eef6ff">a chip that wraps onto lines</span> after</p>"#,
        r#"<p>left <span style="display:inline-block;padding-bottom:6px;border-bottom:2px solid #999"><span style="display:block">top</span>"#,
        r#"<span style="display:block;margin-bottom:5px">bottom</span></span> right</p>"#,
    );
    let mut app = app();
    let (view, cx) = open(&mut app, html);
    let all = texts(cx, &view);
    let chip = text(&all, "a chip that wraps onto lines");
    assert!(chip.last - chip.first > 30.0, "it wraps: {chip:?}");
    on(text(&all, "before").first, chip.last, "before");
    on(text(&all, "after").first, chip.last, "after");
    let base = text(&all, "bottom").last;
    on(text(&all, "left").first, base, "left");
    on(text(&all, "right").first, base, "right");
    assert!(text(&all, "top").first < base - 10.0);
}

#[test]
fn an_inline_block_without_a_line_or_clipping_sits_on_its_bottom_margin_edge() {
    // CSS 2.1 §10.8.1: an inline-block with no line box, or whose
    // `overflow` isn't `visible`, has its bottom margin edge as baseline;
    // so has a replaced element (the SVG).
    let html = concat!(
        r#"<p>x <span style="display:inline-block;width:10px;height:10px;margin-bottom:3px;background:#c33"></span> "#,
        r#"y <span style="display:inline-block;overflow:hidden;padding:4px;border:1px solid #999">clip</span> "#,
        r#"z <svg width="12" height="12" style="display:inline-block"><rect width="12" height="12"/></svg> w</p>"#,
    );
    let mut app = app();
    let (view, cx) = open(&mut app, html);
    let all = texts(cx, &view);
    let base = text(&all, "x").first;
    for w in ["y", "z", "w"] {
        on(text(&all, w).first, base, w);
    }
    on(
        bottom(box_sized(cx, 10.0, 10.0)) + 3.0,
        base,
        "the empty box's margin edge",
    );
    let clip = text(&all, "clip");
    // Its own text sits above: the box's bottom border edge is on the line.
    let clip_box = innermost(cx, "ask-preview-box", clip.x + 1.0);
    on(bottom(clip_box), base, "the clipping box's bottom");
    assert!(clip.first < base - 4.0, "{clip:?}");
    on(
        bottom(bounds(cx, "ask-preview-svg-0".into())),
        base,
        "the SVG's bottom",
    );
}

#[test]
fn an_inline_flex_box_sits_on_its_first_baseline() {
    // CSS Align 3 §9.1: a flex container's baseline is its first item's
    // (an inline-flex box's in a line, unlike an inline-block's last).
    let html = concat!(
        r#"<p>a <span style="display:inline-flex;flex-direction:column;padding:2px;border:1px solid #999">"#,
        r#"<span style="color:#111">first</span><span style="color:#111">second</span></span> b</p>"#,
    );
    let mut app = app();
    let (view, cx) = open(&mut app, html);
    let all = texts(cx, &view);
    let base = text(&all, "first").first;
    on(text(&all, "a").first, base, "a");
    on(text(&all, "b").first, base, "b");
    assert!(text(&all, "second").first > base + 10.0);
}

#[test]
fn ninety_px_inline_block_chip_wraps_onto_same_line_as_chromium() {
    // U08v: a 90 px inline-block chip (74 px content width with 8 px
    // horizontal padding) must let the trailing space after "onto" hang
    // (CSS Text 3 §4.1.3), keeping "wraps onto" together on line 2 just
    // like Chromium instead of wrapping "wraps" alone.
    let html = r#"<p style="margin-top:8px"><span style="display:inline-block;padding:4px 8px;background:#eef6ff;border-radius:4px;width:90px">a chip that wraps onto lines</span> after a two-line chip</p>"#;
    let mut app = app();
    let (view, cx) = open(&mut app, html);
    let all = texts(cx, &view);
    let chip = text(&all, "a chip that wraps onto lines");
    let lines: Vec<&str> = chip.lines.iter().map(|s| s.trim_end()).collect();
    assert_eq!(lines, ["a chip that", "wraps onto", "lines"], "{chip:?}");
    let chip_box = innermost(cx, "ask-preview-box", chip.x + 1.0);
    on(
        f32::from(chip_box.size.width),
        90.0,
        "the chip's border box width",
    );
    on(
        text(&all, "after").first,
        chip.last,
        "after sits on last baseline",
    );
}
