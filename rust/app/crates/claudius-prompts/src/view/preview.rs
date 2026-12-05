//! The AskUserQuestion HTML preview on screen: `PreviewPane`'s light
//! "document" box (AskUserQuestionPrompt.tsx:770), drawn natively from
//! [`crate::preview_layout`]'s tree (U08g) over
//! [`crate::preview_html::sanitize`]'s output (U08b).
//!
//! Boxes are GPUI `div`s with the inline-style subset (flex, the box model,
//! colors, the font); a paragraph is one wrapping `StyledText` with a run
//! per style, or, when it holds inline blocks or several font sizes, a
//! wrapping row of words and blocks. Tables, lists and `<pre>` keep the
//! rich text view (U08b's look), one per island, on the canvas's light
//! style. An inline SVG is rasterized by resvg with
//! [`crate::preview_svg::options`] (U08h) and drawn as an image; a raster
//! data image is decoded by gpui (raster formats only).
//!
//! The box keeps the TS's fixed light canvas in both themes (white, text
//! `#1a1a1a`). Links are re-checked as they're drawn ([`safe_link`]) and
//! open through the platform, never in the app. Images (SVGs and data
//! images) are freed from the window's atlas and gpui's asset cache when
//! the preview changes.

use std::ops::Range;
use std::sync::{Arc, LazyLock};

use gpui_kit::base::text::{CodeBlock, Link, TextView, TextViewState, TextViewStyle};
use gpui_kit::{
    AbsoluteLength, AlignItems, AlignSelf, AnyElement, App, AppContext as _, DefiniteLength, Div,
    Entity, FlexDirection, FlexWrap, Font, FontFeatures, FontStyle, FontWeight, HighlightStyle,
    Hsla, Image, ImageFormat, ImageSource, InteractiveElement as _, InteractiveText, IntoElement,
    JustifyContent, Length, ObjectFit, ParentElement as _, RenderImage, SharedString,
    StatefulInteractiveElement as _, StrikethroughStyle, StyleRefinement, Styled as _,
    StyledImage as _, StyledText, TextAlign, TextRun, UnderlineStyle, Window, div, img, px,
    relative, rgb,
};

use super::style::{Colors, h};
use crate::preview_css::{
    Align, Computed, Direction, Justify, Line, Px, PxSize, ResolvedLineHeight, Rgba, Text,
    TextAlign as CssAlign,
};
use crate::preview_html::{safe_link, sanitize};
use crate::preview_layout::{
    BoxNode, ImageNode, Inline, Island, Node, Para, Run, SizeSpec, SvgNode, build,
};
use crate::preview_svg::{raster_size, rasterize};

/// The canvas's text color (`text-[#1a1a1a]`).
pub const CANVAS_TEXT: u32 = 0x1a1a1a;
/// The link color in the text view's islands (a browser's blue, Tailwind's
/// blue-600). Native links inherit their color, as under preflight.
pub const CANVAS_LINK: u32 = 0x2563eb;

type Highlighter = dyn Fn(&CodeBlock) -> Vec<(Range<usize>, HighlightStyle)> + Send + Sync;

/// No syntax colors, shared so the text view keeps its (empty) highlights
/// between frames.
fn no_highlights() -> Arc<Highlighter> {
    static NONE: LazyLock<Arc<Highlighter>> = LazyLock::new(|| Arc::new(|_| Vec::new()));
    NONE.clone()
}

/// The text view's style on the light canvas, whatever the app's theme.
pub fn canvas_style() -> TextViewStyle {
    TextViewStyle::default()
        .with_foreground(rgb(CANVAS_TEXT).into())
        .with_link(rgb(CANVAS_LINK).into())
        // A table's frame falls back to the theme's surface (dark under a
        // dark theme).
        .with_table(StyleRefinement::default().bg(rgb(0xffffff)))
        .with_dark(false)
}

/// The link the text view draws for `link`: its normalized URL when it is
/// one the preview may open ([`safe_link`]), else `None` (plain text, not
/// clickable). [`sanitize`] already dropped every other link; this holds
/// at the draw too.
pub fn preview_link(link: &Link) -> Option<Link> {
    safe_link(&link.url).map(|url| link.clone().url(url))
}

fn color(c: Rgba) -> Hsla {
    gpui_kit::Rgba {
        r: f32::from(c[0]) / 255.0,
        g: f32::from(c[1]) / 255.0,
        b: f32::from(c[2]) / 255.0,
        a: f32::from(c[3]) / 255.0,
    }
    .into()
}

/// One option's preview, built: the raw HTML, its tree, and what the tree
/// draws through (text views, images).
pub struct HtmlPreview {
    raw: String,
    tree: BoxNode,
    /// The islands' text views, in tree order: the first `used`; the rest
    /// are kept for the next preview (hovering between options reuses
    /// them).
    islands: Vec<Entity<TextViewState>>,
    used: usize,
    /// The SVGs, rasterized, in tree order (`None`: didn't draw).
    svgs: Vec<Option<Arc<RenderImage>>>,
    /// The data images, in tree order.
    images: Vec<Arc<Image>>,
    builds: usize,
}

/// Where the draw is in the tree's resources (they're in walk order).
#[derive(Default)]
struct Cursor {
    island: usize,
    svg: usize,
    image: usize,
    id: usize,
    boxes: usize,
    paras: usize,
}

