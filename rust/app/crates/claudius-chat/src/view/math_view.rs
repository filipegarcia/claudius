//! Math in the markdown (U05b): gpui-base markdown plugins that typeset
//! what [`crate::math::claim`] claims with RaTeX, as rehype-katex does.
//!
//! - The parse (gpui-base's, often on a background task) lays the formula
//!   out once: its box in em, or the error. No color, no size: those are
//!   the render's.
//! - The render rasterizes RaTeX's SVG at the window's scale factor and
//!   draws it at its logical size, so it is as crisp as the text. Images
//!   are cached by TeX, display, device size and color ([`MathImages`]), so
//!   a theme change (a new color) or a move to another display (a new
//!   scale) renders again; nothing else does. A formula the LRU drops is
//!   dropped from GPUI too (U05l): its decoded image from the asset cache
//!   and its tiles from every window's sprite atlas.
//! - Each formula is an accessible `Role::Math` node labelled with its TeX
//!   (U05l), as KaTeX's MathML carries the TeX in its annotation.
//! - Inline math takes the surrounding text's size and color and sits on
//!   its baseline; display math is the global theme's foreground (the
//!   `TextView`'s text color), centered, and
//!   scrolls sideways when wider than the bubble (`globals.css`'s
//!   `.katex-display { overflow-x: auto; padding: 0.25em 0 }`).
//! - An inline formula's line holds KaTeX's box, not the ink (U05z7):
//!   where the raster reaches past the box (`\smash`'s body, a one-symbol
//!   `\mathop` moved by CSS `top`, `\cancel`'s stroke) it paints over the
//!   neighbouring lines, unclipped, as KaTeX's spans do.
//! - A display block is Chromium's line and `.katex-display`'s `0.25em`
//!   padding (U05z7b): `.katex-html` is a block, so its line is at least
//!   the struts on it (`.katex`'s KaTeX_Main at `line-height: 1.2`, and
//!   the font of each glyph on the line, [`Metrics::display_line`]) and
//!   reaches past them where KaTeX's box does. Its `overflow-y: hidden`
//!   clips the ink past the padding box, as the block's scroller does.
//! - TeX RaTeX rejects shows as its source in the muted color, titled with
//!   the error (`throwOnError: false`, `errorColor: var(--muted)`, the
//!   global theme's `muted_foreground`), in the text's font, not the math
//!   font; a display error is not centered.

use std::collections::{HashMap, VecDeque};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use claudius_a11y::A11yExt as _;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::text::{
    InlineElement, InlineRenderContext, MarkdownNode, MarkdownParseContext, MarkdownPlugin,
    markdown_ast as mdast,
};
use gpui_kit::{
    AnyElement, App, Hsla, Image, ImageFormat, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, img, px,
};

use crate::math::{self, Formula, KATEX_SCALE, Metrics};

/// Bumped when what the plugins parse changes, so a state parsed by an
/// older registration parses again (`MarkdownExtensions::parser_revision`).
pub(crate) const PARSER_REVISION: u64 = 0x05b1;

/// Rasterized formulas kept (a few screens of math, at two scales).
const IMAGES: usize = 512;

/// The plugins' names: the custom nodes', and the tests' selectors
/// (`math-inline:<tex>`, `math-block:<tex>`, `math-image:<tex>`,
/// `math-scroll:<tex>` (a display block's scroller), `math-error:<tex>`).
pub const INLINE: &str = "math-inline";
pub const BLOCK: &str = "math-block";
pub const ERROR: &str = "math-error";

/// A claimed formula after the parse.
struct Parsed {
    formula: Formula,
    /// The box in em of the math font, or the error.
    metrics: Result<Metrics, String>,
}

fn parse(node: &mdast::Node, cx: &MarkdownParseContext<'_>, display: bool) -> Option<MarkdownNode> {
    let formula = math::claim(node, cx.node_source(node)).filter(|f| f.display == display)?;
    let metrics = math::layout(&formula.tex, formula.display);
    let name = if display { BLOCK } else { INLINE };
    let text = formula.tex.clone();
    Some(
        MarkdownNode::new(name, Parsed { formula, metrics })
            .text(text)
            .markdown(cx.node_source(node).unwrap_or_default().to_owned()),
    )
}

