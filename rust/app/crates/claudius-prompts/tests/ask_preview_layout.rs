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

/// `got` is `want` to a hundredth of a pixel: for half-pixel layout, which
/// [`close`] can't tell apart.
#[track_caller]
fn assert_at(got: Pixels, want: f32) {
    assert!((got - px(want)).abs() < px(0.01), "{got:?} != {want}");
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
    // What may draw still does: the rect and its local copy, the filter
    // without its `feImage` (U08n: an empty filter, as Chromium's
    // unloaded image leaves it).
    assert!(
        doc.contains("<rect id=\"r\"") && doc.contains("xlink:href=\"#r\""),
        "{doc}"
    );
    assert!(doc.contains("<filter id=\"f\"></filter>"), "{doc}");
    // usvg never even asked to resolve an href while drawing it.
    assert_eq!(preview_svg::resolver_calls(), calls);
    let drawn = cx.read(|cx| view.read(cx).html_preview().unwrap().svg_images()[0].is_some());
    assert!(drawn);
}

/// An `<img>` whose source is an SVG data URL (U08o): drawn as an image
/// of the size Chromium gives it (the x-img-sizes scene), the hostile one
/// without its forbidden parts, and usvg never asked to resolve an href.
#[test]
fn an_svg_data_image_draws_at_its_size_and_never_resolves_an_href() {
    let calls = preview_svg::resolver_calls();
    let src = |svg: &str| {
        format!(
            "data:image/svg+xml,{}",
            svg.replace('#', "%23").replace('"', "%22")
        )
    };
    let own = src(
        "<svg xmlns='http://www.w3.org/2000/svg' width='40' height='20'><rect width='40' height='20' fill='#2563eb'/></svg>",
    );
    let hostile = src(
        "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' width='120' height='60' onload='alert(1)'>\
         <image href='file:///etc/hosts' width='120' height='60'/><image xlink:href='https://evil.example/p.png'/>\
         <foreignObject width='120' height='60'><div>SECRET</div></foreignObject><script>alert(2)</script>\
         <filter id='f'><feImage href='/etc/hosts'/></filter><rect id='r' width='60' height='60' filter='url(#f)'/>\
         <use href='#r' x='60'/></svg>",
    );
    let preview = format!(
        "<img src=\"{own}\" alt=\"own\"><img width=\"80\" src=\"{own}\"><img width=\"100\" height=\"100\" src=\"{own}\">\
         <img src=\"{hostile}\" alt=\"hostile\"><img src=\"data:image/svg+xml,<svg/>\" alt=\"broken\">"
    );
    let mut app = app();
    let (view, cx) = open(&mut app, &[&preview]);
    for (n, (w, h)) in [(40., 20.), (80., 40.), (100., 50.), (120., 60.)]
        .into_iter()
        .enumerate()
    {
        let sel: &'static str = [
            "ask-preview-svg-0",
            "ask-preview-svg-1",
            "ask-preview-svg-2",
            "ask-preview-svg-3",
        ][n];
        let b = bounds(cx, sel);
        assert_px(b.size.width, w);
        assert_px(b.size.height, h);
    }
    let (text, docs, drawn) = cx.read(|cx| {
        let p = view.read(cx).html_preview().unwrap();
        let mut docs = Vec::new();
        p.tree().walk(&mut |n| {
            if let Node::Svg(s) = n {
                docs.push(s.doc.clone());
            }
        });
        let drawn = p.svg_images().iter().filter(|i| i.is_some()).count();
        (p.text(), docs, drawn)
    });
    assert_eq!((docs.len(), drawn), (4, 4));
    // A namespace-less SVG doesn't load: its alt text, as Chromium.
    assert_eq!(text.trim(), "[broken]");
    for gone in [
        "<image",
        "foreignObject",
        "script",
        "SECRET",
        "feImage",
        "onload",
        "evil",
        "/etc/",
    ] {
        assert!(!docs[3].contains(gone), "{gone:?} in {}", docs[3]);
    }
    assert!(docs[3].contains("xlink:href=\"#r\""), "{}", docs[3]);
    assert!(
        docs[3].contains("<filter id=\"f\"></filter>"),
        "{}",
        docs[3]
    );
    assert_eq!(preview_svg::resolver_calls(), calls);
}

