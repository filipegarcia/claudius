//! Inline `<svg>` in the HTML preview (U08h): an allowlisted copy of the
//! subtree, drawn as an image by resvg (the renderer gpui itself uses for
//! SVG) with options that can't reach a file or the network.
//!
//! [`write`] is the sanitizer's half: it writes the `<svg>` subtree back
//! with only what draws offline. Kept: the shapes, text, groups, `<defs>`,
//! `<symbol>`, gradients, clip paths, masks and markers, with their
//! geometry and presentation attributes. Dropped with their content:
//! `<image>`, `<foreignObject>`, `<script>`, `<style>`, `<filter>` (and the
//! filter primitives, `<feImage>` among them), `<pattern>`, animation,
//! fonts and every element outside the list. Attributes: no `on*`, no
//! `class`, no `filter`; an `href` / `xlink:href` only as a `#fragment`;
//! a `url()` only as `url(#id)`; a `style` keeps only the presentation
//! properties, under the same rules. A `<use>` must point at an element of
//! the same SVG that holds no `<use>` itself, within an expansion budget,
//! so a preview can't build an exponential tree.
//!
//! [`standalone`] writes the same copy as a document sized to the box the
//! preview lays it out in (the `xmlns` declarations; the root's viewport is
//! that box in CSS px, as in a browser) and [`rasterize`] draws it with
//! [`options`]: the image
//! resolver refuses every `href` (data URLs included: the sanitizer left no
//! `<image>`, this holds even for one it missed), and the font database
//! holds only the app's bundled Geist faces, loaded from memory, so even
//! text never opens a font file. usvg itself has no network code.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::{Arc, LazyLock};

use html5ever::{Attribute, namespace_url, ns};
use markup5ever_rcdom::{Handle, NodeData};

use crate::preview_css::{declarations, number};

/// More elements than this in one SVG: the rest are left out.
pub const MAX_ELEMENTS: usize = 5_000;
/// `<use>` may copy at most this many elements in total.
pub const USE_BUDGET: usize = 20_000;
/// A sanitized SVG longer than this isn't drawn (the note shows instead).
pub const MAX_BYTES: usize = 512 * 1024;
/// The rasterized image's longest side, in device pixels.
pub const MAX_RASTER: u32 = 2_048;

/// Elements drawn as themselves (html5ever's SVG names).
const ELEMENTS: &[&str] = &[
    "svg",
    "g",
    "defs",
    "symbol",
    "use",
    "path",
    "rect",
    "circle",
    "ellipse",
    "line",
    "polyline",
    "polygon",
    "text",
    "tspan",
    "textPath",
    "linearGradient",
    "radialGradient",
    "stop",
    "clipPath",
    "mask",
    "marker",
    "switch",
];

/// Geometry and presentation attributes (no namespace), also the
/// properties a `style` may set.
const ATTRIBUTES: &[&str] = &[
    "id",
    "x",
    "y",
    "x1",
    "y1",
    "x2",
    "y2",
    "cx",
    "cy",
    "r",
    "rx",
    "ry",
    "fx",
    "fy",
    "fr",
    "width",
    "height",
    "d",
    "points",
    "viewBox",
    "preserveAspectRatio",
    "transform",
    "pathLength",
    "dx",
    "dy",
    "rotate",
    "textLength",
    "lengthAdjust",
    "startOffset",
    "method",
    "spacing",
    "side",
    "offset",
    "gradientUnits",
    "gradientTransform",
    "spreadMethod",
    "clipPathUnits",
    "maskUnits",
    "maskContentUnits",
    "markerWidth",
    "markerHeight",
    "markerUnits",
    "refX",
    "refY",
    "orient",
    "requiredFeatures",
    "systemLanguage",
    "fill",
    "fill-opacity",
    "fill-rule",
    "stroke",
    "stroke-width",
    "stroke-opacity",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-dasharray",
    "stroke-dashoffset",
    "opacity",
    "color",
    "display",
    "visibility",
    "font",
    "font-family",
    "font-size",
    "font-weight",
    "font-style",
    "font-variant",
    "font-stretch",
    "text-anchor",
    "text-decoration",
    "dominant-baseline",
    "alignment-baseline",
    "baseline-shift",
    "letter-spacing",
    "word-spacing",
    "writing-mode",
    "clip-path",
    "clip-rule",
    "mask",
    "marker-start",
    "marker-mid",
    "marker-end",
    "stop-color",
    "stop-opacity",
    "paint-order",
    "vector-effect",
    "shape-rendering",
    "text-rendering",
    "mix-blend-mode",
    "isolation",
    "overflow",
];

/// What a root `style` may also set: the box the preview lays out.
const ROOT_BOX: &[&str] = &[
    "width",
    "height",
    "max-width",
    "min-width",
    "max-height",
    "min-height",
    "margin",
    "margin-top",
    "margin-right",
    "margin-bottom",
    "margin-left",
    "display",
];

fn attr<'a>(attrs: &'a [Attribute], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|a| &*a.name.local == name && a.name.ns == ns!())
        .map(|a| &*a.value)
}

/// `#id` with a plain id, the only reference a preview may make.
fn local_ref(v: &str) -> Option<&str> {
    let id = v.trim().strip_prefix('#')?;
    (!id.is_empty()
        && id
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ':')))
    .then_some(id)
}

