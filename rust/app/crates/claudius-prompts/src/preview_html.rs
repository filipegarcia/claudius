//! The AskUserQuestion HTML preview (U08b), made safe to draw natively.
//!
//! `PreviewPane` (AskUserQuestionPrompt.tsx:752) sets the model's HTML as
//! the `innerHTML` of a light box (`dangerouslySetInnerHTML`): no iframe, no
//! `<script>` ever runs, the app's CSS styles it. The CLI asks the model for
//! "a self-contained HTML fragment (no <html>/<body> wrapper, no <script> or
//! <style> tags, use inline style attributes instead)" and rejects a preview
//! that breaks the tag rules, so what arrives is mockups, tables and code.
//!
//! The native card draws it with the rich text view (gpui-component's
//! `TextView`, simple HTML) rather than a WebView: no script engine at all,
//! no process, nothing covering the popovers. [`sanitize`] is the one pass in
//! between. It parses `raw` the way `innerHTML` on a `<div>` does (html5ever,
//! the parser the text view itself uses, so both see the same tree) and
//! writes it back with only what an offline, script-free render shows:
//!
//! - Elements the text view draws are kept (blocks, headings, lists, tables,
//!   `<pre>`, the inline marks, `<br>`); layout containers (`<section>`,
//!   `<form>`, …) become `<div>`; other elements are unwrapped to their
//!   content, as a browser draws an unknown inline element.
//! - Never drawn, content and all: `<script>`, `<style>`, `<template>`,
//!   embeds and frames, media, `<head>`-only elements, comments, anything
//!   `hidden` or `display: none`.
//! - Attributes are an allowlist: no `on*` handler, `id`, `class` or
//!   `style` survives, except the sizes and colors the text view reads.
//! - Links keep only an absolute http, https or mailto URL ([`safe_link`]);
//!   any other `<a>` is plain text. The card opens a kept link outside the
//!   app, so a preview never navigates it.
//! - Images keep only a `data:image/…` source ([`safe_image`]): the preview
//!   fetches nothing. Another image shows its alt text, as a browser does
//!   for an image that didn't load.
//! - Form controls become text: a field or button is an inline code span
//!   with its value, placeholder or label, a checkbox / radio a glyph, a
//!   `<select>` its chosen option. An `<svg>` becomes a note.
//! - `<details>` without `open` shows only its summary; `<caption>`,
//!   `<dt>` / `<dd>` and `<q>` get the shape a browser gives them.
//! - Elements nested past [`MAX_DEPTH`] keep only their text.
//!
//! What the text view can't draw degrades: inline `style=` layout (flex
//! rows, boxes, borders, backgrounds, colors, font sizes) is dropped, so a
//! layout mockup reads as its text in source order; `<hr>` draws nothing.

use std::fmt::Write as _;

use html5ever::tendril::TendrilSink as _;
use html5ever::{Attribute, ParseOpts, QualName, local_name, namespace_url, ns, parse_fragment};
use markup5ever_rcdom::{Handle, NodeData, RcDom};

/// The note an inline `<svg>` leaves.
pub const SVG_NOTE: &str = "(SVG graphic not shown)";

/// Elements nested deeper than this keep only their text. The walk below
/// and the text view's own parse recurse once per level on the UI thread,
/// so a hostile nesting (tens of thousands of `<div>`s) must not reach them.
pub const MAX_DEPTH: usize = 128;

/// `raw` as the HTML the preview's text view draws (see the module doc).
pub fn sanitize(raw: &str) -> String {
    let context = QualName::new(None, ns!(html), local_name!("div"));
    let dom = parse_fragment(RcDom::default(), ParseOpts::default(), context, Vec::new()).one(raw);
    let mut out = String::new();
    // The fragment's nodes sit under the parser's `<html>` root.
    for root in dom.document.children.borrow().iter() {
        children(root, 0, &mut out);
    }
    out
}

/// A link the preview may open: the normalized URL when `href` is an
/// absolute `http:`, `https:` or `mailto:` URL (WHATWG parsing, so tabs,
/// line feeds and surrounding spaces don't hide a `javascript:`). A relative
/// link, a fragment and every other scheme are `None`.
pub fn safe_link(href: &str) -> Option<String> {
    let url = url::Url::parse(href).ok()?;
    matches!(url.scheme(), "http" | "https" | "mailto").then(|| url.to_string())
}