/// A styled table (U08m): cells side by side on shared columns, each row
/// as tall as its tallest cell, the padding and collapsed borders around
/// the text, an auto table as wide as its content and a `width:100%` one
/// as wide as the canvas, the columns sharing the extra width in
/// proportion to their content (Chromium's auto table layout).
#[test]
fn a_styled_table_lays_out_its_cells_with_padding_and_borders() {
    let mut app = app();
    let (_view, cx) = open(
        &mut app,
        &[
            "<table style=\"border:1px solid #ccc\"><thead><tr style=\"background:#f5f5f5\">\
               <th style=\"padding:6px 10px\">Name</th><th style=\"padding:6px 10px\">Cost</th></tr></thead>\
             <tbody><tr><td style=\"padding:6px 10px;border-top:1px solid #ddd\">Port the shell to native</td>\
               <td style=\"padding:6px 10px;border-top:1px solid #ddd;text-align:right\">$1.24<br>today</td></tr></tbody></table>\
             <table style=\"width:100%;margin-top:8px\"><tr><td>aaaa</td><td>aaaaaaaaaaaa</td></tr></table>",
        ],
    );
    let canvas = bounds(cx, "ask-preview-html");
    let t0 = bounds(cx, "ask-preview-table-0");
    let (h1, h2, d1, d2) = (
        bounds(cx, "ask-preview-cell-0"),
        bounds(cx, "ask-preview-cell-1"),
        bounds(cx, "ask-preview-cell-2"),
        bounds(cx, "ask-preview-cell-3"),
    );
    // The columns line up across rows; a row's cells share its height.
    assert!(close(h1.origin.x, d1.origin.x) && close(h2.origin.x, d2.origin.x));
    assert!(close(h1.size.width, d1.size.width), "{h1:?} {d1:?}");
    assert!(close(h1.size.height, h2.size.height));
    assert!(close(d1.size.height, d2.size.height));
    // Side by side, filling the table but for the outer halves of its
    // 1 px lines (U08k12; Chromium: the table 222.06 px wide at 33, the
    // cells 164.33 + 56.73 from 33.5).
    assert!(close(h2.origin.x, h1.origin.x + h1.size.width));
    assert_at(h1.origin.x - t0.origin.x, 0.5);
    assert_at(h1.origin.y - t0.origin.y, 0.5);
    assert_at(t0.size.width - (h1.size.width + h2.size.width), 1.);
    // An auto table is as wide as its content, not the canvas.
    assert!(
        t0.size.width < canvas.size.width - px(100.),
        "{t0:?} in {canvas:?}"
    );
    // Each cell lays out with half of each collapsed line around it
    // (U08k12, Blink's `GetCellBorders`): the head row is 20 + 12 padding
    // + half the table's 1 px top + half the 1 px line it shares with the
    // body row (the body cells' `border-top`); the body row two lines
    // (`<br>`) + 12 + the other half of that line + half the table's
    // bottom. Chromium: 33 and 53, the table 87.
    assert_at(h1.size.height, 20. + 12. + 0.5 + 0.5);
    assert_at(d1.size.height, 40. + 12. + 0.5 + 0.5);
    assert_at(t0.size.height, 87.);
    // The edges come from several boxes (the table's #ccc, the body
    // cells' #ddd) and draw as one layer over the whole table, from its
    // grid, as Chromium paints them (U08k8; the pixels are
    // ask_preview_borders.rs's).
    let layer = bounds(cx, "ask-preview-table-0-borders");
    assert!(close(layer.origin.x, t0.origin.x) && close(layer.origin.y, t0.origin.y));
    assert!(close(layer.size.width, t0.size.width) && close(layer.size.height, t0.size.height));
    // The text sits inside the padding and the half border: the first
    // cell's paragraph starts 0.5 px (half the table's line) + 10 px
    // (padding) in, 0.5 + 6 down (Chromium: 44, 40 from 33.5, 33.5).
    let name = bounds(cx, "ask-preview-para-0");
    assert_at(name.origin.x - h1.origin.x, 10.5);
    assert_at(name.origin.y - h1.origin.y, 6.5);
    // `vertical-align: middle` (the UA's on rows, inherited by cells): the
    // one-line cell's text centres beside the two-line one, half the line
    // above + 6 px padding + half the 20 px it's short (Chromium: 83,
    // from 66.5).
    let port = bounds(cx, "ask-preview-para-2");
    assert_at(port.origin.y - d1.origin.y, 0.5 + 6. + 10.);
    // The full-width table spans the canvas's content box, its columns
    // in proportion to their content (4 : 12).
    let t1 = bounds(cx, "ask-preview-table-1");
    assert_px(t1.size.width, f32::from(canvas.size.width) - 26.);
    let (a, b) = (
        bounds(cx, "ask-preview-cell-4"),
        bounds(cx, "ask-preview-cell-5"),
    );
    let ratio = b.size.width / a.size.width;
    assert!((ratio - 3.0).abs() < 0.02, "{ratio}: {a:?} {b:?}");
    assert!(close(a.size.width + b.size.width, t1.size.width));
}