/// Every `url(...)` in `v` is `url(#id)` (quoted or not), and nothing that
/// could reach outside the document (escapes, at-rules) is in it.
fn urls_are_local(v: &str) -> bool {
    if v.contains(['\\', '@', '{', '}', '<', '>']) {
        return false;
    }
    let lower = v.to_ascii_lowercase();
    let mut rest = lower.as_str();
    while let Some(i) = rest.find("url(") {
        let after = &rest[i + 4..];
        let Some(end) = after.find(')') else {
            return false;
        };
        let inner = after[..end].trim().trim_matches(['"', '\'']);
        if local_ref(inner).is_none() {
            return false;
        }
        rest = &after[end + 1..];
    }
    // `image(`, `cross-fade(`, `element(`: CSS image functions usvg doesn't
    // read today; never let one through either.
    !(lower.contains("image(") || lower.contains("element(") || lower.contains("cross-fade("))
}

/// Which element a `style` is on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum StyleOf {
    /// The root, in the preview's markup: its box properties stay (the
    /// layout reads them).
    Root,
    /// The root of a [`standalone`] document: sized by the attributes.
    DocRoot,
    Inner,
}

/// A `style` attribute with only the allowed properties.
fn clean_style(css: &str, of: StyleOf) -> String {
    declarations(css)
        .into_iter()
        .filter(|(name, value)| {
            let name = name.as_str();
            let allowed = match of {
                StyleOf::Root => ATTRIBUTES.contains(&name) || ROOT_BOX.contains(&name),
                StyleOf::DocRoot => {
                    ATTRIBUTES.contains(&name) && !matches!(name, "width" | "height")
                }
                StyleOf::Inner => ATTRIBUTES.contains(&name),
            };
            allowed && name != "id" && urls_are_local(value)
        })
        .map(|(n, v)| format!("{n}:{v}"))
        .collect::<Vec<_>>()
        .join(";")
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

/// The element's SVG name when it's kept, `g` for an `<a>` (its children
/// draw, the link doesn't).
fn kept(node: &Handle) -> Option<&'static str> {
    let NodeData::Element { name, .. } = &node.data else {
        return None;
    };
    if name.ns != ns!(svg) {
        return None;
    }
    if &*name.local == "a" {
        return Some("g");
    }
    ELEMENTS.iter().copied().find(|e| *e == &*name.local)
}

/// What the walk learns before writing: ids, the size of each kept
/// subtree, and which subtrees hold a `<use>`.
struct Index {
    /// id -> (elements in its subtree, holds a `<use>`).
    ids: HashMap<String, (usize, bool)>,
}

fn index(root: &Handle, depth: usize, max_depth: usize) -> Index {
    fn walk(
        node: &Handle,
        depth: usize,
        max_depth: usize,
        ids: &mut HashMap<String, (usize, bool)>,
    ) -> (usize, bool) {
        let Some(tag) = kept(node) else {
            return (0, false);
        };
        let mut count = 1;
        let mut has_use = tag == "use";
        if depth < max_depth {
            for c in node.children.borrow().iter() {
                let (n, u) = walk(c, depth + 1, max_depth, ids);
                count += n;
                has_use |= u;
            }
        }
        if let NodeData::Element { attrs, .. } = &node.data
            && let Some(id) = attr(&attrs.borrow(), "id")
        {
            ids.entry(id.to_owned()).or_insert((count, has_use));
        }
        (count, has_use)
    }
    let mut ids = HashMap::new();
    walk(root, depth, max_depth, &mut ids);
    Index { ids }
}

/// How the root element is written.
#[derive(Clone, Copy, Default)]
struct RootOut {
    /// Declare the namespaces (a document of its own, not markup inside
    /// the preview's HTML).
    ns: bool,
    /// The root's size (px), replacing its own.
    size: Option<(f32, f32)>,
    /// A `viewBox` (`0 0 w h`) for a root that has none: an `<img>`'s SVG
    /// drawn at another size than its own scales to it (U08o).
    view_box: Option<(f32, f32)>,
}

struct Writer<'a> {
    index: &'a Index,
    elements: usize,
    use_budget: usize,
    /// Ids already written (a duplicate id is dropped, as the first wins).
    seen: HashSet<String>,
    max_depth: usize,
    root_out: RootOut,
}

