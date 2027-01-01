//! The AskUserQuestion HTML preview on screen: `PreviewPane`'s light
//! "document" box (AskUserQuestionPrompt.tsx:770), drawn natively from
//! [`crate::preview_layout`]'s tree (U08g) over
//! [`crate::preview_html::sanitize`]'s output (U08b).
//!
//! Boxes are GPUI `div`s with the inline-style subset (flex, the box model,
//! colors, the font); a paragraph is one wrapping `StyledText` with a run
//! per style, or, when it holds inline blocks or several font sizes, a
//! wrapping row of words and blocks; tables lay their cells out on their
//! columns ([`super::preview_table`], U08m), lists and `<pre>` are blocks
//! as preflight leaves them. An inline SVG, or an SVG data URL `<img>`
//! (U08o), is rasterized by resvg with [`crate::preview_svg::options`]
//! (U08h) and drawn as an image; a raster data image is decoded by gpui
//! (raster formats only). Italics draw in Geist slanted as Chromium's
//! synthetic oblique ([`crate::oblique`], U08l).
//!
//! The text selects and copies as in the browser (U08i): each paragraph,
//! and each table row, takes part in the window's text selection
//! ([`super::preview_select`]).
//!
//! The box keeps the TS's fixed light canvas in both themes (white, text
//! `#1a1a1a`). Links are re-checked as they're drawn ([`safe_link`]) and
//! open through the platform, never in the app. Images (SVGs and data
//! images) are freed from the window's atlas and gpui's asset cache when
//! the preview changes.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{
    AbsoluteLength, AlignItems, AlignSelf, AnyElement, App, DefiniteLength, Div, FlexDirection,
    FlexWrap, Font, FontFeatures, FontStyle, FontWeight, Hsla, Image, ImageFormat, ImageSource,
    InteractiveElement as _, InteractiveText, IntoElement, JustifyContent, Length, ObjectFit,
    ParentElement as _, RenderImage, SharedString, StatefulInteractiveElement as _,
    StrikethroughStyle, Styled as _, StyledImage as _, StyledText, TextAlign, TextLayout, TextRun,
    UnderlineStyle, Window, WrappedLineLayout, div, img, px, relative, rgb,
};

use super::preview_scroll::ExtentProbe;
use super::preview_select::{Group, SelectDoc};
use super::preview_table::{
    TableLayout, cell_borders, cell_flex, measure_table, table_borders, table_width,
};
use super::style::{Colors, h};
use crate::preview_border::{BoxBorder, LEFT, Mark, Shape, Side, TOP, Tone, marks_at};
use crate::preview_css::{
    Align, Computed, Direction, Display, Justify, Line, Px, PxSize, ResolvedLineHeight, Rgba, Text,
    TextAlign as CssAlign,
};
use crate::preview_html::{safe_link, sanitize};
use crate::preview_layout::{
    BoxNode, CollapsedBorders, FontMetrics, FontSpec, ImageNode, Inline, LineBox, MARKER_TAG,
    Marker, Natural, Node, PaintedEdge, Para, Run, SizeSpec, SvgNode, Symbol, TableCell, TableNode,
    atom_depth, box_first_line, build, content_top, img_box, inline_box, is_simple, line_px_for,
    para_first_line, para_line_px, para_sizes, snap_line,
};
use crate::preview_svg::{raster_size, rasterize};
use claudius_a11y::{A11yExt as _, Pressable as _, Role};

/// The canvas's text color (`text-[#1a1a1a]`).
pub const CANVAS_TEXT: u32 = 0x1a1a1a;
fn color(c: Rgba) -> Hsla {
    gpui_kit::Rgba {
        r: f32::from(c[0]) / 255.0,
        g: f32::from(c[1]) / 255.0,
        b: f32::from(c[2]) / 255.0,
        a: f32::from(c[3]) / 255.0,
    }
    .into()
}

/// A 3-D border side's shade of a drawn colour (U08k3): through its 8-bit
/// RGBA, as the page's colours are, and back.
impl Tone for Hsla {
    fn tone(self, dark: bool) -> Self {
        let c = gpui_kit::Rgba::from(self);
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        color(crate::preview_border::tone(
            [byte(c.r), byte(c.g), byte(c.b), byte(c.a)],
            dark,
        ))
    }
}

/// One option's preview, built: the raw HTML, its tree, and what the tree
/// draws through (text views, images).
pub struct HtmlPreview {
    raw: String,
    tree: BoxNode,
    /// The SVGs, rasterized, in tree order (`None`: didn't draw).
    svgs: Vec<Option<Arc<RenderImage>>>,
    /// The data images, in tree order.
    images: Vec<Arc<Image>>,
    /// The tables' columns, measured (U08m), in tree order.
    tables: Vec<TableLayout>,
    /// The paragraphs' text selection participants (U08i).
    select: SelectDoc,
    /// Each font's ascent and descent (U08j, U08q), read at build.
    metrics: Vec<(FontSpec, (f32, f32))>,
    /// The counter markers' text widths, tabular (U08q).
    widths: Vec<(FontSpec, String, f32)>,
    /// Each paragraph's widest line when it doesn't wrap and draws as one
    /// text (0 otherwise), by paragraph index: its box's minimum width, so
    /// the line's overflow is a box the pane's scroll measures (U08p).
    nowrap: Vec<f32>,
    /// Pre-wrapped visual lines for simple paragraphs in a definite-width box
    /// where GPUI's wrapper would break early on a hanging trailing space
    /// (U08v), indexed by paragraph index (`None`: draw as one `StyledText`).
    wrapped: Vec<Option<Vec<VisualLine>>>,
    /// The canvas's measured width, for the pane's sideways scroll (U08p).
    extent: ExtentProbe,
    /// The texts the last frame drew, in order (for the baseline tests).
    texts: RefCell<Vec<(SharedString, Vec<TextLayout>)>>,
    /// The window's device scale on the last render/sync (gpui snaps line
    /// heights to it, U08u).
    scale: Cell<f32>,
    builds: usize,
}

impl FontMetrics for HtmlPreview {
    fn font(&self, spec: FontSpec) -> (f32, f32) {
        self.metric(spec)
    }

    fn scale(&self) -> f32 {
        self.scale.get()
    }
}

/// A text the preview drew, where it is (window px): see
/// [`HtmlPreview::text_baselines`].
#[derive(Clone, Debug, PartialEq)]
pub struct DrawnText {
    pub text: String,
    pub x: f32,
    /// Its first line's advance (unwrapped).
    pub width: f32,
    /// Its first line's glyph baseline.
    pub first: f32,
    /// Its last line's.
    pub last: f32,
    /// Its laid-out visual lines, top to bottom.
    pub lines: Vec<String>,
}

/// One visual line of a pre-wrapped simple paragraph (U08v).
#[derive(Clone, Debug, PartialEq, Eq)]
struct VisualLine {
    /// Byte range in the paragraph's flat text (`\n`-separated hard lines).
    range: Range<usize>,
    /// `true` when the line's non-space ink fits within the box (drawn with
    /// `whitespace_nowrap` so its trailing space hangs); `false` when a single
    /// unbreakable segment overflows (left to GPUI to break).
    nowrap: bool,
    /// `true` when a hard break (`<br>` / `\n`) precedes this line.
    after_break: bool,
}

/// Where the draw is in the tree's resources (they're in walk order).
#[derive(Default)]
struct Cursor {
    svg: usize,
    image: usize,
    id: usize,
    boxes: usize,
    paras: usize,
    table: usize,
    cells: usize,
    /// The next paragraph's participant.
    sel: usize,
    /// The accent color for keyboard focus rings on links.
    accent: Option<claudius_theme::Rgba>,
    /// The participant the paragraphs being drawn join: the paragraph
    /// whose inline block, or the table row whose cell, holds them.
    group: Option<Group>,
    /// What the next joining paragraph's text copies after what's selected
    /// before it: nothing inside a line, a tab after a cell, else a newline.
    lead: &'static str,
    /// Whether the nodes being drawn are a flex container's items: an
    /// anonymous item's paragraph is as wide as its text then, not its
    /// line (CSS Flexbox §4, §9.2).
    flex: bool,
    /// Active collapsed-border table's descendant block-background context
    /// (`kDescendantBlockBackgroundsOnly`, U08k16): `Some` while inside a
    /// table cell's in-flow block subtree (cleared inside inline-level atoms
    /// and flex items, replaced by nested tables).
    table_ctx: Option<TableContext>,
}

struct TableContext {
    blocks: Vec<CellBlock>,
    clips: Vec<BoxSlot>,
    opacity: f32,
}

impl HtmlPreview {
    /// Points `slot` at `raw`: rebuilt only when the raw preview changed
    /// (the TS memoizes the content the same way). The old images leave
    /// the atlas and the asset cache.
    pub fn sync(slot: &mut Option<HtmlPreview>, raw: &str, window: &mut Window, cx: &mut App) {
        if let Some(p) = slot.as_mut().filter(|p| p.raw == raw) {
            let scale = window.scale_factor();
            if p.scale.get() != scale && !p.tables.is_empty() {
                // The tables' collapsed borders split on the new device
                // pixels (U08k12): measure them again.
                p.tables = table_layouts(&p.tree, window, scale);
            }
            p.scale.set(scale);
            return;
        }
        let tree = build(&sanitize(raw));
        // Italics draw in the slanted faces (U08l): in the text system
        // before anything measures.
        let mut italic = false;
        tree.walk(&mut |n| {
            if let Node::Para(p) = n {
                italic |= p
                    .items
                    .iter()
                    .any(|i| matches!(i, Inline::Run(r) if r.style.italic));
            }
        });
        if italic {
            crate::oblique::register(cx);
        }
        let mut svg_docs = Vec::new();
        let mut images = Vec::new();
        let scale = window.scale_factor();
        let tables = table_layouts(&tree, window, scale);
        let ts = window.text_system().clone();
        let measure = |s: &str, r: &Run| -> f32 {
            if s.is_empty() {
                return 0.0;
            }
            let run = text_run(r, s.len());
            f32::from(
                ts.shape_line(
                    SharedString::from(s.to_owned()),
                    px(r.style.font_size),
                    &[run],
                    None,
                )
                .width,
            )
        };
        // The fonts the baselines and markers measure (U08j, U08q).
        let mut specs: Vec<FontSpec> = Vec::new();
        let mut marker_texts: Vec<(FontSpec, String)> = Vec::new();
        tree.walk(&mut |n| match n {
            Node::Para(p) => {
                specs.push(FontSpec::of_text(&p.text));
                for i in &p.items {
                    if let Inline::Run(r) = i {
                        specs.push(FontSpec::of_run(&r.style));
                    }
                }
            }
            Node::Box(b) => {
                if let Some(m) = &b.marker {
                    specs.push(FontSpec::of_run(&m.style));
                    if m.symbol.is_none() {
                        marker_texts.push((FontSpec::of_run(&m.style), m.text.clone()));
                    }
                }
            }
            _ => {}
        });
        let mut metrics: Vec<(FontSpec, (f32, f32))> = Vec::new();
        for spec in specs {
            if metrics.iter().any(|(s, _)| *s == spec) {
                continue;
            }
            let id = ts.resolve_font(&font(spec.mono, spec.weight, spec.italic));
            let size = px(spec.size);
            metrics.push((
                spec,
                (
                    f32::from(ts.ascent(id, size)),
                    f32::from(ts.descent(id, size)).abs(),
                ),
            ));
        }
        let mut widths: Vec<(FontSpec, String, f32)> = Vec::new();
        for (spec, text) in marker_texts {
            if widths.iter().any(|(s, t, _)| *s == spec && *t == text) {
                continue;
            }
            let mut run = TextRun {
                len: text.len(),
                ..plain_run_of(spec)
            };
            run.font.features = tabular();
            let w = f32::from(
                ts.shape_line(
                    SharedString::from(text.clone()),
                    px(spec.size),
                    &[run],
                    None,
                )
                .width,
            );
            widths.push((spec, text, w));
        }
        // A paragraph that doesn't wrap: its widest line (U08p).
        let mut nowrap = Vec::new();
        tree.walk(&mut |n| {
            if let Node::Para(p) = n {
                nowrap.push(if p.text.nowrap && is_simple(p) {
                    para_lines(p)
                        .iter()
                        .map(|line| line.iter().map(|r| measure(&r.text, r)).sum::<f32>())
                        .fold(0.0, f32::max)
                } else {
                    0.0
                });
            }
        });
        // Simple paragraphs in a definite-width box: pre-wrap with hanging
        // trailing spaces when GPUI's wrapper would break a word early (U08v).
        let mut wrapped = Vec::new();
        collect_wrapped(&tree.children, None, window, &mut wrapped);
        tree.walk(&mut |n| match n {
            Node::Svg(s) => svg_docs.push(s.clone()),
            Node::Image(i) => images.push(Arc::new(Image::from_bytes(
                gpui_format(i.format),
                i.bytes.clone(),
            ))),
            _ => {}
        });
        let svgs = svg_docs.iter().map(|s| svg_image(s, scale)).collect();
        let old = slot.take();
        // The same pane: last frame's extent holds until the new one is
        // measured.
        let old_extent = old.as_ref().map(|p| p.extent.clone()).unwrap_or_default();
        let select = SelectDoc::new(paragraphs(&tree.children), window, cx);
        let builds = old.as_ref().map_or(0, |p| p.builds) + 1;
        if let Some(old) = old {
            old.release(window, cx);
        }
        *slot = Some(HtmlPreview {
            raw: raw.to_owned(),
            tree,
            svgs,
            images,
            tables,
            select,
            metrics,
            widths,
            nowrap,
            wrapped,
            extent: old_extent,
            texts: RefCell::default(),
            scale: Cell::new(scale),
            builds,
        });
    }