/// The cache key: TeX, display, device px per em, color.
type Key = (String, bool, u32, [u32; 4]);

/// The images by key, and the keys from least to most recently used.
type Lru = (HashMap<Key, Arc<Image>>, VecDeque<Key>);

/// Rasterized formulas, least recently used dropped past [`IMAGES`].
pub struct MathImages {
    inner: Mutex<Lru>,
    rendered: AtomicUsize,
    /// How many are kept: [`IMAGES`] (the tests lower it).
    capacity: AtomicUsize,
}

impl Default for MathImages {
    fn default() -> Self {
        Self {
            inner: Mutex::default(),
            rendered: AtomicUsize::new(0),
            capacity: AtomicUsize::new(IMAGES),
        }
    }
}

impl MathImages {
    /// Keeps at most `n` formulas from the next one drawn on (the tests;
    /// the transcript keeps [`IMAGES`]).
    pub fn set_capacity(&self, n: usize) {
        self.capacity.store(n.max(1), Ordering::Relaxed);
    }

    /// The cached formulas, least recently used first (the tests).
    pub fn images(&self) -> Vec<Arc<Image>> {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .1
            .iter()
            .filter_map(|k| guard.0.get(k).cloned())
            .collect()
    }

    /// The device px per em `tex` is cached at (the tests).
    pub fn sizes(&self, tex: &str) -> Vec<f32> {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .0
            .keys()
            .filter(|k| k.0 == tex)
            .map(|k| f32::from_bits(k.2))
            .collect()
    }

    /// How many rasters were made (the tests count re-renders).
    pub fn rendered(&self) -> usize {
        self.rendered.load(Ordering::Relaxed)
    }

    /// `tex` at `font_px` device px per em in `color`, and the images it
    /// pushed out of the cache (for [`release`]); an error (shown as the
    /// source) when RaTeX can't draw it.
    fn get(
        &self,
        f: &Formula,
        font_px: f32,
        color: Hsla,
    ) -> Result<(Arc<Image>, Vec<Arc<Image>>), String> {
        let rgb = color.to_rgb();
        let rgba = [rgb.r, rgb.g, rgb.b, rgb.a];
        let key: Key = (
            f.tex.clone(),
            f.display,
            font_px.to_bits(),
            rgba.map(f32::to_bits),
        );
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let (map, order) = &mut *guard;
        if let Some(img) = map.get(&key) {
            let img = img.clone();
            if let Some(p) = order.iter().position(|k| *k == key) {
                let k = order.remove(p).expect("in range");
                order.push_back(k);
            }
            return Ok((img, Vec::new()));
        }
        let svg = math::svg(&f.tex, f.display, f64::from(font_px), rgba)?;
        let img = Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()));
        self.rendered.fetch_add(1, Ordering::Relaxed);
        map.insert(key.clone(), img.clone());
        order.push_back(key);
        let mut evicted = Vec::new();
        while order.len() > self.capacity.load(Ordering::Relaxed) {
            if let Some(old) = order.pop_front().and_then(|k| map.remove(&k)) {
                evicted.push(old);
            }
        }
        Ok((img, evicted))
    }
}

/// Frees what GPUI holds for formulas the cache dropped: the decoded image
/// in the asset cache (`use_asset` keeps every image it loaded until
/// `remove_asset`) and its tiles in every window's sprite atlas
/// (`App::drop_image`). An image whose decode hasn't finished has no tiles;
/// removing its asset drops the pending load.
fn release(evicted: Vec<Arc<Image>>, window: &mut Window, cx: &mut App) {
    for image in evicted {
        if let Some(render) = image.clone().get_render_image(window, cx) {
            cx.drop_image(render, Some(window));
        }
        image.remove_asset(cx);
    }
}

/// How far the raster reaches past the box, above it and below it, in
/// logical px at `em` px per em: the ink KaTeX draws outside its box
/// (U05z7).
fn overhang(m: &Metrics, em: f32) -> (f32, f32) {
    (
        (m.ink_height - m.height) as f32 * em,
        (m.ink_depth - m.depth) as f32 * em,
    )
}

