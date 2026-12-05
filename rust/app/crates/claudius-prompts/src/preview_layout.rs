//! The sanitized preview as the tree the native renderer draws (U08g).
//!
//! [`build`] re-parses [`crate::preview_html::sanitize`]'s output (so it
//! only ever sees what the sanitizer let through) and computes each
//! element's style ([`crate::preview_css::Computed`]). What comes out:
//!
//! - [`Node::Box`]: a block (or a flex item, or an inline block inside a
//!   line) with its box, its children laid out as blocks or as flex items.
//! - [`Node::Para`]: a run of inline content (text, `<b>`, `<a>`, a styled
//!   `<span>`, `<br>`, inline blocks), whitespace collapsed as CSS does;
//!   the renderer wraps it as one paragraph.
//! - [`Node::Island`]: a table, a list or a `<pre>`, handed to the rich
//!   text view as sanitized HTML (its tables, bullets and code blocks; the
//!   TS under Tailwind's preflight shows them unstyled).
//! - [`Node::Svg`] and [`Node::Image`]: an inline SVG (U08h) and a raster
//!   data image, blocks as preflight makes them.
//!
//! CSS block layout is drawn as a flex column; adjacent vertical margins
//! between siblings collapse (the larger wins), parent / child margins
//! don't. Inline content inside a flex container becomes anonymous items
//! (whitespace-only text is dropped), as in a browser.

use std::fmt::Write as _;

use html5ever::{namespace_url, ns};
use markup5ever_rcdom::{Handle, NodeData};

use crate::preview_css::{
    Computed, Decls, Decoration, Display, PxSize, Rgba, Text, parse_style, tag_defaults,
    transform_text,
};
use crate::preview_html::{MAX_DEPTH, SVG_NOTE, image_data, parse, safe_link};
use crate::preview_svg::{self, SvgSize};

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Box(BoxNode),
    Para(Para),
    Island(Island),
    Svg(SvgNode),
    Image(ImageNode),
}

#[derive(Clone, Debug, PartialEq)]
pub struct BoxNode {
    /// The element's tag (`root` for the canvas).
    pub tag: String,
    pub style: Computed,
    pub children: Vec<Node>,
    /// A block-level link (`<a href>` holding blocks): the box opens it.
    pub link: Option<String>,
    /// A flex item (its parent is a flex container), not a block in flow.
    pub flex_item: bool,
}