/// A selector built at run time (the debug selectors are `'static`).
fn nth(prefix: &str, k: usize) -> &'static str {
    Box::leak(format!("{prefix}-{k}").into_boxed_str())
}

/// Collapsed borders lay out as Chromium's half-borders (U08k12): each
/// cell box holds half the widest edge along each of its sides, the
/// table's box the outer halves of its outer lines (Blink's
/// `GetCellBorders` and `UpdateTableBorder`). Every number is Chromium's,
/// in px from the table's corner, for the same tables (`m01-2468`: 2, 4,
/// 6 and 8 px cells; `m04-odd`: 1 to 8 px, the boxes half a px off):
/// (cell x, cell y, cell height, content x, content y in the cell).
#[test]
fn collapsed_borders_lay_the_cells_out_on_half_lines() {
    const M01: [[f32; 5]; 4] = [
        [3., 2., 46., 16., 12.],
        [55.9375, 2., 46., 17., 12.],
        [3., 48., 48., 18., 14.],
        [55.9375, 48., 48., 19., 14.],
    ];
    const M04: [[f32; 5]; 9] = [
        [3.5, 2.5, 45., 15.5, 11.],
        [56.4375, 2.5, 45., 16.5, 12.5],
        [109.375, 2.5, 45., 17.5, 12.5],
        [3.5, 47.5, 47., 18.5, 13.5],
        [56.4375, 47.5, 47., 18.5, 13.5],
        [109.375, 47.5, 47., 17., 12.75],
        [3.5, 94.5, 48., 18., 14.25],
        [56.4375, 94.5, 48., 18., 14.],
        [109.375, 94.5, 48., 19., 14.],
    ];
    let cell = |w: &str| {
        format!("<td style=\"padding:10px 15px;border:{w}px solid #e11\"><div>ab</div></td>")
    };
    let row = |ws: &[&str]| {
        format!(
            "<tr>{}</tr>",
            ws.iter().map(|w| cell(w)).collect::<String>()
        )
    };
    let html = format!(
        "<table>{}{}</table><table style=\"margin-top:8px\">{}{}{}</table>",
        row(&["2", "4"]),
        row(&["6", "8"]),
        row(&["1", "3", "5"]),
        row(&["7", "2", "4"]),
        row(&["6", "3", "8"]),
    );
    let mut app = app();
    let (_view, cx) = open(&mut app, &[&html]);
    let mut k = 0;
    for (n, (want, height)) in [(&M01[..], 100.), (&M04[..], 146.5)]
        .into_iter()
        .enumerate()
    {
        let t = bounds(cx, nth("ask-preview-table", n));
        assert_at(t.size.height, height);
        for [x, y, h, ix, iy] in want.iter().copied() {
            let (c, div) = (
                bounds(cx, nth("ask-preview-cell", k)),
                bounds(cx, nth("ask-preview-box", k)),
            );
            let what = format!("table {n}, cell {k}: {c:?}, its content {div:?}");
            // The columns are whole px wide here, Chromium's up to 1/16 px
            // narrower (U08m): the cells after them as much further right.
            let off = c.origin.x - t.origin.x - px(x);
            assert!(off.abs() < px(0.13), "{what}: x off by {off:?}");
            assert!((c.origin.y - t.origin.y - px(y)).abs() < px(0.01), "{what}");
            assert!((c.size.height - px(h)).abs() < px(0.01), "{what}");
            assert!(
                (div.origin.x - c.origin.x - px(ix)).abs() < px(0.01),
                "{what}"
            );
            // `vertical-align: middle` centres in 1/64 px in Chromium, on
            // the device's px here (a quarter off where 20.5 px hold 20).
            let dy = div.origin.y - c.origin.y - px(iy);
            assert!(dy.abs() <= px(0.25), "{what}: y off by {dy:?}");
            k += 1;
        }
    }
}