    /// Each text the last frame drew: its string, where it starts and the
    /// baselines gpui draws its first and last lines on (its
    /// `ShapedLine::paint`: half the leading above each line's ascent).
    /// After layout only.
    pub fn text_baselines(&self) -> Vec<DrawnText> {
        self.texts
            .borrow()
            .iter()
            .map(|(text, layouts)| {
                let ad = |w: Option<&Arc<WrappedLineLayout>>| {
                    w.map_or((0.0, 0.0), |w| {
                        (
                            f32::from(w.unwrapped_layout.ascent),
                            f32::from(w.unwrapped_layout.descent),
                        )
                    })
                };
                let (x, width, first) = layouts.first().map_or((0.0, 0.0, 0.0), |l| {
                    let b = l.bounds();
                    let lh = f32::from(l.line_height());
                    let lines = l.line_layouts();
                    let (a, d) = ad(lines.first());
                    let top = f32::from(b.origin.y);
                    (
                        f32::from(b.origin.x),
                        lines
                            .first()
                            .map_or(0.0, |w| f32::from(w.unwrapped_layout.width)),
                        top + (lh - a - d) / 2.0 + a,
                    )
                });
                let last = layouts.last().map_or(first, |l| {
                    let b = l.bounds();
                    let lh = f32::from(l.line_height());
                    let lines = l.line_layouts();
                    let rows: usize = lines.iter().map(|w| w.wrap_boundaries().len() + 1).sum();
                    let (la, ld) = ad(lines.last());
                    let top = f32::from(b.origin.y);
                    top + rows.saturating_sub(1) as f32 * lh + (lh - la - ld) / 2.0 + la
                });
                let mut visual = Vec::new();
                for l in layouts {
                    if !l.line_layouts().is_empty() {
                        visual.extend(l.wrapped_text().split('\n').map(str::to_owned));
                    }
                }
                DrawnText {
                    text: text.to_string(),
                    x,
                    width,
                    first,
                    last,
                    lines: visual,
                }
            })
            .collect()
    }

    /// The canvas's measured width (U08p): the pane's scroll extent.
    pub fn scroll_extent(&self) -> &ExtentProbe {
        &self.extent
    }

    /// `spec`'s ascent and descent (px), as the text system gave them at
    /// build (a font not read then: 0.8 / 0.2 of its size).
    pub fn metric(&self, spec: FontSpec) -> (f32, f32) {
        self.metrics
            .iter()
            .find(|(s, _)| *s == spec)
            .map_or((spec.size * 0.8, spec.size * 0.2), |(_, m)| *m)
    }

    /// `v` px of line height as gpui draws text at it.
    fn snap(&self, v: f32) -> f32 {
        snap_line(v, self.scale.get())
    }