impl Writer<'_> {
    fn node(&mut self, node: &Handle, depth: usize, root: bool, out: &mut String) {
        match &node.data {
            NodeData::Text { contents } => escape_text(&contents.borrow(), out),
            NodeData::Element { attrs, .. } => {
                let Some(tag) = kept(node) else {
                    return;
                };
                if self.elements >= MAX_ELEMENTS {
                    return;
                }
                let attrs = attrs.borrow();
                // A `<use>`: a local id, of an element without `<use>`
                // inside, within the budget.
                let mut href = None;
                if tag == "use" {
                    let target = use_href(&attrs).and_then(local_ref);
                    let Some((id, (size, nested))) = target.and_then(|id| {
                        self.index
                            .ids
                            .get_key_value(id)
                            .map(|(k, v)| (k.clone(), *v))
                    }) else {
                        return;
                    };
                    if nested || size > self.use_budget {
                        return;
                    }
                    self.use_budget -= size;
                    href = Some(id);
                } else if matches!(tag, "textPath" | "linearGradient" | "radialGradient") {
                    href = use_href(&attrs)
                        .and_then(local_ref)
                        .filter(|id| self.index.ids.contains_key(*id))
                        .map(str::to_owned);
                }
                self.elements += 1;
                out.push('<');
                out.push_str(tag);
                let doc = root.then_some(self.root_out).filter(|r| r.ns);
                let sized = doc.and_then(|r| r.size);
                if doc.is_some() {
                    out.push_str(
                        " xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\"",
                    );
                }
                if let Some((w, h)) = sized {
                    let _ = write!(out, " width=\"{w}\" height=\"{h}\"");
                }
                if let Some((w, h)) = doc.and_then(|r| r.view_box)
                    && attr(&attrs, "viewBox").is_none()
                {
                    let _ = write!(out, " viewBox=\"0 0 {w} {h}\"");
                }
                for a in attrs.iter() {
                    if a.name.ns != ns!() {
                        continue;
                    }
                    let name = &*a.name.local;
                    let value = &*a.value;
                    if sized.is_some() && matches!(name, "width" | "height") {
                        continue;
                    }
                    if name == "style" {
                        let of = match (root, doc) {
                            (true, Some(_)) => StyleOf::DocRoot,
                            (true, None) => StyleOf::Root,
                            _ => StyleOf::Inner,
                        };
                        let css = clean_style(value, of);
                        if !css.is_empty() {
                            out.push_str(" style=\"");
                            escape_attr(&css, out);
                            out.push('"');
                        }
                        continue;
                    }
                    if !ATTRIBUTES.contains(&name) || !urls_are_local(value) {
                        continue;
                    }
                    if name == "id" && !self.seen.insert(value.to_owned()) {
                        continue;
                    }
                    let _ = write!(out, " {name}=\"");
                    escape_attr(value, out);
                    out.push('"');
                }
                if let Some(id) = href {
                    out.push_str(" xlink:href=\"#");
                    escape_attr(&id, out);
                    out.push('"');
                }
                out.push('>');
                if depth < self.max_depth {
                    let text_ok = matches!(tag, "text" | "tspan" | "textPath");
                    for c in node.children.borrow().iter() {
                        if matches!(c.data, NodeData::Text { .. }) && !text_ok {
                            continue;
                        }
                        self.node(c, depth + 1, false, out);
                    }
                }
                let _ = write!(out, "</{tag}>");
            }
            _ => {}
        }
    }
}

/// An element's `href`, plain or `xlink:`.
fn use_href(attrs: &[Attribute]) -> Option<&str> {
    attrs
        .iter()
        .find(|a| &*a.name.local == "href" && (a.name.ns == ns!() || a.name.ns == ns!(xlink)))
        .map(|a| &*a.value)
}

/// Writes the allowlisted copy of the `<svg>` element `node` (see the
/// module doc), nested `depth` levels deep in the preview; elements past
/// `max_depth` are left out. `false` (and nothing written) when the result
/// is too big to draw.
pub fn write(node: &Handle, depth: usize, max_depth: usize, out: &mut String) -> bool {
    match copy(node, depth, max_depth, RootOut::default()) {
        Some(svg) => {
            out.push_str(&svg);
            true
        }
        None => false,
    }
}

/// The allowlisted copy of `node` as a standalone document whose root
/// viewport is `width` x `height` CSS px (the box the preview draws it
/// in): the namespaces declared, the root's own size replaced, its box
/// properties dropped. `None` when it's too big to draw.
pub fn standalone(
    node: &Handle,
    depth: usize,
    max_depth: usize,
    width: f32,
    height: f32,
) -> Option<String> {
    copy(
        node,
        depth,
        max_depth,
        RootOut {
            ns: true,
            size: Some((width, height)),
            view_box: None,
        },
    )
}

/// An `<img>`'s SVG (U08o) as a standalone document drawn `width` x
/// `height` CSS px: [`standalone`], and a root without a `viewBox` gets
/// `0 0 natural` so it scales to the box, as a browser draws an SVG image
/// at another size than its own.
pub fn standalone_image(
    node: &Handle,
    width: f32,
    height: f32,
    natural: Option<(f32, f32)>,
) -> Option<String> {
    copy(
        node,
        0,
        MAX_IMAGE_DEPTH,
        RootOut {
            ns: true,
            size: Some((width, height)),
            view_box: natural,
        },
    )
}

/// An `<img>`'s SVG (U08o), allowlisted, as a document of its own (its
/// namespaces declared, its own size kept): what the sanitizer writes back
/// into the image's `src` ([`data_url`]). `None` when it's too big.
pub fn image_document(node: &Handle) -> Option<String> {
    copy(
        node,
        0,
        MAX_IMAGE_DEPTH,
        RootOut {
            ns: true,
            size: None,
            view_box: None,
        },
    )
}

/// How deep an `<img>`'s SVG is copied: its own document, so the
/// preview's nesting doesn't count, with the preview's cap.
const MAX_IMAGE_DEPTH: usize = crate::preview_html::MAX_DEPTH;

/// The SVG namespace, which an SVG image's root must declare: without it
/// the browser's XML parser makes the root an unknown element and the
/// image doesn't load.
const SVG_NS: &str = "http://www.w3.org/2000/svg";

