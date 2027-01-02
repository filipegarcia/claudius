//! Inline `<svg>` in the HTML preview (U08h): an allowlisted copy of the
//! subtree, drawn as an image by resvg (the renderer gpui itself uses for
//! SVG) with options that can't reach a file or the network.
//!
//! [`write`] is the sanitizer's half: it writes the `<svg>` subtree back
//! with only what draws offline. Kept: the shapes, text, groups, `<defs>`,
//! `<symbol>`, gradients, clip paths, masks, markers, filters (every
//! primitive usvg draws but `<feImage>`) and patterns (U08n), with their
//! geometry, presentation and effect attributes. Dropped with their
//! content: `<image>`, `<feImage>` (it can name a file or a URL),
//! `<foreignObject>`, `<script>`, `<style>`, animation, fonts and every
//! element outside the list. Attributes: no `on*`, no `class`; an `href` /
//! `xlink:href` only as a `#fragment` (a pattern's only to another of the
//! same SVG); a `url()` only as `url(#id)`; a `style` keeps only the
//! presentation properties, under the same rules. A `<use>` must point at
//! an element of the same SVG that holds no `<use>` itself, within an
//! expansion budget, so a preview can't build an exponential tree.
//!
//! Filters and patterns cost pixels: [`rasterize`] measures what the
//! parsed tree would make resvg do ([`effect_cost`]: filter regions times
//! primitive weights, blur radii, pattern tiles and their nesting, after
//! `<use>` expansion) and, over any cap ([`EffectCost::fits`]), draws the
//! SVG without them, so a hostile preview can't stall the UI thread.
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

/// The caps on an SVG's filters and patterns (U08n), in device pixels of
/// its raster: past any, it draws without them. Primitives in one
/// `<filter>`.
pub const MAX_PRIMITIVES: usize = 16;
/// Filter applications (each filtered element, `<use>` copies included).
pub const MAX_FILTERS: usize = 32;
/// One application's filter region (twice the largest raster: resvg
/// allows a region five times the canvas each way).
pub const MAX_FILTER_REGION: f64 = 2.0 * (MAX_RASTER as f64) * (MAX_RASTER as f64);
/// A blur's (or drop shadow's) standard deviation.
pub const MAX_BLUR: f32 = 256.0;
/// The filters' work: each application's region times its primitives'
/// weights ([`primitive_weight`]).
pub const MAX_FILTER_WORK: f64 = 12.0e6;
/// Pattern tiles drawn (each painted fill or stroke draws its pattern's
/// tile again, a pattern inside a tile too).
pub const MAX_PATTERN_TILES: usize = 256;
/// Patterns nested in patterns' tiles, this deep at most.
pub const MAX_PATTERN_DEPTH: usize = 3;
/// One tile (the largest raster).
pub const MAX_TILE: f64 = (MAX_RASTER as f64) * (MAX_RASTER as f64);
/// The patterns' work: each tile's pixels times one plus the nodes drawn
/// into it.
pub const MAX_PATTERN_WORK: f64 = 16.0e6;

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

/// Effect elements (U08n), drawn as themselves too; what
/// [`without_effects`] leaves out.
const EFFECTS: &[&str] = &[
    "filter",
    "feBlend",
    "feColorMatrix",
    "feComponentTransfer",
    "feFuncR",
    "feFuncG",
    "feFuncB",
    "feFuncA",
    "feComposite",
    "feConvolveMatrix",
    "feDiffuseLighting",
    "feSpecularLighting",
    "feDistantLight",
    "fePointLight",
    "feSpotLight",
    "feDisplacementMap",
    "feDropShadow",
    "feFlood",
    "feGaussianBlur",
    "feMerge",
    "feMergeNode",
    "feMorphology",
    "feOffset",
    "feTile",
    "feTurbulence",
    "pattern",
];

/// The filter primitives' and patterns' own attributes (U08n): attributes
/// only, never `style` properties.
const EFFECT_ATTRIBUTES: &[&str] = &[
    "filterUnits",
    "primitiveUnits",
    "in",
    "in2",
    "result",
    "mode",
    "type",
    "values",
    "tableValues",
    "slope",
    "intercept",
    "amplitude",
    "exponent",
    "operator",
    "k1",
    "k2",
    "k3",
    "k4",
    "order",
    "kernelMatrix",
    "divisor",
    "bias",
    "targetX",
    "targetY",
    "edgeMode",
    "kernelUnitLength",
    "preserveAlpha",
    "surfaceScale",
    "diffuseConstant",
    "specularConstant",
    "specularExponent",
    "azimuth",
    "elevation",
    "z",
    "pointsAtX",
    "pointsAtY",
    "pointsAtZ",
    "limitingConeAngle",
    "scale",
    "xChannelSelector",
    "yChannelSelector",
    "stdDeviation",
    "radius",
    "baseFrequency",
    "numOctaves",
    "seed",
    "stitchTiles",
    "patternUnits",
    "patternContentUnits",
    "patternTransform",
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
    // U08n: the effect properties.
    "filter",
    "flood-color",
    "flood-opacity",
    "lighting-color",
    "color-interpolation-filters",
    "color-interpolation",
];