/// An image the preview may draw: a `data:image/…` URL, decoded in-process.
/// Anything else would be a fetch (or a file read), which a preview never
/// does.
pub fn safe_image(src: &str) -> bool {
    let src = src.trim_start();
    src.get(..11)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:image/"))
}

/// What becomes of an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// Kept under this name (`strike` is `s`, `kbd` is `code`, …).
    Keep(&'static str),
    /// Dropped with its content.
    Drop,
    /// Replaced by its content.
    Unwrap,
    /// Drawn its own way (links, images, controls, …).
    Special,
}

fn kind(local: &str) -> Kind {
    match local {
        "div" | "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "ul" | "ol" | "li" | "table"
        | "thead" | "tbody" | "tfoot" | "tr" | "th" | "td" | "pre" | "blockquote" | "em" | "i"
        | "strong" | "b" | "u" | "s" | "del" | "code" | "mark" | "br" => Kind::Keep(keep(local)),
        "section" | "article" | "header" | "footer" | "main" | "nav" | "aside" | "address"
        | "figure" | "figcaption" | "form" | "fieldset" | "legend" | "center" | "hgroup"
        | "search" | "dialog" => Kind::Keep("div"),
        "menu" | "dir" => Kind::Keep("ul"),
        "strike" => Kind::Keep("s"),
        "ins" => Kind::Keep("u"),
        "kbd" | "samp" | "tt" => Kind::Keep("code"),
        "var" | "cite" | "dfn" => Kind::Keep("i"),
        "script" | "style" | "template" | "noscript" | "noembed" | "noframes" | "iframe"
        | "frame" | "frameset" | "object" | "embed" | "applet" | "param" | "head" | "title"
        | "meta" | "link" | "base" | "basefont" | "canvas" | "audio" | "video" | "source"
        | "track" | "picture" | "map" | "area" | "datalist" | "option" | "optgroup"
        | "colgroup" | "col" | "progress" | "meter" | "hr" | "wbr" | "slot" | "xmp"
        | "plaintext" => Kind::Drop,
        "a" | "img" | "input" | "button" | "select" | "textarea" | "details" | "summary"
        | "caption" | "dt" | "dd" | "q" | "svg" => Kind::Special,
        _ => Kind::Unwrap,
    }
}

/// The tag a kept element is written with.
fn keep(local: &str) -> &'static str {
    const KEPT: [&str; 30] = [
        "div",
        "p",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "ul",
        "ol",
        "li",
        "table",
        "thead",
        "tbody",
        "tfoot",
        "tr",
        "th",
        "td",
        "pre",
        "blockquote",
        "em",
        "i",
        "strong",
        "b",
        "u",
        "s",
        "del",
        "code",
        "mark",
        "br",
    ];
    KEPT.into_iter().find(|k| *k == local).unwrap_or("div")
}

fn attr<'a>(attrs: &'a [Attribute], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|a| &*a.name.local == name && a.name.ns == ns!())
        .map(|a| &*a.value)
}

fn has_attr(attrs: &[Attribute], name: &str) -> bool {
    attr(attrs, name).is_some()
}

/// `hidden`, or an inline `display: none`: a browser draws nothing.
fn is_hidden(attrs: &[Attribute]) -> bool {
    if has_attr(attrs, "hidden") {
        return true;
    }
    attr(attrs, "style").is_some_and(|css| {
        css.split(';').any(|decl| {
            decl.split_once(':').is_some_and(|(k, v)| {
                k.trim().eq_ignore_ascii_case("display")
                    && v.trim()
                        .trim_end_matches("!important")
                        .trim()
                        .eq_ignore_ascii_case("none")
            })
        })
    })
}

fn escape_text(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
}

fn escape_attr(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
}

fn open(tag: &str, attrs: &[(&str, &str)], out: &mut String) {
    out.push('<');
    out.push_str(tag);
    for (k, v) in attrs {
        let _ = write!(out, " {k}=\"");
        escape_attr(v, out);
        out.push('"');
    }
    out.push('>');
}

fn close(tag: &str, out: &mut String) {
    let _ = write!(out, "</{tag}>");
}