/// At 1x a collapsed line of an odd width can't split in halves (U08k12):
/// the side after it (a cell's top and left, the table's bottom and right)
/// takes the extra px, where the layer's edge (centred on the line, snapped
/// half up) lies, so no content sits under it; the columns are measured
/// with the same split, so the text still fits on its line. Moving the
/// window to a 1x display lays the table out again.
#[test]
fn at_1x_an_odd_collapsed_line_gives_its_extra_px_to_the_side_after_it() {
    let mut app = app();
    let (_view, cx) = open(
        &mut app,
        &[
            "<table><tr><td style=\"padding:10px 15px;border:3px solid #e11\"><div>ab</div></td>\
             <td style=\"padding:10px 15px;border:1px solid #e11\"><div>ab</div></td></tr></table>\
             <table style=\"margin-top:8px\"><tr><td style=\"padding:10px 15px;border-left:2px solid #e11;\
             border-right:3px solid #e11\"><div>ab</div></td></tr></table>",
        ],
    );
    let (c0, d0) = (
        bounds(cx, "ask-preview-cell-0"),
        bounds(cx, "ask-preview-box-0"),
    );
    assert_at(d0.origin.x - c0.origin.x, 1.5 + 15.);
    // `ab` (15.94 px) + 30 + half of 2 + half of 3: 48.44, a 48.5 px column at 2x (U08k17).
    assert_at(bounds(cx, "ask-preview-cell-2").size.width, 48.5);
    cx.simulate_scale_factor_change(1.0);
    settle(cx);
    // At 1x its lines take 1 (after the 2 px line) and 1 (before the 3 px
    // one): measured again, a 48 px column.
    let (c2, d2) = (
        bounds(cx, "ask-preview-cell-2"),
        bounds(cx, "ask-preview-box-2"),
    );
    assert_at(c2.size.width, 48.);
    assert_at(d2.origin.x - c2.origin.x, 1. + 15.);
    assert_at(d2.size.height, 20.);
    let t = bounds(cx, "ask-preview-table-0");
    let (c0, c1) = (
        bounds(cx, "ask-preview-cell-0"),
        bounds(cx, "ask-preview-cell-1"),
    );
    let (d0, d1) = (
        bounds(cx, "ask-preview-box-0"),
        bounds(cx, "ask-preview-box-1"),
    );
    // The table holds 1 px of the 3 px left and top lines, 2 of the 3 px
    // bottom one (cell 0's), and the 1 px right line whole.
    assert_at(c0.origin.x - t.origin.x, 1.);
    assert_at(c0.origin.y - t.origin.y, 1.);
    assert_at(t.size.width - (c0.size.width + c1.size.width), 1. + 1.);
    // Cell 0: 2 px of its 3 px top and left lines, 1 of the 3 px line
    // after it and of its bottom one: 2 + 10 + 20 + 10 + 1.
    assert_at(c0.size.height, 43.);
    assert_at(t.size.height, 1. + 43. + 2.);
    assert_at(d0.origin.x - c0.origin.x, 2. + 15.);
    assert_at(d0.origin.y - c0.origin.y, 2. + 10.);
    // Cell 1: 2 px of the 3 px line before it, 1 of its 1 px top, none of
    // its right and bottom ones; centred in the 22 px left.
    assert_at(c1.origin.x - (c0.origin.x + c0.size.width), 0.);
    assert_at(d1.origin.x - c1.origin.x, 2. + 15.);
    assert_at(d1.origin.y - c1.origin.y, 1. + 10. + 1.);
    // One line each.
    assert_at(d0.size.height, 20.);
    assert_at(d1.size.height, 20.);
}