/// The presentation attributes [`without_effects`] leaves out.
const EFFECT_PROPERTIES: &[&str] = &["filter"];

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

/// A `style` attribute with only the allowed properties (and no effect
/// when `plain`).
fn clean_style(css: &str, of: StyleOf, plain: bool) -> String {
    declarations(css)
        .into_iter()
        .filter(|(name, value)| {
            let name = name.as_str();
            if plain && EFFECT_PROPERTIES.contains(&name) {
                return false;
            }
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
    ELEMENTS
        .iter()
        .chain(EFFECTS)
        .copied()
        .find(|e| *e == &*name.local)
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
    /// Leave the filters and patterns out (U08n: over their budget).
    plain: bool,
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
                if self.elements >= MAX_ELEMENTS || (self.root_out.plain && EFFECTS.contains(&tag))
                {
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
                } else if matches!(
                    tag,
                    "textPath" | "linearGradient" | "radialGradient" | "pattern"
                ) {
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
                        let css = clean_style(value, of, self.root_out.plain);
                        if !css.is_empty() {
                            out.push_str(" style=\"");
                            escape_attr(&css, out);
                            out.push('"');
                        }
                        continue;
                    }
                    let plain = self.root_out.plain;
                    let allowed = (ATTRIBUTES.contains(&name)
                        && !(plain && EFFECT_PROPERTIES.contains(&name)))
                        || (!plain && EFFECT_ATTRIBUTES.contains(&name));
                    if !allowed || !urls_are_local(value) {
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
            plain: false,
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
            plain: false,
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
            plain: false,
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
    static EFFECTS_DROPPED: Cell<usize> = const { Cell::new(0) };
}

/// How many SVGs this thread drew without their filters and patterns
/// (over their caps).
pub fn effects_dropped() -> usize {
    EFFECTS_DROPPED.with(Cell::get)
}

/// `doc` (a standalone document [`rasterize`] takes) without its filters
/// and patterns: the allowlist again, effects left out. Read with the
/// HTML parser as [`image_root`] reads an image's SVG (nothing fetched or
/// expanded).
pub fn without_effects(doc: &str) -> Option<String> {
    let (_dom, root) = image_root(doc)?;
    copy(
        &root,
        0,
        crate::preview_html::MAX_DEPTH + 8,
        RootOut {
            ns: true,
            size: None,
            view_box: None,
            plain: true,
        },
    )
}

/// What an SVG's filters and patterns would make resvg do (U08n), in
/// device pixels of its raster, measured on the parsed tree (so `<use>`
/// copies and CSS filter functions count). See the `MAX_*` caps.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EffectCost {
    /// Filter applications.
    pub filters: usize,
    /// The most primitives in one applied filter.
    pub primitives: usize,
    /// The largest filter region.
    pub region: f64,
    /// The largest blur standard deviation.
    pub blur: f32,
    /// Σ region × primitive weights.
    pub filter_work: f64,
    /// A primitive that is never allowed (an `feImage`) is applied.
    pub forbidden: bool,
    /// Pattern tiles drawn.
    pub tiles: usize,
    /// The deepest pattern nesting (1: a pattern in the drawing).
    pub depth: usize,
    /// The largest tile.
    pub tile: f64,
    /// Σ tile × (1 + nodes drawn into it).
    pub pattern_work: f64,
}

impl EffectCost {
    /// Within every cap.
    pub fn fits(&self) -> bool {
        !self.forbidden
            && self.filters <= MAX_FILTERS
            && self.primitives <= MAX_PRIMITIVES
            && self.region <= MAX_FILTER_REGION
            && self.blur <= MAX_BLUR
            && self.filter_work <= MAX_FILTER_WORK
            && self.tiles <= MAX_PATTERN_TILES
            && self.depth <= MAX_PATTERN_DEPTH
            && self.tile <= MAX_TILE
            && self.pattern_work <= MAX_PATTERN_WORK
    }
}

/// [`EffectCost`] of `tree` drawn with `ts` onto a `size` raster, walking
/// it as resvg renders it: a group's transform onto its parent's, a
/// filter's region in its group's space clipped to the layer resvg allows
/// (the canvas widened twice its size each way), a pattern's tile scaled
/// as `render_pattern_pixmap` scales it and its content drawn into it.
pub fn effect_cost(
    tree: &usvg::Tree,
    ts: resvg::tiny_skia::Transform,
    size: (u32, u32),
) -> EffectCost {
    let mut cost = EffectCost::default();
    let (w, h) = (size.0 as f32, size.1 as f32);
    let layer = usvg::Rect::from_xywh(-2.0 * w, -2.0 * h, 5.0 * w, 5.0 * h);
    walk_cost(tree.root(), ts, layer, 0, &mut cost);
    cost
}

/// How many nodes a group draws (itself and everything under it).
fn nodes(g: &usvg::Group) -> usize {
    1 + g
        .children()
        .iter()
        .map(|n| match n {
            usvg::Node::Group(g) => nodes(g),
            usvg::Node::Text(t) => nodes(t.flattened()),
            _ => 1,
        })
        .sum::<usize>()
}

fn walk_cost(
    g: &usvg::Group,
    parent: resvg::tiny_skia::Transform,
    layer: Option<usvg::Rect>,
    depth: usize,
    cost: &mut EffectCost,
) {
    // Past a cap the SVG draws plain anyway: stop counting.
    if !cost.fits() {
        return;
    }
    let ts = parent.pre_concat(g.transform());
    for f in g.filters() {
        cost.filters += 1;
        cost.primitives = cost.primitives.max(f.primitives().len());
        let region = f
            .rect()
            .transform(ts)
            .and_then(|r| layer.and_then(|l| r.to_rect().intersect(&l)))
            .map_or(0.0, |r| f64::from(r.width()) * f64::from(r.height()));
        cost.region = cost.region.max(region);
        let (sx, sy) = ts.get_scale();
        let (rw, rh) = f
            .rect()
            .transform(ts)
            .map_or((0.0, 0.0), |r| (r.width(), r.height()));
        for p in f.primitives() {
            match primitive_weight(p.kind(), (sx, sy), (rw, rh)) {
                Some((weight, blur)) => {
                    cost.blur = cost.blur.max(blur);
                    cost.filter_work += region * weight;
                }
                None => cost.forbidden = true,
            }
        }
    }
    if let Some(c) = g.clip_path() {
        walk_cost(c.root(), ts.pre_concat(c.transform()), layer, depth, cost);
    }
    if let Some(m) = g.mask() {
        walk_cost(m.root(), ts, layer, depth, cost);
    }
    for n in g.children() {
        match n {
            usvg::Node::Group(c) => walk_cost(c, ts, layer, depth, cost),
            usvg::Node::Text(t) => walk_cost(t.flattened(), ts, layer, depth, cost),
            usvg::Node::Path(p) => {
                let paints = p
                    .fill()
                    .map(|f| f.paint())
                    .into_iter()
                    .chain(p.stroke().map(|s| s.paint()));
                for paint in paints {
                    if let usvg::Paint::Pattern(pat) = paint {
                        pattern_cost(pat, ts, depth + 1, cost);
                    }
                }
            }
            usvg::Node::Image(_) => {}
        }
    }
}

/// One drawing of `pat`'s tile under `ts` (resvg's `render_pattern_pixmap`)
/// at nesting `depth`.
fn pattern_cost(
    pat: &usvg::Pattern,
    ts: resvg::tiny_skia::Transform,
    depth: usize,
    cost: &mut EffectCost,
) {
    cost.tiles += 1;
    cost.depth = cost.depth.max(depth);
    let (sx, sy) = ts.pre_concat(pat.transform()).get_scale();
    let r = pat.rect();
    let tile = f64::from((r.width() * sx).round()) * f64::from((r.height() * sy).round());
    cost.tile = cost.tile.max(tile);
    cost.pattern_work += tile * nodes(pat.root()) as f64;
    if cost.fits() {
        // Its content draws into the tile at the tile's scale, with its
        // own effects (a filter in a tile is a filter too).
        let inner = resvg::tiny_skia::Transform::from_scale(sx, sy);
        let tile_rect = usvg::Rect::from_xywh(
            -2.0 * r.width() * sx,
            -2.0 * r.height() * sy,
            5.0 * r.width() * sx,
            5.0 * r.height() * sy,
        );
        walk_cost(pat.root(), inner, tile_rect, depth, cost);
    }
}

/// A filter primitive's weight (work per region pixel, resvg's loops) and
/// its blur's standard deviation (device px), under a transform scaling by
/// `scale`, in a region `region` px wide and tall; `None` for one never
/// drawn (`feImage`).
pub fn primitive_weight(
    kind: &usvg::filter::Kind,
    scale: (f32, f32),
    region: (f32, f32),
) -> Option<(f64, f32)> {
    use usvg::filter::Kind;
    let (sx, sy) = (scale.0.abs(), scale.1.abs());
    Some(match kind {
        Kind::ColorMatrix(_)
        | Kind::ComponentTransfer(_)
        | Kind::Flood(_)
        | Kind::Offset(_)
        | Kind::Tile(_) => (1.0, 0.0),
        Kind::Blend(_) | Kind::Composite(_) | Kind::DisplacementMap(_) => (2.0, 0.0),
        Kind::Merge(m) => (m.inputs().len().max(1) as f64, 0.0),
        // Three box passes each way (or the IIR's two), whatever the radius.
        Kind::GaussianBlur(b) => (
            6.0,
            (b.std_dev_x().get() * sx).max(b.std_dev_y().get() * sy),
        ),
        // A blur, an offset, a flood and a composite.
        Kind::DropShadow(d) => (
            10.0,
            (d.std_dev_x().get() * sx).max(d.std_dev_y().get() * sy),
        ),
        Kind::ConvolveMatrix(c) => (f64::from(c.matrix().columns() * c.matrix().rows()), 0.0),
        // Every pixel visits its whole window (resvg's loops).
        Kind::Morphology(m) => {
            let cols = ((m.radius_x().get() * sx).ceil() * 2.0)
                .min(region.0)
                .max(1.0);
            let rows = ((m.radius_y().get() * sy).ceil() * 2.0)
                .min(region.1)
                .max(1.0);
            (f64::from(cols) * f64::from(rows), 0.0)
        }
        // Its per-pixel setup, then a noise lookup per octave.
        Kind::Turbulence(t) => (8.0 + 8.0 * f64::from(t.num_octaves().max(1)), 0.0),
        Kind::DiffuseLighting(_) | Kind::SpecularLighting(_) => (12.0, 0.0),
        Kind::Image(_) => return None,
    })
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
        for face in &claudius_gpui_theme::fonts::FILES {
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
/// [`options`]; `None` when it doesn't parse or the size is empty. Its
/// filters and patterns over their caps ([`effect_cost`]), it draws
/// without them ([`without_effects`]).
pub fn rasterize(doc: &str, width: u32, height: u32) -> Option<Raster> {
    let opts = options();
    let mut tree = usvg::Tree::from_data(doc.as_bytes(), &opts).ok()?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)?;
    let size = tree.size();
    let t = resvg::tiny_skia::Transform::from_scale(
        width as f32 / size.width(),
        height as f32 / size.height(),
    );
    if !effect_cost(&tree, t, (width, height)).fits() {
        EFFECTS_DROPPED.with(|c| c.set(c.get() + 1));
        tree = usvg::Tree::from_data(without_effects(doc)?.as_bytes(), &opts).ok()?;
    }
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
             <filter id=\"f\"><feImage href=\"/etc/passwd\"/><feImage href=\"#c\"/></filter>\
             <animate attributeName=\"x\"/><set to=\"1\"/>\
             <font><glyph/></font><title>t</title><desc>d</desc><metadata>m</metadata>\
             <iframe src=\"https://evil.example\"></iframe><circle r=\"1\"/></svg>",
        );
        assert_eq!(
            out,
            "<svg><filter id=\"f\"></filter><circle r=\"1\"></circle></svg>"
        );
    }

    #[test]
    fn filters_and_patterns_are_kept_but_fe_image() {
        // U08n: every primitive usvg draws, with its attributes; `feImage`
        // (a file, a URL, a data URL or an element) goes; a pattern's
        // `href` only to another of the same SVG.
        let out = clean(concat!(
            "<svg><filter id=\"f\" x=\"-10%\" filterUnits=\"userSpaceOnUse\" primitiveUnits=\"objectBoundingBox\">",
            "<feGaussianBlur in=\"SourceGraphic\" stdDeviation=\"2 3\" result=\"b\"/>",
            "<feOffset dx=\"1\" dy=\"2\"/><feFlood flood-color=\"red\" flood-opacity=\".5\"/>",
            "<feComposite in2=\"b\" operator=\"arithmetic\" k1=\"1\" k2=\"0\" k3=\"0\" k4=\"0\"/>",
            "<feColorMatrix type=\"saturate\" values=\"0.2\"/>",
            "<feComponentTransfer><feFuncR type=\"table\" tableValues=\"0 1\"/><feFuncA type=\"linear\" slope=\"2\" intercept=\"0\"/></feComponentTransfer>",
            "<feConvolveMatrix order=\"3\" kernelMatrix=\"0 1 0 1 -4 1 0 1 0\" edgeMode=\"none\"/>",
            "<feMorphology operator=\"dilate\" radius=\"1\"/><feTurbulence baseFrequency=\"0.05\" numOctaves=\"2\" seed=\"3\" stitchTiles=\"stitch\" type=\"fractalNoise\"/>",
            "<feDisplacementMap scale=\"4\" xChannelSelector=\"R\" yChannelSelector=\"G\"/>",
            "<feDiffuseLighting surfaceScale=\"2\" diffuseConstant=\"1\" lighting-color=\"#fff\"><feDistantLight azimuth=\"45\" elevation=\"30\"/></feDiffuseLighting>",
            "<feSpecularLighting specularExponent=\"20\"><fePointLight x=\"1\" y=\"2\" z=\"3\"/></feSpecularLighting>",
            "<feMerge><feMergeNode in=\"b\"/></feMerge><feTile/><feDropShadow dx=\"1\" stdDeviation=\"1\"/>",
            "<feBlend mode=\"multiply\" in2=\"b\"/>",
            "<feImage href=\"https://evil.example/x.png\"/><feImage xlink:href=\"data:image/png;base64,AAAA\"/></filter>",
            "<pattern id=\"p\" width=\"4\" height=\"4\" patternUnits=\"userSpaceOnUse\" patternTransform=\"rotate(45)\"><rect width=\"2\" height=\"4\"/></pattern>",
            "<pattern id=\"q\" href=\"#p\"/><pattern id=\"r\" href=\"x.svg#p\"/><pattern id=\"s\" href=\"https://e.test/#p\"/>",
            "<rect filter=\"url(#f)\" fill=\"url(#q)\" style=\"filter:url(#f) blur(2px)\" width=\"9\" height=\"9\"/></svg>"
        ));
        for kept in [
            "<feGaussianBlur in=\"SourceGraphic\" stdDeviation=\"2 3\" result=\"b\">",
            "filterUnits=\"userSpaceOnUse\" primitiveUnits=\"objectBoundingBox\"",
            "<feFlood flood-color=\"red\" flood-opacity=\".5\">",
            "k1=\"1\"",
            "<feFuncR type=\"table\" tableValues=\"0 1\">",
            "kernelMatrix=\"0 1 0 1 -4 1 0 1 0\"",
            "<feMorphology operator=\"dilate\" radius=\"1\">",
            "numOctaves=\"2\" seed=\"3\" stitchTiles=\"stitch\"",
            "xChannelSelector=\"R\"",
            "<feDistantLight azimuth=\"45\" elevation=\"30\">",
            "<fePointLight x=\"1\" y=\"2\" z=\"3\">",
            "<feMergeNode in=\"b\">",
            "<feTile>",
            "<feDropShadow dx=\"1\" stdDeviation=\"1\">",
            "<feBlend mode=\"multiply\" in2=\"b\">",
            "patternUnits=\"userSpaceOnUse\" patternTransform=\"rotate(45)\"",
            "<pattern id=\"q\" xlink:href=\"#p\"></pattern><pattern id=\"r\"></pattern><pattern id=\"s\"></pattern>",
            "<rect filter=\"url(#f)\" fill=\"url(#q)\" style=\"filter:url(#f) blur(2px)\"",
        ] {
            assert!(out.contains(kept), "{kept}\n{out}");
        }
        assert!(
            !out.contains("feImage") && !out.contains("evil") && !out.contains("data:"),
            "{out}"
        );
        // Effect attributes stay attributes: not `style` properties.
        assert_eq!(
            clean("<svg><rect style=\"stdDeviation:9;numOctaves:9;flood-color:red\"/></svg>"),
            "<svg><rect style=\"flood-color:red\"></rect></svg>"
        );
    }

    #[test]
    fn without_effects_leaves_filters_and_patterns_out() {
        // The plain copy a preview over its effect caps draws.
        let doc = doc(
            "<svg viewBox=\"0 0 4 4\"><filter id=\"f\"><feGaussianBlur stdDeviation=\"1\"/></filter>\
             <pattern id=\"p\" width=\"2\" height=\"2\"><rect width=\"1\" height=\"1\"/></pattern>\
             <rect filter=\"url(#f)\" fill=\"url(#p)\" style=\"filter:blur(1px);stroke:red\" width=\"4\" height=\"4\"/></svg>",
            8.0,
            8.0,
        );
        assert!(doc.contains("<filter") && doc.contains("<pattern"), "{doc}");
        let plain = without_effects(&doc).expect("a plain copy");
        assert!(
            plain.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""),
            "{plain}"
        );
        assert!(plain.contains("width=\"8\" height=\"8\""), "{plain}");
        assert!(plain.contains("viewBox=\"0 0 4 4\""), "{plain}");
        assert!(
            !plain.contains("filter") && !plain.contains("<pattern"),
            "{plain}"
        );
        // The fill's reference stays (to nothing: no paint, as a missing
        // paint server draws).
        assert!(
            plain.contains("<rect fill=\"url(#p)\" style=\"stroke:red\" width=\"4\" height=\"4\">"),
            "{plain}"
        );
    }

    #[test]
    fn handlers_external_refs_and_urls_are_dropped() {
        let out = clean(
            "<svg onload=\"alert(1)\" class=\"c\" xmlns=\"http://www.w3.org/2000/svg\">\
             <a href=\"javascript:alert(1)\" xlink:href=\"https://e.test\"><rect onclick=\"x()\" filter=\"url(#f) url(f.svg#g)\" width=\"1\"/></a>\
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

    /// `body` in a sanitized `w` x `h` document, drawn at its own size;
    /// whether its effects were dropped.
    fn draw(body: &str, w: u32, h: u32) -> (Raster, bool) {
        let d = doc(
            &format!("<svg width=\"{w}\" height=\"{h}\">{body}</svg>"),
            w as f32,
            h as f32,
        );
        let before = effects_dropped();
        let r = rasterize(&d, w, h).expect("drawn");
        (r, effects_dropped() > before)
    }

    /// The cost of `body` in a `w` x `h` document drawn at its own size.
    fn cost(body: &str, w: u32, h: u32) -> EffectCost {
        let d = doc(
            &format!("<svg width=\"{w}\" height=\"{h}\">{body}</svg>"),
            w as f32,
            h as f32,
        );
        let tree = usvg::Tree::from_data(d.as_bytes(), &options()).expect("parsed");
        effect_cost(&tree, resvg::tiny_skia::Transform::identity(), (w, h))
    }

    #[test]
    fn a_filter_draws_its_primitives() {
        // Filter Effects 1 §9.12 (feFlood fills the primitive subregion),
        // §9.18 (feOffset), §9.7 (feComposite `in`): a green flood cut to
        // the red square's shape, moved 4 px right.
        let (r, dropped) = draw(
            "<filter id=\"f\" x=\"0\" y=\"0\" width=\"2\" height=\"1\">\
             <feFlood flood-color=\"#00ff00\"/><feComposite in2=\"SourceGraphic\" operator=\"in\"/>\
             <feOffset dx=\"4\"/></filter>\
             <rect filter=\"url(#f)\" width=\"8\" height=\"8\" fill=\"#ff0000\"/>",
            16,
            8,
        );
        assert!(!dropped);
        for x in 0..4 {
            assert_eq!(pixel(&r, x, 4), [0, 0, 0, 0], "x {x}: moved away");
        }
        for x in 4..12 {
            assert_eq!(pixel(&r, x, 4), [0, 255, 0, 255], "x {x}: green");
        }
        assert_eq!(pixel(&r, 13, 4), [0, 0, 0, 0]);
        // A blur (§9.11) spreads the square's edge: half-covered there,
        // solid in the middle.
        let (r, dropped) = draw(
            "<filter id=\"b\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\"><feGaussianBlur stdDeviation=\"3\"/></filter>\
             <rect filter=\"url(#b)\" x=\"16\" y=\"16\" width=\"32\" height=\"32\" fill=\"#000\"/>",
            64,
            64,
        );
        assert!(!dropped);
        assert_eq!(pixel(&r, 32, 32)[3], 255);
        let edge = pixel(&r, 16, 32)[3];
        assert!((96..=160).contains(&edge), "{edge}");
        assert!(pixel(&r, 9, 32)[3] < 24 && pixel(&r, 9, 32)[3] > 0);
    }

    #[test]
    fn a_pattern_tiles_its_content() {
        // SVG 1.1 §13.3: the tile (x, y, width, height in user space)
        // repeats across the shape; a pattern's `href` lends its content.
        let (r, dropped) = draw(
            "<pattern id=\"p\" width=\"4\" height=\"4\" patternUnits=\"userSpaceOnUse\">\
             <rect width=\"2\" height=\"4\" fill=\"#0000ff\"/></pattern><pattern id=\"q\" href=\"#p\"/>\
             <rect fill=\"url(#q)\" width=\"16\" height=\"4\"/>",
            16,
            4,
        );
        assert!(!dropped);
        for x in 0..16 {
            let want = if x % 4 < 2 {
                [0, 0, 255, 255]
            } else {
                [0, 0, 0, 0]
            };
            assert_eq!(pixel(&r, x, 2), want, "x {x}");
        }
    }

    #[test]
    fn filter_costs_follow_resvgs_work() {
        // A drop shadow on a 100 x 50 box: its region (the box and 10% on
        // each side, Filter Effects 1 §6.1) times blur + offset + merge.
        let c = cost(
            "<filter id=\"s\"><feGaussianBlur stdDeviation=\"2\"/><feOffset dx=\"2\"/>\
             <feMerge><feMergeNode/><feMergeNode in=\"SourceGraphic\"/></feMerge></filter>\
             <rect filter=\"url(#s)\" x=\"50\" y=\"50\" width=\"100\" height=\"50\"/>",
            200,
            200,
        );
        assert_eq!((c.filters, c.primitives), (1, 3));
        assert!((c.region - 120.0 * 60.0).abs() < 1.0, "{c:?}");
        assert!(
            (c.filter_work - 120.0 * 60.0 * (6.0 + 1.0 + 2.0)).abs() < 1.0,
            "{c:?}"
        );
        assert!((c.blur - 2.0).abs() < 1e-4);
        assert!(c.fits());
        // `<use>` copies apply theirs again; CSS filter functions are
        // filters too (Filter Effects 1 §12).
        let c = cost(
            "<filter id=\"o\"><feOffset dx=\"1\"/></filter>\
             <g id=\"g\"><rect filter=\"url(#o)\" width=\"10\" height=\"10\"/><rect style=\"filter:blur(1px)\" width=\"10\" height=\"10\"/></g>\
             <use href=\"#g\"/><use href=\"#g\" x=\"20\"/>",
            100,
            100,
        );
        assert_eq!(c.filters, 6, "{c:?}");
        // A pattern drawn by two shapes: two tiles, each 4 x 4 px with its
        // pattern root and rect.
        let c = cost(
            "<pattern id=\"p\" width=\"4\" height=\"4\" patternUnits=\"userSpaceOnUse\"><rect width=\"2\" height=\"2\"/></pattern>\
             <rect fill=\"url(#p)\" width=\"10\" height=\"10\"/><rect stroke=\"url(#p)\" width=\"10\" height=\"10\"/>",
            100,
            100,
        );
        assert_eq!((c.tiles, c.depth), (2, 1), "{c:?}");
        assert!(
            (c.tile - 16.0).abs() < 1e-6 && c.pattern_work >= 2.0 * 16.0 * 2.0,
            "{c:?}"
        );
    }

    #[test]
    fn primitive_weights_scale_with_their_loops() {
        use usvg::filter::Kind;
        let tree = |prim: &str| {
            let d = doc(
                &format!(
                    "<svg width=\"50\" height=\"50\"><filter id=\"f\">{prim}</filter><rect filter=\"url(#f)\" width=\"40\" height=\"40\"/></svg>"
                ),
                50.0,
                50.0,
            );
            usvg::Tree::from_data(d.as_bytes(), &options()).expect("parsed")
        };
        let weight = |prim: &str, scale: f32| {
            let t = tree(prim);
            let f = &t.filters()[0];
            primitive_weight(f.primitives()[0].kind(), (scale, scale), (1000.0, 1000.0))
        };
        assert_eq!(weight("<feFlood/>", 1.0), Some((1.0, 0.0)));
        assert_eq!(
            weight("<feGaussianBlur stdDeviation=\"3 5\"/>", 2.0),
            Some((6.0, 10.0))
        );
        assert_eq!(
            weight(
                "<feConvolveMatrix order=\"5\" kernelMatrix=\"{}\"/>"
                    .replace("{}", &"1 ".repeat(25))
                    .as_str(),
                1.0
            ),
            Some((25.0, 0.0))
        );
        // A morphology's window: (2 × radius) each way, in device px.
        assert_eq!(
            weight("<feMorphology radius=\"3\"/>", 2.0),
            Some((144.0, 0.0))
        );
        assert_eq!(
            weight("<feTurbulence numOctaves=\"4\"/>", 1.0),
            Some((40.0, 0.0))
        );
        assert_eq!(
            weight(
                "<feMerge><feMergeNode/><feMergeNode/><feMergeNode/></feMerge>",
                1.0
            ),
            Some((3.0, 0.0))
        );
        let t = tree("<feFlood/>");
        let k = t.filters()[0].primitives()[0].kind();
        assert!(matches!(k, Kind::Flood(_)));
    }

    #[test]
    fn a_hostile_filter_is_capped_and_draws_plain() {
        // Each over one cap: the SVG draws without its effects (the red
        // square still shows), and no `href` is ever resolved.
        let calls = resolver_calls();
        let square = "<rect filter=\"url(#f)\" width=\"8\" height=\"8\" fill=\"#ff0000\"/>";
        let offsets = "<feOffset dx=\"1\"/>".repeat(MAX_PRIMITIVES + 1);
        let many_uses = format!(
            "<filter id=\"f\"><feOffset dx=\"1\"/></filter><g id=\"g\">{}</g>{}",
            square.repeat(8),
            "<use href=\"#g\"/>".repeat(4)
        );
        for (what, body) in [
            (
                "too many primitives",
                format!("<filter id=\"f\">{offsets}</filter>{square}"),
            ),
            (
                "a giant blur",
                format!(
                    "<filter id=\"f\"><feGaussianBlur stdDeviation=\"100000\"/></filter>{square}"
                ),
            ),
            (
                "turbulence octaves",
                format!("<filter id=\"f\"><feTurbulence numOctaves=\"99999\"/></filter>{square}"),
            ),
            ("too many applications through use", many_uses),
        ] {
            let (r, dropped) = draw(&body, 64, 64);
            assert!(dropped, "{what}");
            assert_eq!(
                pixel(&r, 4, 4),
                [255, 0, 0, 255],
                "{what}: the square, plain"
            );
        }
        // A morphology visits its whole window (clipped to the region) per
        // pixel: a big radius over a big box.
        let (r, dropped) = draw(
            "<filter id=\"f\"><feMorphology radius=\"1000\"/></filter>\
             <rect filter=\"url(#f)\" width=\"300\" height=\"300\" fill=\"#ff0000\"/>",
            300,
            300,
        );
        assert!(dropped, "a morphology window");
        assert_eq!(pixel(&r, 150, 150), [255, 0, 0, 255]);
        // The same radius on a small box is a small window: drawn.
        assert!(cost("<filter id=\"f\"><feMorphology radius=\"1000\"/></filter><rect filter=\"url(#f)\" width=\"8\" height=\"8\"/>", 64, 64).fits());
        // The same region on a small canvas: resvg clips it to its layer
        // (five canvases each way), so it fits.
        let c = cost(
            "<filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"-100000\" y=\"-100000\" width=\"200000\" height=\"200000\"><feFlood/></filter>\
             <rect filter=\"url(#f)\" width=\"8\" height=\"8\"/>",
            64,
            64,
        );
        assert!((c.region - 320.0 * 320.0).abs() < 1.0 && c.fits(), "{c:?}");
        // A region far past the canvas, at the largest raster: resvg would
        // allocate a layer 5 canvases wide.
        let c = cost(
            "<filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"-100000\" y=\"-100000\" width=\"200000\" height=\"200000\"><feFlood/></filter>\
             <rect filter=\"url(#f)\" width=\"8\" height=\"8\"/>",
            MAX_RASTER,
            MAX_RASTER,
        );
        assert!(c.region > MAX_FILTER_REGION && !c.fits(), "{c:?}");
        // A region over its cap whose work alone would fit: 1.5 canvases
        // square of one flood.
        let c = cost(
            "<filter id=\"f\" x=\"-0.25\" y=\"-0.25\" width=\"1.5\" height=\"1.5\"><feFlood/></filter>\
             <rect filter=\"url(#f)\" width=\"2048\" height=\"2048\"/>",
            MAX_RASTER,
            MAX_RASTER,
        );
        assert!(
            c.region > MAX_FILTER_REGION && c.filter_work <= MAX_FILTER_WORK && !c.fits(),
            "{c:?}"
        );
        // `feImage` to a file, a URL, a data URL or an element: gone before
        // usvg sees it (the filter draws nothing, as an empty one).
        for href in [
            "/etc/passwd",
            "file:///etc/passwd",
            "https://evil.example/x.png",
            "data:image/png;base64,iVBORw0KGgo=",
            "#sq",
        ] {
            let (_, dropped) = draw(
                &format!(
                    "<rect id=\"sq\" width=\"2\" height=\"2\"/><filter id=\"f\"><feImage href=\"{href}\"/></filter>{square}"
                ),
                16,
                16,
            );
            assert!(!dropped, "{href}");
        }
        assert_eq!(resolver_calls(), calls, "never asked");
    }

    #[test]
    fn an_fe_image_that_reached_usvg_would_never_fit() {
        // The sanitizer drops `feImage`; were one parsed (here straight
        // into usvg, the element it points at copied in), its cost is
        // "never": the SVG would draw without its effects.
        let raw = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"16\" height=\"16\">\
                   <rect id=\"sq\" width=\"2\" height=\"2\"/>\
                   <filter id=\"f\"><feImage href=\"#sq\"/></filter>\
                   <rect filter=\"url(#f)\" width=\"8\" height=\"8\"/></svg>";
        let tree = usvg::Tree::from_data(raw.as_bytes(), &options()).expect("parsed");
        let c = effect_cost(&tree, resvg::tiny_skia::Transform::identity(), (16, 16));
        assert!(c.forbidden && !c.fits(), "{c:?}");
    }

    #[test]
    fn a_hostile_pattern_is_capped_and_draws_plain() {
        let calls = resolver_calls();
        // A tile bigger than the largest raster.
        let (_, dropped) = draw(
            "<pattern id=\"p\" width=\"100000\" height=\"100000\" patternUnits=\"userSpaceOnUse\"><rect width=\"9\" height=\"9\"/></pattern>\
             <rect fill=\"url(#p)\" width=\"8\" height=\"8\"/>",
            16,
            16,
        );
        assert!(dropped, "a huge tile");
        // A tile over its cap whose work alone would fit: one 2300 px
        // square shape.
        let c = cost(
            "<pattern id=\"p\" width=\"2300\" height=\"2300\" patternUnits=\"userSpaceOnUse\"><rect width=\"9\" height=\"9\"/></pattern>\
             <rect fill=\"url(#p)\" width=\"8\" height=\"8\"/>",
            16,
            16,
        );
        assert!(
            c.tile > MAX_TILE && c.pattern_work <= MAX_PATTERN_WORK && !c.fits(),
            "{c:?}"
        );
        // Nested past the cap: each pattern's content filled by the next.
        let mut nest = String::new();
        for i in 0..=MAX_PATTERN_DEPTH {
            let _ = write!(
                nest,
                "<pattern id=\"p{i}\" width=\"4\" height=\"4\" patternUnits=\"userSpaceOnUse\"><rect fill=\"url(#p{})\" width=\"4\" height=\"4\"/></pattern>",
                i + 1
            );
        }
        let _ = write!(
            nest,
            "<pattern id=\"p{}\" width=\"2\" height=\"2\" patternUnits=\"userSpaceOnUse\"><rect width=\"1\" height=\"1\"/></pattern>",
            MAX_PATTERN_DEPTH + 1
        );
        let c = cost(
            &format!("{nest}<rect fill=\"url(#p0)\" width=\"8\" height=\"8\"/>"),
            16,
            16,
        );
        assert!(c.depth > MAX_PATTERN_DEPTH && !c.fits(), "{c:?}");
        // Within the cap it draws.
        let (_, dropped) = draw(
            "<pattern id=\"a\" width=\"4\" height=\"4\" patternUnits=\"userSpaceOnUse\"><rect fill=\"url(#b)\" width=\"4\" height=\"4\"/></pattern>\
             <pattern id=\"b\" width=\"2\" height=\"2\" patternUnits=\"userSpaceOnUse\"><rect width=\"1\" height=\"1\"/></pattern>\
             <rect fill=\"url(#a)\" width=\"8\" height=\"8\"/>",
            16,
            16,
        );
        assert!(!dropped);
        // Too many shapes drawing tiles (the red one still shows).
        let body = format!(
            "<pattern id=\"p\" width=\"4\" height=\"4\" patternUnits=\"userSpaceOnUse\"><rect width=\"2\" height=\"2\"/></pattern>{}<rect fill=\"#ff0000\" x=\"12\" width=\"4\" height=\"4\"/>",
            "<rect fill=\"url(#p)\" width=\"4\" height=\"4\"/>".repeat(MAX_PATTERN_TILES + 1)
        );
        let (r, dropped) = draw(&body, 16, 16);
        assert!(dropped, "too many tiles");
        assert_eq!(pixel(&r, 13, 1), [255, 0, 0, 255]);
        assert_eq!(resolver_calls(), calls);
    }
}