    fn width(&self, spec: FontSpec, text: &str) -> f32 {
        self.widths
            .iter()
            .find(|(s, t, _)| *s == spec && t == text)
            .map_or(0.0, |(_, _, w)| *w)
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

    /// The rasterized SVGs (`None`: one that didn't parse).
    pub fn svg_images(&self) -> &[Option<Arc<RenderImage>>] {
        &self.svgs
    }

    /// The paragraphs' text selection participants.
    pub fn select(&self) -> &SelectDoc {
        &self.select
    }

    /// How many times this slot was (re)built.
    pub fn builds(&self) -> usize {
        self.builds
    }

    /// The light box with the rendered preview, snapped to `window`'s current
    /// device scale (U08u).
    pub fn element(&self, c: &Colors, window: &Window) -> AnyElement {
        self.element_at_scale(c, window.scale_factor())
    }

    /// [`Self::element`] at an explicit device `scale`: updates the cached
    /// scale so line-height snapping and marker geometry follow display
    /// changes on the next frame without re-running [`Self::sync`].
    fn element_at_scale(&self, c: &Colors, scale: f32) -> AnyElement {
        self.scale.set(scale);
        self.texts.borrow_mut().clear();
        let mut cur = Cursor {
            accent: Some(c.accent),
            ..Cursor::default()
        };
        let border = h(c.border);
        let canvas = self
            .extent
            .listen(div())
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
            .into_any_element();
        self.extent.wrap(canvas).into_any_element()
    }

    fn node(&self, n: &Node, cur: &mut Cursor, border: Hsla) -> AnyElement {
        match n {
            Node::Box(b) => self.boxed(b, cur, border),
            Node::Para(p) => self.para(p, cur, border),
            Node::Svg(s) => self.svg(s, cur),
            Node::Image(i) => self.image(i, cur),
            Node::Table(t) => self.table(t, cur, border),
        }
    }

    /// A table (U08m): its box at its width rule, a flex row per row, the
    /// cells sized by their columns ([`cell_flex`]).
    fn table(&self, t: &TableNode, cur: &mut Cursor, border: Hsla) -> AnyElement {
        let n = cur.table;
        cur.table += 1;
        let layout = self.tables.get(n).cloned().unwrap_or_default();
        let scale = self.scale.get();
        let (width, min) = table_width(t, &layout, scale);
        // Its border box holds the outer halves of its collapsed lines,
        // split on the device's pixels (U08k12); the layer draws them.
        let rim = table_borders(&t.style, scale);
        let edge = rim[1] + rim[3];
        // Columns are measured in Chromium's 1/64 px `LayoutUnit` (U08k17),
        // while GPUI's `to_taffy` snaps `px(...)` to the nearest device px:
        // ceil each column's box width to a device px so a single line that
        // fits by a fraction never wraps.
        let min_dp = layout
            .cols
            .iter()
            .map(|c| ceil_dp(c.min, scale))
            .sum::<f32>()
            + edge;
        let width_dp = match width {
            PxSize::Px(_) if t.style.width == PxSize::Auto => {
                let cols: f32 = layout.cols.iter().map(|c| ceil_dp(c.max, scale)).sum();
                PxSize::Px((cols + edge).max(min_dp))
            }
            PxSize::Px(w) => PxSize::Px(ceil_dp(w, scale).max(min_dp)),
            PxSize::Pct(p) => PxSize::Pct(p),
            PxSize::Auto => PxSize::Auto,
        };
        // Each cell's border box as laid out this frame, in row order, for
        // the collapsed borders' layer (U08k8).
        let slots: Vec<usize> = t
            .rows
            .iter()
            .scan(0, |n, r| {
                let first = *n;
                *n += r.cells.len();
                Some(first)
            })
            .collect();
        let boxes: CellBoxes =
            Rc::new(RefCell::new(vec![
                None;
                t.rows.iter().map(|r| r.cells.len()).sum()
            ]));
        let outer_table = cur.table_ctx.take();
        if !t.borders.painted.is_empty() {
            cur.table_ctx = Some(TableContext {
                blocks: Vec::new(),
                clips: Vec::new(),
                opacity: 1.0,
            });
        }
        let rows: Vec<AnyElement> = t
            .rows
            .iter()
            .zip(&slots)
            .map(|(r, first)| {
                // A row is one participant (U08i): `Selection.toString()`
                // puts a tab between its cells.
                let own = cur.group.is_none();
                let group = if own {
                    let g = self.select.group(cur.sel);
                    cur.sel += 1;
                    g
                } else {
                    cur.group.clone()
                };
                let outer = std::mem::replace(&mut cur.group, group.clone());
                let outer_lead = cur.lead;
                let cells: Vec<AnyElement> = r
                    .cells
                    .iter()
                    .enumerate()
                    .map(|(i, c)| {
                        cur.lead = match (i, own) {
                            (0, true) => "",
                            (0, false) => "\n",
                            _ => "\t",
                        };
                        self.cell(c, &layout, cur, border, (&boxes, first + i))
                    })
                    .collect();
                cur.group = outer;
                cur.lead = outer_lead;
                let row = self
                    .extent
                    .listen(div())
                    .flex()
                    .flex_row()
                    .w_full()
                    .children(cells)
                    .into_any_element();
                match group {
                    Some(g) if own => g.wrap(row).into_any_element(),
                    _ => row,
                }
            })
            .collect();
        let cell_blocks = cur
            .table_ctx
            .take()
            .map(|ctx| ctx.blocks)
            .unwrap_or_default();
        cur.table_ctx = outer_table;
        let mut el = self.extent.listen(apply_box(div(), &t.style, border));
        {
            let s = el.style();
            s.size.width = length(width_dp);
            s.min_size.width = Some(Length::Definite(px(min_dp.max(min)).into()));
            if t.style.width == PxSize::Auto {
                // As wide as its content, never wider than its line.
                s.max_size.width = Some(Length::Definite(relative(1.0)));
            }
            set_border_widths(s, rim);
            if rim.iter().any(|w| *w > 0.0) {
                s.border_color = Some(gpui_kit::transparent_black());
            }
        }
        // The layer before the rows: the cells' backgrounds, descendant
        // block backgrounds/borders (U08k16), then the edges, then the
        // cells' foreground content over them (U08k14).
        el.debug_selector(move || format!("ask-preview-table-{n}"))
            .child(collapsed_borders(
                t,
                &layout,
                boxes,
                cell_blocks,
                border,
                n,
                rim,
            ))
            .children(rows)
            .into_any_element()
    }

    fn cell(
        &self,
        c: &TableCell,
        l: &TableLayout,
        cur: &mut Cursor,
        border: Hsla,
        probe: (&CellBoxes, usize),
    ) -> AnyElement {
        let k = cur.cells;
        cur.cells += 1;
        let f = cell_flex(l, c.col, c.colspan);
        let st = &c.cell.style;
        // Its halves of the collapsed lines around it, split on the
        // device's pixels as the columns were measured (U08k12).
        let w = cell_borders(st, self.scale.get());
        let mut cell_clip: Option<BoxSlot> = None;
        let outer_opacity = cur.table_ctx.as_mut().map(|ctx| {
            let prev = ctx.opacity;
            ctx.opacity *= st.opacity;
            if st.overflow_hidden {
                let slot: BoxSlot = Rc::new(RefCell::new(None));
                ctx.clips.push(slot.clone());
                cell_clip = Some(slot);
            }
            prev
        });
        let outer = std::mem::replace(&mut cur.flex, false);
        let children: Vec<AnyElement> = c
            .cell
            .children
            .iter()
            .map(|n| self.node(n, cur, border))
            .collect();
        cur.flex = outer;
        if let (Some(ctx), Some(prev)) = (cur.table_ctx.as_mut(), outer_opacity) {
            ctx.opacity = prev;
            if cell_clip.is_some() {
                ctx.clips.pop();
            }
        }
        let mut el = self.extent.listen(apply_box(div(), st, border));
        {
            let s = el.style();
            set_border_widths(s, w);
            // The table's layer paints the background, under the edges
            // (U08k14).
            s.background = None;
            // The column sizes the cell; a cell has no margins.
            s.size.width = None;
            s.max_size.width = None;
            for m in [
                &mut s.margin.top,
                &mut s.margin.right,
                &mut s.margin.bottom,
                &mut s.margin.left,
            ] {
                *m = Some(Length::Definite(px(0.).into()));
            }
            let scale = self.scale.get();
            let basis = match f.basis {
                PxSize::Px(_) => {
                    let cols = l
                        .cols
                        .get(c.col..(c.col + c.colspan).min(l.cols.len()))
                        .unwrap_or(&[]);
                    PxSize::Px(cols.iter().map(|col| ceil_dp(col.max, scale)).sum())
                }
                other => other,
            };
            let min_w: f32 = l
                .cols
                .get(c.col..(c.col + c.colspan).min(l.cols.len()))
                .unwrap_or(&[])
                .iter()
                .map(|col| ceil_dp(col.min, scale))
                .sum();
            s.flex_basis = Some(length(basis).unwrap_or(Length::Auto));
            s.flex_grow = Some(f.grow);
            // The flex algorithm shrinks in proportion to `shrink` times
            // the content-box basis: make that what the cell can give up.
            let inner = match basis {
                PxSize::Px(b) => {
                    b - w[1]
                        - w[3]
                        - match (st.padding[1], st.padding[3]) {
                            (Px::Px(a), Px::Px(b)) => a + b,
                            (Px::Px(a), _) | (_, Px::Px(a)) => a,
                            _ => 0.0,
                        }
                }
                _ => 0.0,
            };
            s.flex_shrink = Some(if inner > 0.0 { f.give / inner } else { 0.0 });
            s.min_size.width = Some(Length::Definite(px(min_w).into()));
            // `vertical-align: middle` (the row groups' UA default, which
            // cells inherit).
            s.justify_content = Some(JustifyContent::Center);
        }
        // The table's layer draws the collapsed edges (U08k8); the cell's
        // border only lays them out, and its box is measured for the layer.
        if w.iter().any(|w| *w > 0.0) {
            el.style().border_color = Some(gpui_kit::transparent_black());
        }
        let (boxes, slot) = probe;
        let boxes = boxes.clone();
        let measure = gpui_kit::canvas(
            move |bounds, _, _| {
                if let Some(b) = boxes.borrow_mut().get_mut(slot) {
                    *b = Some(bounds);
                }
                if let Some(clip) = &cell_clip {
                    *clip.borrow_mut() = Some(inset_bounds(bounds, w));
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .top(px(-w[0]))
        .right(px(-w[1]))
        .bottom(px(-w[2]))
        .left(px(-w[3]));
        el.debug_selector(move || format!("ask-preview-cell-{k}"))
            .children(children)
            .child(measure)
            .into_any_element()
    }

    fn boxed(&self, b: &BoxNode, cur: &mut Cursor, border: Hsla) -> AnyElement {
        // Numbered before its children: the walk's (pre-)order.
        let n = cur.boxes;
        cur.boxes += 1;
        if b.tag == MARKER_TAG
            && let Some(m) = &b.marker
        {
            return self.inside_symbol(m, n);
        }
        let st = &b.style;
        let is_in_flow_block = !st.display.is_inline_level() && !b.flex_item;
        let has_bg = st.background.is_some();
        let has_border = st.border_width.iter().any(|w| *w > 0.0);
        // Inside a collapsed-border table cell, an in-flow block-level box
        // delegates its background and border to the table's layer so they
        // paint under the collapsed edges (`kDescendantBlockBackgroundsOnly`,
        // U08k16). Flex items and inline-level boxes paint in the foreground
        // phase instead (CSS 2.1 Appendix E, Flexbox §4).
        let mut bounds_slot: Option<BoxSlot> = None;
        let mut clip_slot: Option<BoxSlot> = None;
        let children: Vec<AnyElement> = if is_in_flow_block && cur.table_ctx.is_some() {
            let prev_opacity = {
                let ctx = cur.table_ctx.as_mut().expect("checked Some");
                let box_opacity = ctx.opacity * st.opacity;
                if has_bg || has_border {
                    let slot: BoxSlot = Rc::new(RefCell::new(None));
                    let background = st.background.map(|bg| {
                        let mut c = color(bg);
                        c.a *= box_opacity;
                        c
                    });
                    let radii = BoxRadii::new(st);
                    let block_border = if !has_border {
                        BlockBorder::None
                    } else if painted_border(st) {
                        let mut sides = border_sides(st, border);
                        for s in &mut sides {
                            s.color.a *= box_opacity;
                            s.alpha *= box_opacity;
                        }
                        BlockBorder::Marks(sides)
                    } else {
                        let mut c = match st.uniform_border() {
                            Some((Line::Solid, c)) => c.map(color).unwrap_or(border),
                            _ => gpui_kit::transparent_black(),
                        };
                        c.a *= box_opacity;
                        BlockBorder::Solid {
                            widths: st.border_width,
                            color: c,
                        }
                    };
                    ctx.blocks.push(CellBlock {
                        bounds: slot.clone(),
                        clips: ctx.clips.clone(),
                        background,
                        border: block_border,
                        radii,
                    });
                    bounds_slot = Some(slot);
                }
                if st.overflow_hidden {
                    let slot: BoxSlot = Rc::new(RefCell::new(None));
                    ctx.clips.push(slot.clone());
                    clip_slot = Some(slot);
                }
                std::mem::replace(&mut ctx.opacity, box_opacity)
            };
            // Flex items paint atomically like inline-blocks (foreground phase).
            let suspended = if st.display.is_flex() {
                cur.table_ctx.take()
            } else {
                None
            };
            let outer = std::mem::replace(&mut cur.flex, st.display.is_flex());
            let kids: Vec<AnyElement> = b
                .children
                .iter()
                .map(|n| self.node(n, cur, border))
                .collect();
            cur.flex = outer;
            if let Some(ctx) = suspended {
                cur.table_ctx = Some(ctx);
            }
            if let Some(ctx) = cur.table_ctx.as_mut() {
                ctx.opacity = prev_opacity;
                if clip_slot.is_some() {
                    ctx.clips.pop();
                }
            }
            kids
        } else {
            let outer_table = cur.table_ctx.take();
            let outer = std::mem::replace(&mut cur.flex, st.display.is_flex());
            let kids: Vec<AnyElement> = b
                .children
                .iter()
                .map(|n| self.node(n, cur, border))
                .collect();
            cur.flex = outer;
            cur.table_ctx = outer_table;
            kids
        };
        let delegated = bounds_slot.is_some();
        let mut el = self.extent.listen(apply_box(div(), st, border));
        if delegated || BoxRadii::new(st).needs_path() {
            let s = el.style();
            s.background = None;
            if has_border {
                s.border_color = Some(gpui_kit::transparent_black());
            }
        }
        if !b.flex_item
            && st.width == PxSize::Auto
            && (st.margin[1] == PxSize::Auto || st.margin[3] == PxSize::Auto)
        {
            // A block's `width: auto` fills the line (then `max-width`
            // clamps it and the auto margins share the rest); a flex
            // column would shrink it to its content instead.
            el = el.w_full();
        }
        let marker = b.marker.as_ref().map(|m| self.outside_marker(b, m, n));
        let edge = if delegated {
            None
        } else {
            border_canvas(st, border, format!("ask-preview-box-{n}-border"))
        };
        let probe = if bounds_slot.is_some() || clip_slot.is_some() {
            let w = st.border_width;
            Some(
                gpui_kit::canvas(
                    move |bounds, _, _| {
                        if let Some(slot) = &bounds_slot {
                            *slot.borrow_mut() = Some(bounds);
                        }
                        if let Some(clip) = &clip_slot {
                            *clip.borrow_mut() = Some(inset_bounds(bounds, w));
                        }
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .top(px(-w[0]))
                .right(px(-w[1]))
                .bottom(px(-w[2]))
                .left(px(-w[3]))
                .into_any_element(),
            )
        } else {
            None
        };
        let el = el
            .debug_selector(move || format!("ask-preview-box-{n}"))
            .children(if delegated {
                None
            } else {
                background_canvas(st)
            })
            .children(children)
            .children(marker)
            .children(edge)
            .children(probe);
        match &b.link {
            Some(url) => {
                cur.id += 1;
                let url = url.clone();
                let ring = cur.accent.expect("element() sets accent");
                el.id(("ask-preview-link", cur.id))
                    .cursor_pointer()
                    .pressable(Role::Link, url.clone(), ring)
                    .on_click(move |_, _, cx| open(&url, cx))
                    .a11y()
                    .into_any_element()
            }
            None => el.into_any_element(),
        }
    }

    /// A list item's outside marker (U08q), as Chromium places `::marker`
    /// (`ListMarker::InlineMarginsForOutside`): its baseline on the item's
    /// first line; a counter's text ending at the content box's left edge,
    /// a symbol `ascent·2/3 + 8` px left of it, drawn as Skia's shape.
    fn outside_marker(&self, b: &BoxNode, m: &Marker, n: usize) -> AnyElement {
        self.outside_marker_div(b, m)
            .debug_selector(move || format!("ask-preview-marker-{n}"))
            .into_any_element()
    }

    fn outside_marker_div(&self, b: &BoxNode, m: &Marker) -> Div {
        let st = &b.style;
        let spec = FontSpec::of_run(&m.style);
        let (a, d) = self.metric(spec);
        let lh = self.snap(line_px_for(m.line_height, spec.size));
        // No line inside (an image first): the marker's own line, at the
        // content's top.
        let line = box_first_line(b, self).unwrap_or(LineBox {
            top: content_top(st),
            height: lh,
            ascent: a,
            descent: d,
        });
        // Absolute offsets are from the padding box.
        let baseline = line.baseline() - st.border_width[0];
        let left = match st.padding[3] {
            Px::Px(v) => v,
            Px::Pct(_) => 0.0,
        };
        match m.symbol {
            Some(sym) => {
                let r = symbol_rect(a, sym);
                symbol_shape(sym, color(m.style.color), r.size)
                    .absolute()
                    .left(px(left + r.x))
                    .top(px((baseline + r.y).round() + r.inset))
            }
            None => {
                let b_m = (lh - a - d) / 2.0 + a;
                let text = marker_text(m);
                self.texts.borrow_mut().push((
                    SharedString::from(m.text.clone()),
                    vec![text.layout().clone()],
                ));
                // Measured, not right-aligned: gpui rounds a text's box up.
                div()
                    .absolute()
                    .left(px(left - self.width(spec, &m.text)))
                    .top(px(baseline - b_m))
                    .whitespace_nowrap()
                    .line_height(px(lh))
                    .text_size(px(spec.size))
                    .child(text)
            }
        }
    }

    /// An inside symbol marker (U08q): an inline box of Chromium's symbol
    /// width (`ListMarker::WidthOfSymbol`: the bullet + 2 px) and margins
    /// (`InlineMarginsForInside`: -1 px and 1em), the shape at its start,
    /// its bottom on the line's baseline.
    fn inside_symbol(&self, m: &Marker, n: usize) -> AnyElement {
        let spec = FontSpec::of_run(&m.style);
        let (a, _) = self.metric(spec);
        let sym = m.symbol.unwrap_or(Symbol::Disc);
        let r = symbol_rect(a, sym);
        let ascent = a.round();
        let bullet = r.size + 2.0 * r.inset;
        div()
            .debug_selector(move || format!("ask-preview-marker-{n}"))
            .relative()
            .flex_none()
            .w(px(bullet + 1. + spec.size))
            .h(px(ascent))
            .child(
                symbol_shape(sym, color(m.style.color), r.size)
                    .absolute()
                    .left(px(r.inset))
                    .top(px((r.y + ascent).round() + r.inset)),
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
        let natural = image_size(i).map(|(w, h)| Natural::Size(w, h));
        let (w, ratio) = img_box(i.width, i.height, &i.style, natural);
        sized(w, ratio, &i.style)
            .debug_selector(move || format!("ask-preview-image-{n}"))
            .child(img(image).size_full().object_fit(ObjectFit::Fill))
            .into_any_element()
    }

    fn para(&self, p: &Para, cur: &mut Cursor, border: Hsla) -> AnyElement {
        let simple = is_simple(p);
        let lh = para_line_px(p);
        let n = cur.paras;
        cur.paras += 1;
        // Its texts go to the participant of the paragraph whose inline
        // block holds it, else to its own (U08i).
        let nested = cur.group.is_some();
        let group = match &cur.group {
            Some(g) => Some(g.clone()),
            None => {
                let g = self.select.group(cur.sel);
                cur.sel += 1;
                g
            }
        };
        // The paragraphs after it in the same inline block or cell start a
        // line.
        let mut sep = if nested {
            std::mem::replace(&mut cur.lead, "\n")
        } else {
            ""
        };
        let base = self
            .extent
            .listen(div())
            .debug_selector(move || format!("ask-preview-para-{n}"));
        // A block fills its line; a flex item is as wide as its content
        // (a column stretches it).
        let base = if cur.flex { base } else { base.w_full() };
        let base = base.line_height(px(lh)).text_align(align(p.text.align));
        // A line that doesn't wrap is as wide as its box (U08p).
        let base = match self.nowrap.get(n).copied().filter(|w| *w > 0.0) {
            Some(w) => base.min_w(px(w)),
            None => base,
        };
        let base = if p.text.nowrap {
            base.whitespace_nowrap()
        } else {
            base
        };
        let el = if simple {
            let font_size = para_sizes(p).first().copied().unwrap_or(p.text.font_size);
            let SimplePara { text, runs, links } = simple_para_parts(p);
            // Its first baseline (U08j): a flex container aligning items on
            // their baselines reads it off this marker (gpui's text gives
            // taffy none).
            let a = para_first_line(p, self).baseline();
            if let Some(visual_lines) = self.wrapped.get(n).and_then(|v| v.as_deref()) {
                let mut line_els = Vec::with_capacity(visual_lines.len());
                let mut line_layouts = Vec::with_capacity(visual_lines.len());
                for (idx, vl) in visual_lines.iter().enumerate() {
                    let line_text = SharedString::from(text[vl.range.clone()].to_owned());
                    let line_runs = slice_runs(&runs, vl.range.clone());
                    let styled = StyledText::new(line_text.clone()).with_runs(line_runs);
                    let line_sep = if idx == 0 {
                        sep
                    } else if vl.after_break {
                        "\n"
                    } else {
                        ""
                    };
                    if let Some(g) = &group {
                        g.push(line_text, styled.layout(), line_sep);
                    }
                    line_layouts.push(styled.layout().clone());
                    let (ranges, urls) = slice_links(&links, vl.range.clone());
                    cur.id += 1;
                    let text_el = interactive_text(cur.id, styled, ranges, urls);
                    let row = div().w_full().min_w_0();
                    let row = if vl.nowrap {
                        row.whitespace_nowrap()
                    } else {
                        row
                    };
                    line_els.push(row.child(text_el).into_any_element());
                }
                self.texts
                    .borrow_mut()
                    .push((SharedString::from(text), line_layouts));
                base.flex()
                    .flex_col()
                    .text_size(px(font_size))
                    .child(column_baseline(a))
                    .children(line_els)
            } else {
                cur.id += 1;
                let text = SharedString::from(text);
                let styled = StyledText::new(text.clone()).with_runs(runs);
                if let Some(g) = &group {
                    g.push(text.clone(), styled.layout(), sep);
                }
                self.texts
                    .borrow_mut()
                    .push((text, vec![styled.layout().clone()]));
                let ranges: Vec<Range<usize>> = links.iter().map(|(r, _)| r.clone()).collect();
                let urls: Vec<String> = links.into_iter().map(|(_, u)| u).collect();
                let text_el = interactive_text(cur.id, styled, ranges, urls);
                base.flex()
                    .flex_col()
                    .text_size(px(font_size))
                    .child(column_baseline(a))
                    .child(text_el)
            }
        } else {
            // CSS 2.1 §10.8: each word is an inline box around its font's
            // ascent and descent at its own line height, merged with the
            // block's strut (every line box holds it); the row aligns them
            // on their baselines, each marked at its own (U08j).
            let strut_spec = FontSpec::of_text(&p.text);
            let strut = inline_box(p.text.line_height, strut_spec, self);
            // A row of words and inline blocks that wraps like a line.
            let mut items: Vec<AnyElement> = Vec::new();
            let mut line: Vec<AnyElement> = Vec::new();
            let mut lines: Vec<Vec<AnyElement>> = Vec::new();
            for item in &p.items {
                match item {
                    Inline::Run(r) => {
                        let spec = FontSpec::of_run(&r.style);
                        let ib = inline_box(p.text.line_height, spec, self);
                        let above = ib.above.max(strut.above);
                        let below = ib.below.max(strut.below);
                        for word in words(&r.text) {
                            cur.id += 1;
                            let run = text_run(r, word.len());
                            let text = SharedString::from(word.to_owned());
                            let styled = StyledText::new(text.clone()).with_runs(vec![run]);
                            if let Some(g) = &group {
                                g.push(text.clone(), styled.layout(), sep);
                                sep = "";
                            }
                            self.texts
                                .borrow_mut()
                                .push((text, vec![styled.layout().clone()]));
                            let el = div()
                                .flex()
                                .flex_none()
                                .h(px(above + below))
                                .pt(px(above - ib.above))
                                .line_height(px(ib.line_height))
                                .text_size(px(r.style.font_size))
                                .child(row_baseline(ib.above))
                                .child(styled);
                            line.push(match &r.style.link {
                                Some(url) => {
                                    let url = url.clone();
                                    let ring = cur.accent.expect("element() sets accent");
                                    el.id(("ask-preview-word", cur.id))
                                        .cursor_pointer()
                                        .pressable(Role::Link, url.clone(), ring)
                                        .on_click(move |_, _, cx| open(&url, cx))
                                        .a11y()
                                        .into_any_element()
                                }
                                None => el.into_any_element(),
                            });
                        }
                    }
                    Inline::Break => {
                        lines.push(std::mem::take(&mut line));
                        sep = "\n";
                    }
                    Inline::Atom(n) => {
                        // Its paragraphs join this one's participant, the
                        // first inside the line (or after its break). Inline
                        // atoms paint in the foreground phase, over collapsed
                        // table borders (U08k16).
                        let outer = std::mem::replace(&mut cur.group, group.clone());
                        let outer_lead = std::mem::replace(&mut cur.lead, sep);
                        let outer_table = cur.table_ctx.take();
                        let el = self.node(n, cur, border);
                        cur.table_ctx = outer_table;
                        cur.group = outer;
                        cur.lead = outer_lead;
                        sep = "";
                        let wrap = div().flex().flex_none().items_start();
                        line.push(match n.as_ref() {
                            // An inline flex box's baseline is its first
                            // (CSS Align 3 §9.1): taffy finds it.
                            Node::Box(b) if b.style.display == Display::InlineFlex => {
                                wrap.child(el).into_any_element()
                            }
                            // The rest sit on their last line's baseline or
                            // their bottom margin edge (CSS 2.1 §10.8.1).
                            n => wrap
                                .child(depth_baseline(atom_depth(n, self)))
                                .child(el)
                                .into_any_element(),
                        });
                    }
                }
            }
            lines.push(line);
            for l in lines {
                let mut row = self.extent.listen(div()).flex();
                row.style().align_items = Some(AlignItems::Baseline);
                // The line's strut: a line holding only inline blocks (or
                // nothing) is still at least the block's line tall.
                let mut row = row.child(
                    div()
                        .flex()
                        .flex_none()
                        .w(px(0.))
                        .h(px(strut.line_height))
                        .child(row_baseline(strut.above)),
                );
                row = if p.text.nowrap {
                    row.flex_nowrap()
                } else {
                    row.flex_wrap()
                };
                row.style().justify_content = Some(match p.text.align {
                    CssAlign::Center => JustifyContent::Center,
                    CssAlign::Right => JustifyContent::FlexEnd,
                    _ => JustifyContent::FlexStart,
                });
                items.push(row.children(l).into_any_element());
            }
            base.flex().flex_col().children(items)
        };
        match group {
            Some(g) if !nested => g.wrap(el.into_any_element()).into_any_element(),
            _ => el.into_any_element(),
        }
    }
}

/// A zero-size first item of a flex row whose baseline is `above` px below
/// the row's content top (taffy takes a row's first baseline from its first
/// item; an empty box's is its top).
fn row_baseline(above: f32) -> Div {
    let mut el = div().flex_none().w(px(0.)).h(px(0.)).mt(px(above));
    el.style().align_self = Some(AlignSelf::FlexStart);
    el
}

/// [`row_baseline`] `depth` px above the row's bottom (where an inline
/// block's baseline is, from its bottom margin edge).
fn depth_baseline(depth: f32) -> Div {
    let mut el = div().flex_none().w(px(0.)).h(px(0.)).mb(px(depth));
    el.style().align_self = Some(AlignSelf::FlexEnd);
    el
}

/// A zero-width first item of a flex column whose baseline is `above` px
/// down: `above` tall and clipped (taffy gives a clipped box its height as
/// its baseline), a negative margin taking that height back.
fn column_baseline(above: f32) -> Div {
    div()
        .flex_none()
        .w(px(0.))
        .h(px(above))
        .mb(px(-above))
        .overflow_hidden()
}

/// A paragraph's lines (split at its breaks) as their runs.
fn para_lines(p: &Para) -> Vec<Vec<&Run>> {
    let mut lines = vec![Vec::new()];
    for i in &p.items {
        match i {
            Inline::Run(r) => {
                if let Some(l) = lines.last_mut() {
                    l.push(r);
                }
            }
            Inline::Break => lines.push(Vec::new()),
            Inline::Atom(_) => {}
        }
    }
    lines
}

/// A simple paragraph's flat text (`\n` at `<br>`), matching `TextRun`s, and
/// clickable link ranges.
struct SimplePara {
    text: String,
    runs: Vec<TextRun>,
    links: Vec<(Range<usize>, String)>,
}

fn simple_para_parts(p: &Para) -> SimplePara {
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
    SimplePara { text, runs, links }
}

/// The part of `runs` (covering a paragraph's flat text) inside `range`.
fn slice_runs(runs: &[TextRun], range: Range<usize>) -> Vec<TextRun> {
    let mut out = Vec::new();
    let mut at = 0;
    for run in runs {
        let (start, end) = (at, at + run.len);
        at = end;
        let (s, e) = (start.max(range.start), end.min(range.end));
        if s < e {
            out.push(TextRun {
                len: e - s,
                ..run.clone()
            });
        }
    }
    out
}

/// An `InteractiveText` that opens the clicked link range's URL.
fn interactive_text(
    id: usize,
    styled: StyledText,
    ranges: Vec<Range<usize>>,
    urls: Vec<String>,
) -> InteractiveText {
    let text_el = InteractiveText::new(("ask-preview-text", id), styled);
    if ranges.is_empty() {
        text_el
    } else {
        text_el.on_click(ranges, move |ix, _, cx| {
            if let Some(url) = urls.get(ix) {
                open(url, cx);
            }
        })
    }
}

/// The links overlapping `range`, rebased to `0..range.len()`.
fn slice_links(
    links: &[(Range<usize>, String)],
    range: Range<usize>,
) -> (Vec<Range<usize>>, Vec<String>) {
    let mut ranges = Vec::new();
    let mut urls = Vec::new();
    for (r, url) in links {
        let s = r.start.max(range.start);
        let e = r.end.min(range.end);
        if s < e {
            ranges.push((s - range.start)..(e - range.start));
            urls.push(url.clone());
        }
    }
    (ranges, urls)
}

/// The definite content-box width of `b` (CSS px) when it can be determined
/// without the viewport width, else `None`.
fn box_content_width(b: &BoxNode, parent_content: Option<f32>) -> Option<f32> {
    let st = &b.style;
    if b.flex_item && (st.shrink > 0.0 || st.grow > 0.0) {
        return None;
    }
    let resolve_px = |p: Px| -> Option<f32> {
        match p {
            Px::Px(v) => Some(v),
            Px::Pct(pct) => parent_content.map(|pw| pw * pct / 100.0),
        }
    };
    let resolve_size = |s: PxSize| -> Option<f32> {
        match s {
            PxSize::Px(v) => Some(v),
            PxSize::Pct(pct) => parent_content.map(|pw| pw * pct / 100.0),
            PxSize::Auto => None,
        }
    };
    let mut outer = match st.width {
        PxSize::Px(v) => v,
        PxSize::Pct(pct) => parent_content? * pct / 100.0,
        PxSize::Auto => {
            if b.flex_item || st.display != Display::Block {
                return None;
            }
            let pw = parent_content?;
            let ml = resolve_size(st.margin[3])?;
            let mr = resolve_size(st.margin[1])?;
            (pw - ml - mr).max(0.0)
        }
    };
    if let Some(max) = st.max_width {
        outer = outer.min(resolve_px(max)?);
    }
    if st.min_width != PxSize::Auto {
        outer = outer.max(resolve_size(st.min_width)?);
    }
    let pad_h = resolve_px(st.padding[1])? + resolve_px(st.padding[3])?;
    let border_h = st.border_width[1] + st.border_width[3];
    Some((outer - pad_h - border_h).max(0.0))
}

/// Pre-wraps simple paragraphs in definite-width boxes in `BoxNode::walk`
/// pre-order (one entry per `Node::Para`, U08v).
fn collect_wrapped(
    nodes: &[Node],
    parent_content: Option<f32>,
    window: &Window,
    out: &mut Vec<Option<Vec<VisualLine>>>,
) {
    for n in nodes {
        collect_wrapped_node(n, parent_content, window, out);
    }
}

fn collect_wrapped_node(
    n: &Node,
    parent_content: Option<f32>,
    window: &Window,
    out: &mut Vec<Option<Vec<VisualLine>>>,
) {
    match n {
        Node::Box(b) => {
            let child_width = if b.style.display.is_flex()
                && matches!(b.style.direction, Direction::Row | Direction::RowReverse)
            {
                None
            } else {
                box_content_width(b, parent_content)
            };
            collect_wrapped(&b.children, child_width, window, out);
        }
        Node::Table(t) => {
            for r in &t.rows {
                for c in &r.cells {
                    collect_wrapped(&c.cell.children, None, window, out);
                }
            }
        }
        Node::Para(p) => {
            let entry = if is_simple(p) && !p.text.nowrap {
                parent_content.and_then(|w| pre_wrap_para(p, w, window))
            } else {
                None
            };
            out.push(entry);
            for i in &p.items {
                if let Inline::Atom(a) = i {
                    collect_wrapped_node(a, None, window, out);
                }
            }
        }
        Node::Svg(_) | Node::Image(_) => {}
    }
}

/// Splits a simple paragraph into visual lines at `wrap` px with hanging
/// trailing spaces (CSS Text 3 §4.1.3). Returns `None` when GPUI's own
/// wrapper produces the same breaks (no line's trailing space pushes its
/// full advance past `wrap`).
fn pre_wrap_para(p: &Para, wrap: f32, window: &Window) -> Option<Vec<VisualLine>> {
    let SimplePara { text, runs, .. } = simple_para_parts(p);
    if text.is_empty() {
        return None;
    }
    let font_size = para_sizes(p).first().copied().unwrap_or(p.text.font_size);
    let ts = window.text_system();
    let mut lines = Vec::new();
    let mut any_hanging = false;
    let mut at = 0;
    for hard in text.split('\n') {
        let hard_range = at..at + hard.len();
        let after_hard = at > 0;
        at = hard_range.end + 1;
        if hard.is_empty() {
            lines.push(VisualLine {
                range: hard_range,
                nowrap: true,
                after_break: after_hard,
            });
            continue;
        }
        let hard_runs = slice_runs(&runs, hard_range.clone());
        let whole = ts.shape_line(
            SharedString::from(hard.to_owned()),
            px(font_size),
            &hard_runs,
            None,
        );
        let visual = wrap_line_hanging(hard, wrap, |i| f32::from(whole.x_for_index(i)));
        for (idx, (r, nowrap, hanging)) in visual.into_iter().enumerate() {
            any_hanging |= hanging;
            lines.push(VisualLine {
                range: hard_range.start + r.start..hard_range.start + r.end,
                nowrap,
                after_break: idx == 0 && after_hard,
            });
        }
    }
    any_hanging.then_some(lines)
}

/// Breaks one hard line `text` at `wrap` px using Chromium's break rules with
/// trailing spaces hanging (not counted against `wrap`). Each entry is
/// `(byte_range, ink_fits, trailing_space_hangs)`.
fn wrap_line_hanging(
    text: &str,
    wrap: f32,
    x: impl Fn(usize) -> f32,
) -> Vec<(Range<usize>, bool, bool)> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut fits: Option<usize> = None;
    let ink_end = |from: usize, to: usize| -> usize {
        from + text[from..to].trim_end_matches([' ', '\t']).len()
    };
    let ink_width = |from: usize, to: usize| x(ink_end(from, to)) - x(from);
    let push = |out: &mut Vec<(Range<usize>, bool, bool)>, from: usize, to: usize, nowrap: bool| {
        let hanging = nowrap && (x(to) - x(from)) > wrap;
        out.push((from..to, nowrap, hanging));
    };
    for b in claudius_gpui_theme::clamp::break_opportunities(text) {
        if ink_width(start, b) <= wrap {
            fits = Some(b);
            continue;
        }
        if let Some(end) = fits.take() {
            push(&mut out, start, end, true);
            start = end;
        }
        if ink_width(start, b) > wrap {
            push(&mut out, start, b, false);
            start = b;
        } else {
            fits = Some(b);
        }
    }
    if start < text.len() || out.is_empty() {
        let nowrap = ink_width(start, text.len()) <= wrap;
        push(&mut out, start, text.len(), nowrap);
    }
    out
}

/// The text selection participants [`HtmlPreview::element`] draws: each
/// paragraph not inside another's inline block, each table row.
fn paragraphs(nodes: &[Node]) -> usize {
    nodes
        .iter()
        .map(|n| match n {
            Node::Para(_) => 1,
            Node::Box(b) => paragraphs(&b.children),
            // A participant per row.
            Node::Table(t) => t.rows.len(),
            Node::Svg(_) | Node::Image(_) => 0,
        })
        .sum()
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

/// Where Chromium paints a symbol marker (`RelativeSymbolMarkerRect`, in
/// whole px of the font's rounded ascent): `x` from the content box's left
/// edge, `y` from the baseline, its side, and the half-pixel a circle's
/// 1 px stroke spills over the rect (its shape grows by it, see
/// [`symbol_shape`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SymbolRect {
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub inset: f32,
}

/// [`SymbolRect`] for a font of ascent `ascent` (px, rounded as Chromium's
/// `SimpleFontData` rounds it): the marker box starts `ascent·2/3 + 8` px
/// left of the content (`kCMarkerPaddingPx` 7, plus 1), the bullet 1 px into
/// it, `(ascent·2/3 + 1) / 2` px square, `3·(ascent - ascent·2/3) / 2` px
/// below the text's top (integer division throughout, as Chromium's).
pub fn symbol_rect(ascent: f32, sym: Symbol) -> SymbolRect {
    let a = ascent.round() as i32;
    let offset = a * 2 / 3;
    let size = (offset + 1) / 2;
    let y = 3 * (a - offset) / 2;
    let inset = if sym == Symbol::Circle { -0.5 } else { 0.0 };
    SymbolRect {
        x: (-(offset + 8) + 1) as f32 + inset,
        y: (y - a) as f32,
        size: size as f32 - 2.0 * inset,
        inset,
    }
}

/// The shape of a symbol marker in `paint`, `size` px square: a filled
/// disc, a 1 px circle, a filled square.
fn symbol_shape(sym: Symbol, paint: Hsla, size: f32) -> Div {
    let el = div().flex_none().size(px(size));
    match sym {
        Symbol::Disc => el.rounded_full().bg(paint),
        Symbol::Circle => el.rounded_full().border_1().border_color(paint),
        Symbol::Square => el.bg(paint),
    }
}

/// A counter marker's text in the item's font (tabular, see
/// [`text_run`]).
fn marker_text(m: &Marker) -> StyledText {
    let run = text_run(
        &Run {
            text: m.text.clone(),
            style: m.style.clone(),
        },
        m.text.len(),
    );
    StyledText::new(SharedString::from(m.text.clone())).with_runs(vec![run])
}

/// OpenType tabular figures (`tnum`).
fn tabular() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".into(), 1)]))
}

fn plain_run_of(spec: FontSpec) -> TextRun {
    TextRun {
        len: 0,
        font: font(spec.mono, spec.weight, spec.italic),
        color: color([0, 0, 0, 255]),
        background_color: None,
        underline: None,
        strikethrough: None,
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

/// The face a run draws in: Geist or Geist Mono, slanted as Chromium's
/// synthetic oblique where italic (U08l, [`crate::oblique`]; upright if
/// the slanted faces couldn't be made).
fn font(mono: bool, weight: f32, italic: bool) -> Font {
    let oblique = italic && crate::oblique::faces().is_some();
    Font {
        family: match (mono, oblique) {
            (false, false) => claudius_gpui_theme::fonts::SANS,
            (true, false) => claudius_gpui_theme::fonts::MONO,
            (false, true) => crate::oblique::SANS,
            (true, true) => crate::oblique::MONO,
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

pub(super) fn text_run(r: &Run, len: usize) -> TextRun {
    let s = &r.style;
    let c = color(s.color);
    let mut font = font(s.mono, s.weight, s.italic);
    if s.tabular {
        font.features = tabular();
    }
    TextRun {
        len,
        font,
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
        claudius_context_menu::open_external(&url, cx);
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

/// GPUI style fallback only. The paint canvases resolve both axes at layout.
/// A corner radius in px: a percent is of the box's px width when known,
/// else a pill (gpui clamps the radius to the box).
fn corner_px(st: &Computed, r: Px) -> f32 {
    match r {
        Px::Px(v) => v,
        Px::Pct(p) => match st.width {
            PxSize::Px(w) => w * p / 100.0,
            _ if p >= 50.0 => 9_999.0,
            _ => 0.0,
        },
    }
}

/// Keep percentages until layout, including for auto-sized flex children.
#[derive(Clone, Copy)]
struct BoxRadii {
    x: [Px; 4],
    y: [Px; 4],
}

impl BoxRadii {
    fn new(st: &Computed) -> Self {
        Self {
            x: st.radius,
            y: st.radius_y,
        }
    }

    // GPUI quads can draw uniform circular px corners directly.
    fn needs_path(self) -> bool {
        !matches!(self.x[0], Px::Px(_)) || self.x != [self.x[0]; 4] || self.x != self.y
    }

    fn resolve(self, [w, h]: [f32; 2]) -> [[f32; 2]; 4] {
        let axis = |r, len| match r {
            Px::Px(v) => v,
            Px::Pct(p) => len * (p / 100.),
        };
        std::array::from_fn(|i| [axis(self.x[i], w), axis(self.y[i], h)])
    }
}

fn paint_background(
    radii: BoxRadii,
    color: Hsla,
    bounds: gpui_kit::Bounds<gpui_kit::Pixels>,
    window: &mut Window,
) {
    let size = [bounds.size.width.into(), bounds.size.height.into()];
    let shape = crate::preview_border::background(size, radii.resolve(size));
    paint_marks(
        None,
        &[Mark {
            side: TOP,
            color,
            shape,
        }],
        bounds.origin,
        window,
    );
}

fn background_canvas(st: &Computed) -> Option<AnyElement> {
    let radii = BoxRadii::new(st);
    if !radii.needs_path() {
        return None;
    }
    let bg = color(st.background?);
    let [t, r, b, l] = st.border_width;
    Some(
        gpui_kit::canvas(
            |_, _, _| {},
            move |bounds, (), window, _| {
                paint_background(radii, bg, bounds, window);
            },
        )
        .absolute()
        .top(px(-t))
        .right(px(-r))
        .bottom(px(-b))
        .left(px(-l))
        .into_any_element(),
    )
}

/// Whether `st`'s border is drawn by [`border_canvas`] rather than by
/// GPUI (U08k): its drawn sides differ in line or colour, or they are
/// dotted or dashed (U08k1: GPUI's dash pattern isn't Chromium's), double
/// or 3-D (U08k3), or the corners need a path (U08k7a).
pub(crate) fn painted_border(st: &Computed) -> bool {
    st.border_width.iter().any(|w| *w > 0.0)
        && (BoxRadii::new(st).needs_path()
            || !matches!(st.uniform_border(), Some((Line::Solid, _))))
}

/// `st`'s sides with their colours resolved (`None`: the page's border).
fn border_sides(st: &Computed, page_border: Hsla) -> [Side<Hsla>; 4] {
    std::array::from_fn(|i| {
        let c = st.border_colors[i].map(color).unwrap_or(page_border);
        Side {
            width: st.border_width[i],
            line: st.border_lines[i],
            color: c,
            alpha: c.a,
        }
    })
}

/// The border of a box whose sides differ or that isn't solid (U08k, U08k1,
/// U08k3), drawn
/// as Chromium draws it ([`crate::preview_border`]): an absolutely placed
/// layer over the box's border box (absolute children start at the
/// padding box, so its insets are the border widths), painted after the
/// box's children as GPUI paints its own border. `None` when GPUI's border
/// draws it ([`painted_border`]).
fn border_canvas(st: &Computed, page_border: Hsla, name: String) -> Option<AnyElement> {
    if !painted_border(st) {
        return None;
    }
    let sides = border_sides(st, page_border);
    let radii = BoxRadii::new(st);
    let w = st.border_width;
    Some(
        div()
            .absolute()
            .top(px(-w[0]))
            .right(px(-w[1]))
            .bottom(px(-w[2]))
            .left(px(-w[3]))
            .debug_selector(move || name)
            .child(border_marks(sides, radii))
            .into_any_element(),
    )
}

/// A canvas filling its parent that paints the border of `sides` and
/// `radii` at its size (a rounded dotted or dashed one measured at the
/// window's scale, as Skia measures it at the canvas's: U08k2).
fn border_marks(sides: [Side<Hsla>; 4], radii: BoxRadii) -> impl IntoElement {
    gpui_kit::canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let size = [f32::from(bounds.size.width), f32::from(bounds.size.height)];
            let b = BoxBorder {
                size,
                sides,
                radii: radii.resolve(size),
            };
            paint_marks(
                Some(&b),
                &marks_at(&b, window.scale_factor()),
                bounds.origin,
                window,
            );
        },
    )
    .size_full()
}

/// Each table cell's border box as last laid out (window px), in row
/// order (U08k8).
type CellBoxes = Rc<RefCell<Vec<Option<gpui_kit::Bounds<gpui_kit::Pixels>>>>>;

/// One measured box in window px (filled during prepaint, read when the
/// table's collapsed borders layer paints: U08k16).
type BoxSlot = Rc<RefCell<Option<gpui_kit::Bounds<gpui_kit::Pixels>>>>;

/// A descendant block-level box's border delegated to its table's collapsed
/// borders layer (U08k16).
enum BlockBorder {
    None,
    /// Uniform solid border: painted as a GPUI quad with `radii`.
    Solid {
        widths: [f32; 4],
        color: Hsla,
    },
    /// Per-side or styled border: painted with [`marks_at`].
    Marks([Side<Hsla>; 4]),
}

/// One descendant block-level box inside a table cell whose background
/// and/or border paints in the table's layer before the collapsed edges
/// (`kDescendantBlockBackgroundsOnly`, U08k16).
struct CellBlock {
    bounds: BoxSlot,
    clips: Vec<BoxSlot>,
    background: Option<Hsla>,
    border: BlockBorder,
    radii: BoxRadii,
}

/// Insets a border box `b` by border widths `[top, right, bottom, left]` to
/// obtain its padding box (for `overflow: hidden` clipping, U08k16).
fn inset_bounds(
    b: gpui_kit::Bounds<gpui_kit::Pixels>,
    w: [f32; 4],
) -> gpui_kit::Bounds<gpui_kit::Pixels> {
    let left = px(w[3]);
    let top = px(w[0]);
    let width = (b.size.width - px(w[1] + w[3])).max(px(0.));
    let height = (b.size.height - px(w[0] + w[2])).max(px(0.));
    gpui_kit::Bounds {
        origin: gpui_kit::point(b.origin.x + left, b.origin.y + top),
        size: gpui_kit::size(width, height),
    }
}

/// Paints a delegated descendant block-level box's background and border
/// before the table's collapsed edges (U08k16).
fn paint_cell_block(
    block: &CellBlock,
    bounds: gpui_kit::Bounds<gpui_kit::Pixels>,
    scale: f32,
    window: &mut Window,
) {
    let corner_radii = gpui_kit::Corners::all(px(block
        .radii
        .resolve([bounds.size.width.into(), bounds.size.height.into()])[0][0]));
    if let Some(bg) = block.background
        && bg.a > 0.0
    {
        if block.radii.needs_path() {
            paint_background(block.radii, bg, bounds, window);
        } else {
            let mut transparent_border = bg;
            transparent_border.a = 0.0;
            window.paint_quad(gpui_kit::quad(
                bounds,
                corner_radii,
                bg,
                gpui_kit::Edges::default(),
                transparent_border,
                gpui_kit::BorderStyle::Solid,
            ));
        }
    }
    match &block.border {
        BlockBorder::None => {}
        BlockBorder::Solid { widths, color } if color.a > 0.0 => {
            let mut transparent_bg = *color;
            transparent_bg.a = 0.0;
            let border_widths = gpui_kit::Edges {
                top: px(widths[0]),
                right: px(widths[1]),
                bottom: px(widths[2]),
                left: px(widths[3]),
            };
            window.paint_quad(gpui_kit::quad(
                bounds,
                corner_radii,
                transparent_bg,
                border_widths,
                *color,
                gpui_kit::BorderStyle::Solid,
            ));
        }
        BlockBorder::Solid { .. } => {}
        BlockBorder::Marks(sides) => {
            let size = [f32::from(bounds.size.width), f32::from(bounds.size.height)];
            let b = BoxBorder {
                size,
                sides: *sides,
                radii: block.radii.resolve(size),
            };
            paint_marks(Some(&b), &marks_at(&b, scale), bounds.origin, window);
        }
    }
}

/// A table's collapsed borders (U08k8): one layer under its rows that
/// paints the cells' backgrounds (each over its border box: [`snapped`]),
/// then descendant block-level boxes' backgrounds and borders in tree order
/// (`kDescendantBlockBackgroundsOnly`, U08k16),
/// then every edge as Chromium does (`TablePainter::PaintCollapsedBorders`,
/// `table_painters.cc`:518), edge by edge in its order
/// ([`CollapsedBorders::painted`]), each a side drawn on its own
/// ([`marks_at`]: Blink's `DrawBoxSide` draws a row line's edge as a top
/// side, a column line's as a left one), centred on its grid line
/// ([`grid_lines`]: the cells' boxes meet there, each holding its half of
/// the line, U08k12). The cells' content paints over it: Chromium paints
/// the collapsed borders after the descendants' backgrounds and before
/// their foreground (`box_fragment_painter.cc`:873, U08k14). The layer
/// covers the table's border box (`rim`: the table's own border widths).
fn collapsed_borders(
    t: &TableNode,
    layout: &TableLayout,
    boxes: CellBoxes,
    cell_blocks: Vec<CellBlock>,
    page_border: Hsla,
    n: usize,
    rim: [f32; 4],
) -> AnyElement {
    let borders: Arc<CollapsedBorders> = t.borders.clone();
    let cells: Vec<(usize, usize, usize)> = t
        .rows
        .iter()
        .enumerate()
        .flat_map(|(r, row)| row.cells.iter().map(move |c| (r, c.col, c.colspan)))
        .collect();
    // Each cell's background (the row's or group's under one without its
    // own), through the cell's own opacity: the cell draws everything else.
    let fills: Vec<Option<Hsla>> = t
        .rows
        .iter()
        .flat_map(|row| row.cells.iter())
        .map(|c| {
            let st = &c.cell.style;
            st.background.map(|bg| {
                let mut f = color(bg);
                f.a *= st.opacity;
                f
            })
        })
        .collect();
    let widths: Vec<f32> = layout.cols.iter().map(|c| c.max).collect();
    let layer = gpui_kit::canvas(
        |_, _, _| {},
        move |_, (), window, _| {
            let boxes = boxes.borrow();
            for (b, f) in boxes.iter().zip(&fills) {
                if let (Some(b), Some(f)) = (b, f) {
                    window.paint_quad(gpui_kit::fill(snapped(*b), *f));
                }
            }
            let scale = window.scale_factor();
            for block in &cell_blocks {
                let Some(bounds) = *block.bounds.borrow() else {
                    continue;
                };
                let mut clip: Option<gpui_kit::Bounds<gpui_kit::Pixels>> = None;
                for slot in &block.clips {
                    if let Some(b) = *slot.borrow() {
                        clip = Some(match clip {
                            Some(prev) => prev.intersect(&b),
                            None => b,
                        });
                    }
                }
                window.with_content_mask(
                    clip.map(|bounds| gpui_kit::ContentMask { bounds }),
                    |window| paint_cell_block(block, bounds, scale, window),
                );
            }
            let lines = grid_lines(&cells, &boxes, borders.rows, &widths);
            let Some((xs, ys)) = lines else { return };
            for e in &borders.painted {
                let Some([x0, y0, x1, y1]) = edge_rect(e, &xs, &ys) else {
                    continue;
                };
                let paint = e.color.map(color).unwrap_or(page_border);
                let none = Side {
                    width: 0.0,
                    line: Line::None,
                    color: paint,
                    alpha: paint.a,
                };
                let mut sides = [none; 4];
                let (side, thickness) = if e.horizontal {
                    (TOP, y1 - y0)
                } else {
                    (LEFT, x1 - x0)
                };
                sides[side] = Side {
                    width: thickness,
                    line: e.style,
                    ..none
                };
                let b = BoxBorder {
                    size: [x1 - x0, y1 - y0],
                    sides,
                    radii: [[0.0; 2]; 4],
                };
                let origin = gpui_kit::point(px(x0), px(y0));
                paint_marks(Some(&b), &marks_at(&b, scale), origin, window);
            }
        },
    )
    .size_full();
    div()
        .absolute()
        .top(px(-rim[0]))
        .right(px(-rim[1]))
        .bottom(px(-rim[2]))
        .left(px(-rim[3]))
        .debug_selector(move || format!("ask-preview-table-{n}-borders"))
        .child(layer)
        .into_any_element()
}

/// The grid lines of a table laid out as `boxes` (each of `cells`' border
/// box: its row, first column and span), window px: the column lines
/// (`widths.len() + 1`) from the cells' left and right edges, the row
/// lines (`rows + 1`) from their tops and bottoms. A column line no cell
/// edge marks (one only spanning cells cross) is placed from the columns'
/// `widths` between its marked neighbours (U08k15): a column no cell
/// starts in is as narrow as it can be ([`measure_table`]: Blink's
/// mergeable column), so the line lies on the next one, where Chromium
/// starts the next segment of a dashed or dotted row line under a spanning
/// cell. An empty row's lines lie evenly where the rows around it put
/// them. `None` before the cells are laid out.
fn grid_lines(
    cells: &[(usize, usize, usize)],
    boxes: &[Option<gpui_kit::Bounds<gpui_kit::Pixels>>],
    rows: usize,
    widths: &[f32],
) -> Option<(Vec<f32>, Vec<f32>)> {
    let columns = widths.len();
    let mut xs: Vec<Option<f32>> = vec![None; columns + 1];
    let mut ys: Vec<Option<f32>> = vec![None; rows + 1];
    for (&(r, c, span), b) in cells.iter().zip(boxes) {
        let Some(b) = b else { continue };
        let (x0, y0) = (f32::from(b.origin.x), f32::from(b.origin.y));
        let (x1, y1) = (x0 + f32::from(b.size.width), y0 + f32::from(b.size.height));
        if let Some(x) = xs.get_mut(c) {
            x.get_or_insert(x0);
        }
        if let Some(x) = xs.get_mut((c + span).min(columns)) {
            x.get_or_insert(x1);
        }
        if let Some(y) = ys.get_mut(r) {
            y.get_or_insert(y0);
        }
        if let Some(y) = ys.get_mut(r + 1) {
            y.get_or_insert(y1);
        }
    }
    // Where an unmarked line `i` lies between marked ones `a` and `b`, as a
    // share of the way: by the columns' widths, or evenly (rows).
    let fill = |v: Vec<Option<f32>>, widths: Option<&[f32]>| -> Option<Vec<f32>> {
        let known: Vec<(usize, f32)> = v
            .iter()
            .enumerate()
            .filter_map(|(i, x)| x.map(|x| (i, x)))
            .collect();
        let (&(i0, x0), &(i1, x1)) = (known.first()?, known.last()?);
        let share = |a: usize, i: usize, b: usize| match widths {
            Some(w) => {
                let sum = |p: usize, q: usize| w.get(p..q).map_or(0.0, |s| s.iter().sum::<f32>());
                let whole = sum(a, b);
                if whole > 0.0 { sum(a, i) / whole } else { 1.0 }
            }
            None => (i - a) as f32 / (b - a) as f32,
        };
        Some(
            (0..v.len())
                .map(|i| match v[i] {
                    Some(x) => x,
                    None if i < i0 => x0,
                    None if i > i1 => x1,
                    None => {
                        let a = known
                            .iter()
                            .rev()
                            .find(|(k, _)| *k < i)
                            .copied()
                            .unwrap_or((i0, x0));
                        let b = known
                            .iter()
                            .find(|(k, _)| *k > i)
                            .copied()
                            .unwrap_or((i1, x1));
                        a.1 + (b.1 - a.1) * share(a.0, i, b.0)
                    }
                })
                .collect(),
        )
    };
    Some((fill(xs, Some(widths))?, fill(ys, None)?))
}

/// A painted edge's rectangle `[x0, y0, x1, y1]` on the grid lines `xs` /
/// `ys` (window px), centred across its own line, each side rounded to a
/// whole px as Blink's `ToPixelSnappedRect` rounds it (half up); `None`
/// when it's empty (`DrawLineForBoxSide` draws nothing). Whole CSS px, not
/// device px: Chromium's 2x shots snap collapsed edges to CSS px (a 12 px
/// row line at 79.5 paints from 74, not 73.5).
fn edge_rect(e: &PaintedEdge, xs: &[f32], ys: &[f32]) -> Option<[f32; 4]> {
    let snap = |v: f32| (v + 0.5).floor();
    let (along, across) = if e.horizontal { (xs, ys) } else { (ys, xs) };
    let from = snap(along.get(e.along)? - e.start);
    let to = snap(along.get(e.along + 1)? + e.end);
    let side = across.get(e.line)? - e.width / 2.0;
    let (a, b) = (snap(side), snap(side + e.width));
    let r = if e.horizontal {
        [from, a, to, b]
    } else {
        [a, from, b, to]
    };
    (r[2] > r[0] && r[3] > r[1]).then_some(r)
}

/// A cell's border box with each side rounded to a whole px as
/// [`edge_rect`] rounds an edge's: Chromium's 2x shots paint a cell's
/// background so, its box ending on a line's centre (a 9 px bottom line's
/// at 57.5 fills to 58, under its dashes' gaps).
fn snapped(b: gpui_kit::Bounds<gpui_kit::Pixels>) -> gpui_kit::Bounds<gpui_kit::Pixels> {
    let snap = |v: f32| (v + 0.5).floor();
    let (x0, y0) = (f32::from(b.origin.x), f32::from(b.origin.y));
    let (x1, y1) = (x0 + f32::from(b.size.width), y0 + f32::from(b.size.height));
    let (x0, y0, x1, y1) = (snap(x0), snap(y0), snap(x1), snap(y1));
    gpui_kit::Bounds {
        origin: gpui_kit::point(px(x0), px(y0)),
        size: gpui_kit::size(px(x1 - x0), px(y1 - y0)),
    }
}

/// A straight dash or square dot on a rounded border comes from a
/// four-corner fan. Only replace it when both triangles share the
/// diagonal and the other corners complete an axis-aligned rectangle.
fn rectangular_mark(tris: &[[[f32; 2]; 3]]) -> Option<[f32; 4]> {
    let [[a, b, c], [d, e, f]] = *tris else {
        return None;
    };
    if a != d || c != e {
        return None;
    }
    let near =
        |p: [f32; 2], q: [f32; 2]| (p[0] - q[0]).abs() < 0.0001 && (p[1] - q[1]).abs() < 0.0001;
    let (u, v) = ([a[0], c[1]], [c[0], a[1]]);
    ((near(b, u) && near(f, v)) || (near(b, v) && near(f, u))).then_some([
        a[0].min(c[0]),
        a[1].min(c[1]),
        a[0].max(c[0]),
        a[1].max(c[1]),
    ])
}

/// Disjoint device-pixel bands (start, end, coverage). A subpixel
/// interval inside one pixel contributes just once.
fn coverage_bands(lo: f32, hi: f32) -> impl Iterator<Item = (f32, f32, f32)> {
    let start = lo.floor();
    let end = hi.ceil();
    let first = lo.ceil().min(hi);
    [
        (start, first.ceil(), first - lo),
        (lo.ceil(), hi.floor(), 1.0),
        (hi.floor(), end, hi - hi.floor().max(first)),
    ]
    .into_iter()
    .filter(|&(a, b, alpha)| b > a && alpha > 0.0)
}

/// Area of a triangle in the unit pixel at the origin. Integrate x dy
/// around its boundary, clipping each edge to the pixel's rows and
/// clamping x to [0, 1]. The sloping portion is a trapezoid, the part
/// beyond the right edge contributes its full height.
fn pixel_area(t: [[f32; 2]; 3]) -> f32 {
    let mut sum = 0.0;
    for i in 0..3 {
        let [x, y] = t[i];
        let [u, v] = t[(i + 1) % 3];
        let a = y.clamp(0., 1.);
        let b = v.clamp(0., 1.);
        if a == b {
            continue;
        }
        let at = |row| x + (u - x) * ((row - y) / (v - y));
        let (p, q): (f32, f32) = (at(a), at(b));
        let (lo, hi) = (p.min(q), p.max(q));
        let l = lo.clamp(0., 1.);
        let h = hi.clamp(0., 1.);
        let mean = if l == h {
            l
        } else {
            ((h - l) * (h + l) * 0.5 + (hi - 1.).max(0.)) / (hi - lo)
        };
        sum += (b - a) * mean;
    }
    sum.abs()
}

/// U08k20b1/b2. Accumulate the ring tiles before blending so their shared
/// diagonals never show through translucent dashes. Bound both CPU work
/// and quad count for oversized CSS borders, falling back to the GPU path.
fn mark_pixels(
    tris: &[[[f32; 2]; 3]],
    origin: [f32; 2],
    scale: f32,
) -> Option<Vec<([f32; 2], f32)>> {
    let device = |p: [f32; 2]| [(origin[0] + p[0]) * scale, (origin[1] + p[1]) * scale];
    let mut min = [f32::INFINITY; 2];
    let mut max = [f32::NEG_INFINITY; 2];
    for p in tris.iter().flatten().copied().map(device) {
        for k in 0..2 {
            min[k] = min[k].min(p[k].floor());
            max[k] = max[k].max(p[k].ceil());
        }
    }
    let w = max[0] - min[0];
    let h = max[1] - min[1];
    if !(1.0..=1024.).contains(&(w * h)) || tris.len() > 1024 {
        return None;
    }
    // A clipped dot has many thin wedges. Count only pixels within
    // each triangle's bounds against the work limit.
    let mut budget = 32768;
    let mut coverage = vec![0f32; (w * h) as usize];
    for t in tris {
        let t = t.map(device);
        let range = |k: usize| {
            let coords = t.map(|p| p[k] - min[k]);
            let lo = coords.into_iter().fold(f32::INFINITY, f32::min);
            let hi = coords.into_iter().fold(f32::NEG_INFINITY, f32::max);
            lo.floor() as usize..hi.ceil() as usize
        };
        let xs = range(0);
        let ys = range(1);
        let cost = xs.len() * ys.len();
        if cost > budget {
            return None;
        }
        budget -= cost;
        for j in ys {
            for i in xs.clone() {
                let x = min[0] + i as f32;
                let y = min[1] + j as f32;
                coverage[j * w as usize + i] += pixel_area(t.map(|[u, v]| [u - x, v - y]));
            }
        }
    }
    let mut pixels = Vec::new();
    for (index, ink) in coverage.into_iter().enumerate() {
        if ink > 0. {
            let x = min[0] + (index % w as usize) as f32;
            let y = min[1] + (index / w as usize) as f32;
            pixels.push(([x / scale, y / scale], ink.min(1.)));
        }
    }
    Some(pixels)
}

fn paint_marks(
    border: Option<&BoxBorder<Hsla>>,
    ms: &[Mark<Hsla>],
    origin: gpui_kit::Point<gpui_kit::Pixels>,
    window: &mut Window,
) {
    let at = |p: [f32; 2]| gpui_kit::point(origin.x + px(p[0]), origin.y + px(p[1]));
    let solid = gpui_kit::point(0.0f32, 1.0f32);
    // Triangles each corner of which has its `st`.
    let paint_wedges = |wedges: &[[([f32; 2], [f32; 2]); 3]], color: Hsla, window: &mut Window| {
        let st = |p: [f32; 2]| gpui_kit::point(p[0], p[1]);
        let Some(first) = wedges.first() else { return };
        let mut path = gpui_kit::Path::new(at(first[0].0));
        for [a, b, e] in wedges {
            path.push_triangle((at(a.0), at(b.0), at(e.0)), (st(a.1), st(b.1), st(e.1)));
        }
        paint_whole(path, color, window);
    };
    let paint_pixels = |tris: &[[[f32; 2]; 3]], color: Hsla, window: &mut Window| {
        let Some(pixels) = mark_pixels(
            tris,
            [origin.x.into(), origin.y.into()],
            window.scale_factor(),
        ) else {
            return false;
        };
        let unit = px(1. / window.scale_factor());
        for ([x, y], ink) in pixels {
            let mut color = color;
            color.a *= ink;
            window.paint_quad(gpui_kit::fill(
                gpui_kit::Bounds {
                    origin: gpui_kit::point(px(x), px(y)),
                    size: gpui_kit::size(unit, unit),
                },
                color,
            ));
        }
        true
    };
    for m in ms {
        match &m.shape {
            Shape::Rect(o, s) => window.paint_quad(gpui_kit::fill(
                gpui_kit::Bounds {
                    origin: at(*o),
                    size: gpui_kit::size(px(s[0]), px(s[1])),
                },
                m.color,
            )),
            // At its exact centre, not snapped to device pixels as a quad's
            // bounds are (U08k4): wedges whose rim GPUI's path shader
            // antialiases ([`crate::preview_border::dot_wedges`]).
            Shape::Dot(c, d) => {
                let wedges =
                    crate::preview_border::dot_wedges(*c, *d, crate::preview_border::DOT_PAD);
                paint_wedges(&wedges, m.color, window);
            }
            // What a cut leaves of those wedges (U08k13).
            Shape::DotPart(wedges) => {
                if wedges.len() > 128
                    || !paint_pixels(&crate::preview_border::dot_ink(wedges), m.color, window)
                {
                    paint_wedges(wedges, m.color, window);
                }
            }
            Shape::Tris(tris) => {
                // U08k20a. A path has only four coverage samples per pixel.
                // Paint the snapped interior and fractional edge pixels
                // separately so their opacity follows the exact overlap.
                if let Some([l, t, r, b]) = rectangular_mark(tris) {
                    let scale = window.scale_factor();
                    let x = f32::from(origin.x);
                    let y = f32::from(origin.y);
                    for (left, right, w) in coverage_bands((x + l) * scale, (x + r) * scale) {
                        for (top, bottom, h) in coverage_bands((y + t) * scale, (y + b) * scale) {
                            let mut color = m.color;
                            color.a *= w * h;
                            window.paint_quad(gpui_kit::fill(
                                gpui_kit::Bounds {
                                    origin: gpui_kit::point(px(left / scale), px(top / scale)),
                                    size: gpui_kit::size(
                                        px((right - left) / scale),
                                        px((bottom - top) / scale),
                                    ),
                                },
                                color,
                            ));
                        }
                    }
                    continue;
                }
                if border.is_some() && paint_pixels(tris, m.color, window) {
                    continue;
                }
                let Some(first) = tris.first() else { continue };
                let mut path = gpui_kit::Path::new(at(first[0]));
                for t in tris {
                    path.push_triangle((at(t[0]), at(t[1]), at(t[2])), (solid, solid, solid));
                }
                paint_whole(path, m.color, window);
            }
        }
    }
}

/// Paints `path` with its bounds rounded out to the whole device pixels
/// they touch (U08k11). GPUI rasterizes a frame's paths into a texture and
/// copies each one out over its bounds (gpui-pre-apple 0.3.12
/// `metal_renderer.rs` `draw_paths_from_intermediate`: a sprite of
/// `Path::clipped_bounds`, `shaders.metal` `path_sprite_vertex`), and that
/// copy takes only the device pixels whose centres lie inside them. A
/// mark's antialiased edge pixel at its bounds, under half covered (at
/// half, by the float bits), was left behind in the texture. The pixels
/// rounding adds hold none of this path's ink and blend as transparent;
/// GPUI orders and batches paths by these bounds too, so no other path's
/// ink in them is copied twice.
fn paint_whole(mut path: gpui_kit::Path<gpui_kit::Pixels>, color: Hsla, window: &mut Window) {
    let b = path.bounds;
    let [x0, y0, x1, y1] = device_cover(
        [
            f32::from(b.origin.x),
            f32::from(b.origin.y),
            f32::from(b.origin.x + b.size.width),
            f32::from(b.origin.y + b.size.height),
        ],
        window.scale_factor(),
    );
    path.bounds = gpui_kit::Bounds::from_corners(
        gpui_kit::point(px(x0), px(y0)),
        gpui_kit::point(px(x1), px(y1)),
    );
    window.paint_path(path, color);
}

/// The box `[x0, y0, x1, y1]` (window px) rounded out to whole device
/// pixels at `scale`: every pixel a shape inside it can cover any part of.
/// Unchanged at a scale that isn't positive.
fn device_cover(b: [f32; 4], scale: f32) -> [f32; 4] {
    if scale.is_nan() || scale <= 0.0 {
        return b;
    }
    let out = |v: f32, round: fn(f32) -> f32| round(v * scale) / scale;
    [
        out(b[0], f32::floor),
        out(b[1], f32::floor),
        out(b[2], f32::ceil),
        out(b[3], f32::ceil),
    ]
}

/// A box's four border widths (top, right, bottom, left), px.
fn set_border_widths(s: &mut gpui_kit::StyleRefinement, w: [f32; 4]) {
    let bw = |v: f32| Some(AbsoluteLength::Pixels(px(v)));
    s.border_widths.top = bw(w[0]);
    s.border_widths.right = bw(w[1]);
    s.border_widths.bottom = bw(w[2]);
    s.border_widths.left = bw(w[3]);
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
            match st.uniform_border() {
                // Every drawn side solid and alike: GPUI's own border.
                Some((Line::Solid, c)) => {
                    s.border_color = Some(c.map(color).unwrap_or(page_border));
                }
                // Sides that differ, or any other line: [`border_canvas`]
                // draws them over a transparent border of the same widths
                // (U08k, U08k1, U08k3).
                _ => s.border_color = Some(gpui_kit::transparent_black()),
            }
        }
        let radius = |r: Px| -> AbsoluteLength { AbsoluteLength::Pixels(px(corner_px(st, r))) };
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

/// An image's natural size, from its header.
fn image_size(i: &ImageNode) -> Option<(f32, f32)> {
    let (w, h) = image::ImageReader::with_format(std::io::Cursor::new(&i.bytes), i.format)
        .into_dimensions()
        .ok()?;
    let (w, h) = if gpui_kit::picture_is_turned(&i.bytes) {
        (h, w)
    } else {
        (w, h)
    };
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

/// Round `v` up to a whole device pixel at `scale` device px per CSS px
/// so GPUI's `round_to_device_pixel` never shrinks a measured cell box below
/// its content (U08k17).
fn ceil_dp(v: f32, scale: f32) -> f32 {
    if !v.is_finite() || v <= 0.0 {
        return 0.0;
    }
    if scale > 0.0 {
        (v * scale).ceil() / scale
    } else {
        v.ceil()
    }
}

/// Every table's columns (U08m), in tree order, measured with the window's
/// text system at `scale` device px per px (U08k12: [`measure_table`]).
fn table_layouts(tree: &BoxNode, window: &Window, scale: f32) -> Vec<TableLayout> {
    let ts = window.text_system().clone();
    let measure = |s: &str, r: &Run| -> f32 {
        if s.is_empty() {
            return 0.0;
        }
        let run = text_run(r, s.len());
        f32::from(
            ts.shape_line(
                SharedString::from(s.to_owned()),
                px(r.style.font_size),
                &[run],
                None,
            )
            .width,
        )
    };
    let mut tables = Vec::new();
    tree.walk(&mut |n| {
        if let Node::Table(t) = n {
            tables.push(measure_table(t, &measure, scale));
        }
    });
    tables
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

    /// U08k8: a painted edge runs between its two grid lines, reaching
    /// `start` / `end` past them, its width centred across its own line
    /// (where the cells' halves of it meet, U08k12), each side snapped
    /// half up to a whole px (Blink's `ToPixelSnappedRect`); one
    /// that stops short of itself, or lies off the grid, draws nothing.
    #[test]
    fn a_painted_edge_spans_its_grid_cell_and_its_junction_reaches() {
        let e = PaintedEdge {
            horizontal: true,
            line: 1,
            along: 0,
            width: 3.0,
            style: Line::Solid,
            color: None,
            start: 4.0,
            end: -1.5,
        };
        let (xs, ys) = (vec![10.0, 50.25, 90.0], vec![5.0, 30.0]);
        // 6 .. 48.75 along, 28.5 .. 31.5 across.
        assert_eq!(edge_rect(&e, &xs, &ys), Some([6.0, 29.0, 49.0, 32.0]));
        let v = PaintedEdge {
            horizontal: false,
            line: 2,
            ..e
        };
        // 88.5 .. 91.5 across, 1 .. 28.5 along.
        assert_eq!(edge_rect(&v, &xs, &ys), Some([89.0, 1.0, 92.0, 29.0]));
        let short = PaintedEdge {
            start: -20.0,
            end: -21.0,
            ..e
        };
        assert_eq!(edge_rect(&short, &xs, &ys), None);
        assert_eq!(edge_rect(&PaintedEdge { line: 2, ..e }, &xs, &ys), None);
        assert_eq!(edge_rect(&PaintedEdge { along: 2, ..e }, &xs, &ys), None);
        // U08k12: the grid lines are where the cells' halves meet, half a
        // px off a whole one beside an odd line; a 2 px edge there snaps
        // half up, as Chromium's 2x shots do.
        let two = PaintedEdge { width: 2.0, ..e };
        assert_eq!(
            edge_rect(&two, &xs, &[5.0, 30.5]),
            Some([6.0, 30.0, 49.0, 32.0])
        );
    }

    /// U08k14: a cell's background (the borders layer paints it) fills its
    /// border box with each side snapped as an edge's is, so beside an odd
    /// line it meets the edge where Chromium's 2x shot does (`o02`: to 58,
    /// not 57.5).
    #[test]
    fn a_cell_background_snaps_as_its_edges_do() {
        let b = gpui_kit::Bounds {
            origin: gpui_kit::point(px(13.25), px(13.0)),
            size: gpui_kit::size(px(43.75), px(44.5)),
        };
        let s = snapped(b);
        let got = [s.origin.x, s.origin.y, s.size.width, s.size.height].map(f32::from);
        assert_eq!(got, [13.0, 13.0, 44.0, 45.0]);
    }

    /// U08k8: the grid lines come from the cells' border boxes; nothing
    /// before the cells are laid out. U08k15: a column line only spanning
    /// cells cross is placed from the columns' widths: a column no cell
    /// starts in has none, so its line lies on the next one (Chromium's
    /// merged column), not halfway.
    #[test]
    fn grid_lines_come_from_the_cells_boxes() {
        let b = |x: f32, y: f32, w: f32, h: f32| {
            Some(gpui_kit::Bounds {
                origin: gpui_kit::point(px(x), px(y)),
                size: gpui_kit::size(px(w), px(h)),
            })
        };
        // Row 0: one cell over the three columns; row 1: two columns, then
        // one. No cell starts in column 1.
        let cells = [(0, 0, 3), (1, 0, 2), (1, 2, 1)];
        let boxes = [
            b(10.0, 5.0, 90.0, 20.0),
            b(10.0, 25.0, 60.0, 20.0),
            b(70.0, 25.0, 30.0, 20.0),
        ];
        assert_eq!(
            grid_lines(&cells, &boxes, 2, &[60.0, 0.0, 30.0]),
            Some((vec![10.0, 70.0, 70.0, 100.0], vec![5.0, 25.0, 45.0]))
        );
        // From the widths, whatever they are.
        assert_eq!(
            grid_lines(&cells, &boxes, 2, &[20.0, 40.0, 30.0]),
            Some((vec![10.0, 30.0, 70.0, 100.0], vec![5.0, 25.0, 45.0]))
        );
        // No widths at all: on the next line too.
        assert_eq!(
            grid_lines(&cells, &boxes, 2, &[0.0, 0.0, 0.0]).map(|l| l.0),
            Some(vec![10.0, 70.0, 70.0, 100.0])
        );
        assert_eq!(
            grid_lines(&cells, &[None, None, None], 2, &[60.0, 0.0, 30.0]),
            None
        );
        // Between two empty rows a line lies evenly between the rows'
        // lines around it.
        let cells = [(0, 0, 1), (3, 0, 1)];
        let boxes = [b(10.0, 5.0, 50.0, 20.0), b(10.0, 45.0, 50.0, 20.0)];
        assert_eq!(
            grid_lines(&cells, &boxes, 4, &[50.0]).map(|l| l.1),
            Some(vec![5.0, 25.0, 35.0, 45.0, 65.0])
        );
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
        assert!((para_line_px(para) - 20.0 * 20.0 / 14.0).abs() < 1e-4);
        assert_eq!(para_sizes(para), [14.0, 20.0]);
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
            para_line_px(para),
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

    fn boxed(css: &str) -> gpui_kit::StyleRefinement {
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
    fn percentages_follow_the_measured_border_box_on_each_axis() {
        let st = computed("border:2px solid red;background:blue;border-radius:50% 4px / 25% 7px");
        let r = BoxRadii::new(&st);
        assert!(painted_border(&st));
        assert!(background_canvas(&st).is_some());
        assert_eq!(
            r.resolve([120., 40.]),
            [[60., 10.], [4., 7.], [60., 10.], [4., 7.]]
        );
        assert_eq!(r.resolve([80., 60.])[0], [40., 15.]);
        let circle = computed("border-radius:50%");
        assert_eq!(BoxRadii::new(&circle).resolve([100., 40.]), [[50., 20.]; 4]);
    }

    #[test]
    fn a_box_gets_its_sizes_spacing_border_and_paint() {
        let s = boxed(
            "width:100px; height:50%; min-width:10px; min-height:5%; max-width:200px; \
             max-height:30%; padding:1px 2px 3px 4px; margin:5px auto 7px 8px; \
             border:2px solid #ff0000; border-left-width:0; border-radius:3px 50% 1px 2px; \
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
        assert_eq!(s.border_style, None);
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

        // A border colour without a width is kept on `Computed` for child
        // tables, but does not paint a border on this box itself.
        // Sides that differ, dotted, dashed, double or 3-D: GPUI's own
        // border stays transparent (the border layer draws it, U08k, U08k1,
        // U08k3), and only alike solid sides are GPUI's.
        for css in [
            "border:2px solid #000;border-top-color:#f00",
            "border:2px dotted #000",
            "border:2px dashed #000",
            "border-top:3px dashed #f00",
            "border:3px double #000",
            "border:4px groove #000",
            "border:4px ridge #000",
            "border:4px inset #000",
            "border-left:4px outset #000",
            "border:4px solid #000;border-top-style:double",
        ] {
            let s = boxed(css);
            assert_eq!(s.border_color, Some(gpui_kit::transparent_black()), "{css}");
            assert_eq!(s.border_style, None, "{css}");
            assert!(painted_border(&computed(css)), "{css}");
        }
        for css in [
            "border:2px solid #000",
            "border-top-width:1px",
            "border:0 dashed #000",
        ] {
            assert!(!painted_border(&computed(css)), "{css}");
        }
        let color_only = boxed("border-color:#ff0000");
        assert_eq!(color_only.border_color, None);

        // A `<table>` with no border colour of its own paints its parent's
        // computed border colour rather than `page_border`, and resolves an
        // inherited `currentColor` against its own `color`.
        let page = Hsla::from(rgb(0x123456));
        let inherited = build(&sanitize(
            r#"<div style="border-color:#ff0000"><table style="border-width:1px"><tr><td>a</td></tr></table></div>"#,
        ));
        let Node::Box(parent_div) = &inherited.children[0] else {
            panic!("outer div");
        };
        let Node::Table(tbl) = &parent_div.children[0] else {
            panic!("table");
        };
        let cell_style = apply_box(div(), &tbl.rows[0].cells[0].cell.style, page)
            .style()
            .clone();
        assert_eq!(cell_style.border_color, Some(Hsla::from(rgb(0xff0000))));

        let cur = build(&sanitize(
            r#"<div style="color:#ff0000;border-color:currentColor"><table style="color:#0000ff;border-width:1px"><tr><td>a</td></tr></table></div>"#,
        ));
        let Node::Box(parent_div) = &cur.children[0] else {
            panic!("outer div");
        };
        let Node::Table(tbl) = &parent_div.children[0] else {
            panic!("table");
        };
        let cell_style = apply_box(div(), &tbl.rows[0].cells[0].cell.style, page)
            .style()
            .clone();
        assert_eq!(cell_style.border_color, Some(Hsla::from(rgb(0x0000ff))));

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
                tabular: false,
            },
        };
        let red = Hsla::from(rgb(0xff0000));
        let t = text_run(&run, 2);
        assert_eq!(t.len, 2);
        assert_eq!(t.color, red);
        assert_eq!(t.background_color, Some(Hsla::from(rgb(0x00ff00))));
        // Italic: the slanted Geist Mono (U08l).
        assert_eq!(t.font.family, SharedString::from(crate::oblique::MONO));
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
    fn an_image_sizes_from_its_header() {
        let node = |w: Option<f32>, h: Option<f32>, css: &str| ImageNode {
            format: image::ImageFormat::Png,
            bytes: Vec::new(),
            width: w,
            height: h,
            alt: String::new(),
            style: computed(css),
        };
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

    #[test]
    fn a_symbol_marker_sits_where_chromium_puts_it() {
        // Chromium's `ListMarker` (CSS Lists 3 §3.3 leaves the outside
        // position to the UA): ascent rounded, the box `ascent·2/3 + 8` px
        // left of the content, the bullet 1 px into it and
        // `(ascent·2/3 + 1) / 2` square, `3·(ascent − ascent·2/3) / 2` below
        // the text's top (integer maths); a circle a 1 px ring half a pixel
        // out.
        let r = symbol_rect(14.07, Symbol::Disc);
        assert_eq!((r.x, r.y, r.size, r.inset), (-16.0, -7.0, 5.0, 0.0));
        let r = symbol_rect(14.07, Symbol::Square);
        assert_eq!((r.x, r.y, r.size), (-16.0, -7.0, 5.0));
        let r = symbol_rect(14.07, Symbol::Circle);
        assert_eq!((r.x, r.y, r.size, r.inset), (-16.5, -7.0, 6.0, -0.5));
        let r = symbol_rect(28.14, Symbol::Disc);
        assert_eq!((r.x, r.y, r.size), (-25.0, -13.0, 9.0));
        // 14.5 rounds up (as `SimpleFontData`): ascent 15.
        let r = symbol_rect(14.5, Symbol::Disc);
        assert_eq!((r.x, r.y, r.size), (-17.0, -8.0, 5.0));
    }

    #[test]
    fn counter_digits_draw_tabular() {
        // The UA sheet's `::marker { font-variant-numeric: tabular-nums }`.
        let mut style = crate::preview_layout::RunStyle {
            color: [0, 0, 0, 255],
            font_size: 14.0,
            weight: 400.0,
            italic: false,
            mono: false,
            decoration: crate::preview_css::Decoration::default(),
            background: None,
            link: None,
            tabular: true,
        };
        let r = text_run(
            &Run {
                text: "10. ".into(),
                style: style.clone(),
            },
            4,
        );
        assert!(
            r.font
                .features
                .tag_value_list()
                .iter()
                .any(|(t, v)| t == "tnum" && *v == 1)
        );
        style.tabular = false;
        let r = text_run(
            &Run {
                text: "10. ".into(),
                style,
            },
            4,
        );
        assert!(
            !r.font
                .features
                .tag_value_list()
                .iter()
                .any(|(t, _)| t == "tnum")
        );
    }

    #[test]
    fn scale_change_recomputes_line_snapping_and_marker_geometry_without_sync() {
        let html = r#"<ol style="list-style-type:decimal; line-height:15.5px"><li>item</li></ol>
                      <ul style="list-style-type:disc; line-height:16.6px"><li>dot</li></ul>"#;
        let preview = HtmlPreview {
            raw: html.to_owned(),
            tree: build(&sanitize(html)),
            svgs: Vec::new(),
            images: Vec::new(),
            tables: Vec::new(),
            select: SelectDoc::empty(),
            metrics: Vec::new(),
            widths: Vec::new(),
            nowrap: Vec::new(),
            wrapped: Vec::new(),
            extent: ExtentProbe::default(),
            texts: RefCell::default(),
            scale: Cell::new(1.0),
            builds: 1,
        };
        let colors = Colors::of(claudius_gpui_theme::ThemeName::Light);

        let Node::Box(ol) = &preview.tree.children[0] else {
            panic!("expected <ol>");
        };
        let Node::Box(ol_li) = &ol.children[0] else {
            panic!("expected <ol> <li>");
        };
        let Node::Para(ol_para) = &ol_li.children[0] else {
            panic!("expected <ol> <li> paragraph");
        };
        let counter_marker = ol_li.marker.as_ref().expect("outside counter marker");

        let Node::Box(ul) = &preview.tree.children[1] else {
            panic!("expected <ul>");
        };
        let Node::Box(ul_li) = &ul.children[0] else {
            panic!("expected <ul> <li>");
        };
        let symbol_marker = ul_li.marker.as_ref().expect("outside symbol marker");

        // Initial render at 1x scale: 15.5 snaps to 15.0, 16.6 snaps to 17.0.
        let _ = preview.element_at_scale(&colors, 1.0);
        assert_eq!(preview.scale(), 1.0);
        assert_eq!(preview.builds(), 1);
        assert_eq!(para_first_line(ol_para, &preview).height, 15.0);
        let mut counter_1x = preview.outside_marker_div(ol_li, counter_marker);
        assert_eq!(counter_1x.style().text.line_height, Some(px(15.0).into()));
        let mut sym_1x = preview.outside_marker_div(ul_li, symbol_marker);
        assert_eq!(
            sym_1x.style().inset.top,
            Some(Length::Definite(px(8.0).into()))
        );

        // Moving to a 2x display updates snapping and marker geometry on the
        // next render without calling `sync` again: 15.5 stays 15.5, 16.6
        // snaps to 16.5 (moving the symbol marker's top from 8px to 7px).
        let _ = preview.element_at_scale(&colors, 2.0);
        assert_eq!(preview.scale(), 2.0);
        assert_eq!(preview.builds(), 1);
        assert_eq!(para_first_line(ol_para, &preview).height, 15.5);
        let mut counter_2x = preview.outside_marker_div(ol_li, counter_marker);
        assert_eq!(counter_2x.style().text.line_height, Some(px(15.5).into()));
        let mut sym_2x = preview.outside_marker_div(ul_li, symbol_marker);
        assert_eq!(
            sym_2x.style().inset.top,
            Some(Length::Definite(px(7.0).into()))
        );
    }

    #[test]
    fn wrap_line_hanging_keeps_ascii_paths_together() {
        // At five columns "go a/" would fit, but Blink keeps "a/bcd"
        // together. Its trailing space hangs on the second line.
        assert_eq!(
            wrap_line_hanging("go a/bcd now", 5.0, |i| i as f32),
            [
                (0..3, true, false),
                (3..9, true, true),
                (9..12, true, false)
            ]
        );
    }

    #[test]
    fn wrap_line_hanging_lets_trailing_spaces_hang() {
        // Monospace pen: 1 px per byte. "wraps onto" is 10 px (fits in 10),
        // while "wraps onto " is 11 px (trailing space hangs past 10).
        let text = "wraps onto lines";
        let lines = wrap_line_hanging(text, 10.0, |i| i as f32);
        let texts: Vec<(&str, bool, bool)> = lines
            .iter()
            .map(|(r, nowrap, hanging)| (&text[r.clone()], *nowrap, *hanging))
            .collect();
        assert_eq!(texts, [("wraps onto ", true, true), ("lines", true, false)]);
        // When every line fits including its space, nothing hangs.
        let loose = wrap_line_hanging(text, 12.0, |i| i as f32);
        assert!(
            loose
                .iter()
                .all(|(_, nowrap, hanging)| *nowrap && !*hanging)
        );
        // An unbreakable word wider than the wrap width is left to GPUI.
        let long = "superlongword next";
        let overflow = wrap_line_hanging(long, 5.0, |i| i as f32);
        assert_eq!(overflow[0], (0..14, false, false));
        assert_eq!(overflow[1], (14..18, true, false));
    }

    #[test]
    fn box_content_width_subtracts_padding_and_border() {
        let tree = build(&sanitize(
            r#"<p><span style="display:inline-block;padding:4px 8px;border:1px solid #000;width:90px">chip</span></p>"#,
        ));
        let Node::Box(p) = &tree.children[0] else {
            panic!()
        };
        let Node::Para(para) = &p.children[0] else {
            panic!()
        };
        let Inline::Atom(atom) = &para.items[0] else {
            panic!()
        };
        let Node::Box(span) = atom.as_ref() else {
            panic!()
        };
        assert_eq!(box_content_width(span, None), Some(72.0));
        // A flex item that can shrink doesn't have a fixed content width.
        let mut flex_child = span.clone();
        flex_child.flex_item = true;
        assert_eq!(box_content_width(&flex_child, None), None);
    }

    #[test]
    fn slice_runs_and_links_rebase_to_visual_line() {
        let base = plain_run(Computed::root().text);
        let runs = vec![
            TextRun {
                len: 6,
                ..base.clone()
            },
            TextRun { len: 10, ..base },
        ];
        let sliced = slice_runs(&runs, 4..12);
        assert_eq!(sliced.iter().map(|r| r.len).collect::<Vec<_>>(), vec![2, 6]);
        let links = vec![
            (0..5, "https://a.example".to_owned()),
            (8..15, "https://b.example".to_owned()),
        ];
        let (ranges, urls) = slice_links(&links, 4..12);
        assert_eq!(ranges, vec![0..1, 4..8]);
        assert_eq!(urls, vec!["https://a.example", "https://b.example"]);
    }

    #[test]
    fn oblique_dash_coverage_sums_tiles_before_blending() {
        let t = [[0., 0.], [1., 0.], [0., 0.75]];
        assert_eq!(pixel_area(t), 0.375);
        assert_eq!(pixel_area([t[2], t[1], t[0]]), 0.375);
        let tiles = [t, [t[1], [1., 0.75], t[2]]];
        assert_eq!(
            mark_pixels(&tiles, [0., 0.], 1.).unwrap(),
            vec![([0., 0.], 0.75)]
        );
        assert!(mark_pixels(&tiles, [0., 0.], 100.).is_none());
    }

    #[test]
    fn rectangular_marks_keep_fractional_end_coverage() {
        let bands = |a, b| coverage_bands(a, b).collect::<Vec<_>>();
        assert_eq!(bands(1.25, 1.75), [(1., 2., 0.5)]);
        assert_eq!(bands(1., 1.75), [(1., 2., 0.75)]);
        assert_eq!(
            bands(-0.25, 2.125),
            [(-1., 0., 0.25), (0., 2., 1.), (2., 3., 0.125)]
        );
        assert_eq!(bands(2., 4.), [(2., 4., 1.)]);
        let [a, b, c, d] = [[2., 3.], [2., 1.], [0., 1.], [0., 3.]];
        assert_eq!(
            rectangular_mark(&[[a, b, c], [a, c, d]]),
            Some([0., 1., 2., 3.])
        );
        assert_eq!(rectangular_mark(&[[a, b, c], [a, c, [0.5, 3.]]]), None);
    }

    /// U08k11: a path's bounds round out to the device pixels they touch,
    /// at the window's scale: no further, and never in.
    #[test]
    fn a_path_s_bounds_round_out_to_whole_device_pixels() {
        let b = [10.3, 4.74, 20.6, 9.25];
        assert_eq!(device_cover(b, 2.0), [10.0, 4.5, 21.0, 9.5]);
        assert_eq!(device_cover(b, 1.0), [10.0, 4.0, 21.0, 10.0]);
        assert_eq!(
            device_cover([10.7, 0.0, 10.8, 0.1], 2.0),
            [10.5, 0.0, 11.0, 0.5]
        );
        // Already on the grid: unchanged.
        let on = [10.5, 3.0, 20.0, 9.5];
        assert_eq!(device_cover(on, 2.0), on);
        // No scale to round at.
        for s in [0.0, -2.0, f32::NAN] {
            assert_eq!(device_cover(b, s), b);
        }
        // Any box at 1x, 1.5x, 2x and 3x: it holds the box, each side on
        // the device grid and under a device px out.
        for s in [1.0f32, 1.5, 2.0, 3.0] {
            for k in 0..200 {
                let v = |m: u32| ((k * m) % 997) as f32 * 0.37 + 0.013 * m as f32;
                let (x0, y0) = (v(7), v(13));
                let b = [x0, y0, x0 + v(17) / 3.0, y0 + v(29) / 5.0];
                let c = device_cover(b, s);
                for (side, (got, was)) in c.iter().zip(b).enumerate() {
                    let out = if side < 2 { was - got } else { got - was };
                    assert!(
                        (-1e-4..1.0 / s + 1e-4).contains(&out),
                        "{b:?} at {s}: {c:?}"
                    );
                    let d = got * s;
                    assert!((d - d.round()).abs() < 1e-3, "{b:?} at {s}: {c:?}");
                }
            }
        }
    }
}