/// U08k17: fractional 1/64 px column measurements keep a `width: 100%`
/// table's column distribution accurate without 0.5 px whole-px-ceil drift,
/// align `colspan` cells and collapsed borders cleanly with their spanned
/// columns, and keep single-line fractional cells unwrapped at both 2x and 1x.
#[test]
fn fractional_table_columns_preserve_100pct_distribution_and_colspan_alignment() {
    let mut app = app();
    let (_view, cx) = open(
        &mut app,
        &[concat!(
            "<table style=\"width:100%\"><tr><td>aaaa</td><td>aaaaaaaaaaaa</td></tr></table>",
            "<table style=\"margin-top:8px;border:1px solid #c33\">",
            "<tr><td colspan=\"2\" style=\"padding:4px 8px;border:3px solid #c33\">span across two</td></tr>",
            "<tr><td style=\"padding:4px 8px;border:3px solid #c33\">auto width</td>",
            "<td style=\"padding:4px 8px;border:3px solid #c33\">shrinks to its text</td></tr>",
            "</table>",
        )],
    );
    // `width: 100%` table: 1 : 3 distribution within 0.5 px (1 device px at 2x).
    let t0 = bounds(cx, "ask-preview-table-0");
    let (c0, c1) = (
        bounds(cx, "ask-preview-cell-0"),
        bounds(cx, "ask-preview-cell-1"),
    );
    let expected_c0 = f32::from(t0.size.width) * 0.25;
    assert!(
        (f32::from(c0.size.width) - expected_c0).abs() <= 0.5,
        "c0={c0:?}, expected~{expected_c0} in t0={t0:?}"
    );
    assert!(close(c0.size.width + c1.size.width, t0.size.width));

    // Spanning cell aligns with the two columns underneath and neither
    // single-line cell wraps at 2x or 1x.
    for scale in [2.0_f32, 1.0_f32] {
        if (scale - 1.0).abs() < 0.01 {
            cx.simulate_scale_factor_change(1.0);
            settle(cx);
        }
        let t1 = bounds(cx, "ask-preview-table-1");
        let layer = bounds(cx, "ask-preview-table-1-borders");
        let span = bounds(cx, "ask-preview-cell-2");
        let left = bounds(cx, "ask-preview-cell-3");
        let right = bounds(cx, "ask-preview-cell-4");
        assert!(close(layer.origin.x, t1.origin.x) && close(layer.size.width, t1.size.width));
        assert!(close(span.origin.x, left.origin.x), "scale={scale}");
        assert!(
            close(
                span.origin.x + span.size.width,
                right.origin.x + right.size.width
            ),
            "scale={scale}: span={span:?}, right={right:?}"
        );
        assert!(
            close(left.origin.x + left.size.width, right.origin.x),
            "scale={scale}"
        );
        // Single-line cells: 20 px text + 8 px vertical padding + 3 px borders = 31 px.
        assert_at(left.size.height, 31.);
        assert_at(right.size.height, 31.);
    }
}