impl HtmlPreview {
    /// Points `slot` at `raw`: rebuilt only when the raw preview changed
    /// (the TS memoizes the content the same way). The text views are
    /// reused; the old images leave the atlas and the asset cache.
    pub fn sync(slot: &mut Option<HtmlPreview>, raw: &str, window: &mut Window, cx: &mut App) {
        if slot.as_ref().is_some_and(|p| p.raw == raw) {
            return;
        }
        let tree = build(&sanitize(raw));
        let mut islands = Vec::new();
        let mut svg_docs = Vec::new();
        let mut images = Vec::new();
        tree.walk(&mut |n| match n {
            Node::Island(i) => islands.push(i.html.clone()),
            Node::Svg(s) => svg_docs.push(s.clone()),
            Node::Image(i) => images.push(Arc::new(Image::from_bytes(
                gpui_format(i.format),
                i.bytes.clone(),
            ))),
            _ => {}
        });
        let scale = window.scale_factor();
        let svgs = svg_docs.iter().map(|s| svg_image(s, scale)).collect();
        let mut old = slot.take();
        let mut pool = old
            .as_mut()
            .map(|p| std::mem::take(&mut p.islands))
            .unwrap_or_default();
        for (i, html) in islands.iter().enumerate() {
            match pool.get(i) {
                Some(state) => state.update(cx, |s, cx| s.set_text(html, cx)),
                None => pool.push(cx.new(|cx| TextViewState::html(html, cx))),
            }
        }
        let builds = old.as_ref().map_or(0, |p| p.builds) + 1;
        if let Some(old) = old {
            old.release(window, cx);
        }
        *slot = Some(HtmlPreview {
            raw: raw.to_owned(),
            tree,
            used: islands.len(),
            islands: pool,
            svgs,
            images,
            builds,
        });
    }

    /// Frees the images this preview drew: their atlas tiles in every
    /// window and their entries in gpui's asset cache.
    fn release(self, window: &mut Window, cx: &mut App) {
        for render in self.svgs.into_iter().flatten() {
            cx.drop_image(render, Some(window));
        }
        for image in self.images {
            if let Some(render) = image.clone().get_render_image(window, cx) {
                cx.drop_image(render, Some(window));
            }
            image.remove_asset(cx);
        }
    }

    /// The layout tree drawn.
    pub fn tree(&self) -> &BoxNode {
        &self.tree
    }

    /// The text a reader sees (blocks on their own lines).
    pub fn text(&self) -> String {
        self.tree.plain_text()
    }

    /// The text views of the tables, lists and code blocks.
    pub fn islands(&self) -> &[Entity<TextViewState>] {
        &self.islands[..self.used]
    }

    /// The rasterized SVGs (`None`: one that didn't parse).
    pub fn svg_images(&self) -> &[Option<Arc<RenderImage>>] {
        &self.svgs
    }

    /// How many times this slot was (re)built.
    pub fn builds(&self) -> usize {
        self.builds
    }

    /// The light box with the rendered preview.
    pub fn element(&self, c: &Colors) -> AnyElement {
        let mut cur = Cursor::default();
        let border = h(c.border);
        div()
            .debug_selector(|| "ask-preview-html".into())
            .flex()
            .flex_col()
            .rounded(px(6.))
            .border_1()
            .border_color(border)
            .bg(rgb(0xffffff))
            .p(px(12.))
            .text_size(px(14.))
            .line_height(relative(20. / 14.))
            .text_color(rgb(CANVAS_TEXT))
            .font_family(claudius_gpui_theme::fonts::SANS)
            .children(
                self.tree
                    .children
                    .iter()
                    .map(|n| self.node(n, &mut cur, border))
                    .collect::<Vec<_>>(),
            )
            .into_any_element()
    }

    fn node(&self, n: &Node, cur: &mut Cursor, border: Hsla) -> AnyElement {
        match n {
            Node::Box(b) => self.boxed(b, cur, border),
            Node::Para(p) => self.para(p, cur, border),
            Node::Island(i) => self.island(i, cur, border),
            Node::Svg(s) => self.svg(s, cur),
            Node::Image(i) => self.image(i, cur),
        }
    }

    fn boxed(&self, b: &BoxNode, cur: &mut Cursor, border: Hsla) -> AnyElement {
        // Numbered before its children: the walk's (pre-)order.
        let n = cur.boxes;
        cur.boxes += 1;
        let children: Vec<AnyElement> = b
            .children
            .iter()
            .map(|n| self.node(n, cur, border))
            .collect();
        let mut el = apply_box(div(), &b.style, border);
        if !b.flex_item
            && b.style.width == PxSize::Auto
            && (b.style.margin[1] == PxSize::Auto || b.style.margin[3] == PxSize::Auto)
        {
            // A block's `width: auto` fills the line (then `max-width`
            // clamps it and the auto margins share the rest); a flex
            // column would shrink it to its content instead.
            el = el.w_full();
        }
        let el = el
            .debug_selector(move || format!("ask-preview-box-{n}"))
            .children(children);
        match &b.link {
            Some(url) => {
                cur.id += 1;
                let url = url.clone();
                el.id(("ask-preview-link", cur.id))
                    .cursor_pointer()
                    .on_click(move |_, _, cx| open(&url, cx))
                    .into_any_element()
            }
            None => el.into_any_element(),
        }
    }

    fn island(&self, i: &Island, cur: &mut Cursor, border: Hsla) -> AnyElement {
        let Some(state) = self.islands().get(cur.island) else {
            return div().into_any_element();
        };
        let n = cur.island;
        cur.island += 1;
        let style = canvas_style().with_foreground(color(i.style.text.color));
        apply_box(div(), &i.style, border)
            .debug_selector(move || format!("ask-preview-island-{n}"))
            .child(
                TextView::new(state)
                    .style(style)
                    .shared_code_block_highlighter(no_highlights())
                    .link(|link, _| preview_link(link))
                    .w_full(),
            )
            .into_any_element()
    }