/// One paragraph of inline content.
#[derive(Clone, Debug, PartialEq)]
pub struct Para {
    /// The text of the block it sits in (alignment, line height, the font
    /// size of its lines).
    pub text: Text,
    pub items: Vec<Inline>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Inline {
    Run(Run),
    Break,
    /// An inline block (a chip, a styled button), an inline SVG or image.
    Atom(Box<Node>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub text: String,
    pub style: RunStyle,
}

/// How a run of text draws.
#[derive(Clone, Debug, PartialEq)]
pub struct RunStyle {
    pub color: Rgba,
    pub font_size: f32,
    pub weight: f32,
    pub italic: bool,
    pub mono: bool,
    pub decoration: Decoration,
    /// An inline element's background, behind its text.
    pub background: Option<Rgba>,
    pub link: Option<String>,
}

/// A table, list or `<pre>`, drawn by the rich text view.
#[derive(Clone, Debug, PartialEq)]
pub struct Island {
    /// Sanitized HTML of the element.
    pub html: String,
    /// Its box (margins, padding, border, background, width).
    pub style: Computed,
}

/// How a replaced element (SVG, image) sizes: a px width (capped to the
/// line, the height from its ratio) or the line's whole width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SizeSpec {
    Px(f32),
    Fill,
}

/// The width an SVG that fills its line is laid out for (logical px, about
/// the preview pane's): with a `viewBox` it scales to the real width.
pub const FILL_WIDTH: f32 = 720.0;

#[derive(Clone, Debug, PartialEq)]
pub struct SvgNode {
    /// A standalone, sanitized SVG document, its root viewport `logical`.
    pub doc: String,
    pub width: SizeSpec,
    /// Width / height.
    pub ratio: f32,
    /// The size (CSS px) the document's root is drawn at.
    pub logical: (f32, f32),
    pub style: Computed,
}

/// The SVG's box: its width rule and aspect ratio. A CSS width or height
/// in px overrides the attributes'; a CSS percent width fills the line.
pub fn svg_box(size: SvgSize, st: &Computed) -> (SizeSpec, f32) {
    let ratio = size.ratio();
    let css_w = match st.width {
        PxSize::Px(v) => Some(v),
        _ => None,
    };
    let css_h = match st.height {
        PxSize::Px(v) => Some(v),
        _ => None,
    };
    match (css_w, css_h, size) {
        (Some(w), Some(h), _) => (SizeSpec::Px(w), w / h),
        (Some(w), None, _) => (SizeSpec::Px(w), ratio),
        (None, Some(h), _) => (SizeSpec::Px(h * ratio), ratio),
        (None, None, SvgSize::Fixed { width, .. }) => match st.width {
            PxSize::Pct(_) => (SizeSpec::Fill, ratio),
            _ => (SizeSpec::Px(width), ratio),
        },
        (None, None, SvgSize::FillWidth { .. }) => (SizeSpec::Fill, ratio),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImageNode {
    pub format: image::ImageFormat,
    pub bytes: Vec<u8>,
    /// The `width` / `height` attributes, px.
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub alt: String,
    pub style: Computed,
}

/// The tree for a sanitized preview: the canvas box and its content.
pub fn build(sanitized: &str) -> BoxNode {
    let dom = parse(sanitized);
    let root = Computed::root();
    let mut children = Vec::new();
    for html in dom.document.children.borrow().iter() {
        children.extend(block_children(html, &root, 0));
    }
    BoxNode {
        tag: "root".into(),
        style: root,
        children,
        link: None,
        flex_item: false,
    }
}

fn attr(node: &Handle, name: &str) -> Option<String> {
    match &node.data {
        NodeData::Element { attrs, .. } => attrs
            .borrow()
            .iter()
            .find(|a| &*a.name.local == name && a.name.ns == ns!())
            .map(|a| a.value.to_string()),
        _ => None,
    }
}

/// An element's tag (HTML or SVG local name) and its parsed style.
fn element(node: &Handle) -> Option<(String, bool, Decls)> {
    let NodeData::Element { name, .. } = &node.data else {
        return None;
    };
    let svg = name.ns == ns!(svg);
    let decls = attr(node, "style")
        .map(|s| parse_style(&s))
        .unwrap_or_default();
    Some((name.local.to_string(), svg, decls))
}

/// What an element is in the layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Level {
    Island,
    Svg,
    Image,
    Block,
    /// An inline-level box: laid out as a unit inside a line.
    Atom,
    /// Inline content: its text joins the line.
    Inline,
    Break,
}

fn is_block_tag(tag: &str) -> bool {
    tag_defaults(tag).display == Display::Block
}

fn level(node: &Handle, tag: &str, svg: bool, st: &Computed) -> Level {
    if svg {
        return if tag == "svg" {
            if st.display.is_inline_level() && st.display != Display::Inline {
                Level::Atom
            } else {
                Level::Svg
            }
        } else {
            Level::Inline
        };
    }
    match tag {
        "br" => return Level::Break,
        "table" | "pre" => return Level::Island,
        // A list laid out as a flex row (a nav bar, a tag list) is drawn
        // natively, without bullets (preflight's lists have none).
        "ul" | "ol" if !st.display.is_flex() => return Level::Island,
        "img" => {
            return if st.display.is_inline_level() && st.display != Display::Inline {
                Level::Atom
            } else {
                Level::Image
            };
        }
        _ => {}
    }
    match st.display {
        Display::Block | Display::Flex | Display::None => Level::Block,
        Display::InlineBlock | Display::InlineFlex => Level::Atom,
        Display::Inline => {
            if has_block_child(node) {
                // An inline holding blocks (a card wrapped in a link):
                // drawn as the block it visually is.
                Level::Block
            } else if st.has_box() {
                Level::Atom
            } else {
                Level::Inline
            }
        }
    }
}

/// Whether `node` has a child that lays out as a block.
fn has_block_child(node: &Handle) -> bool {
    node.children.borrow().iter().any(|c| {
        let Some((tag, svg, d)) = element(c) else {
            return false;
        };
        if svg {
            return tag == "svg" && !d.display.is_some_and(Display::is_inline_level);
        }
        match d.display {
            Some(disp) => !disp.is_inline_level(),
            None => is_block_tag(&tag) && tag != "img",
        }
    })
}

/// The inline context: what an inline ancestor puts on its runs.
#[derive(Clone, Debug, Default)]
struct RunCtx {
    background: Option<Rgba>,
    link: Option<String>,
}

fn run_style(st: &Computed, ctx: &RunCtx) -> RunStyle {
    RunStyle {
        color: st.text.color,
        font_size: st.text.font_size,
        weight: st.text.weight,
        italic: st.text.italic,
        mono: st.text.mono,
        decoration: st.decoration,
        background: ctx.background,
        link: ctx.link.clone(),
    }
}

/// Collects one paragraph's items, collapsing whitespace.
struct ParaBuilder {
    text: Text,
    items: Vec<Inline>,
    /// The last thing pushed ends in collapsible space (or nothing yet).
    after_space: bool,
}

impl ParaBuilder {
    fn new(text: Text) -> ParaBuilder {
        ParaBuilder {
            text,
            items: Vec::new(),
            after_space: true,
        }
    }

    fn push_text(&mut self, raw: &str, style: RunStyle, text: &Text) {
        let mut s = String::with_capacity(raw.len());
        for c in raw.chars() {
            // CSS's collapsible white space (not the no-break space).
            if matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}') {
                if !self.after_space {
                    s.push(' ');
                    self.after_space = true;
                }
            } else {
                s.push(c);
                self.after_space = false;
            }
        }
        if s.is_empty() {
            return;
        }
        let at_word_start = match self.items.last() {
            Some(Inline::Run(r)) => r.text.ends_with(' '),
            _ => true,
        };
        let s = transform_text(&s, text.transform, at_word_start);
        if let Some(Inline::Run(last)) = self.items.last_mut()
            && last.style == style
        {
            last.text.push_str(&s);
            return;
        }
        self.items.push(Inline::Run(Run { text: s, style }));
    }