/// Lists (U08m): preflight's `ul` / `ol` have no bullets or indent, so the
/// items are blocks that honour their own padding, border and margins.
#[test]
fn a_list_lays_out_its_items_as_styled_blocks() {
    let mut app = app();
    let (view, cx) = open(
        &mut app,
        &[
            "<ul style=\"margin:0;padding:0\"><li style=\"padding:4px 8px;border-bottom:1px solid #eee\">One</li>\
             <li style=\"padding:4px 8px;margin-top:6px;background:#fef3c7\">Two</li></ul><ol><li>Three</li></ol>",
        ],
    );
    let canvas = bounds(cx, "ask-preview-html");
    let (ul, one, two, ol, three) = (
        bounds(cx, "ask-preview-box-0"),
        bounds(cx, "ask-preview-box-1"),
        bounds(cx, "ask-preview-box-2"),
        bounds(cx, "ask-preview-box-3"),
        bounds(cx, "ask-preview-box-4"),
    );
    // No indent: the items start at the canvas's content edge.
    assert_px(one.origin.x - canvas.origin.x, 13.);
    assert_px(three.origin.x - canvas.origin.x, 13.);
    assert!(close(one.size.width, ul.size.width));
    // Padding and border: 20 px line + 8 + 1.
    assert_px(one.size.height, 29.);
    assert_px(two.origin.y - (one.origin.y + one.size.height), 6.);
    assert!(close(ol.origin.y, two.origin.y + two.size.height));
    // No bullet or number in the text either.
    let text = cx.read(|cx| view.read(cx).html_preview().unwrap().text());
    assert_eq!(text, "One\nTwo\nThree");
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

/// `<pre>` is drawn natively (U08i: all of the preview's text selects as
/// one document): HTML's `white-space: pre`, so its spaces stay and its
/// lines don't wrap; the next preview replaces it.
#[test]
fn a_pre_keeps_its_spaces_on_unwrapped_lines() {
    let mut app = app();
    let long = "x".repeat(200);
    let first = format!("<pre>a    b\n{long}</pre><p>{long} {long}</p>");
    let (view, cx) = open(
        &mut app,
        &[
            first.as_str(),
            "<pre>second block</pre><p>between</p><pre>third block</pre>",
        ],
    );
    let text = cx.read(|cx| view.read(cx).html_preview().unwrap().text());
    assert!(text.starts_with("a    b\nxxx"), "{text:?}");
    // Two lines, however long the second; the paragraph after wraps.
    let (pre, p) = (
        bounds(cx, "ask-preview-para-0"),
        bounds(cx, "ask-preview-para-1"),
    );
    assert_px(pre.size.height, 40.);
    assert!(p.size.height > px(40.), "{p:?}");
    let b = bounds(cx, "ask-option-1");
    cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    settle(cx);
    let text = cx.read(|cx| view.read(cx).html_preview().unwrap().text());
    assert_eq!(text, "second block\nbetween\nthird block");
}

/// A line break ending a block opens no line (Chromium: `a<br>` is one
/// line, `<br><br>` two, a lone `<br>` one empty line; a `<pre>`'s closing
/// newline the same).
#[test]
fn a_break_ending_a_block_opens_no_line() {
    let mut app = app();
    let (_view, cx) = open(
        &mut app,
        &[
            "<p><br></p><p><br><br></p><p>a<br><br></p><p>a<br>b</p><p>a<br></p>\
             <pre>x\n</pre><pre>x\n\n</pre>",
        ],
    );
    const PARAS: [&str; 7] = [
        "ask-preview-para-0",
        "ask-preview-para-1",
        "ask-preview-para-2",
        "ask-preview-para-3",
        "ask-preview-para-4",
        "ask-preview-para-5",
        "ask-preview-para-6",
    ];
    let lines: Vec<f32> = PARAS
        .iter()
        .map(|p| f32::from(bounds(cx, p).size.height) / 20.)
        .collect();
    assert_eq!(lines, [1., 2., 2., 2., 1., 1., 2.]);
}

/// Italics (U08l) draw in the slanted faces, Chromium's synthetic oblique:
/// a glyph leans right by a quarter of its height about the baseline,
/// its advance (so the run's width) the upright one's.
#[test]
fn italic_text_draws_in_a_face_slanted_a_quarter_of_its_height() {
    use claudius_prompts::oblique;
    use gpui::{Font, FontFeatures, FontStyle, FontWeight, SharedString, TextRun, black};
    let mut app = app();
    let (view, cx) = open(&mut app, &["<p>H<i>H</i> <em>wide words</em></p>"]);
    assert!(cx.read(|cx| view.read(cx).html_preview().is_some()));
    let font = |family: &str, style| Font {
        family: SharedString::from(family.to_owned()),
        features: FontFeatures::default(),
        fallbacks: None,
        weight: FontWeight::NORMAL,
        style,
    };
    let it = font(oblique::SANS, FontStyle::Italic);
    let up = font(claudius_gpui_theme::fonts::SANS, FontStyle::Normal);
    cx.update(|window, _| {
        let ts = window.text_system();
        let (i, u) = (ts.resolve_font(&it), ts.resolve_font(&up));
        // The preview registered the slanted family (not a fallback).
        assert_eq!(
            ts.get_font_for_id(i).map(|f| f.family),
            Some(SharedString::from(oblique::SANS))
        );
        let size = px(100.);
        let (bi, bu) = (
            ts.typographic_bounds(i, size, 'H').unwrap(),
            ts.typographic_bounds(u, size, 'H').unwrap(),
        );
        // The same height and foot; the top a quarter of the height right.
        assert!(
            (bi.size.height - bu.size.height).abs() < px(0.01),
            "{bi:?} {bu:?}"
        );
        assert!(
            (bi.origin.x - bu.origin.x).abs() < px(0.11),
            "{bi:?} {bu:?}"
        );
        let lean = bi.size.width - bu.size.width;
        assert!(
            (lean - bu.size.height * oblique::SKEW).abs() < px(0.11),
            "{lean:?} for {:?}",
            bu.size.height
        );
        // Advances are the upright face's.
        assert_eq!(
            ts.advance(i, size, 'H').unwrap(),
            ts.advance(u, size, 'H').unwrap()
        );
        let run = |f: &Font| TextRun {
            len: "wide words".len(),
            font: f.clone(),
            color: black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let w = |f: &Font| {
            window
                .text_system()
                .shape_line("wide words".into(), px(14.), &[run(f)], None)
                .width
        };
        assert_eq!(w(&it), w(&up));
    });
}