    fn svg(&self, s: &SvgNode, cur: &mut Cursor) -> AnyElement {
        let image = self.svgs.get(cur.svg).cloned().flatten();
        let n = cur.svg;
        cur.svg += 1;
        let Some(image) = image else {
            return div().into_any_element();
        };
        sized(s.width, s.ratio, &s.style)
            .debug_selector(move || format!("ask-preview-svg-{n}"))
            .child(
                img(ImageSource::Render(image))
                    .size_full()
                    .object_fit(ObjectFit::Fill),
            )
            .into_any_element()
    }

    fn image(&self, i: &ImageNode, cur: &mut Cursor) -> AnyElement {
        let image = self.images.get(cur.image).cloned();
        let n = cur.image;
        cur.image += 1;
        let Some(image) = image else {
            return div().into_any_element();
        };
        let (w, ratio) = image_box(i, image_size(i));
        sized(SizeSpec::Px(w), ratio, &i.style)
            .debug_selector(move || format!("ask-preview-image-{n}"))
            .child(img(image).size_full().object_fit(ObjectFit::Fill))
            .into_any_element()
    }

    fn para(&self, p: &Para, cur: &mut Cursor, border: Hsla) -> AnyElement {
        let simple = p.items.iter().all(|i| !matches!(i, Inline::Atom(_)))
            && sizes(p).windows(2).all(|w| w[0] == w[1]);
        let lh = line_px(p);
        let n = cur.paras;
        cur.paras += 1;
        let base = div()
            .debug_selector(move || format!("ask-preview-para-{n}"))
            .w_full()
            .line_height(px(lh))
            .text_align(align(p.text.align));
        let base = if p.text.nowrap {
            base.whitespace_nowrap()
        } else {
            base
        };
        if simple {
            let font_size = sizes(p).first().copied().unwrap_or(p.text.font_size);
            let mut text = String::new();
            let mut runs = Vec::new();
            let mut links: Vec<(Range<usize>, String)> = Vec::new();
            for item in &p.items {
                match item {
                    Inline::Run(r) => {
                        let start = text.len();
                        text.push_str(&r.text);
                        runs.push(text_run(r, r.text.len()));
                        if let Some(url) = &r.style.link {
                            links.push((start..text.len(), url.clone()));
                        }
                    }
                    Inline::Break => {
                        text.push('\n');
                        let style = runs.last().cloned().unwrap_or_else(|| plain_run(p.text));
                        runs.push(TextRun { len: 1, ..style });
                    }
                    Inline::Atom(_) => {}
                }
            }
            cur.id += 1;
            let styled = StyledText::new(SharedString::from(text)).with_runs(runs);
            let ranges: Vec<Range<usize>> = links.iter().map(|(r, _)| r.clone()).collect();
            let urls: Vec<String> = links.into_iter().map(|(_, u)| u).collect();
            let text_el = InteractiveText::new(("ask-preview-text", cur.id), styled);
            let text_el = if ranges.is_empty() {
                text_el
            } else {
                text_el.on_click(ranges, move |ix, _, cx| {
                    if let Some(url) = urls.get(ix) {
                        open(url, cx);
                    }
                })
            };
            return base
                .text_size(px(font_size))
                .child(text_el)
                .into_any_element();
        }
        // A row of words and inline blocks that wraps like a line.
        let mut items: Vec<AnyElement> = Vec::new();
        let mut line: Vec<AnyElement> = Vec::new();
        let mut lines: Vec<Vec<AnyElement>> = Vec::new();
        for item in &p.items {
            match item {
                Inline::Run(r) => {
                    for word in words(&r.text) {
                        cur.id += 1;
                        let run = text_run(r, word.len());
                        let el = div().flex_none().text_size(px(r.style.font_size)).child(
                            StyledText::new(SharedString::from(word.to_owned()))
                                .with_runs(vec![run]),
                        );
                        line.push(match &r.style.link {
                            Some(url) => {
                                let url = url.clone();
                                el.id(("ask-preview-word", cur.id))
                                    .cursor_pointer()
                                    .on_click(move |_, _, cx| open(&url, cx))
                                    .into_any_element()
                            }
                            None => el.into_any_element(),
                        });
                    }
                }
                Inline::Break => lines.push(std::mem::take(&mut line)),
                Inline::Atom(n) => {
                    let el = self.node(n, cur, border);
                    line.push(div().flex_none().child(el).into_any_element());
                }
            }
        }
        lines.push(line);
        for l in lines {
            let mut row = div().flex().flex_wrap().items_center().min_h(px(lh));
            row.style().justify_content = Some(match p.text.align {
                CssAlign::Center => JustifyContent::Center,
                CssAlign::Right => JustifyContent::FlexEnd,
                _ => JustifyContent::FlexStart,
            });
            items.push(row.children(l).into_any_element());
        }
        base.flex().flex_col().children(items).into_any_element()
    }
}