/// The formula drawn at `em` logical px per em of the math font: an element
/// the size of KaTeX's box, which is all an inline formula's line holds,
/// with the raster painted from the box's top-left less its ink overhang
/// above (`ink_height - height`, U05z7) and to the left (`ink_left`,
/// U05z7a). The raster is an absolutely placed child, so it takes no room
/// in the layout, and the element doesn't clip it: like KaTeX's spans, ink
/// past the box (`\smash`'s body, `\mathllap` / `\mathrlap` /
/// `\mathclap`, a `\mathop` glyph moved by CSS `top`, `\cancel`'s stroke)
/// paints over the text and lines around it (a display block's scroller
/// clips it at the block's edge, U05z7b).
fn image(
    images: &MathImages,
    p: &Parsed,
    m: &Metrics,
    (em, color): (f32, Hsla),
    window: &mut Window,
    cx: &mut App,
) -> Result<AnyElement, String> {
    let scale = window.scale_factor();
    let (image, evicted) = images.get(&p.formula, em * scale, color)?;
    release(evicted, window, cx);
    // gpui-base's `InlineMetrics::is_valid` requires `width > 0` and
    // `height > 0` (otherwise it falls back to drawing the TeX as text),
    // so a 0-wide or 0-tall box floors at 1 logical px (U05z7, U05z7a).
    let w = (m.width as f32 * em).max(1.);
    let h = ((m.height + m.depth) as f32 * em).max(1.);
    let ink_w = (m.ink_width as f32 * em).max(1.);
    let ink_h = ((m.ink_height + m.ink_depth) as f32 * em).max(1.);
    let left = m.ink_left as f32 * em;
    let (above, _) = overhang(m, em);
    Ok(div()
        .flex_none()
        .relative()
        .w(px(w))
        .h(px(h))
        .child(
            img(image)
                .absolute()
                .left(px(-left))
                .top(px(-above))
                .w(px(ink_w))
                .h(px(ink_h))
                .debug_selector({
                    let tex = p.formula.tex.clone();
                    move || format!("math-image:{tex}")
                }),
        )
        .into_any_element())
}

/// An inline formula's baseline from its top, in logical px: its height
/// in em, but never below the device-pixel floor of its box. gpui-base
/// measures the box rounded to device pixels and draws the TeX as text
/// instead when the baseline falls below it, as a depthless formula's
/// (`A`, `x^{\binom{n}{k}}`) did whenever its height rounded down.
fn inline_baseline(m: &Metrics, em: f32, scale: f32) -> f32 {
    let height = ((m.height + m.depth) as f32 * em).max(1.);
    (m.height as f32 * em).min((height * scale).floor() / scale)
}

fn hash(p: &Parsed, node: &MarkdownNode) -> u64 {
    let mut h = DefaultHasher::new();
    p.formula.hash(&mut h);
    node.source_range().map(|r| r.start).hash(&mut h);
    h.finish()
}

/// The source in the muted color, titled with the error.
fn error_text(
    p: &Parsed,
    node: &MarkdownNode,
    err: &str,
    muted: Hsla,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let title = err.to_owned();
    div()
        .id(SharedString::from(format!(
            "math-error-{:x}",
            hash(p, node)
        )))
        .debug_selector({
            let tex = p.formula.tex.clone();
            move || format!("{ERROR}:{tex}")
        })
        .text_color(muted)
        .child(p.formula.tex.clone())
        .tooltip(super::tip(title))
}

/// How the plugins draw: display math's text size (inline math takes the
/// surrounding text's). Colors come from the global theme as they draw.
#[derive(Clone)]
pub struct MathLook {
    pub text_px: f32,
}

pub struct InlineMath {
    pub look: MathLook,
    pub images: Arc<MathImages>,
}

pub struct BlockMath {
    pub look: MathLook,
    pub images: Arc<MathImages>,
}