    fn trim_trailing_space(&mut self) {
        if let Some(Inline::Run(last)) = self.items.last_mut() {
            if last.text.ends_with(' ') {
                last.text.pop();
            }
            if last.text.is_empty() {
                self.items.pop();
            }
        }
    }

    fn push_break(&mut self) {
        self.trim_trailing_space();
        self.items.push(Inline::Break);
        self.after_space = true;
    }

    fn push_atom(&mut self, node: Node) {
        self.items.push(Inline::Atom(Box::new(node)));
        self.after_space = false;
    }

    /// The paragraph so far, if it holds anything; the builder starts over.
    fn take(&mut self) -> Option<Node> {
        self.trim_trailing_space();
        // A paragraph of only breaks draws its empty lines, as a browser.
        let items = std::mem::take(&mut self.items);
        self.after_space = true;
        if items.is_empty() {
            return None;
        }
        Some(Node::Para(Para {
            text: self.text,
            items,
        }))
    }
}

/// `node`'s children laid out as blocks under the style `st`.
fn block_children(node: &Handle, st: &Computed, depth: usize) -> Vec<Node> {
    let mut out = Vec::new();
    let mut para = ParaBuilder::new(st.text);
    inline_into(
        node,
        st,
        &RunCtx::default(),
        depth,
        &mut para,
        &mut out,
        false,
    );
    out.extend(para.take());
    collapse_margins(&mut out);
    out
}

/// `node`'s children as flex items: each element one item, each stretch of
/// text (and inline content around it) an anonymous one.
fn flex_children(node: &Handle, st: &Computed, depth: usize) -> Vec<Node> {
    let mut out = Vec::new();
    let mut para = ParaBuilder::new(st.text);
    inline_into(
        node,
        st,
        &RunCtx::default(),
        depth,
        &mut para,
        &mut out,
        true,
    );
    out.extend(para.take());
    out
}