/// An `<img>`'s SVG markup (U08o) parsed, and its root `<svg>`: the first
/// element, in the SVG namespace, declaring it (`xmlns`), as an SVG
/// image's XML parse needs. The markup is read with the HTML parser (as
/// [`crate::preview_html::parse`]), so no DTD, entity or external
/// reference is ever expanded or fetched. The DOM owns the tree: keep it
/// while the root is used.
pub fn image_root(markup: &str) -> Option<(markup5ever_rcdom::RcDom, Handle)> {
    let dom = crate::preview_html::parse(markup);
    let html = dom.document.children.borrow().first().cloned()?;
    let first = html
        .children
        .borrow()
        .iter()
        .find(|n| matches!(n.data, NodeData::Element { .. }))
        .cloned()?;
    let NodeData::Element { name, attrs, .. } = &first.data else {
        return None;
    };
    let declared = attrs
        .borrow()
        .iter()
        .any(|a| a.name.ns == ns!(xmlns) && &*a.name.local == "xmlns" && a.value.trim() == SVG_NS);
    (name.ns == ns!(svg) && &*name.local == "svg" && declared).then_some((dom, first))
}

/// `doc` as a `data:image/svg+xml` URL, percent-encoded (`#`, `%`, quotes,
/// angle brackets, spaces and non-ASCII escaped, so the URL holds the whole
/// document and no fragment).
pub fn data_url(doc: &str) -> String {
    let mut out = String::with_capacity(doc.len() + 20);
    out.push_str("data:image/svg+xml,");
    for b in doc.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~/:=,;!*'()@".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn copy(node: &Handle, depth: usize, max_depth: usize, root_out: RootOut) -> Option<String> {
    let idx = index(node, depth, max_depth);
    let mut w = Writer {
        index: &idx,
        elements: 0,
        use_budget: USE_BUDGET,
        seen: HashSet::new(),
        max_depth,
        root_out,
    };
    let mut svg = String::new();
    w.node(node, depth, true, &mut svg);
    (!svg.is_empty() && svg.len() <= MAX_BYTES).then_some(svg)
}

/// A root size attribute: a number, `px` or not; percentages and other
/// units leave the size to the box.
fn size_attr(v: Option<&str>) -> Option<f32> {
    let v = v?.trim();
    let n = v.strip_suffix("px").unwrap_or(v);
    number(n.trim()).filter(|n| *n > 0.0 && *n <= 100_000.0)
}

/// The aspect ratio of a `viewBox` (`min-x min-y width height`).
fn view_box_ratio(v: Option<&str>) -> Option<f32> {
    let nums: Vec<f32> = v?
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .map(number)
        .collect::<Option<_>>()?;
    match nums.as_slice() {
        [_, _, w, h] if *w > 0.0 && *h > 0.0 => Some(w / h),
        _ => None,
    }
}

/// How an inline SVG sizes itself, as a browser sizes the replaced
/// element: its `width` / `height`, the `viewBox`'s ratio for the missing
/// one, else 300 x 150; with only a ratio it fills the line's width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SvgSize {
    /// A fixed size in px (still capped to the preview's width, keeping
    /// the ratio).
    Fixed { width: f32, height: f32 },
    /// The container's width, the height from the ratio (width / height).
    FillWidth { ratio: f32 },
}

impl SvgSize {
    pub fn of(width: Option<&str>, height: Option<&str>, view_box: Option<&str>) -> SvgSize {
        let (w, h, r) = (
            size_attr(width),
            size_attr(height),
            view_box_ratio(view_box),
        );
        match (w, h, r) {
            (Some(width), Some(height), _) => SvgSize::Fixed { width, height },
            (Some(width), None, Some(r)) => SvgSize::Fixed {
                width,
                height: width / r,
            },
            (Some(width), None, None) => SvgSize::Fixed {
                width,
                height: 150.0,
            },
            (None, Some(height), Some(r)) => SvgSize::Fixed {
                width: height * r,
                height,
            },
            (None, Some(height), None) => SvgSize::Fixed {
                width: 300.0,
                height,
            },
            (None, None, Some(ratio)) => SvgSize::FillWidth { ratio },
            (None, None, None) => SvgSize::Fixed {
                width: 300.0,
                height: 150.0,
            },
        }
    }

    pub fn ratio(&self) -> f32 {
        match *self {
            SvgSize::Fixed { width, height } => width / height,
            SvgSize::FillWidth { ratio } => ratio,
        }
    }
}

/// The device-pixel size to draw an SVG at, `scale` device pixels per
/// logical one, the longest side capped at [`MAX_RASTER`].
pub fn raster_size(width: f32, height: f32, scale: f32) -> (u32, u32) {
    let (w, h) = (width * scale, height * scale);
    let fit = (MAX_RASTER as f32 / w.max(h)).min(1.0);
    (
        ((w * fit).round() as u32).max(1),
        ((h * fit).round() as u32).max(1),
    )
}

thread_local! {
    static RESOLVER_CALLS: Cell<usize> = const { Cell::new(0) };
}

/// How many times usvg asked this thread's [`options`] to resolve an
/// `href` (every answer was "nothing"). Tests use it to see that a
/// sanitized preview never even asks.
pub fn resolver_calls() -> usize {
    RESOLVER_CALLS.with(Cell::get)
}

fn refused() {
    RESOLVER_CALLS.with(|c| c.set(c.get() + 1));
}