impl InlineMath {
    fn draw(
        &self,
        node: &MarkdownNode,
        size: Pixels,
        (color, muted): (Hsla, Hsla),
        window: &mut Window,
        cx: &mut App,
    ) -> (AnyElement, Option<Pixels>) {
        let Some(p) = node.data::<Parsed>() else {
            return (div().into_any_element(), None);
        };
        let em = f32::from(size) * KATEX_SCALE;
        let scale = window.scale_factor();
        let drawn = p.metrics.as_ref().map_err(String::clone).and_then(|m| {
            image(&self.images, p, m, (em, color), window, cx)
                .map(|el| (el, inline_baseline(m, em, scale)))
        });
        match drawn {
            Ok((el, ascent)) => (
                div()
                    .id(SharedString::from(format!(
                        "math-inline-{:x}",
                        hash(p, node)
                    )))
                    .role(Role::Math)
                    .aria_label(p.formula.tex.clone())
                    .flex_none()
                    .debug_selector({
                        let tex = p.formula.tex.clone();
                        move || format!("{INLINE}:{tex}")
                    })
                    .child(el)
                    // The probe sees the drawn node (U22c1).
                    .a11y()
                    .into_any_element(),
                Some(px(ascent)),
            ),
            Err(e) => (error_text(p, node, &e, muted).into_any_element(), None),
        }
    }
}

impl MarkdownPlugin for InlineMath {
    fn name(&self) -> &str {
        INLINE
    }

    fn parse(&self, node: &mdast::Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        parse(node, cx, false)
    }

    fn render(&self, node: &MarkdownNode, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = (cx.theme().foreground, cx.theme().muted_foreground);
        self.draw(node, px(self.look.text_px), colors, window, cx).0
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        context: &InlineRenderContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<InlineElement> {
        let colors = (context.text_style().color, cx.theme().muted_foreground);
        let (el, baseline) = self.draw(node, context.font_size(), colors, window, cx);
        // An error is a line of the text's own style (gpui-base's wrapper
        // carries it), so its default bottom alignment is the text's.
        let el = InlineElement::new(el);
        Some(match baseline {
            Some(b) => el.with_baseline(b),
            None => el,
        })
    }
}

impl MarkdownPlugin for BlockMath {
    fn is_block(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        BLOCK
    }

    fn parse(&self, node: &mdast::Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        parse(node, cx, true)
    }

    fn render(&self, node: &MarkdownNode, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(p) = node.data::<Parsed>() else {
            return div().into_any_element();
        };
        let text_px = self.look.text_px;
        let em = text_px * KATEX_SCALE;
        let color = cx.theme().foreground;
        let pad = text_px * 0.25;
        let drawn = p.metrics.as_ref().map_err(String::clone).and_then(|m| {
            let el = image(&self.images, p, m, (em, color), window, cx)?;
            Ok((el, m))
        });
        match drawn {
            // The block is Chromium's line (the struts on it, or KaTeX's
            // box where it reaches further) and the padding (U05z7b): the
            // scroller's padding holds the room the struts add around the
            // box. GPUI's scroll mask clips both axes at the scroller, the
            // block, as `overflow-y: hidden` clips at the padding box.
            // Auto margins center the formula while it fits and pin it
            // left once it scrolls, so its start stays reachable.
            Ok((el, m)) => {
                let (above, below) = m.display_line(f64::from(em));
                // The element's extent above the baseline and below it
                // (`image`'s 1 px floor hangs below a 0-tall box).
                let up = m.height as f32 * em;
                let down = ((m.height + m.depth) as f32 * em).max(1.) - up;
                let top = pad + (above as f32 - up).max(0.);
                let bottom = pad + (below as f32 - down).max(0.);
                div()
                    .id(SharedString::from(format!(
                        "math-block-{:x}",
                        hash(p, node)
                    )))
                    .role(Role::Math)
                    .aria_label(p.formula.tex.clone())
                    .debug_selector({
                        let tex = p.formula.tex.clone();
                        move || format!("{BLOCK}:{tex}")
                    })
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("scroll")
                            .debug_selector({
                                let tex = p.formula.tex.clone();
                                move || format!("math-scroll:{tex}")
                            })
                            .w_full()
                            .flex()
                            .overflow_x_scroll()
                            .restrict_scroll_to_axis()
                            .pt(px(top))
                            .pb(px(bottom))
                            .child(div().flex_none().mx_auto().child(el))
                            .a11y()
                            .keyboard_scroll(cx.theme().ring),
                    )
                    // The probe sees the drawn node (U22c1).
                    .a11y()
                    .into_any_element()
            }
            Err(e) => error_text(p, node, &e, cx.theme().muted_foreground)
                .w_full()
                .into_any_element(),
        }
    }
}