/// Walks `node`'s children: inline content goes into `para`, blocks (and,
/// in a flex container, every element) flush it and go into `out`.
fn inline_into(
    node: &Handle,
    st: &Computed,
    ctx: &RunCtx,
    depth: usize,
    para: &mut ParaBuilder,
    out: &mut Vec<Node>,
    flex: bool,
) {
    if depth >= MAX_DEPTH + 8 {
        return;
    }
    for c in node.children.borrow().iter() {
        match &c.data {
            NodeData::Text { contents } => {
                para.push_text(&contents.borrow(), run_style(st, ctx), &st.text);
            }
            NodeData::Element { .. } => {
                let Some((tag, svg, decls)) = element(c) else {
                    continue;
                };
                let cs = Computed::of(&st.text, st.decoration, &tag, &decls);
                if cs.display == Display::None {
                    continue;
                }
                let lvl = level(c, &tag, svg, &cs);
                let blockified = flex && !matches!(lvl, Level::Break);
                match (lvl, blockified) {
                    (Level::Break, _) => para.push_break(),
                    (Level::Inline, false) => {
                        let mut inner = ctx.clone();
                        if cs.background.is_some() {
                            inner.background = cs.background;
                        }
                        if tag == "a"
                            && let Some(href) = attr(c, "href").and_then(|h| safe_link(&h))
                        {
                            inner.link = Some(href);
                        }
                        inline_into(c, &cs, &inner, depth + 1, para, out, false);
                    }
                    (Level::Atom, false) => {
                        if let Some(n) = node_of(c, &tag, svg, cs, Level::Atom, depth, false) {
                            para.push_atom(n);
                        }
                    }
                    (lvl, _) => {
                        out.extend(para.take());
                        let lvl = if lvl == Level::Inline || lvl == Level::Atom {
                            Level::Block
                        } else {
                            lvl
                        };
                        if let Some(n) = node_of(c, &tag, svg, cs, lvl, depth, flex) {
                            out.push(n);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// The node for an element laid out on its own.
fn node_of(
    c: &Handle,
    tag: &str,
    svg: bool,
    mut cs: Computed,
    lvl: Level,
    depth: usize,
    flex_item: bool,
) -> Option<Node> {
    if svg {
        let size = SvgSize::of(
            attr(c, "width").as_deref(),
            attr(c, "height").as_deref(),
            attr(c, "viewBox").as_deref(),
        );
        let (width, ratio) = svg_box(size, &cs);
        let ratio = if ratio.is_finite() && ratio > 0.0 {
            ratio
        } else {
            2.0
        };
        let w = match width {
            SizeSpec::Px(w) => w,
            SizeSpec::Fill => FILL_WIDTH,
        };
        let logical = (w, w / ratio);
        // The sanitizer already wrote this subtree; writing it again
        // (idempotent) keeps the allowlist at the draw too.
        return Some(
            match preview_svg::standalone(c, depth, MAX_DEPTH + 8, logical.0, logical.1) {
                Some(doc) => Node::Svg(SvgNode {
                    doc,
                    width,
                    ratio,
                    logical,
                    style: cs,
                }),
                None => Node::Para(Para {
                    text: cs.text,
                    items: vec![Inline::Run(Run {
                        text: SVG_NOTE.into(),
                        style: run_style(&cs, &RunCtx::default()),
                    })],
                }),
            },
        );
    }
    match tag {
        "img" => {
            let src = attr(c, "src")?;
            let (format, bytes) = image_data(&src)?;
            let px = |n: &str| {
                attr(c, n)
                    .and_then(|v| crate::preview_css::number(v.trim().trim_end_matches("px")))
                    .filter(|v| *v > 0.0 && *v <= 100_000.0)
            };
            return Some(Node::Image(ImageNode {
                format,
                bytes,
                width: px("width"),
                height: px("height"),
                alt: attr(c, "alt").unwrap_or_default(),
                style: cs,
            }));
        }
        "table" | "pre" => {
            let mut html = String::new();
            serialize(c, &mut html, 0);
            return Some(Node::Island(Island { html, style: cs }));
        }
        "ul" | "ol" if !cs.display.is_flex() => {
            let mut html = String::new();
            serialize(c, &mut html, 0);
            return Some(Node::Island(Island { html, style: cs }));
        }
        _ => {}
    }
    if lvl == Level::Block && cs.display.is_inline_level() {
        cs.display = if cs.display == Display::InlineFlex {
            Display::Flex
        } else {
            Display::Block
        };
    }
    let children = if cs.display.is_flex() {
        flex_children(c, &cs, depth + 1)
    } else {
        block_children(c, &cs, depth + 1)
    };
    let link = (tag == "a")
        .then(|| attr(c, "href").and_then(|h| safe_link(&h)))
        .flatten();
    Some(Node::Box(BoxNode {
        tag: tag.to_owned(),
        style: cs,
        children,
        link,
        flex_item,
    }))
}

/// Adjacent siblings' vertical margins collapse: the gap is the larger of
/// the upper one's bottom and the lower one's top (px margins only).
fn collapse_margins(nodes: &mut [Node]) {
    for i in 1..nodes.len() {
        let (before, after) = nodes.split_at_mut(i);
        let (Some(prev), Some(next)) = (style_mut(&mut before[i - 1]), style_mut(&mut after[0]))
        else {
            continue;
        };
        if let (PxSize::Px(b), PxSize::Px(t)) = (prev.margin[2], next.margin[0])
            && b > 0.0
            && t > 0.0
        {
            // The flex column adds both; the lower top keeps what the
            // larger margin has over the upper bottom.
            next.margin[0] = PxSize::Px((t - b).max(0.0));
        }
    }
}

fn style_mut(n: &mut Node) -> Option<&mut Computed> {
    match n {
        Node::Box(b) => Some(&mut b.style),
        Node::Island(i) => Some(&mut i.style),
        Node::Svg(s) => Some(&mut s.style),
        Node::Image(i) => Some(&mut i.style),
        Node::Para(_) => None,
    }
}

const VOID: &[&str] = &["br", "img", "input", "hr", "wbr"];

/// Sanitized markup written back (for the text view): text escaped, the
/// attributes as they are (the sanitizer already reduced them), an inline
/// SVG as its note (the text view doesn't draw SVG).
fn serialize(node: &Handle, out: &mut String, depth: usize) {
    match &node.data {
        NodeData::Text { contents } => escape(&contents.borrow(), false, out),
        NodeData::Element { name, attrs, .. } => {
            if name.ns != ns!(html) {
                if &*name.local == "svg" {
                    let _ = write!(out, "<em>{SVG_NOTE}</em>");
                }
                return;
            }
            let tag = &*name.local;
            out.push('<');
            out.push_str(tag);
            for a in attrs.borrow().iter() {
                if a.name.ns != ns!() {
                    continue;
                }
                let _ = write!(out, " {}=\"", &*a.name.local);
                escape(&a.value, true, out);
                out.push('"');
            }
            out.push('>');
            if VOID.contains(&tag) {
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
            if depth < MAX_DEPTH + 8 {
                for c in node.children.borrow().iter() {
                    serialize(c, out, depth + 1);
                }
            }
            let _ = write!(out, "</{tag}>");
        }
        _ => {}
    }
}

fn escape(s: &str, attr: bool, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attr => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
}

impl Node {
    /// The text a reader sees, blocks on their own lines (for tests and
    /// accessibility checks; an island's text is its markup's text).
    pub fn text(&self, out: &mut String) {
        match self {
            Node::Box(b) => b.text(out),
            Node::Para(p) => {
                for i in &p.items {
                    match i {
                        Inline::Run(r) => out.push_str(&r.text),
                        Inline::Break => out.push('\n'),
                        Inline::Atom(n) => {
                            let mut s = String::new();
                            n.text(&mut s);
                            out.push_str(&s);
                        }
                    }
                }
            }
            Node::Island(i) => {
                let dom = parse(&i.html);
                let mut s = String::new();
                fn walk(n: &Handle, s: &mut String) {
                    match &n.data {
                        NodeData::Text { contents } => s.push_str(&contents.borrow()),
                        NodeData::Element { name, .. } => {
                            let block = !matches!(
                                &*name.local,
                                "b" | "strong"
                                    | "i"
                                    | "em"
                                    | "u"
                                    | "s"
                                    | "del"
                                    | "code"
                                    | "mark"
                                    | "a"
                                    | "span"
                            );
                            if block && !s.is_empty() && !s.ends_with('\n') {
                                s.push('\n');
                            }
                            for c in n.children.borrow().iter() {
                                walk(c, s);
                            }
                        }
                        _ => {
                            for c in n.children.borrow().iter() {
                                walk(c, s);
                            }
                        }
                    }
                }
                walk(&dom.document, &mut s);
                out.push_str(s.trim());
            }
            Node::Svg(_) => {}
            Node::Image(i) => out.push_str(&i.alt),
        }
    }
}

impl BoxNode {
    pub fn text(&self, out: &mut String) {
        for c in &self.children {
            if !out.is_empty() && !out.ends_with('\n') && !matches!(c, Node::Svg(_)) {
                out.push('\n');
            }
            c.text(out);
        }
    }

    /// [`BoxNode::text`] as a string.
    pub fn plain_text(&self) -> String {
        let mut s = String::new();
        self.text(&mut s);
        s
    }

    /// Every node under this box, depth first (the box itself first).
    pub fn walk<'a>(&'a self, f: &mut dyn FnMut(&'a Node)) {
        for c in &self.children {
            walk_node(c, f);
        }
    }
}

fn walk_node<'a>(n: &'a Node, f: &mut dyn FnMut(&'a Node)) {
    f(n);
    match n {
        Node::Box(b) => b.walk(f),
        Node::Para(p) => {
            for i in &p.items {
                if let Inline::Atom(a) = i {
                    walk_node(a, f);
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview_css::{Px, ROOT_TEXT};
    use crate::preview_html::sanitize;

    fn tree(raw: &str) -> BoxNode {
        build(&sanitize(raw))
    }

    fn boxes(t: &BoxNode) -> Vec<&BoxNode> {
        let mut v = Vec::new();
        t.walk(&mut |n| {
            if let Node::Box(b) = n {
                v.push(b);
            }
        });
        v
    }

    fn runs(n: &Node) -> Vec<&Run> {
        match n {
            Node::Para(p) => p
                .items
                .iter()
                .filter_map(|i| match i {
                    Inline::Run(r) => Some(r),
                    _ => None,
                })
                .collect(),
            _ => panic!("a paragraph: {n:?}"),
        }
    }

    #[test]
    fn the_cards_mockup_is_a_flex_row_of_boxes() {
        let t = tree(crate::target::samples::PREVIEW_CARDS);
        assert_eq!(t.children.len(), 1);
        let Node::Box(row) = &t.children[0] else {
            panic!("{t:?}")
        };
        assert_eq!(row.style.display, Display::Flex);
        assert_eq!(row.style.column_gap, Px::Px(8.0));
        assert_eq!(row.children.len(), 2);
        for (card, (title, meta)) in row.children.iter().zip([
            ("Port the shell", "opus \u{b7} $1.24"),
            ("Fix CI", "sonnet \u{b7} $0.31"),
        ]) {
            let Node::Box(card) = card else { panic!() };
            assert_eq!(card.style.border_width, [1.0; 4]);
            assert_eq!(card.style.border_color, Some([0xdd, 0xdd, 0xdd, 255]));
            assert_eq!(card.style.radius, [Px::Px(8.0); 4]);
            assert_eq!(card.style.padding, [Px::Px(8.0); 4]);
            assert_eq!(card.style.width, PxSize::Px(120.0));
            assert_eq!(card.children.len(), 3);
            let Node::Box(swatch) = &card.children[0] else {
                panic!()
            };
            assert_eq!(swatch.style.height, PxSize::Px(48.0));
            assert!(swatch.style.background.is_some());
            assert!(swatch.children.is_empty());
            let Node::Box(p1) = &card.children[1] else {
                panic!()
            };
            assert_eq!(p1.style.margin[0], PxSize::Px(6.0));
            let r = runs(&p1.children[0]);
            assert_eq!(r[0].text, title);
            assert_eq!(r[0].style.weight, 600.0);
            let Node::Box(p2) = &card.children[2] else {
                panic!()
            };
            let r = runs(&p2.children[0]);
            assert_eq!(r[0].text, meta);
            assert_eq!(r[0].style.color, [0x66, 0x66, 0x66, 255]);
            assert_eq!(r[0].style.font_size, 12.0);
        }
    }

    #[test]
    fn whitespace_collapses_as_css_does() {
        let t = tree("  <p>  a \n\t b  <b> c </b> d  </p> ");
        let Node::Box(p) = &t.children[0] else {
            panic!()
        };
        let r = runs(&p.children[0]);
        let text: String = r.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(text, "a b c d");
        assert_eq!(r[1].text, "c ");
        assert_eq!(r[1].style.weight, 700.0);
        // A break drops the spaces around it.
        assert_eq!(tree("a <br> b").plain_text(), "a\nb");
        // A no-break space stays.
        assert_eq!(tree("a\u{a0} b").plain_text(), "a\u{a0} b");
        // Text-only whitespace between blocks draws nothing.
        assert_eq!(tree("<p>a</p>\n  <p>b</p>").children.len(), 2);
    }

    #[test]
    fn inline_styles_become_run_styles() {
        let t = tree(
            "<p style=\"color:#123456;font-size:12px\">x <span style=\"color:red;background:#ff0\">y \
             <em>z</em></span> <code>c</code> <u>u</u> <a href=\"https://e.test/\">l</a></p>",
        );
        let Node::Box(p) = &t.children[0] else {
            panic!()
        };
        let r = runs(&p.children[0]);
        let find = |s: &str| r.iter().find(|r| r.text.trim() == s).copied().unwrap();
        assert_eq!(find("x").style.color, [0x12, 0x34, 0x56, 255]);
        assert_eq!(find("x").style.font_size, 12.0);
        assert_eq!(find("y").style.color, [255, 0, 0, 255]);
        assert_eq!(find("y").style.background, Some([255, 255, 0, 255]));
        assert!(find("z").style.italic);
        assert_eq!(find("z").style.background, Some([255, 255, 0, 255]));
        assert!(find("c").style.mono);
        assert!(find("u").style.decoration.underline);
        assert_eq!(find("l").style.link.as_deref(), Some("https://e.test/"));
        assert_eq!(find("l").style.color, [0x12, 0x34, 0x56, 255]);
    }

    #[test]
    fn boxed_inlines_are_atoms_in_the_line() {
        let t = tree(
            "<p>Tags: <span style=\"padding:2px 6px;border-radius:4px;background:#eef\">new</span> \
             <span style=\"display:inline-block;width:20px\">w</span> end</p>",
        );
        let Node::Box(p) = &t.children[0] else {
            panic!()
        };
        let Node::Para(para) = &p.children[0] else {
            panic!()
        };
        let atoms: Vec<_> = para
            .items
            .iter()
            .filter(|i| matches!(i, Inline::Atom(_)))
            .collect();
        assert_eq!(atoms.len(), 2);
        assert_eq!(t.plain_text(), "Tags: new w end");
    }

    #[test]
    fn flex_children_are_items_and_text_is_anonymous() {
        let t = tree("<div style=\"display:flex\">Total: <b>$5</b> <span>!</span>  </div>");
        let Node::Box(row) = &t.children[0] else {
            panic!()
        };
        assert_eq!(row.children.len(), 3);
        assert!(matches!(&row.children[0], Node::Para(_)));
        let Node::Box(b) = &row.children[1] else {
            panic!()
        };
        assert_eq!(b.style.display, Display::Block);
        assert_eq!(b.tag, "b");
        assert!(b.flex_item);
        assert!(!row.flex_item);
        assert_eq!(runs(&row.children[0])[0].text, "Total:");
    }

    #[test]
    fn an_inline_holding_blocks_is_a_block() {
        let t = tree("<a href=\"https://e.test/x\"><div>card</div></a>");
        let Node::Box(a) = &t.children[0] else {
            panic!("{t:?}")
        };
        assert_eq!(a.link.as_deref(), Some("https://e.test/x"));
        assert_eq!(a.style.display, Display::Block);
    }

    #[test]
    fn tables_lists_and_pre_are_islands() {
        let t = tree(
            "<div><table style=\"width:100%\"><tr><td>a</td></tr></table><ul><li>b</li></ul><pre>\n  c\n</pre><svg><circle r=\"1\"/></svg></div>",
        );
        let Node::Box(d) = &t.children[0] else {
            panic!()
        };
        let kinds: Vec<_> = d
            .children
            .iter()
            .map(|c| match c {
                Node::Island(i) => i.html.clone(),
                Node::Svg(_) => "svg".into(),
                _ => "?".into(),
            })
            .collect();
        assert_eq!(
            kinds,
            [
                "<table style=\"width:100%\"><tbody><tr><td>a</td></tr></tbody></table>",
                "<ul><li>b</li></ul>",
                "<pre>  c\n</pre>",
                "svg"
            ]
        );
        let Node::Island(table) = &d.children[0] else {
            panic!()
        };
        assert_eq!(table.style.width, PxSize::Pct(100.0));
        assert_eq!(t.plain_text(), "a\nb\nc");
        // An SVG inside an island is its note.
        let t = tree("<ul><li><svg><circle r=\"1\"/></svg></li></ul>");
        let Node::Island(i) = &t.children[0] else {
            panic!()
        };
        assert_eq!(i.html, format!("<ul><li><em>{SVG_NOTE}</em></li></ul>"));
    }

    #[test]
    fn svg_nodes_carry_a_document_and_a_size() {
        let t = tree(
            "<svg width=\"120\" viewBox=\"0 0 60 30\" onload=\"x\"><rect width=\"60\" height=\"30\"/><image href=\"/etc/passwd\"/></svg>",
        );
        let Node::Svg(s) = &t.children[0] else {
            panic!("{t:?}")
        };
        assert_eq!(
            (s.width, s.ratio, s.logical),
            (SizeSpec::Px(120.0), 2.0, (120.0, 60.0))
        );
        assert!(s.doc.starts_with("<svg xmlns="));
        assert!(
            s.doc
                .contains(" width=\"120\" height=\"60\" viewBox=\"0 0 60 30\""),
            "{}",
            s.doc
        );
        // A viewBox alone fills the line; a CSS px width wins.
        let t = tree(
            "<svg viewBox=\"0 0 40 10\"></svg><svg viewBox=\"0 0 40 10\" style=\"width:80px\"></svg><svg width=\"10\" height=\"10\" style=\"width:100%\"></svg>",
        );
        let got: Vec<_> = t
            .children
            .iter()
            .map(|n| match n {
                Node::Svg(s) => (s.width, s.ratio),
                _ => panic!(),
            })
            .collect();
        assert_eq!(
            got,
            [
                (SizeSpec::Fill, 4.0),
                (SizeSpec::Px(80.0), 4.0),
                (SizeSpec::Fill, 1.0)
            ]
        );
        assert!(
            !s.doc.contains("image") && !s.doc.contains("onload"),
            "{}",
            s.doc
        );
        // `display: inline-block` makes it an atom in its line.
        let t =
            tree("<p>a <svg style=\"display:inline-block\" width=\"8\" height=\"8\"></svg> b</p>");
        let Node::Box(p) = &t.children[0] else {
            panic!()
        };
        let Node::Para(para) = &p.children[0] else {
            panic!()
        };
        assert!(
            para.items
                .iter()
                .any(|i| matches!(i, Inline::Atom(n) if matches!(**n, Node::Svg(_))))
        );
    }

    #[test]
    fn raster_data_images_are_image_nodes() {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(2, 1, image::Rgba([0, 0, 255, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let b64 = {
            const T: &[u8; 64] =
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            let mut out = String::new();
            for chunk in png.chunks(3) {
                let b = [
                    chunk[0],
                    *chunk.get(1).unwrap_or(&0),
                    *chunk.get(2).unwrap_or(&0),
                ];
                let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
                for i in 0..4 {
                    out.push(if i <= chunk.len() {
                        T[((n >> (18 - 6 * i)) & 63) as usize] as char
                    } else {
                        '='
                    });
                }
            }
            out
        };
        let t = tree(&format!(
            "<img src=\"data:image/png;base64,{b64}\" width=\"20\" alt=\"dot\">"
        ));
        let Node::Image(i) = &t.children[0] else {
            panic!("{t:?}")
        };
        assert_eq!(i.format, image::ImageFormat::Png);
        assert_eq!(i.width, Some(20.0));
        assert_eq!(i.height, None);
        assert_eq!(i.alt, "dot");
    }

    #[test]
    fn sibling_margins_collapse() {
        let t = tree(
            "<p style=\"margin:8px 0\">a</p><p style=\"margin:12px 0 4px\">b</p><p style=\"margin-top:2px\">c</p>",
        );
        let m: Vec<_> = t
            .children
            .iter()
            .map(|c| match c {
                Node::Box(b) => b.style.margin[0],
                _ => panic!(),
            })
            .collect();
        assert_eq!(m, [PxSize::Px(8.0), PxSize::Px(4.0), PxSize::Px(0.0)]);
    }

    #[test]
    fn hidden_and_nested_styles_cascade() {
        let t = tree(
            "<div style=\"color:#00f;font-weight:700\"><p style=\"display:none\">x</p><p>inherits</p></div>",
        );
        let Node::Box(d) = &t.children[0] else {
            panic!()
        };
        assert_eq!(d.children.len(), 1);
        let Node::Box(p) = &d.children[0] else {
            panic!()
        };
        assert_eq!(p.style.text.color, [0, 0, 255, 255]);
        assert_eq!(p.style.text.weight, 700.0);
        assert_eq!(p.style.background, None);
        assert_eq!(t.style.text, ROOT_TEXT);
    }

    #[test]
    fn text_transform_applies_to_runs() {
        assert_eq!(
            tree("<p style=\"text-transform:uppercase\">ab <b>cd</b></p>").plain_text(),
            "AB CD"
        );
        assert_eq!(
            tree("<p style=\"text-transform:capitalize\">ab <b>cd</b>ef</p>").plain_text(),
            "Ab Cdef"
        );
    }

    #[test]
    fn deep_nesting_stays_bounded() {
        let n = 5_000;
        let raw = format!("{}deep{}", "<div>".repeat(n), "</div>".repeat(n));
        let t = tree(&raw);
        assert_eq!(t.plain_text(), "deep");
        let raw = format!(
            "{}x{}",
            "<span style=\"color:red\">".repeat(n),
            "</span>".repeat(n)
        );
        assert_eq!(tree(&raw).plain_text(), "x");
        let _ = boxes(&t);
        // The layout caps its own depth too (it doesn't rely on the
        // sanitizer's).
        fn depth(b: &BoxNode) -> usize {
            1 + b
                .children
                .iter()
                .filter_map(|c| match c {
                    Node::Box(b) => Some(depth(b)),
                    _ => None,
                })
                .max()
                .unwrap_or(0)
        }
        let raw = format!("{}x{}", "<div>".repeat(150), "</div>".repeat(150));
        let d = depth(&build(&raw));
        assert!(d <= MAX_DEPTH + 9, "{d}");
    }

    #[test]
    fn islands_stay_blocks_and_a_flex_list_is_native_inline() {
        // An inline `<pre>` is still the text view's block (whitespace kept).
        let t = tree("<div>a <pre style=\"display:inline\">x  y</pre> b</div>");
        let Node::Box(d) = &t.children[0] else {
            panic!()
        };
        let kinds: Vec<&str> = d
            .children
            .iter()
            .map(|c| match c {
                Node::Para(_) => "para",
                Node::Island(_) => "island",
                _ => "?",
            })
            .collect();
        assert_eq!(kinds, ["para", "island", "para"]);
        // An inline-flex list is an inline block in its line.
        let t = tree(
            "<div>tags <ul style=\"display:inline-flex;gap:4px\"><li>a</li><li>b</li></ul> end</div>",
        );
        let Node::Box(d) = &t.children[0] else {
            panic!()
        };
        assert_eq!(d.children.len(), 1, "{d:?}");
        let Node::Para(p) = &d.children[0] else {
            panic!()
        };
        let Some(Inline::Atom(list)) = p.items.get(1) else {
            panic!("{p:?}")
        };
        let Node::Box(list) = &**list else { panic!() };
        assert_eq!(
            (list.tag.as_str(), list.style.display),
            ("ul", Display::InlineFlex)
        );
    }

    #[test]
    fn same_styled_text_is_one_run() {
        let t = tree("<p>a <span style=\"font-size:14px\">b</span> <b>c</b></p>");
        let Node::Box(p) = &t.children[0] else {
            panic!()
        };
        let r = runs(&p.children[0]);
        assert_eq!(
            r.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
            ["a b ", "c"]
        );
    }

    #[test]
    fn the_layout_rechecks_links() {
        // `build` is for sanitized markup, but a link is checked again.
        let t = build(
            "<p><a href=\"javascript:alert(1)\">x</a> <a href=\"https://example.com/\">y</a></p>\
             <a href=\"file:///etc/passwd\"><div>card</div></a><a href=\"https://example.com/c\"><div>ok</div></a>",
        );
        let Node::Box(p) = &t.children[0] else {
            panic!()
        };
        let links: Vec<_> = runs(&p.children[0])
            .iter()
            .map(|r| (r.text.as_str(), r.style.link.clone()))
            .collect();
        assert_eq!(
            links,
            [("x ", None), ("y", Some("https://example.com/".to_owned()))]
        );
        let cards: Vec<_> = boxes(&t)
            .into_iter()
            .filter(|b| b.tag == "a")
            .map(|b| b.link.clone())
            .collect();
        assert_eq!(cards, [None, Some("https://example.com/c".to_owned())]);
    }

    #[test]
    fn a_css_size_on_an_svg_keeps_its_ratio() {
        let t = tree(
            "<svg viewBox=\"0 0 40 20\" style=\"height:50px\"><rect width=\"40\" height=\"20\"/></svg>",
        );
        let Node::Svg(s) = &t.children[0] else {
            panic!("{t:?}")
        };
        assert_eq!(
            (s.width, s.ratio, s.logical),
            (SizeSpec::Px(100.0), 2.0, (100.0, 50.0))
        );
        let t = tree("<svg viewBox=\"0 0 40 20\" style=\"width:80px\"></svg>");
        let Node::Svg(s) = &t.children[0] else {
            panic!("{t:?}")
        };
        assert_eq!((s.width, s.logical), (SizeSpec::Px(80.0), (80.0, 40.0)));
        let t = tree("<svg width=\"10\" height=\"10\" style=\"width:60px;height:20px\"></svg>");
        let Node::Svg(s) = &t.children[0] else {
            panic!("{t:?}")
        };
        assert_eq!((s.width, s.ratio), (SizeSpec::Px(60.0), 3.0));
    }
}