/// The font database: the bundled Geist and Geist Mono, from memory; every
/// generic family maps to them.
fn fonts() -> Arc<usvg::fontdb::Database> {
    static DB: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
        let mut db = usvg::fontdb::Database::new();
        for face in claudius_gpui_theme::fonts::FILES {
            db.load_font_data(face.data.to_vec());
        }
        let sans = claudius_gpui_theme::fonts::SANS;
        db.set_serif_family(sans);
        db.set_sans_serif_family(sans);
        db.set_cursive_family(sans);
        db.set_fantasy_family(sans);
        db.set_monospace_family(claudius_gpui_theme::fonts::MONO);
        Arc::new(db)
    });
    DB.clone()
}

/// usvg's options for a preview: no image `href` resolves (not a file, not
/// a data URL), no resources directory, no style sheet, fonts from
/// memory only; the default text is the canvas's sans face.
pub fn options() -> usvg::Options<'static> {
    usvg::Options {
        resources_dir: None,
        font_family: claudius_gpui_theme::fonts::SANS.to_owned(),
        font_size: 14.0,
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| {
                refused();
                None
            }),
            resolve_string: Box::new(|_, _| {
                refused();
                None
            }),
        },
        fontdb: fonts(),
        style_sheet: None,
        ..usvg::Options::default()
    }
}