/// The attributes a kept element carries: only what the text view reads.
fn kept_attrs<'a>(tag: &str, attrs: &'a [Attribute]) -> Vec<(&'static str, &'a str)> {
    let names: &[&'static str] = match tag {
        "td" | "th" => &["width", "style"],
        "mark" => &["color", "style"],
        _ => &[],
    };
    names
        .iter()
        .filter_map(|n| attr(attrs, n).map(|v| (*n, v)))
        .collect()
}

/// The text a browser shows under `node`, in order: its descendants' text,
/// not a hidden, never-drawn or foreign (SVG, MathML) one's. Iterative, so
/// any depth is fine.
fn visible_text(node: &Handle, out: &mut String) {
    let mut stack: Vec<Handle> = node.children.borrow().iter().rev().cloned().collect();
    while let Some(n) = stack.pop() {
        match &n.data {
            NodeData::Text { contents } => out.push_str(&contents.borrow()),
            NodeData::Element { name, attrs, .. }
                if name.ns == ns!(html)
                    && !is_hidden(&attrs.borrow())
                    && kind(&name.local) != Kind::Drop =>
            {
                stack.extend(n.children.borrow().iter().rev().cloned());
            }
            _ => {}
        }
    }
}

/// The text a control shows: [`visible_text`], spaces collapsed.
fn text_of(node: &Handle) -> String {
    let mut s = String::new();
    visible_text(node, &mut s);
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// An inline code span holding `text`: how a control reads in the preview.
fn chip(text: &str, out: &mut String) {
    out.push_str("<code>");
    escape_text(
        if text.is_empty() {
            "\u{a0}\u{a0}\u{a0}"
        } else {
            text
        },
        out,
    );
    out.push_str("</code>");
}

fn children(node: &Handle, depth: usize, out: &mut String) {
    for c in node.children.borrow().iter() {
        write_node(c, depth, out);
    }
}

fn write_node(node: &Handle, depth: usize, out: &mut String) {
    if depth >= MAX_DEPTH
        && let NodeData::Element { name, attrs, .. } = &node.data
    {
        // Too deep: the element's text, without its markup.
        if !is_hidden(&attrs.borrow()) && kind(&name.local) != Kind::Drop {
            let mut text = String::new();
            visible_text(node, &mut text);
            escape_text(&text, out);
        }
        return;
    }
    let (name, attrs) = match &node.data {
        NodeData::Text { contents } => return escape_text(&contents.borrow(), out),
        NodeData::Element { name, attrs, .. } => (name, attrs.borrow()),
        // Comments, processing instructions, doctypes.
        _ => return,
    };
    if is_hidden(&attrs) {
        return;
    }
    if name.ns != ns!(html) {
        // SVG and MathML: the tree under an `<svg>` is handled at its root
        // (a foreign `<a>` or `<script>` never gets here); MathML's text shows.
        return if &*name.local == "svg" {
            note(out)
        } else {
            children(node, depth + 1, out)
        };
    }
    let local = &*name.local;
    match kind(local) {
        Kind::Drop => {}
        Kind::Unwrap => children(node, depth + 1, out),
        Kind::Keep(tag) => {
            // A browser draws a table's caption above it; the text view
            // draws rows only.
            if tag == "table" {
                for c in node.children.borrow().iter() {
                    if is_element(c, "caption") {
                        out.push_str("<p><b>");
                        children(c, depth + 1, out);
                        out.push_str("</b></p>");
                    }
                }
            }
            let kept = kept_attrs(tag, &attrs);
            open(tag, &kept, out);
            if tag == "br" {
                return;
            }
            // The parser drops a `<pre>`'s first line feed; keep one that
            // was content.
            if tag == "pre"
                && let Some(first) = node.children.borrow().first()
                && let NodeData::Text { contents } = &first.data
                && contents.borrow().starts_with('\n')
            {
                out.push('\n');
            }
            children(node, depth + 1, out);
            close(tag, out);
        }
        Kind::Special => special(local, node, &attrs, depth, out),
    }
}

fn note(out: &mut String) {
    out.push_str("<em>");
    out.push_str(SVG_NOTE);
    out.push_str("</em>");
}

fn special(local: &str, node: &Handle, attrs: &[Attribute], depth: usize, out: &mut String) {
    let depth = depth + 1;
    match local {
        "a" => match attr(attrs, "href").and_then(safe_link) {
            Some(href) => {
                let mut kept = vec![("href", href.as_str())];
                if let Some(title) = attr(attrs, "title") {
                    kept.push(("title", title));
                }
                open("a", &kept, out);
                children(node, depth, out);
                close("a", out);
            }
            None => children(node, depth, out),
        },
        "img" => match attr(attrs, "src").filter(|s| safe_image(s)) {
            Some(src) => {
                let mut kept = vec![("src", src)];
                for n in ["alt", "title", "width", "height", "style"] {
                    if let Some(v) = attr(attrs, n) {
                        kept.push((n, v));
                    }
                }
                open("img", &kept, out);
            }
            None => {
                let alt = attr(attrs, "alt").map(str::trim).unwrap_or_default();
                if !alt.is_empty() {
                    escape_text(&format!("[{alt}]"), out);
                }
            }
        },
        "input" => {
            let ty = attr(attrs, "type")
                .map(|t| t.trim().to_ascii_lowercase())
                .unwrap_or_default();
            let checked = has_attr(attrs, "checked");
            let value = attr(attrs, "value").unwrap_or_default();
            match ty.as_str() {
                "hidden" => {}
                "checkbox" => out.push(if checked { '\u{2611}' } else { '\u{2610}' }),
                "radio" => out.push(if checked { '\u{25c9}' } else { '\u{25cb}' }),
                "submit" | "reset" | "button" => {
                    let fallback = match ty.as_str() {
                        "submit" => "Submit",
                        "reset" => "Reset",
                        _ => "",
                    };
                    chip(if value.is_empty() { fallback } else { value }, out);
                }
                _ => {
                    let shown = if value.is_empty() {
                        attr(attrs, "placeholder").unwrap_or_default()
                    } else {
                        value
                    };
                    chip(shown, out);
                }
            }
        }
        "button" => chip(&text_of(node), out),
        "textarea" => {
            let text = text_of(node);
            let shown = if text.is_empty() {
                attr(attrs, "placeholder").unwrap_or_default().to_owned()
            } else {
                text
            };
            chip(&shown, out);
        }
        "select" => {
            let mut options = Vec::new();
            collect_options(node, &mut options);
            let chosen = options
                .iter()
                .find(|(_, selected)| *selected)
                .or(options.first())
                .map(|(label, _)| label.as_str())
                .unwrap_or_default();
            chip(&format!("{chosen} \u{25be}"), out);
        }
        "details" => {
            let open_ = has_attr(attrs, "open");
            out.push_str("<div>");
            let kids = node.children.borrow();
            let summary = kids.iter().find(|c| is_element(c, "summary"));
            out.push_str("<p>");
            out.push(if open_ { '\u{25be}' } else { '\u{25b8}' });
            out.push(' ');
            match summary {
                Some(s) => children(s, depth, out),
                None => out.push_str("Details"),
            }
            out.push_str("</p>");
            if open_ {
                for c in kids.iter().filter(|c| !is_element(c, "summary")) {
                    write_node(c, depth, out);
                }
            }
            out.push_str("</div>");
        }
        // A summary outside its `<details>`: a plain block.
        "summary" => {
            out.push_str("<div>");
            children(node, depth, out);
            out.push_str("</div>");
        }
        // Moved above its table (the text view draws rows only).
        "caption" => {}
        "dt" => {
            out.push_str("<div><b>");
            children(node, depth, out);
            out.push_str("</b></div>");
        }
        "dd" => {
            out.push_str("<div>");
            children(node, depth, out);
            out.push_str("</div>");
        }
        "q" => {
            out.push('\u{201c}');
            children(node, depth, out);
            out.push('\u{201d}');
        }
        "svg" => note(out),
        _ => children(node, depth, out),
    }
}

fn is_element(node: &Handle, local: &str) -> bool {
    matches!(&node.data, NodeData::Element { name, .. } if name.ns == ns!(html) && &*name.local == local)
}

fn collect_options(node: &Handle, out: &mut Vec<(String, bool)>) {
    for c in node.children.borrow().iter() {
        if let NodeData::Element { name, attrs, .. } = &c.data {
            if name.ns != ns!(html) {
                continue;
            }
            match &*name.local {
                "option" => {
                    let attrs = attrs.borrow();
                    let text = text_of(c);
                    let label = if text.is_empty() {
                        attr(&attrs, "label").unwrap_or_default().to_owned()
                    } else {
                        text
                    };
                    out.push((label, has_attr(&attrs, "selected")));
                }
                "optgroup" => collect_options(c, out),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn same(raw: &str, want: &str) {
        assert_eq!(sanitize(raw), want, "{raw}");
    }

    #[test]
    fn what_the_text_view_draws_is_kept() {
        same(
            "<h3>Cards</h3><p>One <b>bold</b>, <i>it</i>, <code>x</code><br>next</p>",
            "<h3>Cards</h3><p>One <b>bold</b>, <i>it</i>, <code>x</code><br>next</p>",
        );
        same(
            "<table><thead><tr><th width=\"40%\">A</th></tr></thead><tbody><tr><td style=\"width:20px\" class=\"c\">1</td></tr></tbody></table>",
            "<table><thead><tr><th width=\"40%\">A</th></tr></thead><tbody><tr><td style=\"width:20px\">1</td></tr></tbody></table>",
        );
        same(
            "<pre><code class=\"language-rust\">fn x() {}\n</code></pre>",
            "<pre><code>fn x() {}\n</code></pre>",
        );
        same(
            "<ul><li>a</li></ul><ol><li>b</li></ol><blockquote>q</blockquote>",
            "<ul><li>a</li></ul><ol><li>b</li></ol><blockquote>q</blockquote>",
        );
        same(
            "<u>u</u><s>s</s><del>d</del><strong>st</strong><em>em</em><mark color=\"#fde68a\" id=\"m\">m</mark>",
            "<u>u</u><s>s</s><del>d</del><strong>st</strong><em>em</em><mark color=\"#fde68a\">m</mark>",
        );
        same(
            "<h1>1</h1><h2>2</h2><h4>4</h4><h5>5</h5><h6>6</h6><tfoot></tfoot>",
            "<h1>1</h1><h2>2</h2><h4>4</h4><h5>5</h5><h6>6</h6>",
        );
    }

    #[test]
    fn other_elements_are_renamed_or_unwrapped() {
        same(
            "<section><header>h</header><form><fieldset><legend>l</legend></fieldset></form></section>",
            "<div><div>h</div><div><div><div>l</div></div></div></div>",
        );
        same(
            "<menu><li>m</li></menu><strike>a</strike><ins>b</ins><kbd>c</kbd><samp>d</samp><var>e</var><cite>f</cite>",
            "<ul><li>m</li></ul><s>a</s><u>b</u><code>c</code><code>d</code><i>e</i><i>f</i>",
        );
        same(
            "<span style=\"color:red\">a</span><font color=red>b</font><my-card>c</my-card><small>d</small>",
            "abcd",
        );
    }

    #[test]
    fn scripts_styles_and_embeds_draw_nothing() {
        same("a<script>alert(1)</script>b", "ab");
        same("<style>p{color:red}</style><p>x</p>", "<p>x</p>");
        same(
            "<td><script>alert(1)</script>cell</td><span><style>x</style>s</span>",
            "cells",
        );
        same(
            "<template><p>t</p></template><noscript><p>n</p></noscript>",
            "",
        );
        same(
            "<iframe src=\"https://e.test\"></iframe><object data=\"x\">o</object><embed src=\"x\"><canvas>c</canvas><video src=\"v\">v</video><audio>a</audio>",
            "",
        );
        same(
            "<head><title>t</title><meta charset=utf-8><link rel=x><base href=/></head>",
            "",
        );
        same("a<!-- secret --><hr>b<wbr>c", "abc");
        same("<html><body><p>frag</p></body></html>", "<p>frag</p>");
    }

    #[test]
    fn handlers_ids_classes_and_styles_are_dropped() {
        same(
            "<div onclick=\"x()\" id=\"i\" class=\"c\" style=\"color:red\" data-x=\"1\">t</div>",
            "<div>t</div>",
        );
        same("<p onmouseover=\"steal()\">p</p>", "<p>p</p>");
    }

    #[test]
    fn hidden_elements_draw_nothing() {
        same("<p hidden>a</p><p>b</p>", "<p>b</p>");
        same("<p style=\"display:none\">a</p>", "");
        same(
            "<p style=\"color: red; DISPLAY : NONE !important\">a</p>",
            "",
        );
        same("<p style=\"display:block\">a</p>", "<p>a</p>");
        same("<p style=\"displayed:none\">a</p>", "<p>a</p>");
        same("<p style=\"display\">a</p>", "<p>a</p>");
        same(
            "<button>Go<span hidden>x</span></button>",
            "<code>Go</code>",
        );
        // An icon's SVG text isn't the control's label.
        same(
            "<button><svg><text>icon</text></svg>Go</button>",
            "<code>Go</code>",
        );
    }

    #[test]
    fn only_absolute_web_and_mail_links_stay_links() {
        same(
            "<a href=\"https://example.com/a b\" title=\"Docs\" target=\"_self\" onclick=\"x\">docs</a>",
            "<a href=\"https://example.com/a%20b\" title=\"Docs\">docs</a>",
        );
        same(
            "<a href=\"mailto:a@b.test\">mail</a>",
            "<a href=\"mailto:a@b.test\">mail</a>",
        );
        for bad in [
            "javascript:alert(1)",
            "JaVaScRiPt:alert(1)",
            "java\tscript:alert(1)",
            "  javascript:alert(1)",
            "vbscript:x",
            "data:text/html,<script>alert(1)</script>",
            "file:///etc/passwd",
            "/settings",
            "#top",
            "",
        ] {
            let raw = format!("<a href=\"{bad}\">t<b>b</b></a>");
            assert_eq!(sanitize(&raw), "t<b>b</b>", "{bad}");
        }
        same("<a name=\"x\">anchor</a>", "anchor");
    }

    #[test]
    fn safe_link_is_http_https_or_mailto() {
        assert_eq!(
            safe_link(" https://Example.com/x?q=1#f ").as_deref(),
            Some("https://example.com/x?q=1#f")
        );
        assert_eq!(
            safe_link("http://e.test").as_deref(),
            Some("http://e.test/")
        );
        assert_eq!(
            safe_link("mailto:a@b.test").as_deref(),
            Some("mailto:a@b.test")
        );
        for bad in [
            "javascript:alert(1)",
            "jav\nascript:alert(1)",
            "ftp://e.test",
            "data:text/html,x",
            "blob:https://e.test/1",
            "file:///x",
            "e.test",
            "//e.test/x",
            "",
        ] {
            assert_eq!(safe_link(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_data_images_are_drawn() {
        same(
            "<img src=\"data:image/png;base64,AA==\" alt=\"dot\" title=\"t\" width=\"8\" height=\"9\" style=\"width:8px\" onerror=\"x\" class=\"c\">",
            "<img src=\"data:image/png;base64,AA==\" alt=\"dot\" title=\"t\" width=\"8\" height=\"9\" style=\"width:8px\">",
        );
        same("<img src=x onerror=alert(1)>", "");
        same(
            "<img src=\"https://e.test/a.png\" alt=\" Logo \">",
            "[Logo]",
        );
        same("<img alt=\"none\">", "[none]");
        assert!(safe_image("data:image/png;base64,AA=="));
        assert!(safe_image(" DATA:IMAGE/svg+xml,<svg/>"));
        for bad in [
            "data:text/html,x",
            "data:image",
            "https://e.test/a.png",
            "file:///a.png",
            "a.png",
            "",
        ] {
            assert!(!safe_image(bad), "{bad}");
        }
    }

    #[test]
    fn form_controls_read_as_text() {
        same(
            "<input placeholder=\"Email\"><input value=\"me\" placeholder=\"Email\"><input type=hidden value=s><input>",
            "<code>Email</code><code>me</code><code>\u{a0}\u{a0}\u{a0}</code>",
        );
        same(
            "<input type=checkbox checked><input type=CHECKBOX><input type=radio checked><input type=radio>",
            "\u{2611}\u{2610}\u{25c9}\u{25cb}",
        );
        same(
            "<input type=submit><input type=reset><input type=button value=Go><input type=submit value=Send>",
            "<code>Submit</code><code>Reset</code><code>Go</code><code>Send</code>",
        );
        same(
            "<button onclick=\"x()\"> Save  <b>now</b> </button>",
            "<code>Save now</code>",
        );
        same(
            "<select><option>Small</option><option selected>Large</option></select><select><optgroup label=g><option label=\"Lab\"></option></optgroup></select><select></select>",
            "<code>Large \u{25be}</code><code>Lab \u{25be}</code><code> \u{25be}</code>",
        );
        same(
            "<textarea placeholder=\"Notes\"></textarea><textarea>Hi <b>there</b></textarea>",
            "<code>Notes</code><code>Hi &lt;b&gt;there&lt;/b&gt;</code>",
        );
    }

    #[test]
    fn browser_shapes_details_captions_terms_and_quotes() {
        same(
            "<details><summary>More</summary><p>hidden</p></details>",
            "<div><p>\u{25b8} More</p></div>",
        );
        same(
            "<details open><summary>More</summary><p>shown</p></details>",
            "<div><p>\u{25be} More</p><p>shown</p></div>",
        );
        same(
            "<details><p>x</p></details>",
            "<div><p>\u{25b8} Details</p></div>",
        );
        same("<summary>s</summary>", "<div>s</div>");
        same(
            "<table><caption>Plans</caption><tr><td>a</td></tr></table>",
            "<p><b>Plans</b></p><table><tbody><tr><td>a</td></tr></tbody></table>",
        );
        same(
            "<dl><dt>Term</dt><dd>Meaning</dd></dl>",
            "<div><b>Term</b></div><div>Meaning</div>",
        );
        same("<q>hi</q>", "\u{201c}hi\u{201d}");
    }

    #[test]
    fn svg_becomes_a_note_and_mathml_its_text() {
        same(
            "<svg viewBox=\"0 0 10 10\"><a href=\"javascript:alert(1)\"><text>x</text></a><script>alert(1)</script></svg>",
            &format!("<em>{SVG_NOTE}</em>"),
        );
        same("<math><mi>x</mi><mn>2</mn></math>", "x2");
    }

    #[test]
    fn deep_nesting_keeps_its_text_without_its_markup() {
        // Deep enough to overflow a test thread's 2 MB stack without the cap.
        let n = 8_000;
        let raw = format!(
            "{}deep <b>bold</b><script>x</script><span hidden>h</span>{}",
            "<div>".repeat(n),
            "</div>".repeat(n)
        );
        let out = sanitize(&raw);
        assert_eq!(out.matches("<div>").count(), MAX_DEPTH);
        assert_eq!(out.matches("</div>").count(), MAX_DEPTH);
        let inner = format!(
            "{}deep bold{}",
            "<div>".repeat(MAX_DEPTH),
            "</div>".repeat(MAX_DEPTH)
        );
        assert_eq!(out, inner);
        // Just inside the cap, the markup is still kept.
        let raw = format!(
            "{}<b>b</b>{}",
            "<div>".repeat(MAX_DEPTH - 1),
            "</div>".repeat(MAX_DEPTH - 1)
        );
        assert_eq!(sanitize(&raw), raw);
        // At the cap: what is never drawn stays out; MathML keeps its text.
        let raw = format!(
            "{}<script>s</script><p hidden>h</p><math>m</math>t{}",
            "<div>".repeat(MAX_DEPTH),
            "</div>".repeat(MAX_DEPTH)
        );
        let want = format!(
            "{}mt{}",
            "<div>".repeat(MAX_DEPTH),
            "</div>".repeat(MAX_DEPTH)
        );
        assert_eq!(sanitize(&raw), want);
        // Unwrapped and specially drawn elements count their depth too.
        let raw = format!("{}x{}", "<span>".repeat(n), "</span>".repeat(n));
        assert_eq!(sanitize(&raw), "x");
        let raw = format!("{}x{}", "<q>".repeat(n), "</q>".repeat(n));
        let want = format!(
            "{}x{}",
            "\u{201c}".repeat(MAX_DEPTH),
            "\u{201d}".repeat(MAX_DEPTH)
        );
        assert_eq!(sanitize(&raw), want);
        // A deep control's text, without recursion.
        let raw = format!(
            "<button>{}Go{}</button>",
            "<span>".repeat(n),
            "</span>".repeat(n)
        );
        assert_eq!(sanitize(&raw), "<code>Go</code>");
    }

    #[test]
    fn text_and_attributes_stay_escaped() {
        same(
            "&lt;script&gt;alert(1)&lt;/script&gt; &amp;",
            "&lt;script&gt;alert(1)&lt;/script&gt; &amp;",
        );
        same(
            "<a href=\"https://e.test/?a=1&amp;b=2\" title='say \"hi\" &lt;3'>x</a>",
            "<a href=\"https://e.test/?a=1&amp;b=2\" title=\"say &quot;hi&quot; &lt;3\">x</a>",
        );
        same("<pre>\n\nindented\n</pre>", "<pre>\n\nindented\n</pre>");
        same("<pre>\nflat</pre>", "<pre>flat</pre>");
    }
}