/// `text`'s words, each with the (collapsed) space after it.
fn words(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, c) in text.char_indices() {
        if c == ' ' {
            out.push(&text[start..=i]);
            start = i + 1;
        }
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// The font sizes of a paragraph's runs.
fn sizes(p: &Para) -> Vec<f32> {
    p.items
        .iter()
        .filter_map(|i| match i {
            Inline::Run(r) => Some(r.style.font_size),
            _ => None,
        })
        .collect()
}

/// A line's height: the block's line height, grown for larger runs.
fn line_px(p: &Para) -> f32 {
    let biggest = sizes(p).into_iter().fold(p.text.font_size, f32::max);
    match p.text.line_height {
        ResolvedLineHeight::Factor(f) => f * biggest,
        ResolvedLineHeight::Px(v) => v.max(biggest),
    }
}

fn plain_run(t: Text) -> TextRun {
    TextRun {
        len: 0,
        font: font(t.mono, t.weight, t.italic),
        color: color(t.color),
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

fn font(mono: bool, weight: f32, italic: bool) -> Font {
    Font {
        family: if mono {
            claudius_gpui_theme::fonts::MONO
        } else {
            claudius_gpui_theme::fonts::SANS
        }
        .into(),
        features: FontFeatures::default(),
        fallbacks: None,
        weight: FontWeight(weight),
        style: if italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        },
    }
}

fn text_run(r: &Run, len: usize) -> TextRun {
    let s = &r.style;
    let c = color(s.color);
    TextRun {
        len,
        font: font(s.mono, s.weight, s.italic),
        color: c,
        background_color: s.background.map(color),
        underline: s.decoration.underline.then_some(UnderlineStyle {
            thickness: px(1.),
            color: Some(c),
            wavy: false,
        }),
        strikethrough: s.decoration.line_through.then_some(StrikethroughStyle {
            thickness: px(1.),
            color: Some(c),
        }),
    }
}

fn open(url: &str, cx: &mut App) {
    if let Some(url) = safe_link(url) {
        cx.open_url(&url);
    }
}

fn align(a: CssAlign) -> TextAlign {
    match a {
        CssAlign::Left | CssAlign::Justify => TextAlign::Left,
        CssAlign::Center => TextAlign::Center,
        CssAlign::Right => TextAlign::Right,
    }
}

fn definite(p: Px) -> DefiniteLength {
    match p {
        Px::Px(v) => px(v).into(),
        Px::Pct(v) => relative(v / 100.0),
    }
}

fn length(s: PxSize) -> Option<Length> {
    match s {
        PxSize::Px(v) => Some(Length::Definite(px(v).into())),
        PxSize::Pct(v) => Some(Length::Definite(relative(v / 100.0))),
        PxSize::Auto => None,
    }
}

/// `el` with the box, flex and text properties of `st`.
fn apply_box(el: Div, st: &Computed, page_border: Hsla) -> Div {
    let mut el = el.flex();
    {
        let s = el.style();
        s.flex_direction = Some(if st.display.is_flex() {
            match st.direction {
                Direction::Row => FlexDirection::Row,
                Direction::RowReverse => FlexDirection::RowReverse,
                Direction::Column => FlexDirection::Column,
                Direction::ColumnReverse => FlexDirection::ColumnReverse,
            }
        } else {
            FlexDirection::Column
        });
        if st.display.is_flex() {
            s.flex_wrap = Some(if st.wrap {
                FlexWrap::Wrap
            } else {
                FlexWrap::NoWrap
            });
            s.gap.width = Some(definite(st.column_gap));
            s.gap.height = Some(definite(st.row_gap));
            s.align_items = st.align_items.map(|a| match a {
                Align::Start => AlignItems::FlexStart,
                Align::End => AlignItems::FlexEnd,
                Align::Center => AlignItems::Center,
                Align::Stretch => AlignItems::Stretch,
                Align::Baseline => AlignItems::Baseline,
            });
            s.justify_content = st.justify.map(|j| match j {
                Justify::Start => JustifyContent::FlexStart,
                Justify::End => JustifyContent::FlexEnd,
                Justify::Center => JustifyContent::Center,
                Justify::Between => JustifyContent::SpaceBetween,
                Justify::Around => JustifyContent::SpaceAround,
                Justify::Evenly => JustifyContent::SpaceEvenly,
            });
        }
        s.align_self = st.align_self.map(|a| match a {
            Align::Start => AlignSelf::FlexStart,
            Align::End => AlignSelf::FlexEnd,
            Align::Center => AlignSelf::Center,
            Align::Stretch => AlignSelf::Stretch,
            Align::Baseline => AlignSelf::Baseline,
        });
        s.flex_grow = Some(st.grow);
        s.flex_shrink = Some(st.shrink);
        s.flex_basis = Some(length(st.basis).unwrap_or(Length::Auto));
        s.size.width = length(st.width);
        s.size.height = length(st.height);
        s.min_size.width = length(st.min_width);
        s.min_size.height = length(st.min_height);
        s.max_size.width = st.max_width.map(|m| Length::Definite(definite(m)));
        s.max_size.height = st.max_height.map(|m| Length::Definite(definite(m)));
        s.margin.top = Some(length(st.margin[0]).unwrap_or(Length::Auto));
        s.margin.right = Some(length(st.margin[1]).unwrap_or(Length::Auto));
        s.margin.bottom = Some(length(st.margin[2]).unwrap_or(Length::Auto));
        s.margin.left = Some(length(st.margin[3]).unwrap_or(Length::Auto));
        s.padding.top = Some(definite(st.padding[0]));
        s.padding.right = Some(definite(st.padding[1]));
        s.padding.bottom = Some(definite(st.padding[2]));
        s.padding.left = Some(definite(st.padding[3]));
        let bw = |v: f32| AbsoluteLength::Pixels(px(v));
        s.border_widths.top = Some(bw(st.border_width[0]));
        s.border_widths.right = Some(bw(st.border_width[1]));
        s.border_widths.bottom = Some(bw(st.border_width[2]));
        s.border_widths.left = Some(bw(st.border_width[3]));
        if st.border_width.iter().any(|w| *w > 0.0) {
            s.border_color = Some(st.border_color.map(color).unwrap_or(page_border));
            if st.border_line == Line::Dashed {
                s.border_style = Some(gpui_kit::BorderStyle::Dashed);
            }
        }
        let radius = |r: Px| -> AbsoluteLength {
            AbsoluteLength::Pixels(px(match r {
                Px::Px(v) => v,
                // A percent of the box: of its px width when known, else a
                // pill (gpui clamps the radius to the box).
                Px::Pct(p) => match st.width {
                    PxSize::Px(w) => w * p / 100.0,
                    _ if p >= 50.0 => 9_999.0,
                    _ => 0.0,
                },
            }))
        };
        s.corner_radii.top_left = Some(radius(st.radius[0]));
        s.corner_radii.top_right = Some(radius(st.radius[1]));
        s.corner_radii.bottom_right = Some(radius(st.radius[2]));
        s.corner_radii.bottom_left = Some(radius(st.radius[3]));
        if let Some(bg) = st.background {
            s.background = Some(color(bg).into());
        }
        if st.opacity < 1.0 {
            s.opacity = Some(st.opacity);
        }
        if st.overflow_hidden {
            s.overflow.x = Some(gpui_kit::Overflow::Hidden);
            s.overflow.y = Some(gpui_kit::Overflow::Hidden);
        }
    }
    let t = &st.text;
    let el = el
        .text_color(color(t.color))
        .text_size(px(t.font_size))
        .font_weight(FontWeight(t.weight))
        .font_family(if t.mono {
            claudius_gpui_theme::fonts::MONO
        } else {
            claudius_gpui_theme::fonts::SANS
        })
        .text_align(align(t.align));
    let el = match t.line_height {
        ResolvedLineHeight::Factor(f) => el.line_height(relative(f)),
        ResolvedLineHeight::Px(v) => el.line_height(px(v)),
    };
    let el = if t.italic { el.italic() } else { el };
    if t.nowrap { el.whitespace_nowrap() } else { el }
}

/// The box a replaced element draws in: its width (never wider than the
/// line) and the height from `ratio`; margins from its style.
fn sized(w: SizeSpec, ratio: f32, st: &Computed) -> Div {
    let el = div()
        .flex_none()
        .max_w_full()
        .aspect_ratio(ratio.max(0.001));
    let mut el = match w {
        SizeSpec::Px(w) => el.w(px(w)),
        SizeSpec::Fill => el.w_full(),
    };
    let s = el.style();
    s.margin.top = Some(length(st.margin[0]).unwrap_or(Length::Auto));
    s.margin.right = Some(length(st.margin[1]).unwrap_or(Length::Auto));
    s.margin.bottom = Some(length(st.margin[2]).unwrap_or(Length::Auto));
    s.margin.left = Some(length(st.margin[3]).unwrap_or(Length::Auto));
    if let Some(m) = st.max_width {
        s.max_size.width = Some(Length::Definite(definite(m)));
    }
    el
}

/// An image's box: its px width (a CSS px width wins) and its ratio, from
/// the `width` / `height` attributes and its `natural` size.
fn image_box(i: &ImageNode, natural: Option<(f32, f32)>) -> (f32, f32) {
    let (w, ratio) = match (i.width, i.height, natural) {
        (Some(w), Some(h), _) => (w, w / h),
        (Some(w), None, Some((nw, nh))) => (w, nw / nh),
        (None, Some(h), Some((nw, nh))) => (h * nw / nh, nw / nh),
        (None, None, Some((nw, nh))) => (nw, nw / nh),
        (Some(w), None, None) => (w, 1.0),
        (None, Some(h), None) => (h, 1.0),
        (None, None, None) => (16.0, 1.0),
    };
    match i.style.width {
        PxSize::Px(v) => (v, ratio),
        _ => (w, ratio),
    }
}

/// An image's natural size, from its header.
fn image_size(i: &ImageNode) -> Option<(f32, f32)> {
    let (w, h) = image::ImageReader::with_format(std::io::Cursor::new(&i.bytes), i.format)
        .into_dimensions()
        .ok()?;
    (w > 0 && h > 0).then_some((w as f32, h as f32))
}

fn gpui_format(f: image::ImageFormat) -> ImageFormat {
    match f {
        image::ImageFormat::Jpeg => ImageFormat::Jpeg,
        image::ImageFormat::Gif => ImageFormat::Gif,
        image::ImageFormat::WebP => ImageFormat::Webp,
        image::ImageFormat::Bmp => ImageFormat::Bmp,
        _ => ImageFormat::Png,
    }
}

/// The SVG rasterized for its box at `scale` device px per logical px, as
/// gpui's image (straight-alpha BGRA).
fn svg_image(s: &SvgNode, scale: f32) -> Option<Arc<RenderImage>> {
    let (dw, dh) = raster_size(s.logical.0, s.logical.1, scale.max(1.0));
    let raster = rasterize(&s.doc, dw, dh)?;
    let mut bgra = raster.rgba;
    for p in bgra.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
        let a = p[3];
        if a > 0 && a < 255 {
            let f = 255.0 / f32::from(a);
            for c in &mut p[..3] {
                *c = (f32::from(*c) * f).round().min(255.0) as u8;
            }
        }
    }
    let buffer = image::RgbaImage::from_raw(raster.width, raster.height, bgra)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_safe_links_are_drawn_as_links() {
        let drawn = preview_link(&Link::new(" https://Example.com/a b").title("t"));
        assert_eq!(
            drawn,
            Some(Link::new("https://example.com/a%20b").title("t"))
        );
        for bad in [
            "javascript:alert(1)",
            "/settings",
            "#x",
            "file:///etc/passwd",
        ] {
            assert_eq!(preview_link(&Link::new(bad)), None, "{bad}");
        }
    }

    #[test]
    fn the_canvas_style_is_light_whatever_the_theme() {
        let s = canvas_style();
        assert!(!s.is_dark());
        assert_eq!(s.foreground(), rgb(CANVAS_TEXT).into());
        assert_eq!(s.link(), rgb(CANVAS_LINK).into());
        assert_eq!(s.table().background, Some(rgb(0xffffff).into()));
    }

    #[test]
    fn words_keep_their_space() {
        assert_eq!(words("ab cd e"), ["ab ", "cd ", "e"]);
        assert_eq!(words("ab "), ["ab "]);
        assert_eq!(words(""), Vec::<&str>::new());
    }

    #[test]
    fn an_svg_rasterizes_at_its_box_times_the_scale() {
        let tree = build(&sanitize(
            "<svg width=\"50\" height=\"25\"><rect width=\"25\" height=\"25\" fill=\"#ff8000\"/>\
             <rect x=\"25\" width=\"25\" height=\"25\" fill=\"#ff8000\" fill-opacity=\"0.5\"/></svg>",
        ));
        let Node::Svg(s) = &tree.children[0] else {
            panic!("{tree:?}")
        };
        let img = svg_image(s, 2.0).expect("drawn");
        let size = img.size(0);
        assert_eq!((size.width.0, size.height.0), (100, 50));
        // Straight (not premultiplied) BGRA.
        let bytes = img.as_bytes(0).unwrap();
        assert_eq!(&bytes[..4], [0, 128, 255, 255]);
        let half = &bytes[4 * 75..4 * 76];
        assert_eq!(half[3], 128, "{half:?}");
        assert!(
            half[2] == 255 && half[1].abs_diff(128) <= 1 && half[0] == 0,
            "{half:?}"
        );
        assert_eq!((s.width, s.ratio), (SizeSpec::Px(50.0), 2.0));
    }

    #[test]
    fn line_heights_and_colors() {
        assert_eq!(
            color([255, 0, 0, 255]),
            Hsla::from(gpui_kit::Rgba {
                r: 1.0,
                g: 0.0,
                b: 0.0,
                a: 1.0
            })
        );
        let tree = build(&sanitize(
            "<p>a <span style=\"font-size:20px\">b</span></p>",
        ));
        let Node::Box(p) = &tree.children[0] else {
            panic!()
        };
        let Node::Para(para) = &p.children[0] else {
            panic!()
        };
        assert!((line_px(para) - 20.0 * 20.0 / 14.0).abs() < 1e-4);
        assert_eq!(sizes(para), [14.0, 20.0]);
        let fixed = build(&sanitize(
            "<p style=\"line-height:10px\">a <span style=\"font-size:20px\">b</span></p>",
        ));
        let Node::Box(p) = &fixed.children[0] else {
            panic!()
        };
        let Node::Para(para) = &p.children[0] else {
            panic!()
        };
        assert_eq!(
            line_px(para),
            20.0,
            "a px line height grows to the biggest run"
        );
    }

    fn computed(css: &str) -> Computed {
        use crate::preview_css::{Decoration, parse_style};
        Computed::of(
            &Computed::root().text,
            Decoration::default(),
            "div",
            &parse_style(css),
        )
    }

    fn boxed(css: &str) -> StyleRefinement {
        let page = Hsla::from(rgb(0x123456));
        let mut el = apply_box(div(), &computed(css), page);
        el.style().clone()
    }

    fn abs(v: f32) -> Option<AbsoluteLength> {
        Some(AbsoluteLength::Pixels(px(v)))
    }

    fn def(v: f32) -> Option<DefiniteLength> {
        Some(px(v).into())
    }

    #[test]
    fn a_box_gets_every_flex_property() {
        let s = boxed(
            "display:flex; flex-direction:row-reverse; flex-wrap:wrap; column-gap:6px; \
             row-gap:10%; align-items:center; justify-content:space-between; \
             align-self:flex-end; flex-grow:2; flex-shrink:0; flex-basis:40px",
        );
        assert_eq!(s.display, Some(gpui_kit::Display::Flex));
        assert_eq!(s.flex_direction, Some(FlexDirection::RowReverse));
        assert_eq!(s.flex_wrap, Some(FlexWrap::Wrap));
        assert_eq!(s.gap.width, def(6.0));
        assert_eq!(s.gap.height, Some(relative(0.1)));
        assert_eq!(s.align_items, Some(AlignItems::Center));
        assert_eq!(s.justify_content, Some(JustifyContent::SpaceBetween));
        assert_eq!(s.align_self, Some(AlignSelf::FlexEnd));
        assert_eq!((s.flex_grow, s.flex_shrink), (Some(2.0), Some(0.0)));
        assert_eq!(s.flex_basis, Some(Length::Definite(px(40.0).into())));
        for (css, dir, items, justify) in [
            ("display:flex", FlexDirection::Row, None, None),
            (
                "display:flex; flex-direction:column; align-items:baseline; justify-content:space-evenly",
                FlexDirection::Column,
                Some(AlignItems::Baseline),
                Some(JustifyContent::SpaceEvenly),
            ),
            (
                "display:flex; flex-direction:column-reverse; align-items:flex-start; justify-content:center",
                FlexDirection::ColumnReverse,
                Some(AlignItems::FlexStart),
                Some(JustifyContent::Center),
            ),
            (
                "display:flex; align-items:flex-end; justify-content:flex-end",
                FlexDirection::Row,
                Some(AlignItems::FlexEnd),
                Some(JustifyContent::FlexEnd),
            ),
            (
                "display:flex; align-items:stretch; justify-content:space-around",
                FlexDirection::Row,
                Some(AlignItems::Stretch),
                Some(JustifyContent::SpaceAround),
            ),
            (
                "display:flex; justify-content:flex-start",
                FlexDirection::Row,
                None,
                Some(JustifyContent::FlexStart),
            ),
        ] {
            let s = boxed(css);
            assert_eq!(s.flex_direction, Some(dir), "{css}");
            assert_eq!(s.flex_wrap, Some(FlexWrap::NoWrap), "{css}");
            assert_eq!(
                (s.align_items, s.justify_content),
                (items, justify),
                "{css}"
            );
        }
        for (css, a) in [
            ("align-self:flex-start", AlignSelf::FlexStart),
            ("align-self:center", AlignSelf::Center),
            ("align-self:stretch", AlignSelf::Stretch),
            ("align-self:baseline", AlignSelf::Baseline),
        ] {
            assert_eq!(boxed(css).align_self, Some(a), "{css}");
        }
        // A block is a column with no gap, wrap or alignment of its own.
        let block = boxed("align-items:center; justify-content:center; gap:4px; flex-wrap:wrap");
        assert_eq!(block.flex_direction, Some(FlexDirection::Column));
        assert_eq!(
            (
                block.flex_wrap,
                block.gap.width,
                block.align_items,
                block.justify_content
            ),
            (None, None, None, None)
        );
        assert_eq!(block.flex_basis, Some(Length::Auto));
        assert_eq!((block.flex_grow, block.flex_shrink), (Some(0.0), Some(1.0)));
    }

    #[test]
    fn a_box_gets_its_sizes_spacing_border_and_paint() {
        let s = boxed(
            "width:100px; height:50%; min-width:10px; min-height:5%; max-width:200px; \
             max-height:30%; padding:1px 2px 3px 4px; margin:5px auto 7px 8px; \
             border:2px dashed #ff0000; border-left-width:0; border-radius:3px 50% 1px 2px; \
             background:#00ff00; opacity:0.5; overflow:hidden",
        );
        assert_eq!(s.size.width, Some(Length::Definite(px(100.0).into())));
        assert_eq!(s.size.height, Some(Length::Definite(relative(0.5))));
        assert_eq!(s.min_size.width, Some(Length::Definite(px(10.0).into())));
        assert_eq!(s.min_size.height, Some(Length::Definite(relative(0.05))));
        assert_eq!(s.max_size.width, Some(Length::Definite(px(200.0).into())));
        assert_eq!(s.max_size.height, Some(Length::Definite(relative(0.3))));
        let p = &s.padding;
        assert_eq!(
            (p.top, p.right, p.bottom, p.left),
            (def(1.0), def(2.0), def(3.0), def(4.0))
        );
        let m = &s.margin;
        let l = |v: f32| Some(Length::Definite(px(v).into()));
        assert_eq!(
            (m.top, m.right, m.bottom, m.left),
            (l(5.0), Some(Length::Auto), l(7.0), l(8.0))
        );
        let b = &s.border_widths;
        assert_eq!(
            (b.top, b.right, b.bottom, b.left),
            (abs(2.0), abs(2.0), abs(2.0), abs(0.0))
        );
        assert_eq!(s.border_color, Some(Hsla::from(rgb(0xff0000))));
        assert_eq!(s.border_style, Some(gpui_kit::BorderStyle::Dashed));
        // 50% of a 100px-wide box.
        let r = &s.corner_radii;
        assert_eq!(
            (r.top_left, r.top_right, r.bottom_right, r.bottom_left),
            (abs(3.0), abs(50.0), abs(1.0), abs(2.0))
        );
        assert_eq!(s.background, Some(Hsla::from(rgb(0x00ff00)).into()));
        assert_eq!(s.opacity, Some(0.5));
        assert_eq!(s.overflow.x, Some(gpui_kit::Overflow::Hidden));
        assert_eq!(s.overflow.y, Some(gpui_kit::Overflow::Hidden));

        // No style: auto sizes, no paint, no border color or style.
        let plain = boxed("");
        assert_eq!((plain.size.width, plain.size.height), (None, None));
        assert_eq!(plain.max_size.width, None);
        assert_eq!(
            (plain.background, plain.opacity, plain.border_color),
            (None, None, None)
        );
        assert_eq!((plain.border_style, plain.overflow.x), (None, None));
        assert_eq!(plain.margin.top, l(0.0));

        // A border width alone is preflight's solid border in the page's
        // border color; the shorthand's missing color is the text's.
        let solid = boxed("border-top-width:1px");
        assert_eq!(solid.border_color, Some(Hsla::from(rgb(0x123456))));
        assert_eq!(solid.border_style, None);
        assert_eq!(solid.border_widths.top, abs(1.0));
        assert_eq!(solid.border_widths.bottom, abs(0.0));
        let current = boxed("color:#00ff00; border-top:1px solid");
        assert_eq!(current.border_color, Some(Hsla::from(rgb(0x00ff00))));

        // A percent radius on an auto-width box: a pill from 50%, else square.
        let pill = boxed("border-radius:50%");
        assert_eq!(pill.corner_radii.top_left, abs(9_999.0));
        let square = boxed("border-radius:49%");
        assert_eq!(square.corner_radii.top_left, abs(0.0));
        assert_eq!(boxed("opacity:1").opacity, None);
    }

    #[test]
    fn a_box_sets_its_inherited_text() {
        let s = boxed(
            "color:#0000ff; font-weight:700; font-size:20px; font-family:monospace; \
             line-height:30px; font-style:italic; white-space:nowrap; text-align:right",
        );
        let t = &s.text;
        assert_eq!(t.color, Some(Hsla::from(rgb(0x0000ff))));
        assert_eq!(t.font_weight, Some(FontWeight(700.0)));
        assert_eq!(t.font_size, Some(px(20.0).into()));
        assert_eq!(
            t.font_family,
            Some(SharedString::from(claudius_gpui_theme::fonts::MONO))
        );
        assert_eq!(t.line_height, Some(px(30.0).into()));
        assert_eq!(t.font_style, Some(FontStyle::Italic));
        assert_eq!(t.white_space, Some(gpui_kit::WhiteSpace::Nowrap));
        assert_eq!(t.text_align, Some(TextAlign::Right));

        let plain = boxed("");
        let t = &plain.text;
        assert_eq!(t.color, Some(Hsla::from(rgb(CANVAS_TEXT))));
        assert_eq!(t.font_weight, Some(FontWeight(400.0)));
        assert_eq!(t.font_size, Some(px(14.0).into()));
        assert_eq!(
            t.font_family,
            Some(SharedString::from(claudius_gpui_theme::fonts::SANS))
        );
        assert_eq!(t.line_height, Some(relative(20.0 / 14.0)));
        assert_eq!((t.font_style, t.white_space), (None, None));
        assert_eq!(t.text_align, Some(TextAlign::Left));
        assert_eq!(
            boxed("text-align:center").text.text_align,
            Some(TextAlign::Center)
        );
        assert_eq!(
            boxed("text-align:justify").text.text_align,
            Some(TextAlign::Left)
        );
    }

    #[test]
    fn a_run_draws_its_color_weight_font_and_decoration() {
        use crate::preview_css::Decoration;
        use crate::preview_layout::RunStyle;
        let run = Run {
            text: "abc".into(),
            style: RunStyle {
                color: [255, 0, 0, 255],
                font_size: 14.0,
                weight: 600.0,
                italic: true,
                mono: true,
                decoration: Decoration {
                    underline: true,
                    line_through: true,
                },
                background: Some([0, 255, 0, 255]),
                link: None,
            },
        };
        let red = Hsla::from(rgb(0xff0000));
        let t = text_run(&run, 2);
        assert_eq!(t.len, 2);
        assert_eq!(t.color, red);
        assert_eq!(t.background_color, Some(Hsla::from(rgb(0x00ff00))));
        assert_eq!(
            t.font.family,
            SharedString::from(claudius_gpui_theme::fonts::MONO)
        );
        assert_eq!(
            (t.font.weight, t.font.style),
            (FontWeight(600.0), FontStyle::Italic)
        );
        let u = t.underline.expect("underlined");
        assert_eq!((u.thickness, u.color, u.wavy), (px(1.), Some(red), false));
        let s = t.strikethrough.expect("struck");
        assert_eq!((s.thickness, s.color), (px(1.), Some(red)));

        let mut plain = run.clone();
        plain.style.italic = false;
        plain.style.mono = false;
        plain.style.decoration = Decoration::default();
        plain.style.background = None;
        let t = text_run(&plain, 3);
        assert_eq!(
            t.font.family,
            SharedString::from(claudius_gpui_theme::fonts::SANS)
        );
        assert_eq!(t.font.style, FontStyle::Normal);
        assert_eq!(
            (t.background_color, t.underline, t.strikethrough),
            (None, None, None)
        );

        let root = Computed::root().text;
        let t = plain_run(root);
        assert_eq!((t.len, t.color), (0, Hsla::from(rgb(CANVAS_TEXT))));
        assert_eq!(t.font.weight, FontWeight(400.0));
    }

    #[test]
    fn an_image_sizes_from_its_attributes_and_natural_size() {
        let node = |w: Option<f32>, h: Option<f32>, css: &str| ImageNode {
            format: image::ImageFormat::Png,
            bytes: Vec::new(),
            width: w,
            height: h,
            alt: String::new(),
            style: computed(css),
        };
        let wide = Some((200.0, 100.0));
        assert_eq!(
            image_box(&node(Some(8.0), Some(4.0), ""), Some((1.0, 1.0))),
            (8.0, 2.0)
        );
        assert_eq!(image_box(&node(Some(40.0), None, ""), wide), (40.0, 2.0));
        assert_eq!(image_box(&node(None, Some(10.0), ""), wide), (20.0, 2.0));
        assert_eq!(image_box(&node(None, None, ""), wide), (200.0, 2.0));
        assert_eq!(image_box(&node(Some(30.0), None, ""), None), (30.0, 1.0));
        assert_eq!(image_box(&node(None, Some(12.0), ""), None), (12.0, 1.0));
        assert_eq!(image_box(&node(None, None, ""), None), (16.0, 1.0));
        assert_eq!(
            image_box(&node(None, None, "width:50px"), wide),
            (50.0, 2.0)
        );
        assert_eq!(
            image_box(&node(None, None, "width:50%"), wide),
            (200.0, 2.0)
        );
        // The natural size comes from the header.
        let (format, bytes) = crate::preview_html::image_data(
            "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==",
        )
        .expect("a png");
        let png = ImageNode {
            format,
            bytes,
            ..node(None, None, "")
        };
        assert_eq!(image_size(&png), Some((1.0, 1.0)));
        assert_eq!(gpui_format(format), ImageFormat::Png);
        assert_eq!(gpui_format(image::ImageFormat::Jpeg), ImageFormat::Jpeg);
        assert_eq!(gpui_format(image::ImageFormat::Gif), ImageFormat::Gif);
        assert_eq!(gpui_format(image::ImageFormat::WebP), ImageFormat::Webp);
        assert_eq!(gpui_format(image::ImageFormat::Bmp), ImageFormat::Bmp);
    }

    #[test]
    fn a_replaced_box_is_its_width_and_ratio_capped_to_the_line() {
        let st = computed("margin:1px auto; max-width:50%");
        let mut el = sized(SizeSpec::Px(40.0), 2.0, &st);
        let s = el.style().clone();
        assert_eq!(s.size.width, Some(Length::Definite(px(40.0).into())));
        assert_eq!(s.aspect_ratio, Some(2.0));
        assert_eq!(s.flex_shrink, Some(0.0));
        assert_eq!(s.max_size.width, Some(Length::Definite(relative(0.5))));
        let l = Some(Length::Definite(px(1.0).into()));
        assert_eq!((s.margin.top, s.margin.right), (l, Some(Length::Auto)));
        let mut fill = sized(SizeSpec::Fill, 0.0, &computed(""));
        let s = fill.style().clone();
        assert_eq!(s.size.width, Some(Length::Definite(relative(1.0))));
        assert_eq!(s.max_size.width, Some(Length::Definite(relative(1.0))));
        assert_eq!(s.aspect_ratio, Some(0.001));
    }
}