/// An image drawn from an SVG document: `width` x `height` RGBA pixels,
/// premultiplied (tiny-skia's layout).
pub struct Raster {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Draws `doc` stretched to `width` x `height` device pixels with
/// [`options`]; `None` when it doesn't parse or the size is empty.
pub fn rasterize(doc: &str, width: u32, height: u32) -> Option<Raster> {
    let tree = usvg::Tree::from_data(doc.as_bytes(), &options()).ok()?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)?;
    let size = tree.size();
    let t = resvg::tiny_skia::Transform::from_scale(
        width as f32 / size.width(),
        height as f32 / size.height(),
    );
    resvg::render(&tree, t, &mut pixmap.as_mut());
    Some(Raster {
        width,
        height,
        rgba: pixmap.take(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use html5ever::tendril::TendrilSink as _;
    use html5ever::{ParseOpts, QualName, local_name, parse_fragment};
    use markup5ever_rcdom::RcDom;

    /// The first `<svg>` of `html`.
    fn svg_of(html: &str) -> (RcDom, Handle) {
        let context = QualName::new(None, ns!(html), local_name!("div"));
        let dom =
            parse_fragment(RcDom::default(), ParseOpts::default(), context, Vec::new()).one(html);
        fn find(n: &Handle) -> Option<Handle> {
            if let NodeData::Element { name, .. } = &n.data
                && &*name.local == "svg"
            {
                return Some(n.clone());
            }
            n.children.borrow().iter().find_map(find)
        }
        let svg = find(&dom.document).expect("an svg");
        (dom, svg)
    }

    /// The first `<svg>` of `html`, written back.
    fn clean(html: &str) -> String {
        let (_dom, svg) = svg_of(html);
        let mut out = String::new();
        assert!(write(&svg, 0, 128, &mut out));
        out
    }

    /// The first `<svg>` of `html` as a document sized `w` x `h`.
    fn doc(html: &str, w: f32, h: f32) -> String {
        let (_dom, svg) = svg_of(html);
        standalone(&svg, 0, 128, w, h).expect("drawn")
    }

    #[test]
    fn shapes_text_and_paint_servers_are_kept() {
        assert_eq!(
            clean(
                "<svg viewBox=\"0 0 10 10\" width=\"20\"><defs><linearGradient id=\"g\"><stop offset=\"0\" stop-color=\"red\"/></linearGradient></defs>\
                 <rect x=\"1\" width=\"2\" height=\"3\" fill=\"url(#g)\" rx=\"1\"/><circle r=\"4\" style=\"fill: blue; stroke: url( '#g' )\"/>\
                 <text x=\"1\" y=\"9\" font-size=\"3\">A &amp; <tspan>B</tspan></text></svg>"
            ),
            "<svg viewBox=\"0 0 10 10\" width=\"20\"><defs><linearGradient id=\"g\"><stop offset=\"0\" stop-color=\"red\"></stop></linearGradient></defs>\
             <rect x=\"1\" width=\"2\" height=\"3\" fill=\"url(#g)\" rx=\"1\"></rect><circle r=\"4\" style=\"fill:blue;stroke:url( '#g' )\"></circle>\
             <text x=\"1\" y=\"9\" font-size=\"3\">A &amp; <tspan>B</tspan></text></svg>"
        );
    }

    #[test]
    fn forbidden_elements_go_with_their_content() {
        let out = clean(
            "<svg><image href=\"file:///etc/passwd\" width=\"9\" height=\"9\"/>\
             <image xlink:href=\"https://evil.example/x.png\"/>\
             <foreignObject><div>html <img src=x onerror=alert(1)></div></foreignObject>\
             <script>alert(1)</script><style>@import url(https://evil.example/x.css);</style>\
             <filter id=\"f\"><feImage href=\"/etc/passwd\"/><feTurbulence numOctaves=\"99999\"/></filter>\
             <pattern id=\"p\"><rect/></pattern><animate attributeName=\"x\"/><set to=\"1\"/>\
             <font><glyph/></font><title>t</title><desc>d</desc><metadata>m</metadata>\
             <iframe src=\"https://evil.example\"></iframe><circle r=\"1\"/></svg>",
        );
        assert_eq!(out, "<svg><circle r=\"1\"></circle></svg>");
    }

    #[test]
    fn handlers_external_refs_and_urls_are_dropped() {
        let out = clean(
            "<svg onload=\"alert(1)\" class=\"c\" xmlns=\"http://www.w3.org/2000/svg\">\
             <a href=\"javascript:alert(1)\" xlink:href=\"https://e.test\"><rect onclick=\"x()\" filter=\"url(#f)\" width=\"1\"/></a>\
             <rect fill=\"url(https://evil.example/p.svg#g)\" stroke=\"url(#ok)\" width=\"2\"/>\
             <rect style=\"fill:url(file:///x#y); stroke: red; behavior: url(x.htc); width: 9px\" width=\"3\"/>\
             <rect style=\"fill: r\\65 d; stroke: blue\" width=\"4\"/>\
             <rect mask=\"url('#m') \" clip-path=\"url(other.svg#c)\" width=\"5\"/></svg>",
        );
        assert_eq!(
            out,
            "<svg><g><rect width=\"1\"></rect></g>\
             <rect stroke=\"url(#ok)\" width=\"2\"></rect>\
             <rect style=\"stroke:red;width:9px\" width=\"3\"></rect>\
             <rect style=\"stroke:blue\" width=\"4\"></rect>\
             <rect mask=\"url('#m') \" width=\"5\"></rect></svg>"
        );
        for bad in [
            "url(#a) url(http://x)",
            "image(x.png)",
            "url(#a",
            "@import x",
        ] {
            assert!(!urls_are_local(bad), "{bad}");
        }
        assert!(urls_are_local("url(#a) none"));
        assert!(urls_are_local("red"));
    }

    #[test]
    fn use_points_only_at_local_use_free_ids() {
        let out = clean(
            "<svg><defs><circle id=\"dot\" r=\"1\"/><g id=\"again\"><use href=\"#dot\"/></g></defs>\
             <use href=\"#dot\" x=\"1\"/><use xlink:href=\"#dot\" x=\"2\"/>\
             <use href=\"other.svg#dot\"/><use href=\"https://e.test/a.svg#dot\"/>\
             <use href=\"#missing\"/><use href=\"#again\"/><use/></svg>",
        );
        assert_eq!(
            out,
            "<svg><defs><circle id=\"dot\" r=\"1\"></circle><g id=\"again\"><use xlink:href=\"#dot\"></use></g></defs>\
             <use x=\"1\" xlink:href=\"#dot\"></use><use x=\"2\" xlink:href=\"#dot\"></use></svg>"
        );
        // textPath and gradient templates: local ids only.
        let out = clean(
            "<svg><path id=\"p\" d=\"M0 0H9\"/><linearGradient id=\"a\"/><linearGradient id=\"b\" href=\"#a\"/>\
             <linearGradient id=\"c\" href=\"x.svg#a\"/><text><textPath href=\"#p\">t</textPath><textPath href=\"file:///p\">u</textPath></text></svg>",
        );
        assert_eq!(
            out,
            "<svg><path id=\"p\" d=\"M0 0H9\"></path><linearGradient id=\"a\"></linearGradient>\
             <linearGradient id=\"b\" xlink:href=\"#a\"></linearGradient><linearGradient id=\"c\"></linearGradient>\
             <text><textPath xlink:href=\"#p\">t</textPath><textPath>u</textPath></text></svg>"
        );
    }

    #[test]
    fn use_expansion_is_budgeted() {
        // 400 rects referenced 100 times: 40,400 copies, past the budget.
        let rects = "<rect width=\"1\"/>".repeat(400);
        let uses = "<use href=\"#big\"/>".repeat(100);
        let out = clean(&format!("<svg><g id=\"big\">{rects}</g>{uses}</svg>"));
        let copied = out.matches("<use").count();
        assert_eq!(copied, USE_BUDGET / 401);
        // Too many elements: the rest are left out.
        let many = "<rect/>".repeat(MAX_ELEMENTS + 50);
        let out = clean(&format!("<svg>{many}</svg>"));
        assert_eq!(out.matches("<rect").count(), MAX_ELEMENTS - 1);
    }

    #[test]
    fn a_reference_is_a_hash_and_a_plain_name() {
        // A bare `x` is a relative URL (another file), not `#x`; an id is a
        // name, so `#a/b` or `#a b` refer to nothing.
        let out = clean(
            "<svg><circle id=\"x\" r=\"1\"/><use href=\"x\"/>\
             <rect fill=\"url(x)\" width=\"1\"/><rect fill=\"url(#a/b)\" width=\"2\"/>\
             <rect fill=\"url(#a b)\" width=\"3\"/><linearGradient href=\"#nowhere\"/></svg>",
        );
        assert_eq!(
            out,
            "<svg><circle id=\"x\" r=\"1\"></circle><rect width=\"1\"></rect>\
             <rect width=\"2\"></rect><rect width=\"3\"></rect><linearGradient></linearGradient></svg>"
        );
        assert_eq!(local_ref(" #a-b_c.d:e "), Some("a-b_c.d:e"));
        for bad in ["a", "#", "#a/b", "#a\"b", "##a"] {
            assert_eq!(local_ref(bad), None, "{bad}");
        }
    }

    #[test]
    fn nesting_past_the_depth_cap_is_left_out() {
        let (_dom, svg) = svg_of(&format!("<svg>{}</svg>", "<g>".repeat(10)));
        let mut out = String::new();
        assert!(write(&svg, 0, 4, &mut out));
        assert_eq!(out.matches("<g>").count(), 4, "{out}");
        let mut deeper = String::new();
        assert!(write(&svg, 2, 4, &mut deeper));
        assert_eq!(deeper.matches("<g>").count(), 2, "{deeper}");
    }

    #[test]
    fn duplicate_ids_and_stray_text_are_dropped() {
        assert_eq!(
            clean("<svg>stray<g id=\"a\">x</g><g id=\"a\"></g><text>kept</text></svg>"),
            "<svg><g id=\"a\"></g><g></g><text>kept</text></svg>"
        );
    }

    #[test]
    fn an_image_root_is_a_namespaced_svg_and_scales_to_its_box() {
        let (_dom, root) = image_root(
            "<?xml version=\"1.0\"?>\n<!DOCTYPE svg [<!ENTITY x \"boom\">]><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"20\"><text>&x;</text></svg>",
        )
        .expect("a root");
        // No DTD entity is expanded (the HTML parser reads it).
        let d = standalone_image(&root, 80.0, 40.0, Some((40.0, 20.0))).unwrap();
        assert_eq!(
            d,
            "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"80\" height=\"40\" viewBox=\"0 0 40 20\"><text>&amp;x;</text></svg>"
        );
        // Its own viewBox stays.
        let (_dom, root) = image_root(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 4 2\" width=\"40\"></svg>",
        )
        .unwrap();
        let d = standalone_image(&root, 8.0, 4.0, Some((40.0, 20.0))).unwrap();
        assert!(
            d.ends_with("width=\"8\" height=\"4\" viewBox=\"0 0 4 2\"></svg>"),
            "{d}"
        );
        // Kept as its own document: the namespaces and its size.
        assert_eq!(
            image_document(&root).unwrap(),
            "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" viewBox=\"0 0 4 2\" width=\"40\"></svg>"
        );
        for bad in [
            "<svg width=\"1\"></svg>",
            "<svg xmlns=\"http://www.w3.org/1999/xhtml\"></svg>",
            "<g xmlns=\"http://www.w3.org/2000/svg\"></g>",
            "<p>x</p><svg xmlns=\"http://www.w3.org/2000/svg\"></svg>",
            "",
        ] {
            assert!(image_root(bad).is_none(), "{bad}");
        }
        // Drawn: scaled to the box.
        let (_dom, root) = image_root(
            "<svg xmlns='http://www.w3.org/2000/svg' width='2' height='1'><rect width='1' height='1' fill='#f00'/><rect x='1' width='1' height='1' fill='#00f'/></svg>",
        )
        .unwrap();
        let d = standalone_image(&root, 20.0, 10.0, Some((2.0, 1.0))).unwrap();
        let r = rasterize(&d, 20, 10).unwrap();
        assert_eq!(pixel(&r, 5, 5), [255, 0, 0, 255]);
        assert_eq!(pixel(&r, 15, 5), [0, 0, 255, 255]);
    }

    #[test]
    fn a_data_url_holds_the_whole_document() {
        let doc = "<svg a=\"#x 100%\">\u{e9}&amp;</svg>";
        let url = data_url(doc);
        assert_eq!(
            url,
            "data:image/svg+xml,%3Csvg%20a=%22%23x%20100%25%22%3E%C3%A9%26amp;%3C/svg%3E"
        );
        assert_eq!(crate::preview_html::svg_data(&url).as_deref(), Some(doc));
    }

    #[test]
    fn the_root_style_keeps_its_box() {
        assert_eq!(
            clean("<svg style=\"width:100%;max-width:300px;fill:red;position:fixed\"></svg>"),
            "<svg style=\"width:100%;max-width:300px;fill:red\"></svg>"
        );
        assert_eq!(
            clean("<svg><g style=\"width:1px;margin:2px;fill:red\"></g></svg>"),
            "<svg><g style=\"width:1px;fill:red\"></g></svg>"
        );
    }

    #[test]
    fn sizes_follow_the_replaced_element_rules() {
        let s = |w, h, v| SvgSize::of(w, h, v);
        assert_eq!(
            s(Some("200"), Some("100px"), None),
            SvgSize::Fixed {
                width: 200.0,
                height: 100.0
            }
        );
        assert_eq!(
            s(Some("200"), None, Some("0 0 40 10")),
            SvgSize::Fixed {
                width: 200.0,
                height: 50.0
            }
        );
        assert_eq!(
            s(None, Some("50"), Some("0,0,40,10")),
            SvgSize::Fixed {
                width: 200.0,
                height: 50.0
            }
        );
        assert_eq!(
            s(None, None, Some("0 0 40 10")),
            SvgSize::FillWidth { ratio: 4.0 }
        );
        assert_eq!(
            s(None, None, None),
            SvgSize::Fixed {
                width: 300.0,
                height: 150.0
            }
        );
        assert_eq!(
            s(Some("100%"), None, Some("0 0 2 1")),
            SvgSize::FillWidth { ratio: 2.0 }
        );
        assert_eq!(
            s(Some("50"), None, None),
            SvgSize::Fixed {
                width: 50.0,
                height: 150.0
            }
        );
        assert_eq!(
            s(None, Some("10"), None),
            SvgSize::Fixed {
                width: 300.0,
                height: 10.0
            }
        );
        assert_eq!(
            s(Some("-5"), Some("inf"), Some("0 0 0 1")),
            SvgSize::Fixed {
                width: 300.0,
                height: 150.0
            }
        );
        assert_eq!(raster_size(100.0, 50.0, 2.0), (200, 100));
        assert_eq!(raster_size(4000.0, 1000.0, 2.0), (MAX_RASTER, 512));
        assert_eq!(raster_size(0.1, 0.1, 1.0), (1, 1));
        assert_eq!(SvgSize::FillWidth { ratio: 3.0 }.ratio(), 3.0);
    }

    fn pixel(r: &Raster, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * r.width + x) * 4) as usize;
        [r.rgba[i], r.rgba[i + 1], r.rgba[i + 2], r.rgba[i + 3]]
    }

    #[test]
    fn a_sanitized_svg_draws() {
        let d = doc(
            "<svg width=\"20\" height=\"10\" viewBox=\"0 0 20 10\" style=\"width:50%;fill:red\"><rect width=\"10\" height=\"10\" fill=\"#ff0000\"/>\
             <use href=\"#b\"/><defs><rect id=\"b\" x=\"10\" width=\"10\" height=\"10\" fill=\"blue\"/></defs></svg>",
            40.0,
            20.0,
        );
        assert!(
            d.starts_with(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"40\" height=\"20\" viewBox=\"0 0 20 10\" style=\"fill:red\">"
            ),
            "{d}"
        );
        let r = rasterize(&d, 80, 40).expect("drawn");
        assert_eq!((r.width, r.height), (80, 40));
        assert_eq!(pixel(&r, 10, 20), [255, 0, 0, 255]);
        assert_eq!(pixel(&r, 70, 20), [0, 0, 255, 255]);
        assert!(rasterize("<svg", 10, 10).is_none());
        assert!(rasterize(&d, 0, 10).is_none());
    }

    #[test]
    fn without_a_view_box_user_units_are_css_px() {
        // A browser draws `r=4` as 4 px in the default 300 x 150 box.
        let d = doc("<svg><circle r=\"4\" fill=\"#000\"/></svg>", 300.0, 150.0);
        let r = rasterize(&d, 300, 150).unwrap();
        assert_eq!(pixel(&r, 1, 1)[3], 255);
        assert_eq!(pixel(&r, 6, 6)[3], 0);
        assert_eq!(pixel(&r, 150, 75)[3], 0);
    }

    #[test]
    fn text_draws_from_the_bundled_fonts_only() {
        let db = fonts();
        assert_eq!(db.len(), claudius_gpui_theme::fonts::FILES.len());
        for face in db.faces() {
            assert!(
                matches!(face.source, usvg::fontdb::Source::Binary(_)),
                "{:?} is loaded from memory",
                face.families
            );
        }
        let d = doc(
            "<svg width=\"60\" height=\"20\"><text x=\"0\" y=\"16\" font-size=\"16\" font-family=\"Arial, serif\">Hi</text></svg>",
            60.0,
            20.0,
        );
        let r = rasterize(&d, 60, 20).unwrap();
        assert!(r.rgba.chunks(4).any(|p| p[3] > 0), "the text drew");
    }

    /// Raw documents, past the sanitizer: the options alone keep every
    /// `href` from reaching a file (or anything else).
    #[test]
    fn the_options_never_resolve_an_href() {
        let dir = std::env::temp_dir().join(format!("u08h-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // A real, readable PNG (1x1 red): the default resolver would draw it.
        let png = dir.join("red.png");
        let mut bytes = Vec::new();
        image::RgbaImage::from_pixel(1, 1, image::Rgba([255, 0, 0, 255]))
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        std::fs::write(&png, &bytes).unwrap();
        let path = png.display().to_string();
        let data = format!("data:image/png;base64,{}", base64_encode(&bytes));
        let before = resolver_calls();
        for href in [path.clone(), format!("file://{path}"), data.clone()] {
            let doc = format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"10\" height=\"10\">\
                 <image href=\"{href}\" width=\"10\" height=\"10\"/>\
                 <image xlink:href=\"{href}\" width=\"10\" height=\"10\"/>\
                 <filter id=\"f\"><feImage href=\"{href}\"/></filter><rect width=\"10\" height=\"10\" filter=\"url(#f)\" fill=\"none\"/></svg>"
            );
            // usvg drops an unresolved image (and a filter whose image
            // didn't resolve); either way nothing of the file draws.
            if let Some(r) = rasterize(&doc, 10, 10) {
                assert!(r.rgba.iter().all(|b| *b == 0), "{href}: nothing drawn");
            }
        }
        assert!(resolver_calls() > before, "usvg asked, and was refused");
        // The same documents through the sanitizer: usvg never even asks.
        let calls = resolver_calls();
        for href in [path.as_str(), data.as_str()] {
            let d = doc(
                &format!(
                    "<svg width=\"10\" height=\"10\"><image href=\"{href}\" width=\"10\" height=\"10\"/><rect width=\"1\" height=\"1\"/></svg>"
                ),
                10.0,
                10.0,
            );
            assert!(!d.contains("<image"), "{d}");
            let r = rasterize(&d, 10, 10).unwrap();
            assert_eq!(pixel(&r, 0, 0)[3], 255);
        }
        assert_eq!(resolver_calls(), calls);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn base64_encode(bytes: &[u8]) -> String {
        const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let b = [
                chunk[0],
                chunk.get(1).copied().unwrap_or(0),
                chunk.get(2).copied().unwrap_or(0),
            ];
            let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
            for i in 0..4 {
                if i <= chunk.len() {
                    out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
                } else {
                    out.push('=');
                }
            }
        }
        out
    }
}
