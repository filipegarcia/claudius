//! The HTML preview's native layout (U08g) and inline SVG (U08h),
//! headless: an inline-styled mockup lays out as the browser lays it out
//! (flex rows, gaps, padding, borders, widths), the font changes what
//! text measures, an inline SVG draws as an image of its size (capped to
//! the canvas), a hostile SVG draws without what it may not do, and the
//! images leave the atlas when the preview changes. macOS (CoreText).
//!
//! The boxes are found by their walk index (`ask-preview-box-N`, depth
//! first, as `preview_layout::BoxNode::walk` visits them).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use claudius_prompts::preview_layout::Node;
use claudius_prompts::preview_svg;
use claudius_prompts::target::samples;
use claudius_prompts::view::AskView;
use claudius_prompts::{ChatPrompts, FixturePrompts, PromptTarget};
use gpui::{
    Bounds, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement, Modifiers,
    ParentElement as _, Pixels, Render, Styled as _, TestAppContext, TestDispatcher,
    VisualTestContext, Window, div, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

struct Host {
    prompts: ChatPrompts,
    focus: FocusHandle,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .flex()
            .flex_col()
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

/// The live ask with one option per preview (the first focused).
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
    let (host, cx) = app.add_window_view(|window, cx| {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Host {
            prompts: ChatPrompts::new(target, ThemeName::Light, cx),
            focus,
        }
    });
    cx.simulate_resize(size(px(1280.), px(900.)));
    settle(cx);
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

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn close(a: Pixels, b: Pixels) -> bool {
    (a - b).abs() < px(0.51)
}

#[track_caller]
fn assert_px(got: Pixels, want: f32) {
    assert!(close(got, px(want)), "{got:?} != {want}");
}

#[test]
fn a_flex_row_lays_out_side_by_side_with_gap_padding_and_border() {
    let mut app = app();
    let (_view, cx) = open(&mut app, &[samples::PREVIEW_CARDS]);
    let canvas = bounds(cx, "ask-preview-html");
    // Box 0 is the row; 1 and 5 the cards; 2 / 6 their swatches, 3 / 7
    // their titles, 4 / 8 their meta lines.
    let row = bounds(cx, "ask-preview-box-0");
    let (c1, c2) = (
        bounds(cx, "ask-preview-box-1"),
        bounds(cx, "ask-preview-box-5"),
    );
    // The row sits inside the canvas's 1 px border and 12 px padding.
    assert_px(row.origin.x - canvas.origin.x, 13.);
    assert_px(row.origin.y - canvas.origin.y, 13.);
    // Side by side, 120 px wide (border-box, as preflight), 8 px apart.
    assert_px(c1.size.width, 120.);
    assert_px(c2.size.width, 120.);
    assert!(close(c1.origin.y, c2.origin.y), "{c1:?} {c2:?}");
    assert_px(c2.origin.x - (c1.origin.x + c1.size.width), 8.);
    assert!(close(c1.size.height, c2.size.height));
    // Inside a card: 1 px border + 8 px padding; the swatch fills the
    // content width and is 48 px tall; the title is 6 px below it.
    let swatch = bounds(cx, "ask-preview-box-2");
    assert_px(swatch.origin.x - c1.origin.x, 9.);
    assert_px(swatch.origin.y - c1.origin.y, 9.);
    assert_px(swatch.size.width, 120. - 18.);
    assert_px(swatch.size.height, 48.);
    let title = bounds(cx, "ask-preview-box-3");
    assert_px(title.origin.y - (swatch.origin.y + swatch.size.height), 6.);
    let meta = bounds(cx, "ask-preview-box-4");
    assert!(close(meta.origin.y, title.origin.y + title.size.height));
    // The card ends 8 px + 1 px under its last line.
    assert_px(
        c1.origin.y + c1.size.height - (meta.origin.y + meta.size.height),
        9.,
    );
    // A 12 px line on the canvas's 20/14 line height.
    assert_px(meta.size.height, 12. * 20. / 14.);
    // The row is as tall as its cards, and the canvas wraps it.
    assert!(close(row.size.height, c1.size.height));
    assert_px(
        canvas.origin.y + canvas.size.height - (row.origin.y + row.size.height),
        13.,
    );
}

#[test]
fn the_font_weight_and_size_change_what_text_measures() {
    let mut app = app();
    let (_view, cx) = open(
        &mut app,
        &["<div style=\"display:flex;align-items:flex-start\">\
           <span style=\"font-weight:700\">MMMMMMMM</span>\
           <span style=\"font-weight:400\">MMMMMMMM</span>\
           <span style=\"font-size:28px\">MMMMMMMM</span>\
           <span style=\"font-family:monospace\">iiiiiiii</span>\
           <span style=\"font-family:sans-serif\">iiiiiiii</span></div>"],
    );
    let bold = bounds(cx, "ask-preview-box-1").size;
    let regular = bounds(cx, "ask-preview-box-2").size;
    let big = bounds(cx, "ask-preview-box-3").size;
    let mono = bounds(cx, "ask-preview-box-4").size;
    let sans = bounds(cx, "ask-preview-box-5").size;
    assert!(bold.width > regular.width, "{bold:?} vs {regular:?}");
    // Twice the font size, twice the width (and a taller line).
    let ratio = big.width / regular.width;
    assert!((ratio - 2.0).abs() < 0.05, "{ratio}");
    assert!(big.height > regular.height);
    // Monospace `i`s are as wide as any glyph; proportional ones are thin.
    assert!(mono.width > sans.width * 1.5, "{mono:?} vs {sans:?}");
}

#[test]
fn flex_direction_wrap_justify_and_widths() {
    let mut app = app();
    let (_view, cx) = open(
        &mut app,
        &[
            "<div style=\"display:flex;flex-direction:column;gap:10px;width:300px\">\
             <div style=\"height:20px\"></div><div style=\"height:30px;width:50%\"></div></div>\
           <div style=\"display:flex;justify-content:space-between;width:300px;margin-top:5px\">\
             <div style=\"width:40px;height:10px\"></div><div style=\"width:60px;height:10px\"></div></div>\
           <div style=\"display:flex;flex-wrap:wrap;gap:4px 6px;width:100px;margin-top:5px\">\
             <div style=\"width:60px;height:10px\"></div><div style=\"width:60px;height:10px\"></div></div>\
           <div style=\"display:flex;width:200px;margin-top:5px\">\
             <div style=\"flex:1;height:10px\"></div><div style=\"flex:3;height:10px\"></div></div>\
           <div style=\"max-width:80px;padding:0 10px;margin:5px auto 0\">x</div>",
        ],
    );
    // Column: stacked with the gap; 50% of the 300 px column.
    let (a, b) = (
        bounds(cx, "ask-preview-box-1"),
        bounds(cx, "ask-preview-box-2"),
    );
    assert_px(b.origin.y - (a.origin.y + a.size.height), 10.);
    assert_px(a.size.width, 300.);
    assert_px(b.size.width, 150.);
    // space-between: the second item ends at the row's right edge.
    let row = bounds(cx, "ask-preview-box-3");
    let last = bounds(cx, "ask-preview-box-5");
    assert_px(row.size.width, 300.);
    assert_px(
        last.origin.x + last.size.width,
        f32::from(row.origin.x + row.size.width),
    );
    // Wrap: two 60 px items don't fit in 100 px, so the second wraps 4 px
    // below the first.
    let (w1, w2) = (
        bounds(cx, "ask-preview-box-7"),
        bounds(cx, "ask-preview-box-8"),
    );
    assert!(close(w1.origin.x, w2.origin.x));
    assert_px(w2.origin.y - (w1.origin.y + w1.size.height), 4.);
    // flex: 1 / 3 split 200 px 50 / 150.
    assert_px(bounds(cx, "ask-preview-box-10").size.width, 50.);
    assert_px(bounds(cx, "ask-preview-box-11").size.width, 150.);
    // max-width with auto margins: centered in the canvas's content box.
    let canvas = bounds(cx, "ask-preview-html");
    let centered = bounds(cx, "ask-preview-box-12");
    assert_px(centered.size.width, 80.);
    let left = centered.origin.x - (canvas.origin.x + px(13.));
    let right =
        (canvas.origin.x + canvas.size.width - px(13.)) - (centered.origin.x + centered.size.width);
    assert!(close(left, right), "{left:?} vs {right:?}");
}

#[test]
fn an_inline_chip_sits_in_its_line() {
    let mut app = app();
    let (_view, cx) = open(
        &mut app,
        &[
            "<p>Status: <span style=\"background:#dcfce7;color:#166534;padding:2px 8px;border-radius:9999px\">Active</span> since May</p>",
        ],
    );
    let p = bounds(cx, "ask-preview-box-0");
    let chip = bounds(cx, "ask-preview-box-1");
    assert!(chip.origin.x > p.origin.x + px(20.), "{chip:?} in {p:?}");
    assert!(chip.origin.y >= p.origin.y && chip.origin.y < p.origin.y + px(10.));
    // Its padding: 8 px each side of the word, 2 px over and under.
    assert!(chip.size.width > px(16.) && chip.size.height > px(16.));
    assert!(p.size.height < px(40.), "one line: {p:?}");
}

#[test]
fn an_inline_svg_draws_as_an_image_of_its_size() {
    let mut app = app();
    let (view, cx) = open(
        &mut app,
        &[
            "<svg width=\"200\" height=\"100\" viewBox=\"0 0 20 10\"><rect width=\"20\" height=\"10\" fill=\"#2563eb\"/></svg>\
           <svg viewBox=\"0 0 40 10\"><rect width=\"40\" height=\"10\"/></svg>\
           <svg width=\"4000\" height=\"1000\"><rect width=\"9\" height=\"9\"/></svg>\
           <svg><circle r=\"4\"/></svg>",
        ],
    );
    let canvas = bounds(cx, "ask-preview-html");
    let content_w = canvas.size.width - px(26.);
    let fixed = bounds(cx, "ask-preview-svg-0");
    assert_px(fixed.size.width, 200.);
    assert_px(fixed.size.height, 100.);
    // A viewBox alone fills the line, keeping its ratio.
    let fill = bounds(cx, "ask-preview-svg-1");
    assert!(close(fill.size.width, content_w), "{fill:?}");
    assert!(close(fill.size.height, content_w / 4.), "{fill:?}");
    // Wider than the canvas: capped to it, the ratio kept.
    let wide = bounds(cx, "ask-preview-svg-2");
    assert!(close(wide.size.width, content_w), "{wide:?}");
    assert!(close(wide.size.height, content_w / 4.), "{wide:?}");
    // No size at all: the browser's 300 x 150.
    let default = bounds(cx, "ask-preview-svg-3");
    assert_px(default.size.width, 300.);
    assert_px(default.size.height, 150.);
    // Each one rasterized at its box times the window's scale.
    let scale = cx.update(|window, _| window.scale_factor());
    let images = cx.read(|cx| view.read(cx).html_preview().unwrap().svg_images().to_vec());
    assert_eq!(images.len(), 4);
    let first = images[0].as_ref().expect("drawn");
    let s = first.size(0);
    assert_eq!(
        (s.width.0, s.height.0),
        ((200. * scale) as i32, (100. * scale) as i32)
    );
    let biggest = images[2].as_ref().expect("drawn").size(0);
    assert!(biggest.width.0 <= preview_svg::MAX_RASTER as i32);
}

#[test]
fn a_hostile_svg_draws_without_the_forbidden_parts() {
    let calls = preview_svg::resolver_calls();
    let hostile = "<svg width=\"120\" height=\"60\" onload=\"alert(1)\" viewBox=\"0 0 120 60\">\
        <image href=\"file:///etc/passwd\" width=\"120\" height=\"60\"/>\
        <image xlink:href=\"https://evil.example/pixel.png\" width=\"9\" height=\"9\"/>\
        <foreignObject width=\"120\" height=\"60\"><div>SECRET html</div></foreignObject>\
        <script>alert(document.cookie)</script>\
        <style>@import url(https://evil.example/x.css);</style>\
        <filter id=\"f\"><feImage href=\"/etc/hosts\"/></filter>\
        <use href=\"https://evil.example/sprite.svg#icon\"/>\
        <a href=\"javascript:alert(2)\"><rect id=\"r\" width=\"60\" height=\"60\" fill=\"url(https://evil.example/p#g)\" style=\"stroke:url(file:///x#y)\" onclick=\"alert(3)\"/></a>\
        <use href=\"#r\" x=\"60\"/></svg>";
    let mut app = app();
    let (view, cx) = open(&mut app, &[hostile]);
    let svg = bounds(cx, "ask-preview-svg-0");
    assert_px(svg.size.width, 120.);
    assert_px(svg.size.height, 60.);
    let (text, doc) = cx.read(|cx| {
        let p = view.read(cx).html_preview().unwrap();
        let mut doc = String::new();
        p.tree().walk(&mut |n| {
            if let Node::Svg(s) = n {
                doc = s.doc.clone();
            }
        });
        (p.text(), doc)
    });
    assert!(!text.contains("SECRET"), "{text:?}");
    for gone in [
        "<image",
        "foreignObject",
        "script",
        "style>",
        "filter",
        "feImage",
        "onload",
        "onclick",
        "javascript",
        "evil.example",
        "file:",
        "/etc/",
    ] {
        assert!(!doc.contains(gone), "{gone:?} in {doc}");
    }
    // What may draw still does: the rect and its local copy.
    assert!(
        doc.contains("<rect id=\"r\"") && doc.contains("xlink:href=\"#r\""),
        "{doc}"
    );
    // usvg never even asked to resolve an href while drawing it.
    assert_eq!(preview_svg::resolver_calls(), calls);
    let drawn = cx.read(|cx| view.read(cx).html_preview().unwrap().svg_images()[0].is_some());
    assert!(drawn);
}

#[test]
fn a_block_link_opens_outside_the_app_and_others_dont() {
    let mut app = app();
    let (_view, cx) = open(
        &mut app,
        &[
            "<a href=\"https://example.com/card\"><div style=\"padding:20px;border:1px solid #ccc\">Card</div></a>\
           <div style=\"padding:20px\">Not a link</div>",
        ],
    );
    let plain = bounds(cx, "ask-preview-box-2");
    cx.simulate_click(plain.center(), Modifiers::none());
    settle(cx);
    assert_eq!(cx.opened_url(), None);
    let card = bounds(cx, "ask-preview-box-0");
    cx.simulate_click(card.center(), Modifiers::none());
    settle(cx);
    assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/card"));
}

#[test]
fn a_changed_preview_frees_its_images() {
    let mut app = app();
    let (view, cx) = open(
        &mut app,
        &[
            "<svg width=\"40\" height=\"20\"><rect width=\"40\" height=\"20\" fill=\"red\"/></svg>",
            "<p>No image here</p>",
        ],
    );
    let first = cx
        .read(|cx| view.read(cx).html_preview().unwrap().svg_images()[0].clone())
        .expect("drawn");
    assert!(cx.update(|window, _| window.has_image_atlas_entry(&first)));
    // Another option's preview: the SVG leaves the atlas.
    let b = bounds(cx, "ask-option-1");
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    settle(cx);
    assert!(
        cx.read(|cx| view.read(cx).html_preview().unwrap().text())
            .contains("No image here")
    );
    assert!(!cx.update(|window, _| window.has_image_atlas_entry(&first)));
}

/// The text the preview's text views (islands) render.
fn island_texts(view: &Entity<AskView>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.read(|cx| {
        view.read(cx)
            .html_preview()
            .unwrap()
            .islands()
            .iter()
            .map(|s| s.read(cx).rendered_text().as_str().to_owned())
            .collect()
    })
}

#[test]
fn a_reused_text_view_shows_the_new_preview() {
    let mut app = app();
    let (view, cx) = open(
        &mut app,
        &[
            "<pre>first block</pre>",
            "<pre>second block</pre><p>between</p><pre>third block</pre>",
        ],
    );
    let texts = island_texts(&view, cx);
    assert_eq!(texts.len(), 1);
    assert!(texts[0].contains("first block"), "{texts:?}");
    let first = cx.read(|cx| view.read(cx).html_preview().unwrap().islands()[0].entity_id());
    let b = bounds(cx, "ask-option-1");
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    settle(cx);
    let texts = island_texts(&view, cx);
    assert_eq!(texts.len(), 2, "{texts:?}");
    assert!(texts[0].contains("second block"), "{texts:?}");
    assert!(texts[1].contains("third block"), "{texts:?}");
    let again = cx.read(|cx| view.read(cx).html_preview().unwrap().islands()[0].entity_id());
    assert_eq!(again, first, "the first text view is reused");
}
