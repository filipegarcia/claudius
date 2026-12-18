//! The sanitized preview as the tree the native renderer draws (U08g).
//!
//! [`build`] re-parses [`crate::preview_html::sanitize`]'s output (so it
//! only ever sees what the sanitizer let through) and computes each
//! element's style ([`crate::preview_css::Computed`]). What comes out:
//!
//! - [`Node::Box`]: a block (or a flex item, or an inline block inside a
//!   line) with its box, its children laid out as blocks or as flex items.
//! - [`Node::Para`]: a run of inline content (text, `<b>`, `<a>`, a styled
//!   `<span>`, `<br>`, inline blocks), whitespace collapsed as CSS does
//!   (or kept, `white-space: pre` and a `<pre>`'s); the renderer wraps it
//!   as one paragraph.
//! - [`Node::Table`]: a `<table>`'s cells on its grid (U08m). Lists are
//!   blocks: preflight takes their bullets and indent; a `list-style` of
//!   their own gives their items a [`Marker`] (U08q).
//! - [`Node::Svg`] and [`Node::Image`]: an inline SVG (U08h) and a raster
//!   data image, blocks as preflight makes them.
//!
//! CSS block layout is drawn as a flex column; adjacent vertical margins
//! between siblings collapse (the larger wins), parent / child margins
//! don't. Inline content inside a flex container becomes anonymous items
//! (whitespace-only text is dropped), as in a browser.

use std::sync::Arc;

use html5ever::{namespace_url, ns};
use markup5ever_rcdom::{Handle, NodeData};

use crate::preview_css::{
    Computed, Decls, Decoration, Display, Line, ListType, Px, PxSize, ResolvedLineHeight, Rgba,
    Space, Text, parse_style, tag_defaults, transform_text,
};
use crate::preview_html::{MAX_DEPTH, SVG_NOTE, image_data, parse, safe_link, svg_data};
use crate::preview_svg::{self, SvgSize};

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Box(BoxNode),
    Para(Para),
    Svg(SvgNode),
    Image(ImageNode),
    Table(TableNode),
}

/// A `<table>` (U08m), as Chromium lays one out under preflight
/// (`table { border-collapse: collapse }`, cells without padding or
/// borders unless styled, `th` bold and centred): rows of cells on a grid
/// of `columns`, the borders collapsed.
#[derive(Clone, Debug, PartialEq)]
pub struct TableNode {
    /// The table's box: margins, width, background. Its border widths are
    /// the outer halves of its collapsed outer lines (U08k12; drawn by the
    /// borders layer, not as its own border), and a collapsing table has
    /// no padding or radius.
    pub style: Computed,
    pub columns: usize,
    /// In drawing order: the first `<thead>`'s rows first, the first
    /// `<tfoot>`'s last.
    pub rows: Vec<TableRow>,
    /// Its collapsed borders on its grid, and how Chromium paints them
    /// (U08k8): the view draws them over the rows, the cells' own borders
    /// only lay them out.
    pub borders: Arc<CollapsedBorders>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TableRow {
    /// In column order, with a placeholder where a cell above spans down.
    pub cells: Vec<TableCell>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TableCell {
    pub col: usize,
    pub colspan: usize,
    pub rowspan: usize,
    /// The cell (`th` / `td`): its style, with the row's (or row group's)
    /// background under it, its collapsed borders (half of each side's
    /// widest edge: U08k12), and its content.
    pub cell: BoxNode,
    /// Its CSS or `width` attribute width (px or percent).
    pub width: PxSize,
    /// Where a cell of an earlier row spans down: no content of its own.
    pub placeholder: bool,
    /// Each side's collapsed edge, its line and colour (top, right,
    /// bottom, left; half its width is the cell style's): the widest one
    /// painted along the side (the first on a tie). The edges between
    /// cells come from different boxes, so unlike a box's border they may
    /// differ; the view draws them from [`TableNode::borders`].
    pub edges: [Edge; 4],
}

/// A collapsed table border edge's line and colour (`None`: the page's
/// border colour).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edge {
    pub line: Line,
    pub color: Option<Rgba>,
}

/// One collapsed border edge on a table's grid (U08k8): what won its
/// conflicts (CSS 2.1 §17.6.2.1, as Blink's `TableBorders::MergeBorders`
/// resolves them: `table_borders.cc`), and the place of the box it came
/// from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridEdge {
    /// px; 0 for `hidden`.
    pub width: f32,
    /// Its line, as the collapsing model draws it ([`collapsed_line`]):
    /// [`Line::None`] where no box set it.
    pub line: Line,
    /// `None`: the page's border colour.
    pub color: Option<Rgba>,
    /// The order of the box that set it (Blink's `box_order`): the cells
    /// in tree order, then the rows, the row groups and the table; 0 where
    /// no box did. The lower one wins a tie for a junction.
    pub order: u32,
    /// Inside a spanning cell (Blink's `kDoNotFill`): no box fills it.
    pub inner: bool,
}

impl GridEdge {
    /// No box set it.
    pub const NONE: GridEdge = GridEdge {
        width: 0.0,
        line: Line::None,
        color: None,
        order: 0,
        inner: false,
    };

    /// Whether it draws (Blink's `CanPaint`): a width, and a line other
    /// than `none` and `hidden`.
    pub fn paints(&self) -> bool {
        self.width > 0.0 && !matches!(self.line, Line::None | Line::Hidden)
    }
}

/// A collapsed edge as Chromium paints it (U08k8; Blink's
/// `TablePainter::PaintCollapsedBorders`, `table_painters.cc`:518): whole,
/// as one side drawn on its own (`BoxBorderPainter::DrawBoxSide`, no
/// miters), centred on its grid line, from one grid line across to the
/// next, reaching into the junction at each end when it wins it and
/// stopping short of it when it doesn't.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaintedEdge {
    /// Along a row line (`true`) or a column line.
    pub horizontal: bool,
    /// Its grid line: a row line (0 is the table's top) or a column line
    /// (0 is its left).
    pub line: usize,
    /// The column (horizontal) or row (vertical) it runs beside: from grid
    /// line `along` to `along + 1`.
    pub along: usize,
    pub width: f32,
    pub style: Line,
    /// `None`: the page's border colour.
    pub color: Option<Rgba>,
    /// How far past its start and end grid lines it reaches, px: half its
    /// junction's size across it, negative where it stops short
    /// (`ComputeEdgeJoints`, `table_painters.cc`:243).
    pub start: f32,
    pub end: f32,
}

/// A table's collapsed borders (U08k8, U08k9): every edge of its grid,
/// resolved, and the edges Chromium paints, in its order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CollapsedBorders {
    pub rows: usize,
    pub columns: usize,
    /// Row line `i` over column `c` at `i * columns + c`.
    h: Vec<GridEdge>,
    /// Column line `j` beside row `r` at `r * (columns + 1) + j`.
    v: Vec<GridEdge>,
    /// Each row group's rows (first, count), in drawing order: Chromium
    /// paints a table's collapsed borders group by group.
    sections: Vec<(usize, usize)>,
    /// The painted edges, in paint order (the later over the earlier).
    pub painted: Vec<PaintedEdge>,
    /// The widest painted edge on each row line (`rows + 1`, from the
    /// top) and column line (`columns + 1`, from the left).
    pub row_lines: Vec<f32>,
    pub column_lines: Vec<f32>,
}

impl CollapsedBorders {
    fn new(rows: usize, columns: usize) -> CollapsedBorders {
        CollapsedBorders {
            rows,
            columns,
            h: vec![GridEdge::NONE; (rows + 1) * columns],
            v: vec![GridEdge::NONE; rows * (columns + 1)],
            ..Default::default()
        }
    }

    /// The edge on row line `i` over column `c` ([`GridEdge::NONE`] off
    /// the grid).
    pub fn h(&self, i: usize, c: usize) -> GridEdge {
        if i <= self.rows && c < self.columns {
            self.h[i * self.columns + c]
        } else {
            GridEdge::NONE
        }
    }

    /// The edge on column line `j` beside row `r` ([`GridEdge::NONE`] off
    /// the grid).
    pub fn v(&self, r: usize, j: usize) -> GridEdge {
        if r < self.rows && j <= self.columns {
            self.v[r * (self.columns + 1) + j]
        } else {
            GridEdge::NONE
        }
    }

    /// `h` / `v` one step back (`None` before the first).
    fn h_at(&self, i: Option<usize>, c: Option<usize>) -> GridEdge {
        i.zip(c).map_or(GridEdge::NONE, |(i, c)| self.h(i, c))
    }

    fn v_at(&self, r: Option<usize>, j: usize) -> GridEdge {
        r.map_or(GridEdge::NONE, |r| self.v(r, j))
    }

    /// `MergeBorders`: the box `st` over rows `r0 .. r0 + rs` and columns
    /// `c0 .. c0 + cs` offers its four sides to the edges around it, then
    /// (a spanning cell) closes the edges inside it.
    #[allow(clippy::too_many_arguments)]
    fn merge(
        &mut self,
        r0: usize,
        c0: usize,
        rs: usize,
        cs: usize,
        st: &Computed,
        order: u32,
        cell: bool,
    ) {
        let rs = rs.min(self.rows.saturating_sub(r0));
        let cs = cs.min(self.columns.saturating_sub(c0));
        if rs == 0 || cs == 0 {
            return;
        }
        let side = |i: usize| {
            let line = collapsed_line(st.border_lines[i]);
            (line != Line::None).then_some(GridEdge {
                width: st.border_width[i],
                line,
                color: st.border_colors[i],
                order,
                inner: false,
            })
        };
        let cols = self.columns;
        let offer = |e: &mut GridEdge, src: GridEdge| {
            if more_specific(src, *e) {
                *e = src;
            }
        };
        if let Some(src) = side(0) {
            for c in c0..c0 + cs {
                offer(&mut self.h[r0 * cols + c], src);
            }
        }
        if let Some(src) = side(2) {
            for c in c0..c0 + cs {
                offer(&mut self.h[(r0 + rs) * cols + c], src);
            }
        }
        if let Some(src) = side(3) {
            for r in r0..r0 + rs {
                offer(&mut self.v[r * (cols + 1) + c0], src);
            }
        }
        if let Some(src) = side(1) {
            for r in r0..r0 + rs {
                offer(&mut self.v[r * (cols + 1) + c0 + cs], src);
            }
        }
        // `MarkInnerBordersAsDoNotFill`.
        if cell && (rs > 1 || cs > 1) {
            for r in r0..r0 + rs {
                for j in c0 + 1..c0 + cs {
                    let e = &mut self.v[r * (cols + 1) + j];
                    e.inner |= e.order == 0;
                }
            }
            for i in r0 + 1..r0 + rs {
                for c in c0..c0 + cs {
                    let e = &mut self.h[i * cols + c];
                    e.inner |= e.order == 0;
                }
            }
        }
    }

    /// The junction at the start of row line `i`'s edge over column `c`
    /// (equally, the end of its edge over column `c - 1`, the end of
    /// column line `c`'s edge beside row `i - 1` and the start of its
    /// edge beside row `i`).
    fn junction(&self, i: usize, c: usize) -> Joint {
        joint(
            self.h_at(Some(i), c.checked_sub(1)),
            self.h(i, c),
            self.v_at(i.checked_sub(1), c),
            self.v(i, c),
        )
    }

    /// The painted edges, in paint order, and the lines' widths.
    fn finish(&mut self) {
        let (rows, cols) = (self.rows, self.columns);
        let paints = |e: GridEdge| if e.paints() { e.width } else { 0.0 };
        self.row_lines = (0..=rows)
            .map(|i| (0..cols).map(|c| paints(self.h(i, c))).fold(0.0, f32::max))
            .collect();
        self.column_lines = (0..=cols)
            .map(|j| (0..rows).map(|r| paints(self.v(r, j))).fold(0.0, f32::max))
            .collect();
        // Group by group; each group's edges row by row, the column line
        // before the row line at each column (the edge index order,
        // `table_borders.h`), its last row line too, which the next group
        // doesn't paint again (`previous_painted_row_index`).
        let mut out = Vec::new();
        let mut last: Option<usize> = None;
        for &(first, count) in &self.sections {
            for r in first..=first + count {
                for j in 0..=cols {
                    if r < first + count {
                        let e = self.v(r, j);
                        if e.paints() {
                            let (s, t) = (self.junction(r, j), self.junction(r + 1, j));
                            out.push(PaintedEdge {
                                horizontal: false,
                                line: j,
                                along: r,
                                width: e.width,
                                style: e.line,
                                color: e.color,
                                start: reach(s.hv != 1 && s.v != 1, s.height),
                                end: reach(t.hv != 1 && t.v != -1, t.height),
                            });
                        }
                    }
                    if j < cols && last != Some(r) {
                        let e = self.h(r, j);
                        if e.paints() {
                            let (s, t) = (self.junction(r, j), self.junction(r, j + 1));
                            out.push(PaintedEdge {
                                horizontal: true,
                                line: r,
                                along: j,
                                width: e.width,
                                style: e.line,
                                color: e.color,
                                start: reach(s.hv != -1 && s.h != 1, s.width),
                                end: reach(t.hv != -1 && t.h != -1, t.width),
                            });
                        }
                    }
                }
            }
            last = Some(first + count);
        }
        self.painted = out;
    }
}

/// Half a junction's size, outward when the edge wins it.
fn reach(wins: bool, size: f32) -> f32 {
    if wins { size / 2.0 } else { -size / 2.0 }
}

/// `IsSourceMoreSpecificThanEdge` (`table_borders.cc`:13): whether `src`
/// takes the edge `edge` holds. Nothing takes an edge inside a spanning
/// cell; `hidden` takes any other and keeps it (CSS 2.1 §17.6.2.1 rule
/// 1); else the wider wins, then the higher-ranked line, and a tie stays
/// with the box that came first.
fn more_specific(src: GridEdge, edge: GridEdge) -> bool {
    if edge.inner {
        return false;
    }
    if edge.order == 0 || src.line == Line::Hidden {
        return true;
    }
    if edge.line == Line::Hidden {
        return false;
    }
    if src.width != edge.width {
        return src.width > edge.width;
    }
    line_rank(src.line) > line_rank(edge.line)
}

/// `TableCollapsedEdge::CompareForPaint` (`table_painters.cc`:116): 1 when
/// `a` gets a junction before `b`, -1 when `b` does, 0 on a tie (both get
/// it). An edge that paints beats one that doesn't; then the wider, then
/// the higher-ranked line, then the box that came first.
fn paint_rank(a: GridEdge, b: GridEdge) -> i8 {
    match (a.paints(), b.paints()) {
        (false, false) => 0,
        (false, true) => -1,
        (true, false) => 1,
        (true, true) if a.width != b.width => {
            if a.width > b.width {
                1
            } else {
                -1
            }
        }
        (true, true) if a.line == b.line => match a.order.cmp(&b.order) {
            std::cmp::Ordering::Less => 1,
            std::cmp::Ordering::Greater => -1,
            std::cmp::Ordering::Equal => 0,
        },
        (true, true) => {
            if line_rank(a.line) > line_rank(b.line) {
                1
            } else {
                -1
            }
        }
    }
}

/// A junction (`ComputeEdgeJoints`, `table_painters.cc`:243): its height
/// is the width of the horizontal edge that wins it between the one
/// `before` it and the one `after` (`h`), its width that of the vertical
/// edge that wins it between the one `over` it and the one `under` (`v`);
/// `hv` sets those two winners against each other.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Joint {
    height: f32,
    width: f32,
    h: i8,
    v: i8,
    hv: i8,
}

fn joint(before: GridEdge, after: GridEdge, over: GridEdge, under: GridEdge) -> Joint {
    let h = paint_rank(before, after);
    let v = paint_rank(over, under);
    let across = if h == 1 { before } else { after };
    let down = if v == 1 { over } else { under };
    Joint {
        height: across.width,
        width: down.width,
        h,
        v,
        hv: paint_rank(across, down),
    }
}

/// The most columns a cell spans, and a table may have (as HTML's
/// `colspan` cap).
pub const MAX_COLSPAN: usize = 1000;
/// The most rows a cell spans (HTML's `rowspan` cap).
pub const MAX_ROWSPAN: usize = 65_534;
/// A table's grid (rows x columns) stops growing past this: later rows
/// are left out.
pub const MAX_TABLE_SLOTS: usize = 100_000;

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
    /// A list item's outside marker (U08q); an inside one is part of its
    /// first line instead (a run, or a [`MARKER_TAG`] atom).
    pub marker: Option<Marker>,
}

/// A list item's marker (CSS Lists 3 §2, `::marker`): the counter's text in
/// the item's font, or a symbol Chromium paints as a shape.
#[derive(Clone, Debug, PartialEq)]
pub struct Marker {
    /// What the marker reads, with its suffix (`"1. "`, `"\u{2022} "`).
    pub text: String,
    /// `disc` / `circle` / `square`: painted as a shape, not the glyph.
    pub symbol: Option<Symbol>,
    /// The item's text: the marker's font, size and colour.
    pub style: RunStyle,
    /// The item's line height.
    pub line_height: ResolvedLineHeight,
}

/// The predefined symbol markers Chromium paints as shapes (its
/// `ListMarker::RelativeSymbolMarkerRect`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Symbol {
    Disc,
    Circle,
    Square,
}

/// The tag of the atom an inside symbol marker is (U08q): an empty box the
/// renderer paints the symbol in.
pub const MARKER_TAG: &str = "::marker";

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
    /// Tabular figures: a marker's text (the UA's `::marker {
    /// font-variant-numeric: tabular-nums }`, U08q).
    pub tabular: bool,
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

/// What an image knows of its own size: a natural size in CSS px, or only
/// an aspect ratio (width / height; an SVG with a `viewBox` alone).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Natural {
    Size(f32, f32),
    Ratio(f32),
}

/// An `<img>`'s box: its width rule and aspect ratio, as Chromium sizes it
/// under Tailwind's preflight (`img { max-width: 100%; height: auto }`).
/// The `height` attribute loses to preflight's `height: auto`, so the
/// height always follows the ratio unless the image's own style sets a px
/// height (CSS beats the attributes' presentational hints). The ratio is
/// the image's own (the attributes' `aspect-ratio: auto w / h` only stands
/// in when it has none). The width: a CSS px or percent width, else the
/// `width` attribute, else a CSS px height times the ratio, else the
/// natural width; an image with only a ratio fills its line. `natural`
/// `None` (a header that didn't read) draws 16 px square, as before.
pub fn img_box(
    attr_w: Option<f32>,
    attr_h: Option<f32>,
    st: &Computed,
    natural: Option<Natural>,
) -> (SizeSpec, f32) {
    let ratio = match natural {
        Some(Natural::Size(w, h)) => w / h,
        Some(Natural::Ratio(r)) => r,
        None => match (attr_w, attr_h) {
            (Some(w), Some(h)) => w / h,
            _ => 1.0,
        },
    };
    let css_h = match st.height {
        PxSize::Px(v) => Some(v),
        _ => None,
    };
    match (st.width, css_h) {
        (PxSize::Px(w), Some(h)) => return (SizeSpec::Px(w), w / h),
        (PxSize::Px(w), None) => return (SizeSpec::Px(w), ratio),
        (PxSize::Pct(_), _) => return (SizeSpec::Fill, ratio),
        (PxSize::Auto, _) => {}
    }
    let width = match (attr_w, css_h, natural) {
        (Some(w), _, _) => SizeSpec::Px(w),
        (None, Some(h), _) => SizeSpec::Px(h * ratio),
        (None, None, Some(Natural::Size(w, _))) => SizeSpec::Px(w),
        (None, None, Some(Natural::Ratio(_))) => SizeSpec::Fill,
        (None, None, None) => SizeSpec::Px(16.0),
    };
    let ratio = match (attr_w, css_h) {
        // A px height with the attribute's width: both given.
        (Some(w), Some(h)) => w / h,
        _ => ratio,
    };
    (width, ratio)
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
        marker: None,
    }
}

/// A list item's marker text for counter value `n` (CSS Counter Styles 3
/// §6, the predefined styles; their suffix is `". "`, a symbol's `" "`):
/// `None` for `list-style-type: none`. A value outside a style's range
/// falls back to `decimal` (§3.1.6): the alphabetic styles start at 1, the
/// Roman ones cover 1..=3999.
pub fn marker_text(ty: ListType, n: i64) -> Option<String> {
    let decimal = |n: i64| format!("{n}. ");
    Some(match ty {
        ListType::None => return None,
        ListType::Disc => "\u{2022} ".into(),
        ListType::Circle => "\u{25e6} ".into(),
        ListType::Square => "\u{25aa} ".into(),
        ListType::Decimal => decimal(n),
        // `pad: 2 "0"`: the negative sign counts toward the width.
        ListType::DecimalLeadingZero => {
            if (0..10).contains(&n) {
                format!("0{n}. ")
            } else {
                decimal(n)
            }
        }
        ListType::LowerAlpha | ListType::UpperAlpha => {
            if n < 1 {
                return Some(decimal(n));
            }
            // `system: alphabetic`: bijective base 26.
            let mut v = n;
            let mut out = Vec::new();
            while v > 0 {
                v -= 1;
                out.push(b'a' + (v % 26) as u8);
                v /= 26;
            }
            out.reverse();
            let s = String::from_utf8(out).unwrap_or_default();
            if ty == ListType::UpperAlpha {
                format!("{}. ", s.to_ascii_uppercase())
            } else {
                format!("{s}. ")
            }
        }
        ListType::LowerRoman | ListType::UpperRoman => {
            if !(1..=3999).contains(&n) {
                return Some(decimal(n));
            }
            // `system: additive`.
            const ROMAN: [(i64, &str); 13] = [
                (1000, "m"),
                (900, "cm"),
                (500, "d"),
                (400, "cd"),
                (100, "c"),
                (90, "xc"),
                (50, "l"),
                (40, "xl"),
                (10, "x"),
                (9, "ix"),
                (5, "v"),
                (4, "iv"),
                (1, "i"),
            ];
            let mut v = n;
            let mut s = String::new();
            for (value, digits) in ROMAN {
                while v >= value {
                    s.push_str(digits);
                    v -= value;
                }
            }
            if ty == ListType::UpperRoman {
                s = s.to_ascii_uppercase();
            }
            format!("{s}. ")
        }
    })
}

/// The symbol a list style paints, if it's one of the shapes.
fn symbol_of(ty: ListType) -> Option<Symbol> {
    match ty {
        ListType::Disc => Some(Symbol::Disc),
        ListType::Circle => Some(Symbol::Circle),
        ListType::Square => Some(Symbol::Square),
        _ => None,
    }
}

/// HTML's "rules for parsing integers" (an `ol`'s `start`, an `li`'s
/// `value`): leading white space, a sign, digits; what follows is ignored.
/// Outside a 32-bit integer's range, `None` (as Chromium).
pub fn html_integer(s: &str) -> Option<i64> {
    let s = s.trim_start_matches([' ', '\t', '\n', '\r', '\u{c}']);
    let (neg, rest) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    // Leading zeros are just digits; a value past an i64 (failing `parse`)
    // is far out of range too.
    let v: i64 = rest[..digits].parse().ok()?;
    let v = if neg { -v } else { v };
    (i64::from(i32::MIN) <= v && v <= i64::from(i32::MAX)).then_some(v)
}

/// A list's `list-item` counter (HTML §4.4.8's ordinal values): its next
/// value and its step (`-1` in a `reversed` `ol`).
struct Counter {
    next: i64,
    step: i64,
}

impl Counter {
    /// The counter `parent` starts for its items: an `ol`'s `start` (a
    /// reversed one's default is its item count), else 1.
    fn of(parent: &Handle, items: impl FnOnce() -> i64) -> Counter {
        let ol = matches!(&parent.data, NodeData::Element { name, .. } if &*name.local == "ol");
        let reversed = ol && attr(parent, "reversed").is_some();
        let start = ol.then(|| attr(parent, "start")).flatten();
        let step = if reversed { -1 } else { 1 };
        let next = match start.as_deref().and_then(html_integer) {
            Some(v) => v,
            None if reversed => items(),
            None => 1,
        };
        Counter { next, step }
    }

    /// The next item's value (its own `value` attribute resets it).
    fn take(&mut self, value: Option<i64>) -> i64 {
        let v = value.unwrap_or(self.next);
        self.next = v.saturating_add(self.step);
        v
    }
}

/// A font, as the metrics read it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontSpec {
    pub mono: bool,
    pub weight: f32,
    pub italic: bool,
    pub size: f32,
}

impl FontSpec {
    pub fn of_run(r: &RunStyle) -> FontSpec {
        FontSpec {
            mono: r.mono,
            weight: r.weight,
            italic: r.italic,
            size: r.font_size,
        }
    }

    pub fn of_text(t: &Text) -> FontSpec {
        FontSpec {
            mono: t.mono,
            weight: t.weight,
            italic: t.italic,
            size: t.font_size,
        }
    }
}

/// What the baselines are read from (U08j): the text system's font
/// metrics and the device scale gpui snaps a text's line height to.
pub trait FontMetrics {
    /// A font's ascent and descent (px, both positive).
    fn font(&self, spec: FontSpec) -> (f32, f32);
    /// Device pixels per px.
    fn scale(&self) -> f32;
}

/// The metrics the baseline rules read.
pub type Metrics<'a> = &'a dyn FontMetrics;

/// A line height as gpui lays text out at it: snapped to the device pixel,
/// half toward zero (its `Window::pixel_snap`), so the glyphs sit where the
/// baselines say.
pub fn snap_line(v: f32, scale: f32) -> f32 {
    if scale.is_nan() || scale <= 0.0 {
        return v;
    }
    ((v * scale).abs() - 0.5).ceil().copysign(v) / scale
}

/// A line's metrics: where its top is (px below the node's border-box
/// top), its height, and its ascent and descent (the largest of its runs').
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineBox {
    pub top: f32,
    pub height: f32,
    pub ascent: f32,
    pub descent: f32,
}

impl LineBox {
    /// Where gpui draws the line's glyphs: half the leading above the
    /// ascent (its `ShapedLine::paint`).
    pub fn baseline(&self) -> f32 {
        self.top + (self.height - self.ascent - self.descent) / 2.0 + self.ascent
    }
}

/// The font sizes of a paragraph's runs.
pub fn para_sizes(p: &Para) -> Vec<f32> {
    p.items
        .iter()
        .filter_map(|i| match i {
            Inline::Run(r) => Some(r.style.font_size),
            _ => None,
        })
        .collect()
}

/// Whether the renderer draws `p` as one wrapping text (no inline blocks,
/// one font size), not as a row of words.
pub fn is_simple(p: &Para) -> bool {
    p.items.iter().all(|i| !matches!(i, Inline::Atom(_)))
        && para_sizes(p).windows(2).all(|w| w[0] == w[1])
}

/// A simple paragraph's line height: the block's, grown for larger runs.
pub fn para_line_px(p: &Para) -> f32 {
    let biggest = para_sizes(p).into_iter().fold(p.text.font_size, f32::max);
    match p.text.line_height {
        ResolvedLineHeight::Factor(f) => f * biggest,
        ResolvedLineHeight::Px(v) => v.max(biggest),
    }
}

/// `line_height` for text of `size` px (CSS: a factor scales with the
/// font, a length is inherited as is).
pub fn line_px_for(line_height: ResolvedLineHeight, size: f32) -> f32 {
    match line_height {
        ResolvedLineHeight::Factor(f) => f * size,
        ResolvedLineHeight::Px(v) => v,
    }
}

/// The first line of paragraph `p` (its top is the paragraph's): the
/// ascent / descent of the runs before its first break (or its own font's
/// when it has none). A simple paragraph's line is [`para_line_px`] tall;
/// a row of words' is the CSS line box of its words and strut, aligned on
/// their baselines (U08j).
pub fn para_first_line(p: &Para, m: Metrics) -> LineBox {
    let first: Vec<&RunStyle> = p
        .items
        .iter()
        .take_while(|i| !matches!(i, Inline::Break))
        .filter_map(|i| match i {
            Inline::Run(r) => Some(&r.style),
            _ => None,
        })
        .collect();
    let strut = m.font(FontSpec::of_text(&p.text));
    if is_simple(p) {
        let (a, d) = first
            .iter()
            .map(|r| m.font(FontSpec::of_run(r)))
            .reduce(|x, y| (x.0.max(y.0), x.1.max(y.1)))
            .unwrap_or(strut);
        return LineBox {
            top: 0.0,
            height: snap_line(para_line_px(p), m.scale()),
            ascent: a,
            descent: d,
        };
    }
    // Each inline box's half-leading around its own font (CSS 2.1
    // §10.8.1), the strut's with the block's font.
    let mut boxes = vec![inline_box(
        p.text.line_height,
        FontSpec::of_text(&p.text),
        m,
    )];
    for r in &first {
        boxes.push(inline_box(p.text.line_height, FontSpec::of_run(r), m));
    }
    let above = boxes.iter().map(|b| b.above).fold(f32::MIN, f32::max);
    let below = boxes.iter().map(|b| b.below).fold(f32::MIN, f32::max);
    // As one line box whose glyph baseline is `above` down.
    let (a, d) = (strut.0, strut.1);
    let height = above + below;
    LineBox {
        top: above - (height - a - d) / 2.0 - a,
        height,
        ascent: a,
        descent: d,
    }
}

/// The first line box under `n` (CSS 2.1 §10.8.1's first baseline), its top
/// below `n`'s border-box top; `None` when its first in-flow child has no
/// line (an image, an SVG, a table, an empty box).
pub fn first_line(n: &Node, m: Metrics) -> Option<LineBox> {
    match n {
        Node::Para(p) => Some(para_first_line(p, m)),
        Node::Box(b) => box_first_line(b, m),
        Node::Svg(_) | Node::Image(_) | Node::Table(_) => None,
    }
}

/// [`first_line`] of a box.
pub fn box_first_line(b: &BoxNode, m: Metrics) -> Option<LineBox> {
    let child = b.children.first()?;
    let mut line = first_line(child, m)?;
    let margin = match style_of(child).map(|s| s.margin[0]) {
        Some(PxSize::Px(v)) => v,
        _ => 0.0,
    };
    line.top += content_top(&b.style) + margin;
    Some(line)
}

/// One word's (or the strut's) inline box in a row of words (U08j): CSS 2.1
/// §10.8.1's half-leading around the font, at the block's line height for
/// that font size. `above` / `below`: from the baseline to the box's top /
/// bottom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InlineBox {
    pub line_height: f32,
    pub above: f32,
    pub below: f32,
}

/// [`InlineBox`] of text in `spec` under the line height `lh` (as gpui
/// snaps it).
pub fn inline_box(lh: ResolvedLineHeight, spec: FontSpec, m: Metrics) -> InlineBox {
    let (a, d) = m.font(spec);
    let line_height = snap_line(line_px_for(lh, spec.size), m.scale());
    let above = (line_height + a - d) / 2.0;
    InlineBox {
        line_height,
        above,
        below: line_height - above,
    }
}

/// How far a simple paragraph's last line's baseline is above its bottom:
/// gpui puts it half the leading above the descent.
fn simple_last_depth(p: &Para, m: Metrics) -> f32 {
    let last: Vec<&RunStyle> = last_line_runs(p);
    let (a, d) = last
        .iter()
        .map(|r| m.font(FontSpec::of_run(r)))
        .reduce(|x, y| (x.0.max(y.0), x.1.max(y.1)))
        .unwrap_or_else(|| m.font(FontSpec::of_text(&p.text)));
    let l = snap_line(para_line_px(p), m.scale());
    l - ((l - a - d) / 2.0 + a)
}

/// The runs after a paragraph's last break.
fn last_line_runs(p: &Para) -> Vec<&RunStyle> {
    let start = p
        .items
        .iter()
        .rposition(|i| matches!(i, Inline::Break))
        .map_or(0, |i| i + 1);
    p.items[start..]
        .iter()
        .filter_map(|i| match i {
            Inline::Run(r) => Some(&r.style),
            _ => None,
        })
        .collect()
}

/// How far above its bottom margin edge an inline-level box's baseline is,
/// as it sits in a line (U08j): CSS 2.1 §10.8.1, an inline-block's baseline
/// is its last line box's, or its bottom margin edge when it has none or
/// its `overflow` isn't `visible`; a replaced element's (an image, an SVG)
/// is its bottom margin edge. `0.0` for the margin edge.
pub fn atom_depth(n: &Node, m: Metrics) -> f32 {
    let margin_bottom = match style_of(n).map(|s| s.margin[2]) {
        Some(PxSize::Px(v)) => v,
        _ => 0.0,
    };
    match n {
        Node::Box(b) if !b.style.overflow_hidden => {
            last_depth(n, m).map_or(0.0, |d| d + margin_bottom)
        }
        Node::Para(p) => para_last_depth(p, m),
        _ => 0.0,
    }
}

/// How far above `n`'s border-box bottom its last baseline is; `None` when
/// its last in-flow child has no baseline, it is an empty flex container,
/// or `overflow` clips it.
pub fn last_depth(n: &Node, m: Metrics) -> Option<f32> {
    match n {
        Node::Para(p) => Some(para_last_depth(p, m)),
        Node::Box(b) => {
            if b.style.overflow_hidden {
                return None;
            }
            if b.style.display.is_flex() {
                return flex_last_depth(b, m);
            }
            let child = b.children.last()?;
            Some(last_depth(child, m)? + child_margin_bottom(child) + box_bottom_inset(&b.style))
        }
        Node::Svg(_) | Node::Image(_) | Node::Table(_) => None,
    }
}

/// CSS Flexbox §8.5: a flex container's last baseline above its border-box
/// bottom (`None` when empty or clipped by `overflow`).
fn flex_last_depth(b: &BoxNode, m: Metrics) -> Option<f32> {
    use crate::preview_css::{Align, Direction};

    if b.style.overflow_hidden || b.children.is_empty() {
        return None;
    }
    let inset = box_bottom_inset(&b.style);
    // When the chosen flex item has no baseline parallel to the container's
    // axis, CSS Flexbox §8.5 synthesizes one from its border edge (0.0).
    let item_depth = |c: &Node| last_depth(c, m).unwrap_or(0.0) + child_margin_bottom(c);
    let inner = match b.style.direction {
        Direction::Row | Direction::RowReverse => {
            // Single-line row with baseline-aligned items: shared alignment
            // baseline of those items (CSS Flexbox §8.5 step 1).
            let aligned = (!b.style.wrap)
                .then(|| {
                    b.children
                        .iter()
                        .filter(|c| {
                            style_of(c)
                                .and_then(|s| s.align_self)
                                .or(b.style.align_items)
                                == Some(Align::Baseline)
                        })
                        .map(item_depth)
                        .reduce(f32::max)
                })
                .flatten();
            aligned.unwrap_or_else(|| item_depth(b.children.last().expect("non-empty")))
        }
        Direction::Column => item_depth(b.children.last().expect("non-empty")),
        Direction::ColumnReverse => item_depth(b.children.first().expect("non-empty")),
    };
    Some(inner + inset)
}

fn child_margin_bottom(n: &Node) -> f32 {
    match style_of(n).map(|s| s.margin[2]) {
        Some(PxSize::Px(v)) => v,
        _ => 0.0,
    }
}

fn box_bottom_inset(st: &Computed) -> f32 {
    let pad = match st.padding[2] {
        Px::Px(v) => v,
        Px::Pct(_) => 0.0,
    };
    pad + st.border_width[2]
}

/// A paragraph's last line's baseline above its bottom: a simple one's from
/// its line height, a row of words' from its last line's boxes (the
/// strut's, each word's, each inline block's).
pub fn para_last_depth(p: &Para, m: Metrics) -> f32 {
    if is_simple(p) {
        return simple_last_depth(p, m);
    }
    let strut = inline_box(p.text.line_height, FontSpec::of_text(&p.text), m);
    let start = p
        .items
        .iter()
        .rposition(|i| matches!(i, Inline::Break))
        .map_or(0, |i| i + 1);
    p.items[start..]
        .iter()
        .map(|i| match i {
            Inline::Run(r) => {
                let spec = FontSpec::of_run(&r.style);
                inline_box(p.text.line_height, spec, m).below
            }
            Inline::Atom(n) => atom_depth(n, m),
            Inline::Break => 0.0,
        })
        .fold(strut.below, f32::max)
}

/// How far below its border-box top a box's content starts (its top border
/// and px padding).
pub fn content_top(st: &Computed) -> f32 {
    st.border_width[0]
        + match st.padding[0] {
            Px::Px(v) => v,
            Px::Pct(_) => 0.0,
        }
}

fn style_of(n: &Node) -> Option<&Computed> {
    match n {
        Node::Box(b) => Some(&b.style),
        Node::Table(t) => Some(&t.style),
        Node::Svg(s) => Some(&s.style),
        Node::Image(i) => Some(&i.style),
        Node::Para(_) => None,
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
    Table,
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
        // Lists are blocks: preflight's have no bullets, numbers or
        // indent (`list-style: none`, `padding: 0`), so a `<li>` is a
        // block with its own style (U08m).
        "table" => return Level::Table,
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
        tabular: false,
    }
}

/// Collects one paragraph's items, collapsing whitespace.
struct ParaBuilder {
    text: Text,
    items: Vec<Inline>,
    /// The last thing pushed ends in collapsible space (or nothing yet).
    after_space: bool,
    /// The last run ends in a collapsed space (one a line end removes).
    trailing_collapsed: bool,
    /// Characters since the last line break (preserved tabs stop at
    /// multiples of 8, CSS `tab-size: 8`).
    column: usize,
}

/// CSS's initial `tab-size`.
const TAB_SIZE: usize = 8;

impl ParaBuilder {
    fn new(text: Text) -> ParaBuilder {
        ParaBuilder {
            text,
            items: Vec::new(),
            after_space: true,
            trailing_collapsed: false,
            column: 0,
        }
    }

    fn push_text(&mut self, raw: &str, style: RunStyle, text: &Text) {
        // CSS Text 3 §4.1.1: `pre` keeps every space, tab and newline;
        // `pre-line` only the newlines.
        if text.space != Space::Collapse {
            let pre = text.space == Space::Pre;
            for (i, line) in raw.split('\n').enumerate() {
                if i > 0 {
                    self.push_break();
                }
                if pre {
                    let mut s = String::with_capacity(line.len());
                    for c in line.chars().filter(|c| *c != '\r') {
                        if c == '\t' {
                            let n = TAB_SIZE - self.column % TAB_SIZE;
                            s.extend(std::iter::repeat_n(' ', n));
                            self.column += n;
                        } else {
                            s.push(c);
                            self.column += 1;
                        }
                    }
                    self.push_collapsed(s, style.clone(), text, false);
                } else {
                    // The break before trims the spaces ending a line, the
                    // spaces starting one collapse away (§4.1.2).
                    self.push_collapsing(line, style.clone(), text);
                }
            }
            return;
        }
        self.push_collapsing(raw, style, text);
    }

    /// `raw` with its runs of white space collapsed to one space.
    fn push_collapsing(&mut self, raw: &str, style: RunStyle, text: &Text) {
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
        self.column += s.chars().count();
        self.push_collapsed(s, style, text, true);
    }

    /// Text already collapsed (`collapsible`: its spaces may still go at a
    /// line end) or preserved, appended to the last run when it styles the
    /// same.
    fn push_collapsed(&mut self, s: String, style: RunStyle, text: &Text, collapsible: bool) {
        if s.is_empty() {
            return;
        }
        if collapsible {
            self.trailing_collapsed = s.ends_with(' ');
        } else {
            // A preserved space isn't collapsible: a collapsible one after
            // it stays (§4.1.1).
            self.trailing_collapsed = false;
            self.after_space = false;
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

    /// Removes a collapsed space a line end leaves dangling (CSS Text 3
    /// §4.1.2); a preserved one stays.
    fn trim_trailing_space(&mut self) {
        if !self.trailing_collapsed {
            return;
        }
        self.trailing_collapsed = false;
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
        self.column = 0;
    }

    fn push_atom(&mut self, node: Node) {
        self.items.push(Inline::Atom(Box::new(node)));
        self.after_space = false;
        self.trailing_collapsed = false;
        self.column += 1;
    }

    /// The paragraph so far, if it holds anything; the builder starts over.
    fn take(&mut self) -> Option<Node> {
        self.trim_trailing_space();
        let mut items = std::mem::take(&mut self.items);
        self.after_space = true;
        self.column = 0;
        if items.is_empty() {
            return None;
        }
        // A line break ending the block (a `<br>`, a preserved newline)
        // opens no line of its own, as in Chromium: `a<br>` is one line,
        // `<br><br>` two; a block of one `<br>` is one empty line.
        // (A paragraph left empty draws one line, at the block's height.)
        if matches!(items.last(), Some(Inline::Break)) {
            items.pop();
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
    // The list items' numbering (U08q), started at the first one.
    let mut counter: Option<Counter> = None;
    for c in node.children.borrow().iter() {
        match &c.data {
            NodeData::Text { contents } => {
                para.push_text(&contents.borrow(), run_style(st, ctx), &st.text);
            }
            NodeData::Element { .. } => {
                let Some((tag, svg, decls)) = element(c) else {
                    continue;
                };
                let cs = st.child(&tag, &decls);
                if cs.display == Display::None {
                    continue;
                }
                let lvl = level(c, &tag, svg, &cs);
                let ordinal = (cs.list_item && !svg).then(|| {
                    let ctr =
                        counter.get_or_insert_with(|| Counter::of(node, || list_items(node, st)));
                    ctr.take(attr(c, "value").as_deref().and_then(html_integer))
                });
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
                        if let Some(n) = node_of(c, &tag, svg, cs, Level::Atom, depth, false, None)
                        {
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
                        if let Some(n) = node_of(c, &tag, svg, cs, lvl, depth, flex, ordinal) {
                            out.push(n);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// How many of `node`'s children are list items (a reversed `ol`'s first
/// value). A `display: none` child isn't one: any `display` but
/// `list-item` clears `list_item` (CSS Display 3 §2.4).
fn list_items(node: &Handle, st: &Computed) -> i64 {
    let n = node
        .children
        .borrow()
        .iter()
        .filter(|c| {
            element(c).is_some_and(|(tag, svg, d)| {
                let cs = st.child(&tag, &d);
                !svg && cs.list_item
            })
        })
        .count();
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// The marker of a list item styled `cs` whose counter is `n`: its text in
/// the item's font and colour, undecorated (CSS Lists 3 §2).
fn list_marker(cs: &Computed, n: i64) -> Option<Marker> {
    let text = marker_text(cs.text.list_type, n)?;
    let mut style = run_style(cs, &RunCtx::default());
    style.decoration = Decoration::default();
    style.tabular = true;
    Some(Marker {
        text,
        symbol: symbol_of(cs.text.list_type),
        style,
        line_height: cs.text.line_height,
    })
}

/// An inside marker (`list-style-position: inside`) as the start of the
/// item's first line: its text as a run, a symbol as a [`MARKER_TAG`] atom;
/// a line of its own when the item starts with a block (as Chromium).
fn put_inside(children: &mut Vec<Node>, m: Marker, cs: &Computed) {
    let item = match m.symbol {
        None => Inline::Run(Run {
            text: m.text.clone(),
            style: m.style.clone(),
        }),
        Some(_) => {
            let mut style =
                Computed::of(&cs.text, Decoration::default(), "span", &Decls::default());
            style.display = Display::InlineBlock;
            Inline::Atom(Box::new(Node::Box(BoxNode {
                tag: MARKER_TAG.into(),
                style,
                children: Vec::new(),
                link: None,
                flex_item: false,
                marker: Some(m),
            })))
        }
    };
    match children.first_mut() {
        Some(Node::Para(p)) => p.items.insert(0, item),
        _ => children.insert(
            0,
            Node::Para(Para {
                text: cs.text,
                items: vec![item],
            }),
        ),
    }
}

/// The node for an element laid out on its own (`ordinal`: a list item's
/// counter value).
#[allow(clippy::too_many_arguments)]
fn node_of(
    c: &Handle,
    tag: &str,
    svg: bool,
    mut cs: Computed,
    lvl: Level,
    depth: usize,
    flex_item: bool,
    ordinal: Option<i64>,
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
            let px = |n: &str| {
                attr(c, n)
                    .and_then(|v| crate::preview_css::number(v.trim().trim_end_matches("px")))
                    .filter(|v| *v > 0.0 && *v <= 100_000.0)
            };
            if let Some((format, bytes)) = image_data(&src) {
                return Some(Node::Image(ImageNode {
                    format,
                    bytes,
                    width: px("width"),
                    height: px("height"),
                    alt: attr(c, "alt").unwrap_or_default(),
                    style: cs,
                }));
            }
            return svg_image(&src, px("width"), px("height"), cs);
        }
        "table" => return Some(Node::Table(table(c, cs, depth))),
        _ => {}
    }
    if lvl == Level::Block && cs.display.is_inline_level() {
        cs.display = if cs.display == Display::InlineFlex {
            Display::Flex
        } else {
            Display::Block
        };
    }
    let mut children = if cs.display.is_flex() {
        flex_children(c, &cs, depth + 1)
    } else {
        block_children(c, &cs, depth + 1)
    };
    let link = (tag == "a")
        .then(|| attr(c, "href").and_then(|h| safe_link(&h)))
        .flatten();
    let mut marker = ordinal.and_then(|n| list_marker(&cs, n));
    if cs.text.list_inside
        && let Some(m) = marker.take()
    {
        put_inside(&mut children, m, &cs);
    }
    Some(Node::Box(BoxNode {
        tag: tag.to_owned(),
        style: cs,
        children,
        link,
        flex_item,
        marker,
    }))
}

/// An `<img>` whose source is an SVG data URL (U08o): sized by
/// [`img_box`] from its attributes, its style and the SVG's own size
/// ([`SvgSize`]), drawn as an inline SVG is (U08h), through the allowlist
/// again ([`preview_svg::standalone_image`]).
fn svg_image(src: &str, attr_w: Option<f32>, attr_h: Option<f32>, cs: Computed) -> Option<Node> {
    let markup = svg_data(src)?;
    let (_dom, root) = preview_svg::image_root(&markup)?;
    let size = SvgSize::of(
        attr(&root, "width").as_deref(),
        attr(&root, "height").as_deref(),
        attr(&root, "viewBox").as_deref(),
    );
    let (natural, own) = match size {
        SvgSize::Fixed { width, height } => (Natural::Size(width, height), Some((width, height))),
        SvgSize::FillWidth { ratio } => (Natural::Ratio(ratio), None),
    };
    let (width, ratio) = img_box(attr_w, attr_h, &cs, Some(natural));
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
    let doc = preview_svg::standalone_image(&root, logical.0, logical.1, own)?;
    Some(Node::Svg(SvgNode {
        doc,
        width,
        ratio,
        logical,
        style: cs,
    }))
}

/// A `<table>`'s rows and cells (U08m): the row groups in drawing order,
/// each cell placed on the grid as HTML's table model places it (spans
/// skip the slots taken above), the text cascading table → row group →
/// row → cell, the backgrounds layered, the borders collapsed.
fn table(node: &Handle, mut st: Computed, depth: usize) -> TableNode {
    // The row groups (the parser wraps bare rows in a `<tbody>`).
    let mut groups: Vec<(String, Handle, Computed)> = Vec::new();
    for c in node.children.borrow().iter() {
        let Some((tag, false, decls)) = element(c) else {
            continue;
        };
        if !matches!(tag.as_str(), "thead" | "tbody" | "tfoot" | "tr") {
            continue;
        }
        let gs = st.child(&tag, &decls);
        if gs.display != Display::None {
            groups.push((tag, c.clone(), gs));
        }
    }
    // Drawn first and last whatever their place in the source.
    if let Some(i) = groups.iter().position(|g| g.0 == "thead") {
        let g = groups.remove(i);
        groups.insert(0, g);
    }
    if let Some(i) = groups.iter().position(|g| g.0 == "tfoot") {
        let g = groups.remove(i);
        groups.push(g);
    }
    // Each row: its style, its group's, and its cells.
    struct Raw {
        cell: BoxNode,
        own: Computed,
        width: PxSize,
        colspan: usize,
        rowspan: usize,
    }
    let mut rows: Vec<(Computed, Computed, Vec<Raw>)> = Vec::new();
    let mut group_of: Vec<usize> = Vec::new();
    for (gi, (tag, g, gs)) in groups.iter().enumerate() {
        let trs: Vec<(Handle, Computed)> = if tag == "tr" {
            vec![(g.clone(), gs.clone())]
        } else {
            g.children
                .borrow()
                .iter()
                .filter_map(|c| {
                    let (t, svg, decls) = element(c)?;
                    let rs = gs.child(&t, &decls);
                    (!svg && t == "tr" && rs.display != Display::None).then(|| (c.clone(), rs))
                })
                .collect()
        };
        for (tr, rs) in trs {
            let mut cells = Vec::new();
            for c in tr.children.borrow().iter() {
                let Some((t, false, decls)) = element(c) else {
                    continue;
                };
                if !matches!(t.as_str(), "td" | "th") {
                    continue;
                }
                let mut cs = rs.child(&t, &decls);
                if cs.display == Display::None {
                    continue;
                }
                cs.display = Display::Block;
                let span = |n: &str, max: usize, zero: usize| -> usize {
                    attr(c, n)
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        .map_or(1, |v| if v == 0 { zero } else { v.min(max) })
                };
                let width = match cs.width {
                    PxSize::Auto => attr(c, "width")
                        .and_then(|v| {
                            let v = v.trim();
                            match v.strip_suffix('%') {
                                Some(p) => crate::preview_css::number(p.trim()).map(PxSize::Pct),
                                None => crate::preview_css::number(v.trim_end_matches("px"))
                                    .map(PxSize::Px),
                            }
                        })
                        .filter(|w| match w {
                            PxSize::Px(v) | PxSize::Pct(v) => *v > 0.0 && *v <= 100_000.0,
                            PxSize::Auto => false,
                        })
                        .unwrap_or(PxSize::Auto),
                    w => w,
                };
                let children = block_children(c, &cs, depth + 3);
                cells.push(Raw {
                    own: cs.clone(),
                    cell: BoxNode {
                        tag: t,
                        style: cs,
                        children,
                        link: None,
                        flex_item: true,
                        marker: None,
                    },
                    width,
                    colspan: span("colspan", MAX_COLSPAN, 1),
                    // `rowspan="0"`: to the end of the row group.
                    rowspan: span("rowspan", MAX_ROWSPAN, MAX_ROWSPAN),
                });
            }
            rows.push((gs.clone(), rs, cells));
            group_of.push(gi);
        }
    }
    // Place the cells: a slot taken by a cell spanning down from above is
    // skipped; a row span stops at its group's end. Each slot remembers
    // the cell owning it. Rows past MAX_TABLE_SLOTS slots
    // are left out (a hostile table can't make the grid huge).
    let mut owners: Vec<Vec<Option<(usize, usize)>>> = Vec::new();
    let mut placed: Vec<Vec<(usize, Raw)>> = Vec::new();
    let mut columns = 0;
    let total = rows.len();
    for r in 0..total {
        let group_end = (r..total)
            .take_while(|i| group_of[*i] == group_of[r])
            .count()
            + r;
        let cells = std::mem::take(&mut rows[r].2);
        if owners.len() <= r {
            owners.push(Vec::new());
        }
        placed.push(Vec::new());
        let mut col = 0;
        for mut raw in cells {
            while owners[r].get(col).copied().flatten().is_some() {
                col += 1;
            }
            if col >= MAX_COLSPAN {
                break;
            }
            raw.colspan = raw.colspan.min(MAX_COLSPAN - col);
            raw.rowspan = raw.rowspan.min(group_end - r);
            let wide = columns.max(col + raw.colspan);
            if wide * (r + raw.rowspan) > MAX_TABLE_SLOTS {
                break;
            }
            columns = wide;
            while owners.len() < r + raw.rowspan {
                owners.push(Vec::new());
            }
            let i = placed[r].len();
            for row in owners.iter_mut().skip(r).take(raw.rowspan) {
                if row.len() < col + raw.colspan {
                    row.resize(col + raw.colspan, None);
                }
                row[col..col + raw.colspan].fill(Some((r, i)));
            }
            let span = raw.colspan;
            placed[r].push((col, raw));
            col += span;
        }
        if columns * (r + 1) >= MAX_TABLE_SLOTS {
            break;
        }
    }
    let n = placed.len();
    rows.truncate(n);
    group_of.truncate(n);
    // Columns past the last one a cell starts in are dropped and the
    // spans into them cut short (U08k15): an auto-layout table counts
    // `current_column + 1` per cell (Blink's `ComputeMaxColumn`,
    // `table_layout_utils.h`:155) and trims the mergeable columns off its
    // end (`table_layout_utils.cc`:109).
    let started = placed.iter().flatten().map(|(c, _)| c + 1).max();
    columns = columns.min(started.unwrap_or(0));
    for (col, raw) in placed.iter_mut().flatten() {
        raw.colspan = raw.colspan.min(columns - *col);
    }
    // The collapsed borders on the grid (U08k8, U08k9), merged as Blink's
    // `TableBorders::ComputeTableBorders` merges them (`table_borders.cc`):
    // the cells in tree order, then the rows, the row groups and the
    // table, each edge kept by the first box nothing after it beats.
    let mut grid = CollapsedBorders::new(n, columns);
    let mut order = 0u32;
    for (r, cells) in placed.iter().enumerate() {
        for (col, raw) in cells {
            order += 1;
            grid.merge(r, *col, raw.rowspan, raw.colspan, &raw.own, order, true);
        }
    }
    for (r, (_, rs, _)) in rows.iter().enumerate() {
        order += 1;
        grid.merge(r, 0, 1, columns, rs, order, false);
    }
    let mut r = 0;
    while r < n {
        let g = group_of[r];
        let end = r + (r..n).take_while(|i| group_of[*i] == g).count();
        // A bare `<tr>` is its own group, its style the row's.
        if groups[g].0 != "tr" {
            order += 1;
            grid.merge(r, 0, end - r, columns, &rows[r].0, order, false);
        }
        grid.sections.push((r, end - r));
        r = end;
    }
    grid.merge(0, 0, n, columns, &st, order + 1, false);
    grid.finish();
    let none = Edge {
        line: Line::None,
        color: None,
    };
    // A side's widest painted edge (the first on a tie): the cell lays out
    // with half of it there (U08k12), as Blink's `GetCellBorders` gives
    // each cell box half the widest edge along each side
    // (`table_borders.cc`:335), so the halves meet on the grid lines.
    let widest = |edges: &mut dyn Iterator<Item = GridEdge>| -> (f32, Edge) {
        edges.filter(|e| e.paints()).fold((0.0, none), |best, e| {
            if e.width > best.0 {
                (
                    e.width,
                    Edge {
                        line: e.line,
                        color: e.color,
                    },
                )
            } else {
                best
            }
        })
    };
    let mut out_rows: Vec<TableRow> = (0..n).map(|_| TableRow { cells: Vec::new() }).collect();
    for r in 0..n {
        let (gs, rs, _) = &rows[r];
        for (col, raw) in &placed[r] {
            let (col, span) = (*col, raw.colspan);
            let last_row = (r + raw.rowspan).min(n) - 1;
            let sides = [
                widest(&mut (col..col + span).map(|c| grid.h(r, c))),
                widest(&mut (r..=last_row).map(|rr| grid.v(rr, col + span))),
                widest(&mut (col..col + span).map(|c| grid.h(last_row + 1, c))),
                widest(&mut (r..=last_row).map(|rr| grid.v(rr, col))),
            ];
            let lines = sides.map(|s| s.1);
            let mut cell = raw.cell.clone();
            let s = &mut cell.style;
            // Each side is its collapsed edge's: half its width lays the
            // cell out; the table's layer draws the edges
            // ([`TableNode::borders`]).
            for (k, (w, e)) in sides.iter().enumerate() {
                s.border_width[k] = *w / 2.0;
                s.border_lines[k] = e.line;
                s.border_colors[k] = e.color;
            }
            s.radius = [Px::Px(0.0); 4];
            s.radius_y = [Px::Px(0.0); 4];
            if s.background.is_none() {
                s.background = rs.background.or(gs.background);
            }
            // A placeholder in each row the cell spans down into: its
            // background and side borders, no content.
            let below = out_rows.iter_mut().enumerate();
            for (rr, row) in below.take(last_row + 1).skip(r + 1) {
                let mut ph = cell.clone();
                ph.children.clear();
                ph.style.border_width[0] = 0.0;
                if rr < last_row {
                    ph.style.border_width[2] = 0.0;
                }
                row.cells.push(TableCell {
                    col,
                    colspan: span,
                    rowspan: 1,
                    cell: ph,
                    width: raw.width,
                    placeholder: true,
                    edges: lines,
                });
            }
            if last_row > r {
                cell.style.border_width[2] = 0.0;
            }
            out_rows[r].cells.push(TableCell {
                col,
                colspan: span,
                rowspan: raw.rowspan,
                cell,
                width: raw.width,
                placeholder: false,
                edges: lines,
            });
        }
    }
    for row in &mut out_rows {
        row.cells.sort_by_key(|c| c.col);
    }
    // The table's box holds the outer halves of its outer lines, each half
    // the widest painted edge along its side (Blink's `UpdateTableBorder`:
    // `GetCellBorders` over the whole grid, U08k12); the layer draws them,
    // the table's own border colour never. A collapsing table has no
    // padding and no rounded corners.
    let half = |lines: &[f32], last: bool| {
        let w = if last { lines.last() } else { lines.first() };
        w.copied().unwrap_or(0.0) / 2.0
    };
    st.border_width = [
        half(&grid.row_lines, false),
        half(&grid.column_lines, true),
        half(&grid.row_lines, true),
        half(&grid.column_lines, false),
    ];
    st.padding = [Px::Px(0.0); 4];
    st.radius = [Px::Px(0.0); 4];
    st.radius_y = [Px::Px(0.0); 4];
    TableNode {
        style: st,
        columns,
        rows: out_rows,
        borders: Arc::new(grid),
    }
}

/// A collapsed border's style rank (CSS 2.1 §17.6.2.1: "double, solid,
/// dashed, dotted, ridge, outset, groove, and the lowest: inset"): among
/// equally wide edges the higher rank wins. A table's own edges never
/// meet `inset` / `outset` here: [`collapsed_line`] maps them first; nor
/// `hidden`, which wins or loses before any rank counts (U08k9).
pub(crate) fn line_rank(l: Line) -> u8 {
    match l {
        Line::Double => 8,
        Line::Solid => 7,
        Line::Dashed => 6,
        Line::Dotted => 5,
        Line::Ridge => 4,
        Line::Outset => 3,
        Line::Groove => 2,
        Line::Inset => 1,
        Line::None | Line::Hidden => 0,
    }
}

/// A side's line in the collapsing border model (U08k3): `inset` is drawn
/// as `ridge` and `outset` as `groove` (CSS 2.1 §17.6.3), and Chromium
/// maps them before it resolves the conflicts (its `CollapsedBorderStyle`):
/// in its shots an `inset` edge beats an `outset` or `groove` one of the
/// same width and ties a `ridge` one (the first cell's wins), where §17.6.2.1
/// alone would rank it last.
pub(crate) fn collapsed_line(l: Line) -> Line {
    match l {
        Line::Inset => Line::Ridge,
        Line::Outset => Line::Groove,
        l => l,
    }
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
        Node::Table(t) => Some(&mut t.style),
        Node::Svg(s) => Some(&mut s.style),
        Node::Image(i) => Some(&mut i.style),
        Node::Para(_) => None,
    }
}

impl Node {
    /// The text a reader sees, blocks on their own lines (for tests and
    /// accessibility checks).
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
            Node::Svg(_) => {}
            Node::Image(i) => out.push_str(&i.alt),
            // As `innerText`: a tab between cells, rows on their lines.
            Node::Table(t) => {
                let rows: Vec<String> = t
                    .rows
                    .iter()
                    .map(|r| {
                        r.cells
                            .iter()
                            .filter(|c| !c.placeholder)
                            .map(|c| c.cell.plain_text())
                            .collect::<Vec<_>>()
                            .join("\t")
                    })
                    .collect();
                out.push_str(&rows.join("\n"));
            }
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
        Node::Table(t) => {
            for r in &t.rows {
                for c in &r.cells {
                    c.cell.walk(f);
                }
            }
        }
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
    use crate::preview_css::{ROOT_TEXT, parse_style};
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
            assert_eq!(
                card.style.uniform_border(),
                Some((Line::Solid, Some([0xdd, 0xdd, 0xdd, 255])))
            );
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
        let Node::Box(span) = &row.children[2] else {
            panic!("{:?}", row.children[2])
        };
        assert_eq!(span.style.display, Display::Block);
        assert_eq!(span.tag, "span");
        assert!(span.flex_item);
        assert!(!row.flex_item);
        assert_eq!(runs(&row.children[0])[0].text, "Total:");
    }

    #[test]
    fn unstyled_spans_in_flex_container_are_distinct_flex_items() {
        // U08r: unstyled `<span>`s inside a flex container stay distinct flex
        // items (preserving gap and per-item alignment) rather than merging
        // into one anonymous flex item.
        let t = tree(
            "<div style=\"display:flex; gap:12px; align-items:center\"><span>A</span><span>B</span></div>",
        );
        let Node::Box(row) = &t.children[0] else {
            panic!("{t:?}")
        };
        assert_eq!(row.style.display, Display::Flex);
        assert_eq!(row.style.column_gap, Px::Px(12.0));
        assert_eq!(row.style.row_gap, Px::Px(12.0));
        assert_eq!(
            row.style.align_items,
            Some(crate::preview_css::Align::Center)
        );
        assert_eq!(row.children.len(), 2);
        for (child, want) in row.children.iter().zip(["A", "B"]) {
            let Node::Box(item) = child else {
                panic!("expected flex item box, got {child:?}")
            };
            assert_eq!(item.tag, "span");
            assert!(item.flex_item);
            assert_eq!(item.style.display, Display::Block);
            assert_eq!(item.plain_text(), want);
        }

        // Whitespace between unstyled spans in a flex container is dropped,
        // leaving the two spans as distinct flex items.
        let t = tree("<div style=\"display:flex; gap:12px\"><span>A</span> <span>B</span></div>");
        let Node::Box(row) = &t.children[0] else {
            panic!("{t:?}")
        };
        assert_eq!(row.children.len(), 2);
        assert!(matches!(&row.children[0], Node::Box(b) if b.tag == "span" && b.flex_item));
        assert!(matches!(&row.children[1], Node::Box(b) if b.tag == "span" && b.flex_item));

        // `display: inline-flex` also keeps unstyled spans as distinct items.
        let t = tree(
            "<p><span style=\"display:inline-flex; gap:8px\"><span>A</span><span>B</span></span></p>",
        );
        let Node::Box(p) = &t.children[0] else {
            panic!("{t:?}")
        };
        let Node::Para(para) = &p.children[0] else {
            panic!("{p:?}")
        };
        let Inline::Atom(atom) = &para.items[0] else {
            panic!("{para:?}")
        };
        let Node::Box(inline_row) = atom.as_ref() else {
            panic!("{atom:?}")
        };
        assert_eq!(inline_row.style.display, Display::InlineFlex);
        assert_eq!(inline_row.style.column_gap, Px::Px(8.0));
        assert_eq!(inline_row.children.len(), 2);
        assert!(matches!(&inline_row.children[0], Node::Box(b) if b.tag == "span" && b.flex_item));
        assert!(matches!(&inline_row.children[1], Node::Box(b) if b.tag == "span" && b.flex_item));
    }

    #[test]
    fn unstyled_spans_in_block_flow_stay_inline() {
        let t = tree("<p><span>A</span> <span>B</span></p>");
        let Node::Box(p) = &t.children[0] else {
            panic!("{t:?}")
        };
        assert_eq!(p.children.len(), 1);
        let r = runs(&p.children[0]);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].text, "A B");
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
    fn pre_keeps_its_white_space_and_lists_are_blocks() {
        let t = tree(
            "<div><ul style=\"color:#00f\"><li style=\"padding:4px\">b</li><li>c</li></ul><pre>\n  c\n</pre><svg><circle r=\"1\"/></svg></div>",
        );
        let Node::Box(d) = &t.children[0] else {
            panic!()
        };
        // Preflight's lists: `list-style: none`, no padding; an `<li>` is a
        // block with its own style.
        let Node::Box(ul) = &d.children[0] else {
            panic!("{d:?}")
        };
        assert_eq!(ul.tag, "ul");
        let lis: Vec<&BoxNode> = ul
            .children
            .iter()
            .map(|c| match c {
                Node::Box(b) => b,
                _ => panic!("{c:?}"),
            })
            .collect();
        assert_eq!(
            lis.iter().map(|b| b.tag.as_str()).collect::<Vec<_>>(),
            ["li", "li"]
        );
        assert_eq!(lis[0].style.padding, [Px::Px(4.0); 4]);
        assert_eq!(lis[1].style.text.color, [0, 0, 255, 255]);
        assert!(lis.iter().all(|b| b.style.display == Display::Block));
        // HTML's `pre { white-space: pre }` in preflight's monospace: a
        // block whose spaces stay (the parser drops the line feed opening
        // it; the one closing it opens no line).
        let Node::Box(pre) = &d.children[1] else {
            panic!("{d:?}")
        };
        assert_eq!(
            (pre.tag.as_str(), pre.style.text.mono, pre.style.text.space),
            ("pre", true, Space::Pre)
        );
        assert!(pre.style.text.nowrap);
        let Node::Para(p) = &pre.children[0] else {
            panic!("{pre:?}")
        };
        assert_eq!(p.items.len(), 1, "{p:?}");
        assert_eq!(runs(&pre.children[0])[0].text, "  c");
        assert!(matches!(d.children[2], Node::Svg(_)));
        // An SVG inside a `<pre>` is drawn (preflight's `svg { display:
        // block }`).
        let t = tree("<pre><svg><circle r=\"1\"/></svg></pre>");
        let Node::Box(pre) = &t.children[0] else {
            panic!()
        };
        assert!(matches!(pre.children[0], Node::Svg(_)), "{pre:?}");
    }

    #[test]
    fn white_space_pre_keeps_spaces_tabs_and_newlines() {
        // CSS Text 3 §4.1.1: preserved tabs stop at multiples of
        // `tab-size: 8`, a kept newline breaks the line.
        let t = tree("<pre>a\tb\n\tc  d\n\n</pre>");
        let Node::Box(pre) = &t.children[0] else {
            panic!()
        };
        let Node::Para(p) = &pre.children[0] else {
            panic!()
        };
        let kinds: Vec<String> = p
            .items
            .iter()
            .map(|i| match i {
                Inline::Run(r) => r.text.clone(),
                Inline::Break => "\\n".into(),
                Inline::Atom(_) => "atom".into(),
            })
            .collect();
        // The last newline opens no line; the one before it an empty one.
        assert_eq!(kinds, ["a       b", "\\n", "        c  d", "\\n"]);
        // `pre-line`: newlines kept, spaces collapse and go at line ends.
        let t = tree("<p style=\"white-space:pre-line\">  a   b  \n  c </p>");
        assert_eq!(t.plain_text(), "a b\nc");
        let Node::Box(p) = &t.children[0] else {
            panic!()
        };
        assert!(!p.style.text.nowrap);
        // `pre-wrap` keeps the spaces and wraps.
        let t = tree("<p style=\"white-space:pre-wrap\">a  b </p>");
        let Node::Box(p) = &t.children[0] else {
            panic!()
        };
        assert_eq!(
            (p.style.text.space, p.style.text.nowrap),
            (Space::Pre, false)
        );
        assert_eq!(runs(&p.children[0])[0].text, "a  b ");
        // A preserved space isn't collapsible: the collapsible ones beside
        // it stay (§4.1.1, "following another collapsible space").
        let t = tree("<p>x <span style=\"white-space:pre\"> y </span> z</p>");
        assert_eq!(t.plain_text(), "x  y  z");
        // `normal` collapses again inside a `<pre>`.
        let t = tree("<pre><span style=\"white-space:normal\">a   b</span>  c</pre>");
        assert_eq!(t.plain_text(), "a b  c");
    }

    fn table_of(t: &BoxNode) -> &TableNode {
        let mut found = None;
        t.walk(&mut |n| {
            if let Node::Table(x) = n
                && found.is_none()
            {
                found = Some(x);
            }
        });
        found.expect("a table")
    }

    #[test]
    fn a_table_is_rows_of_cells_on_a_grid() {
        let t = tree(
            "<table style=\"width:100%\"><tfoot><tr><td>f</td></tr></tfoot><tbody><tr><td colspan=\"2\">a</td><td rowspan=\"2\">r</td></tr>\
             <tr><th>b</th><td style=\"display:none\">x</td><td>c</td></tr></tbody><thead><tr><th>h</th></tr></thead></table>",
        );
        let tb = table_of(&t);
        assert_eq!(tb.style.width, PxSize::Pct(100.0));
        assert_eq!(tb.columns, 3);
        let shape: Vec<Vec<(usize, usize, bool, String)>> = tb
            .rows
            .iter()
            .map(|r| {
                r.cells
                    .iter()
                    .map(|c| (c.col, c.colspan, c.placeholder, c.cell.plain_text()))
                    .collect()
            })
            .collect();
        // The head first and the foot last, whatever the source order; the
        // row span leaves a placeholder in the next row, the cell after it
        // skips the taken slot.
        assert_eq!(
            shape,
            [
                vec![(0, 1, false, "h".to_owned())],
                vec![(0, 2, false, "a".into()), (2, 1, false, "r".into())],
                vec![
                    (0, 1, false, "b".into()),
                    (1, 1, false, "c".into()),
                    (2, 1, true, String::new())
                ],
                vec![(0, 1, false, "f".into())],
            ]
        );
        // `th`: bold and centred (the UA's, which preflight keeps).
        let th = &tb.rows[2].cells[0].cell;
        assert_eq!(th.tag, "th");
        assert_eq!(
            (th.style.text.weight, th.style.text.align),
            (700.0, crate::preview_css::TextAlign::Center)
        );
        assert_eq!(tb.rows[1].cells[1].rowspan, 2);
        // innerText: tabs between cells, rows on their lines.
        assert_eq!(t.plain_text(), "h\na\tr\nb\tc\nf");
        // Spans past HTML's caps, or zero, are clamped (and a span past the
        // last column a cell starts in cut to it, U08k15).
        let t = tree(
            "<table><tr><td colspan=\"5000\" rowspan=\"0\">a</td></tr><tr><td>b</td></tr></table>",
        );
        let tb = table_of(&t);
        assert_eq!((tb.columns, tb.rows[0].cells[0].colspan), (1, 1));
        assert_eq!(tb.rows[0].cells[0].rowspan, 2);
        assert!(tb.rows[1].cells.iter().any(|c| c.placeholder));
        let t = tree(
            "<table><tr><td colspan=\"5000\">a</td><td>z</td></tr><tr><td>b</td></tr></table>",
        );
        let tb = table_of(&t);
        assert_eq!(tb.columns, 1);
        assert_eq!(tb.rows[0].cells.len(), 1);
        // A slot a cell above spans down into is skipped (HTML's table
        // forming: a cell starts at the first slot not yet covered).
        let t = tree(
            "<table><tr><td rowspan=\"2\">r</td><td>a</td></tr><tr><td>b</td><td>c</td></tr></table>",
        );
        let tb = table_of(&t);
        assert_eq!(tb.columns, 3);
        let cols: Vec<Vec<(usize, bool)>> = tb
            .rows
            .iter()
            .map(|r| r.cells.iter().map(|c| (c.col, c.placeholder)).collect())
            .collect();
        assert_eq!(
            cols,
            [
                vec![(0, false), (1, false)],
                vec![(0, true), (1, false), (2, false)]
            ]
        );
    }

    #[test]
    fn cell_styles_cascade_and_backgrounds_layer() {
        let t = tree(
            "<table style=\"color:#f00;background:#eee\"><tbody style=\"background:#ddd\"><tr style=\"font-weight:700;background:#ccc\">\
             <td style=\"padding:4px 8px;text-align:right\">a</td><td style=\"background:#00f\">b</td></tr>\
             <tr><td width=\"40%\">c</td><td width=\"120\" style=\"width:30px\">d</td></tr></tbody></table>",
        );
        let tb = table_of(&t);
        let a = &tb.rows[0].cells[0];
        assert_eq!(
            a.cell.style.padding,
            [Px::Px(4.0), Px::Px(8.0), Px::Px(4.0), Px::Px(8.0)]
        );
        assert_eq!(a.cell.style.text.color, [255, 0, 0, 255]);
        assert_eq!(a.cell.style.text.weight, 700.0);
        assert_eq!(
            a.cell.style.text.align,
            crate::preview_css::TextAlign::Right
        );
        // The row's background under a cell without one; a cell's own wins;
        // the group's where the row has none; the table's stays on its box.
        assert_eq!(a.cell.style.background, Some([0xcc, 0xcc, 0xcc, 255]));
        assert_eq!(
            tb.rows[0].cells[1].cell.style.background,
            Some([0, 0, 255, 255])
        );
        assert_eq!(
            tb.rows[1].cells[0].cell.style.background,
            Some([0xdd, 0xdd, 0xdd, 255])
        );
        assert_eq!(tb.style.background, Some([0xee, 0xee, 0xee, 255]));
        // The `width` attribute, unless CSS sets one.
        assert_eq!(tb.rows[1].cells[0].width, PxSize::Pct(40.0));
        assert_eq!(tb.rows[1].cells[1].width, PxSize::Px(30.0));
    }

    #[test]
    fn borders_collapse_the_wider_winning() {
        let t = tree(
            "<table style=\"border:3px solid #000;padding:9px;border-radius:4px\"><tr style=\"border-bottom:2px solid #0f0\">\
             <td style=\"border:1px solid #f00;border-radius:3px\">a</td><td>b</td></tr>\
             <tr><td style=\"border-top:4px dashed #00f\">c</td><td style=\"border:1px solid #f00\">d</td></tr></table>",
        );
        let tb = table_of(&t);
        // No padding; the table's box holds the outer halves of its outer
        // lines (U08k12: Blink's `UpdateTableBorder`).
        assert_eq!(tb.style.border_width, [1.5; 4]);
        assert_eq!(tb.style.padding, [Px::Px(0.0); 4]);
        assert_eq!(tb.style.radius, [Px::Px(0.0); 4]);
        assert_eq!(tb.style.radius_y, [Px::Px(0.0); 4]);
        let w = |r: usize, c: usize| tb.rows[r].cells[c].cell.style.border_width;
        // Each cell lays out with half of each side's edge (U08k12). a: top
        // and left are the table's (3 beats 1); right is its own 1 (b has
        // none); bottom: c's dashed 4 beats the row's 2 and a's 1.
        assert_eq!(w(0, 0), [1.5, 0.5, 2.0, 1.5]);
        let a = &tb.rows[0].cells[0].cell.style;
        // Each side of the cell's own style is its collapsed edge's (U08k).
        let (k, r, b) = (
            Some([0, 0, 0, 255]),
            Some([255, 0, 0, 255]),
            Some([0, 0, 255, 255]),
        );
        assert_eq!(a.border_colors, [k, r, b, k]);
        assert_eq!(
            a.border_lines,
            [Line::Solid, Line::Solid, Line::Dashed, Line::Solid]
        );
        assert_eq!(a.radius, [Px::Px(0.0); 4]);
        assert_eq!(a.radius_y, [Px::Px(0.0); 4]);
        // b: top the table's, right the table's, bottom the row's 2 over d's
        // 1, left a's 1.
        assert_eq!(w(0, 1), [1.5, 1.5, 1.0, 0.5]);
        // c: its own dashed top, left and bottom the table's, right its
        // neighbour's 1.
        assert_eq!(w(1, 0), [2.0, 0.5, 1.5, 1.5]);
        assert_eq!(w(1, 1), [1.0, 1.5, 1.5, 0.5]);
        // Each edge keeps the winner's own line and colour (CSS 2
        // §17.6.2.1: the winning border is drawn as declared).
        let black = Edge {
            line: Line::Solid,
            color: Some([0, 0, 0, 255]),
        };
        let red = Edge {
            line: Line::Solid,
            color: Some([255, 0, 0, 255]),
        };
        let blue = Edge {
            line: Line::Dashed,
            color: Some([0, 0, 255, 255]),
        };
        assert_eq!(tb.rows[0].cells[0].edges, [black, red, blue, black]);
        let green = Edge {
            line: Line::Solid,
            color: Some([0, 255, 0, 255]),
        };
        assert_eq!(tb.rows[0].cells[1].edges, [black, black, green, red]);
        assert_eq!(tb.rows[1].cells[0].edges, [blue, red, black, black]);
        // The same width and style, only the colour differs: the cell's
        // wins over the row's, wherever each sits (§17.6.2.1, rule 4).
        let t = tree(
            "<table><tr style=\"border:2px solid #0f0\"><td>a</td></tr>\
             <tr><td style=\"border:2px solid #f00\">b</td></tr></table>",
        );
        assert_eq!(table_of(&t).rows[0].cells[0].edges[2], red);
    }

    /// U08k: among equally wide collapsed edges `dotted` ranks below
    /// `dashed` and `solid` (CSS 2.1 §17.6.2.1 rule 3), whichever cell
    /// sits where; a wider dotted edge still beats a narrower solid one.
    #[test]
    fn dotted_collapses_below_dashed_and_solid() {
        assert!(line_rank(Line::Solid) > line_rank(Line::Dashed));
        assert!(line_rank(Line::Dashed) > line_rank(Line::Dotted));
        assert!(line_rank(Line::Dotted) > line_rank(Line::None));
        let pair = |a: &str, b: &str| {
            let t = tree(&format!(
                "<table><tr><td style=\"border-right:{a}\">a</td><td style=\"border-left:{b}\">b</td></tr></table>"
            ));
            table_of(&t).rows[0].cells[0].edges[1]
        };
        let edge = |line, c: [u8; 3]| Edge {
            line,
            color: Some([c[0], c[1], c[2], 255]),
        };
        let (red, blue) = ([255, 0, 0], [0, 0, 255]);
        // The left cell would win a tie by position (rule 4): its dotted
        // edge loses to the right cell's dashed one all the same.
        assert_eq!(
            pair("3px dotted red", "3px dashed blue"),
            edge(Line::Dashed, blue)
        );
        assert_eq!(
            pair("3px dashed red", "3px dotted blue"),
            edge(Line::Dashed, red)
        );
        assert_eq!(
            pair("2px dotted red", "2px solid blue"),
            edge(Line::Solid, blue)
        );
        // Two dotted edges: the tie goes to the left cell.
        assert_eq!(
            pair("2px dotted red", "2px dotted blue"),
            edge(Line::Dotted, red)
        );
        // Width first: a 3 px dotted edge beats a 2 px solid one.
        assert_eq!(
            pair("3px dotted red", "2px solid blue"),
            edge(Line::Dotted, red)
        );
        // The cell's own style takes its collapsed edge's line.
        let t = tree(
            "<table><tr><td style=\"border-right:3px dotted red\">a</td><td>b</td></tr></table>",
        );
        let a = &table_of(&t).rows[0].cells[0].cell.style;
        assert_eq!(a.border_lines[1], Line::Dotted);
        assert_eq!(a.border_colors[1], Some([255, 0, 0, 255]));
    }

    /// U08k3: `double` and the 3-D styles rank as CSS 2.1 §17.6.2.1 says
    /// (double > solid > dashed > dotted > ridge > outset > groove > inset),
    /// after the collapsing model maps `inset` to `ridge` and `outset` to
    /// `groove`. Each pair is a left cell's right edge against the right
    /// cell's left edge, both 6 px, with the winner Chromium draws in its
    /// shot of the same tables (`m8-ranks`, `m6-table`).
    #[test]
    fn double_and_the_3d_styles_collapse_as_chromium_ranks_them() {
        let order = [
            Line::Double,
            Line::Solid,
            Line::Dashed,
            Line::Dotted,
            Line::Ridge,
            Line::Outset,
            Line::Groove,
            Line::Inset,
            Line::None,
        ];
        for w in order.windows(2) {
            assert!(line_rank(w[0]) > line_rank(w[1]), "{:?} > {:?}", w[0], w[1]);
        }
        assert_eq!(collapsed_line(Line::Inset), Line::Ridge);
        assert_eq!(collapsed_line(Line::Outset), Line::Groove);
        for l in [
            Line::Double,
            Line::Solid,
            Line::Groove,
            Line::Ridge,
            Line::Dotted,
        ] {
            assert_eq!(collapsed_line(l), l);
        }
        let pair = |a: &str, b: &str| {
            let t = tree(&format!(
                "<table><tr><td style=\"border-right:6px {a} red\">a</td><td style=\"border-left:6px {b} blue\">b</td></tr></table>"
            ));
            table_of(&t).rows[0].cells[0].edges[1]
        };
        let red = |line| Edge {
            line,
            color: Some([255, 0, 0, 255]),
        };
        let blue = |line| Edge {
            line,
            color: Some([0, 0, 255, 255]),
        };
        // Chromium's winners (the left cell wins a tie).
        assert_eq!(pair("double", "solid"), red(Line::Double));
        assert_eq!(pair("solid", "double"), blue(Line::Double));
        assert_eq!(pair("solid", "dashed"), red(Line::Solid));
        assert_eq!(pair("ridge", "dotted"), blue(Line::Dotted));
        assert_eq!(pair("dotted", "ridge"), red(Line::Dotted));
        assert_eq!(pair("inset", "dotted"), blue(Line::Dotted));
        assert_eq!(pair("ridge", "outset"), red(Line::Ridge));
        assert_eq!(pair("ridge", "groove"), red(Line::Ridge));
        assert_eq!(pair("groove", "ridge"), blue(Line::Ridge));
        // `inset` as `ridge`, `outset` as `groove`.
        assert_eq!(pair("inset", "outset"), red(Line::Ridge));
        assert_eq!(pair("outset", "inset"), blue(Line::Ridge));
        assert_eq!(pair("inset", "groove"), red(Line::Ridge));
        assert_eq!(pair("groove", "inset"), blue(Line::Ridge));
        assert_eq!(pair("inset", "ridge"), red(Line::Ridge));
        assert_eq!(pair("ridge", "inset"), red(Line::Ridge));
        assert_eq!(pair("outset", "groove"), red(Line::Groove));
        assert_eq!(pair("groove", "outset"), red(Line::Groove));
        // Width still comes first.
        let t = tree(
            "<table><tr><td style=\"border-right:4px double red\">a</td><td style=\"border-left:5px inset blue\">b</td></tr></table>",
        );
        assert_eq!(table_of(&t).rows[0].cells[0].edges[1], blue(Line::Ridge));
        // The cell's own style takes the mapped line.
        let t = tree("<table><tr><td style=\"border:8px inset red\">a</td><td>b</td></tr></table>");
        let a = &table_of(&t).rows[0].cells[0].cell.style;
        assert_eq!(a.border_lines, [Line::Ridge; 4]);
    }

    /// The painted edge on grid line `line` beside `along`, and its place in
    /// the paint order (U08k8).
    fn painted(t: &TableNode, horizontal: bool, line: usize, along: usize) -> (usize, PaintedEdge) {
        let b = &t.borders;
        b.painted
            .iter()
            .copied()
            .enumerate()
            .find(|(_, e)| e.horizontal == horizontal && e.line == line && e.along == along)
            .unwrap_or_else(|| panic!("no edge ({horizontal}, {line}, {along}): {:?}", b.painted))
    }

    fn rgb(c: u32) -> Option<Rgba> {
        Some([(c >> 16) as u8, (c >> 8) as u8, c as u8, 255])
    }

    /// U08k8: Chromium paints each collapsed edge whole, in its order (each
    /// row's column line before its row line, column by column), reaching
    /// half its junction's size into each junction it wins and stopping
    /// half short of each it loses. A lone cell's four alike edges (its
    /// `j11` shot): each wins both its corners, so the order decides them:
    /// the top over the left, the right over the top, the bottom over both.
    #[test]
    fn collapsed_edges_paint_whole_in_chromiums_order() {
        let t = tree(
            "<table><tr><td style=\"border:8px solid;border-color:#f00 #0a0 #00f #f80\">a</td></tr></table>",
        );
        let tb = table_of(&t);
        let e = |horizontal, line, color| PaintedEdge {
            horizontal,
            line,
            along: 0,
            width: 8.0,
            style: Line::Solid,
            color: rgb(color),
            start: 4.0,
            end: 4.0,
        };
        assert_eq!(
            tb.borders.painted,
            vec![
                e(false, 0, 0xff8800),
                e(true, 0, 0xff0000),
                e(false, 1, 0x00aa00),
                e(true, 1, 0x0000ff),
            ]
        );
        assert_eq!(tb.borders.row_lines, vec![8.0, 8.0]);
        assert_eq!(tb.borders.column_lines, vec![8.0, 8.0]);
        // The cell lays out with half of each of its four edges, the
        // table's box with the outer halves (U08k12).
        assert_eq!(tb.rows[0].cells[0].cell.style.border_width, [4.0; 4]);
        assert_eq!(tb.style.border_width, [4.0; 4]);

        // Four double cells (`j05`): a tie goes to the box that came first,
        // in the conflicts and at the junctions. The middle junction is the
        // top-left cell's: its bottom and right edges cross there whole
        // (a "#"); the others stop short of it.
        let t = tree(
            "<table><tr><td style=\"border:9px double #f00\">a</td><td style=\"border:9px double #0a0\">b</td></tr>\
             <tr><td style=\"border:9px double #00f\">c</td><td style=\"border:9px double #f80\">d</td></tr></table>",
        );
        let tb = table_of(&t);
        let b = &tb.borders;
        assert_eq!(
            [
                b.h(1, 0).order,
                b.h(1, 1).order,
                b.v(0, 1).order,
                b.v(1, 1).order
            ],
            [1, 2, 1, 3]
        );
        let (h10, h11, v01, v11) = (
            painted(tb, true, 1, 0).1,
            painted(tb, true, 1, 1).1,
            painted(tb, false, 1, 0).1,
            painted(tb, false, 1, 1).1,
        );
        assert_eq!((h10.color, h10.end), (rgb(0xff0000), 4.5));
        assert_eq!((v01.color, v01.end), (rgb(0xff0000), 4.5));
        assert_eq!((h11.color, h11.start), (rgb(0x00aa00), -4.5));
        assert_eq!((v11.color, v11.start), (rgb(0x0000ff), -4.5));
        assert!(painted(tb, false, 1, 0).0 < painted(tb, true, 1, 0).0);

        // Unequal widths (`j14`): the table's 8 px edge wins each junction
        // with the cells' 2 px one; the inner edge stops half the 8 px
        // short of the table's line at each end, the table's top runs into
        // the junction by half the inner edge's 2 px.
        let t = tree(
            "<table style=\"border:8px solid #f00\"><tr><td style=\"border:2px solid #00f\">a</td>\
             <td style=\"border:2px solid #00f\">b</td></tr></table>",
        );
        let tb = table_of(&t);
        let inner = painted(tb, false, 1, 0).1;
        assert_eq!((inner.width, inner.start, inner.end), (2.0, -4.0, -4.0));
        assert_eq!(painted(tb, true, 0, 0).1.end, 1.0);
        assert_eq!(painted(tb, true, 0, 1).1.start, 1.0);
        assert_eq!(tb.borders.column_lines, vec![8.0, 2.0, 8.0]);

        // A junction no row line crosses (`ask-preview-double-3d`'s last
        // table): the double edge ends on the bottom line's centre, half
        // the line's 8 px above the table's bottom, not at its bottom.
        let t = tree(
            "<table><tr><td style=\"border-right:6px double #f00\">a</td><td>b</td>\
             <td style=\"border-bottom:8px solid #00f\">c</td></tr></table>",
        );
        let tb = table_of(&t);
        let d = painted(tb, false, 1, 0).1;
        assert_eq!((d.start, d.end), (0.0, 0.0));
        assert_eq!(tb.borders.row_lines, vec![0.0, 8.0]);
        assert_eq!(painted(tb, true, 1, 2).1.start, 0.0);
    }

    /// U08k8: a table paints its collapsed borders row group by row group
    /// (`j21`); the line between two groups is the first group's, painted
    /// before any of the next group's edges, and only once. An edge inside
    /// a spanning cell is no box's (Blink's `kDoNotFill`).
    #[test]
    fn collapsed_borders_paint_group_by_group_and_skip_spans() {
        let t = tree(
            "<table><thead style=\"border:6px solid #f00\"><tr><td style=\"border:2px solid #000\">a</td>\
             <td style=\"border:2px solid #000\">b</td></tr></thead><tbody style=\"border:4px solid #00f\">\
             <tr style=\"border:8px solid #0a0\"><td style=\"border:2px solid #000\">c</td>\
             <td style=\"border:2px solid #000\">d</td></tr></tbody></table>",
        );
        let tb = table_of(&t);
        let b = &tb.borders;
        // The row's 8 px beats the groups' 6 and 4 on the line between them.
        assert_eq!((b.h(1, 0).width, b.h(1, 0).color), (8.0, rgb(0x00aa00)));
        assert_eq!(b.row_lines, vec![6.0, 8.0, 8.0]);
        let between = b
            .painted
            .iter()
            .filter(|e| e.horizontal && e.line == 1)
            .count();
        assert_eq!(between, 2);
        // The thead's last line before the tbody's first edge.
        assert!(painted(tb, true, 1, 1).0 < painted(tb, false, 0, 1).0);
        // The thead's own edges come first.
        assert_eq!(painted(tb, false, 0, 0).0, 0);

        let t = tree(
            "<table><tr style=\"border-bottom:4px solid #f00\"><td rowspan=\"2\">a</td><td>b</td></tr>\
             <tr><td>c</td></tr></table>",
        );
        let b = &table_of(&t).borders;
        assert!(b.h(1, 0).inner && !b.h(1, 0).paints(), "{:?}", b.h(1, 0));
        assert_eq!((b.h(1, 1).width, b.h(1, 1).color), (4.0, rgb(0xff0000)));
        assert!(
            !b.painted
                .iter()
                .any(|e| e.horizontal && e.line == 1 && e.along == 0)
        );
        // A spanning cell's side is the widest edge along it, the first on a
        // tie (half its width lays the cell out, U08k12).
        let t = tree(
            "<table><tr><td colspan=\"2\">a</td></tr><tr><td style=\"border-top:4px solid #f00\">b</td>\
             <td style=\"border-top:6px solid #00f\">c</td></tr></table>",
        );
        let a = &table_of(&t).rows[0].cells[0];
        assert_eq!(a.cell.style.border_width[2], 3.0);
        assert_eq!(a.edges[2].color, rgb(0x0000ff));
        let t = tree(
            "<table><tr><td colspan=\"2\">a</td></tr><tr><td style=\"border-top:4px solid #f00\">b</td>\
             <td style=\"border-top:4px solid #00f\">c</td></tr></table>",
        );
        let a = &table_of(&t).rows[0].cells[0];
        assert_eq!(a.cell.style.border_width[2], 2.0);
        assert_eq!(a.edges[2].color, rgb(0xff0000));
    }

    /// U08k15: the grid ends at the last column a cell starts in (Blink's
    /// `ComputeMaxColumn` and the trim of mergeable columns off the end),
    /// spans into the dropped columns cut short; a column inside the grid
    /// that no cell starts in stays (`t01`, `t02`: Chromium draws the
    /// outer line once, where the last started column ends).
    #[test]
    fn the_grid_ends_at_the_last_column_a_cell_starts_in() {
        let t = tree(
            "<table><tr><td>a</td><td colspan=\"3\">b</td></tr><tr><td colspan=\"4\">c</td></tr></table>",
        );
        let tb = table_of(&t);
        assert_eq!(tb.columns, 2);
        let spans: Vec<Vec<(usize, usize)>> = tb
            .rows
            .iter()
            .map(|r| r.cells.iter().map(|c| (c.col, c.colspan)).collect())
            .collect();
        assert_eq!(spans, [vec![(0, 1), (1, 1)], vec![(0, 2)]]);
        assert_eq!(tb.borders.column_lines.len(), 3);
        // A row span's placeholders take the cut span too.
        let t = tree(
            "<table><tr><td>a</td><td colspan=\"3\" rowspan=\"2\">b</td></tr><tr><td>c</td></tr></table>",
        );
        let tb = table_of(&t);
        assert_eq!(tb.columns, 2);
        assert_eq!(
            (tb.rows[1].cells[1].col, tb.rows[1].cells[1].colspan),
            (1, 1)
        );
        assert!(tb.rows[1].cells[1].placeholder);
        // Inside the grid a column only spans cross stays.
        let t = tree("<table><tr><td colspan=\"2\">a</td><td>b</td></tr></table>");
        assert_eq!(table_of(&t).columns, 3);
    }

    /// U08k9: a `hidden` side wins every collapsed conflict at its edge
    /// (CSS 2.1 §17.6.2.1 rule 1), against each style and any width, before
    /// or after the other box, and the edge draws nothing: the cells beside
    /// it lay out without it (`j15` .. `j18`).
    #[test]
    fn hidden_wins_every_collapsed_conflict_at_its_edge() {
        let none = Edge {
            line: Line::None,
            color: None,
        };
        for s in [
            "solid", "dashed", "dotted", "double", "ridge", "groove", "inset", "outset",
        ] {
            for raw in [
                format!(
                    "<table><tr><td style=\"border:8px {s} red\">a</td><td style=\"border-left:hidden\">b</td></tr></table>"
                ),
                format!(
                    "<table><tr><td style=\"border-right:hidden\">a</td><td style=\"border:8px {s} red\">b</td></tr></table>"
                ),
            ] {
                let t = tree(&raw);
                let tb = table_of(&t);
                let b = &tb.borders;
                assert_eq!(b.v(0, 1).line, Line::Hidden, "{raw}");
                assert!(!b.v(0, 1).paints(), "{raw}");
                assert!(
                    !b.painted.iter().any(|e| !e.horizontal && e.line == 1),
                    "{raw}: {:?}",
                    b.painted
                );
                assert_eq!(b.column_lines[1], 0.0, "{raw}");
                let (a, c) = (&tb.rows[0].cells[0], &tb.rows[0].cells[1]);
                assert_eq!(
                    (a.edges[1], a.cell.style.border_width[1]),
                    (none, 0.0),
                    "{raw}"
                );
                assert_eq!(c.cell.style.border_width[3], 0.0, "{raw}");
            }
        }
        // A hidden table border hides the table's outer edges, whatever the
        // cells say; the inner one stays (`j17`).
        let t = tree(
            "<table style=\"border:2px hidden\"><tr><td style=\"border:6px solid #f00\">a</td>\
             <td style=\"border:6px solid #00f\">b</td></tr></table>",
        );
        let tb = table_of(&t);
        assert_eq!(tb.borders.painted.len(), 1, "{:?}", tb.borders.painted);
        let inner = painted(tb, false, 1, 0).1;
        assert_eq!((inner.width, inner.color), (6.0, rgb(0xff0000)));
        assert_eq!(tb.borders.row_lines, vec![0.0, 0.0]);
        assert_eq!(tb.borders.column_lines, vec![0.0, 6.0, 0.0]);
        assert_eq!(
            tb.rows[0].cells[0].cell.style.border_width,
            [0.0, 3.0, 0.0, 0.0]
        );
        assert_eq!(
            tb.rows[0].cells[1].cell.style.border_width,
            [0.0, 0.0, 0.0, 3.0]
        );
        assert_eq!(tb.style.border_width, [0.0; 4]);
        // From a row, too.
        let t = tree(
            "<table><tr style=\"border-bottom:hidden\"><td style=\"border:8px solid #f00\">a</td></tr></table>",
        );
        assert_eq!(table_of(&t).borders.h(1, 0).line, Line::Hidden);
        // Beside a hidden edge, the junction has no width: the narrow top
        // ends and the wide one starts on the column line (`j15`).
        let t = tree(
            "<table><tr><td style=\"border:2px solid #000;border-right:hidden\">a</td>\
             <td style=\"border:8px solid #f00\">b</td></tr></table>",
        );
        let tb = table_of(&t);
        assert_eq!(painted(tb, true, 0, 0).1.end, 0.0);
        assert_eq!(painted(tb, true, 0, 1).1.start, 0.0);
        assert_eq!(tb.borders.row_lines, vec![8.0, 8.0]);
    }

    #[test]
    fn a_hostile_table_stays_bounded() {
        let rows = "<tr><td colspan=\"1000\">x</td></tr>".repeat(500);
        let t = tree(&format!("<table>{rows}</table>"));
        let tb = table_of(&t);
        assert!(
            tb.columns * tb.rows.len() <= MAX_TABLE_SLOTS,
            "{}",
            tb.rows.len()
        );
        assert_eq!(tb.rows.len(), MAX_TABLE_SLOTS / 1000);
        // A cell spanning down past the cap is left out rather than given
        // its slots; the rows after it stay.
        let rows = "<tr><td>x</td></tr>".repeat(499);
        let t = tree(&format!(
            "<table><tr><td colspan=\"1000\" rowspan=\"0\">big</td></tr>{rows}</table>"
        ));
        let tb = table_of(&t);
        assert_eq!((tb.columns, tb.rows.len()), (1, 500));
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
    fn an_inline_pre_joins_its_line_and_a_flex_list_is_native_inline() {
        // An inline `<pre>` is inline content that keeps its spaces.
        let t = tree("<div>a <pre style=\"display:inline\">x  y</pre> b</div>");
        let Node::Box(d) = &t.children[0] else {
            panic!()
        };
        assert_eq!(d.children.len(), 1, "{d:?}");
        assert_eq!(t.plain_text(), "a x  y b");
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

    fn css(style: &str) -> Computed {
        Computed::of(
            &Computed::root().text,
            Decoration::default(),
            "img",
            &parse_style(style),
        )
    }

    /// Chromium under preflight (`img { max-width: 100%; height: auto }`),
    /// measured on a 20 x 10 PNG and on SVG images (U08o's side-by-side).
    #[test]
    fn an_img_sizes_as_chromium_does_under_preflight() {
        let png = Some(Natural::Size(20.0, 10.0));
        let b = |w, h, style: &str, n| img_box(w, h, &css(style), n);
        // `width="40" height="40"`: the height attribute loses to
        // `height: auto`, the image keeps its own ratio (40 x 20).
        assert_eq!(
            b(Some(40.0), Some(40.0), "", png),
            (SizeSpec::Px(40.0), 2.0)
        );
        // `height="40"` alone: the natural size.
        assert_eq!(b(None, Some(40.0), "", png), (SizeSpec::Px(20.0), 2.0));
        // `style="height:40px"`: CSS wins, the width follows (80 x 40).
        assert_eq!(b(None, None, "height:40px", png), (SizeSpec::Px(80.0), 2.0));
        // A CSS width wins over the attribute; both CSS sizes set the ratio.
        assert_eq!(
            b(Some(9.0), None, "width:50px", png),
            (SizeSpec::Px(50.0), 2.0)
        );
        assert_eq!(
            b(None, None, "width:60px;height:20px", png),
            (SizeSpec::Px(60.0), 3.0)
        );
        assert_eq!(
            b(Some(30.0), None, "height:10px", png),
            (SizeSpec::Px(30.0), 3.0)
        );
        assert_eq!(b(None, None, "width:100%", png), (SizeSpec::Fill, 2.0));
        assert_eq!(b(None, None, "", png), (SizeSpec::Px(20.0), 2.0));
        // An SVG with only a viewBox fills its line.
        let ratio = Some(Natural::Ratio(4.0));
        assert_eq!(b(None, None, "", ratio), (SizeSpec::Fill, 4.0));
        assert_eq!(b(Some(80.0), None, "", ratio), (SizeSpec::Px(80.0), 4.0));
        // No natural size known: the attributes' ratio, else a 16 px square.
        assert_eq!(
            b(Some(30.0), Some(10.0), "", None),
            (SizeSpec::Px(30.0), 3.0)
        );
        assert_eq!(b(None, Some(12.0), "", None), (SizeSpec::Px(16.0), 1.0));
    }

    #[test]
    fn an_svg_data_image_is_an_svg_node() {
        // The x-img-sizes scene: an SVG's own size, scaled by `width`,
        // a viewBox alone filling the line, nothing at all as 300 x 150.
        let src = |svg: &str| format!("data:image/svg+xml,{}", svg.replace('#', "%23"));
        let t = tree(&format!(
            "<img src=\"{}\"><img width=\"80\" src=\"{}\"><img src=\"{}\"><img src=\"{}\"><img width=\"100\" height=\"100\" src=\"{}\">",
            src(
                "<svg xmlns='http://www.w3.org/2000/svg' width='40' height='20'><rect width='20' height='20' fill='#f00'/></svg>"
            ),
            src(
                "<svg xmlns='http://www.w3.org/2000/svg' width='40' height='20'><rect width='20' height='20'/></svg>"
            ),
            src("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 40 10'/>"),
            src("<svg xmlns='http://www.w3.org/2000/svg'/>"),
            src(
                "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 20 10' width='60' height='30'/>"
            ),
        ));
        let got: Vec<_> = t
            .children
            .iter()
            .map(|n| match n {
                Node::Svg(s) => (s.width, s.ratio, s.logical),
                _ => panic!("{n:?}"),
            })
            .collect();
        assert_eq!(
            got,
            [
                (SizeSpec::Px(40.0), 2.0, (40.0, 20.0)),
                (SizeSpec::Px(80.0), 2.0, (80.0, 40.0)),
                (SizeSpec::Fill, 4.0, (FILL_WIDTH, FILL_WIDTH / 4.0)),
                (SizeSpec::Px(300.0), 2.0, (300.0, 150.0)),
                (SizeSpec::Px(100.0), 2.0, (100.0, 50.0)),
            ]
        );
        let Node::Svg(scaled) = &t.children[1] else {
            panic!()
        };
        assert!(
            scaled
                .doc
                .contains(" width=\"80\" height=\"40\" viewBox=\"0 0 40 20\""),
            "{}",
            scaled.doc
        );
        // Unsanitized markup is checked again: an SVG that isn't one draws
        // nothing, an inline-block one is an atom in its line.
        assert!(
            build("<img src=\"data:image/svg+xml,<svg/>\">")
                .children
                .is_empty()
        );
        let t = tree(&format!(
            "<p>a <img style=\"display:inline-block\" src=\"{}\"> b</p>",
            src("<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'/>")
        ));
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

    /// Every list item's outside marker text, in walk order.
    fn markers(t: &BoxNode) -> Vec<String> {
        boxes(t)
            .iter()
            .filter(|b| b.tag != MARKER_TAG)
            .filter_map(|b| b.marker.as_ref().map(|m| m.text.clone()))
            .collect()
    }

    #[test]
    fn marker_text_writes_each_predefined_counter_style() {
        // CSS Counter Styles 3 §6.1 (numeric `decimal`, padded
        // `decimal-leading-zero`, additive Roman), §6.2 (alphabetic), §6.3
        // (cyclic symbols, suffixed by a space); the rest suffixed ". ".
        let m = |ty, n| marker_text(ty, n).expect("a marker");
        assert_eq!(m(ListType::Disc, 7), "\u{2022} ");
        assert_eq!(m(ListType::Circle, 1), "\u{25e6} ");
        assert_eq!(m(ListType::Square, -3), "\u{25aa} ");
        assert_eq!(m(ListType::Decimal, 1), "1. ");
        assert_eq!(m(ListType::Decimal, 42), "42. ");
        assert_eq!(m(ListType::DecimalLeadingZero, 7), "07. ");
        assert_eq!(m(ListType::DecimalLeadingZero, 0), "00. ");
        assert_eq!(m(ListType::DecimalLeadingZero, 12), "12. ");
        // The sign counts toward `pad: 2`.
        assert_eq!(m(ListType::DecimalLeadingZero, -5), "-5. ");
        assert_eq!(m(ListType::LowerAlpha, 1), "a. ");
        assert_eq!(m(ListType::LowerAlpha, 26), "z. ");
        assert_eq!(m(ListType::LowerAlpha, 27), "aa. ");
        assert_eq!(m(ListType::LowerAlpha, 702), "zz. ");
        assert_eq!(m(ListType::LowerAlpha, 703), "aaa. ");
        assert_eq!(m(ListType::UpperAlpha, 28), "AB. ");
        assert_eq!(m(ListType::LowerRoman, 4), "iv. ");
        assert_eq!(m(ListType::LowerRoman, 1994), "mcmxciv. ");
        assert_eq!(m(ListType::UpperRoman, 3999), "MMMCMXCIX. ");
        assert_eq!(m(ListType::UpperRoman, 9), "IX. ");
        assert_eq!(marker_text(ListType::None, 1), None);
    }

    #[test]
    fn a_value_outside_a_counter_styles_range_falls_back_to_decimal() {
        // CSS Counter Styles 3 §3.1.6 / §3.1.7: alphabetic styles cover
        // 1 and up, the Roman ones 1..=3999; else `decimal`, with its `-`.
        assert_eq!(marker_text(ListType::LowerAlpha, 0).as_deref(), Some("0. "));
        assert_eq!(
            marker_text(ListType::UpperAlpha, -2).as_deref(),
            Some("-2. ")
        );
        assert_eq!(marker_text(ListType::LowerRoman, 0).as_deref(), Some("0. "));
        assert_eq!(
            marker_text(ListType::UpperRoman, 4000).as_deref(),
            Some("4000. ")
        );
        assert_eq!(marker_text(ListType::Decimal, -7).as_deref(), Some("-7. "));
        assert_eq!(
            marker_text(ListType::LowerAlpha, i64::from(i32::MAX)).as_deref(),
            Some("fxshrxw. ")
        );
    }

    #[test]
    fn html_integers_parse_by_the_html_rules() {
        // HTML §2.3.4.1: leading whitespace, a sign, digits up to the first
        // non-digit; nothing else is a number. Chromium keeps 32 bits.
        assert_eq!(html_integer("3"), Some(3));
        assert_eq!(html_integer("  \t-12"), Some(-12));
        assert_eq!(html_integer("+5"), Some(5));
        assert_eq!(html_integer("7th"), Some(7));
        assert_eq!(html_integer("2147483647"), Some(2_147_483_647));
        assert_eq!(html_integer("-2147483648"), Some(-2_147_483_648));
        // Leading zeros are digits like any other.
        assert_eq!(html_integer("00000000001"), Some(1));
        assert_eq!(html_integer("-0"), Some(0));
        assert_eq!(html_integer("000"), Some(0));
        assert_eq!(
            html_integer(&format!("{}2147483647", "0".repeat(40))),
            Some(2_147_483_647)
        );
        for bad in [
            "",
            "x",
            "-",
            "+-1",
            " +",
            "2147483648",
            "99999999999",
            "000099999999999",
            "99999999999999999999999999",
            "\u{a0}3",
            "١",
        ] {
            assert_eq!(html_integer(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn list_items_are_numbered_by_start_reversed_and_value() {
        // HTML §4.4.8 (`li`'s ordinal value) and §4.4.5 (`ol`'s `start`,
        // `reversed`: its default start is its item count); an item
        // that isn't rendered isn't counted, a nested list counts anew.
        let t = tree(concat!(
            r#"<ol style="list-style:decimal" start="3"><li>a</li><li value="10">b</li><li>c</li>"#,
            r#"<li style="display:none">x</li><li>d</li></ol>"#
        ));
        assert_eq!(markers(&t), ["3. ", "10. ", "11. ", "12. "]);
        let t = tree(concat!(
            r#"<ol reversed style="list-style:decimal"><li>a</li><li style="display:none">x</li>"#,
            r#"<li>b</li><li>c</li></ol>"#
        ));
        assert_eq!(markers(&t), ["3. ", "2. ", "1. "]);
        let t = tree(
            r#"<ol reversed start="10" style="list-style:upper-roman"><li>a</li><li value="2">b</li><li>c</li></ol>"#,
        );
        assert_eq!(markers(&t), ["X. ", "II. ", "I. "]);
        let t = tree(
            r#"<ol start="-1" style="list-style:decimal"><li>a</li><li>b</li><li>c</li></ol>"#,
        );
        assert_eq!(markers(&t), ["-1. ", "0. ", "1. "]);
        // A bad `start` is no start; a `ul` has none.
        let t = tree(r#"<ol start="x" style="list-style:lower-alpha"><li>a</li><li>b</li></ol>"#);
        assert_eq!(markers(&t), ["a. ", "b. "]);
        let t = tree(r#"<ul start="5" style="list-style:decimal"><li>a</li><li>b</li></ul>"#);
        assert_eq!(markers(&t), ["1. ", "2. "]);
        let t = tree(concat!(
            r#"<ol style="list-style:decimal"><li>a<ol style="list-style:lower-roman"><li>x</li><li>y</li></ol></li>"#,
            r#"<li>b</li></ol>"#
        ));
        assert_eq!(markers(&t), ["1. ", "i. ", "ii. ", "2. "]);
    }

    #[test]
    fn only_list_items_under_a_list_style_get_markers() {
        // Preflight's `list-style: none` on lists (no marker), an inline
        // style's type (inherited by the items), `display: list-item` on
        // any element (CSS Display 3 §2.4), `none` again on one item.
        let t = tree("<ul><li>a</li></ul><ol><li>b</li></ol>");
        assert!(markers(&t).is_empty());
        let t = tree(concat!(
            r#"<ul style="list-style:square"><li>a</li><li style="list-style:none">b</li>"#,
            r#"<li style="display:block">c</li><li style="list-style-type:circle">d</li></ul>"#,
            r#"<div style="display:list-item">e</div>"#
        ));
        assert_eq!(markers(&t), ["\u{25aa} ", "\u{25e6} ", "\u{2022} "]);
        let li = boxes(&t)
            .into_iter()
            .find(|b| b.marker.is_some())
            .expect("an item");
        assert_eq!(
            li.marker.as_ref().and_then(|m| m.symbol),
            Some(Symbol::Square)
        );
    }

    #[test]
    fn a_marker_takes_its_items_font_and_colour_undecorated() {
        // CSS Lists 3 §2: `::marker` inherits the item's font and colour;
        // text decorations don't reach it (Chromium draws none); a
        // counter's digits are tabular (`font-variant-numeric:
        // tabular-nums` in the UA sheet).
        let t = tree(
            r#"<ol style="list-style:decimal;text-decoration:underline"><li style="color:#c96442;font-size:20px;font-weight:700">x</li></ol>"#,
        );
        let li = boxes(&t)
            .into_iter()
            .find(|b| b.marker.is_some())
            .expect("an item");
        let m = li.marker.as_ref().expect("its marker");
        assert_eq!(m.style.color, li.style.text.color);
        assert_eq!((m.style.font_size, m.style.weight), (20.0, 700.0));
        assert_eq!(m.style.decoration, Decoration::default());
        assert!(m.style.tabular);
        assert_eq!(m.symbol, None);
        assert_eq!(m.line_height, li.style.text.line_height);
    }

    #[test]
    fn an_inside_marker_starts_the_items_first_line() {
        // CSS Lists 3 §3.3 `inside`: the marker is the first inline box of
        // the item's first line: a counter's text a run, a symbol an
        // inline box; before a block, a line of its own.
        let t = tree(r#"<ol style="list-style:decimal inside" start="4"><li>four</li></ol>"#);
        let li = boxes(&t)
            .into_iter()
            .find(|b| b.tag == "li")
            .expect("the item");
        assert!(li.marker.is_none());
        let r = runs(&li.children[0]);
        assert_eq!(r[0].text, "4. ");
        assert!(r[0].style.tabular);
        assert_eq!(r[1].text, "four");
        let t = tree(r#"<ul style="list-style:square inside"><li>sq</li></ul>"#);
        let li = boxes(&t)
            .into_iter()
            .find(|b| b.tag == "li")
            .expect("the item");
        let Node::Para(p) = &li.children[0] else {
            panic!("{li:?}")
        };
        let Inline::Atom(a) = &p.items[0] else {
            panic!("{p:?}")
        };
        let Node::Box(mk) = a.as_ref() else {
            panic!("{a:?}")
        };
        assert_eq!(mk.tag, MARKER_TAG);
        assert_eq!(mk.style.display, Display::InlineBlock);
        assert_eq!(
            mk.marker.as_ref().and_then(|m| m.symbol),
            Some(Symbol::Square)
        );
        assert_eq!(runs(&li.children[0])[0].text, "sq");
        let t = tree(r#"<ul style="list-style:disc inside"><li><p>block</p></li></ul>"#);
        let li = boxes(&t)
            .into_iter()
            .find(|b| b.tag == "li")
            .expect("the item");
        assert_eq!(li.children.len(), 2);
        let Node::Para(p) = &li.children[0] else {
            panic!("{li:?}")
        };
        assert_eq!(p.items.len(), 1);
        assert!(matches!(&li.children[1], Node::Box(b) if b.tag == "p"));
    }

    /// Font metrics for the baseline rules: 0.8 / 0.2 of the size.
    struct Fake(f32);

    impl FontMetrics for Fake {
        fn font(&self, spec: FontSpec) -> (f32, f32) {
            (spec.size * 0.8, spec.size * 0.2)
        }

        fn scale(&self) -> f32 {
            self.0
        }
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    /// The first paragraph under `t`.
    fn first_para(t: &BoxNode) -> &Para {
        fn find(nodes: &[Node]) -> Option<&Para> {
            nodes.iter().find_map(|n| match n {
                Node::Para(p) => Some(p),
                Node::Box(b) => find(&b.children),
                _ => None,
            })
        }
        find(&t.children).expect("a paragraph")
    }

    /// The inline blocks of `t`'s paragraphs, in order.
    fn atoms(t: &BoxNode) -> Vec<Node> {
        let mut v = Vec::new();
        t.walk(&mut |n| {
            if let Node::Para(p) = n {
                for i in &p.items {
                    if let Inline::Atom(a) = i {
                        v.push(a.as_ref().clone());
                    }
                }
            }
        });
        v
    }

    #[test]
    fn a_line_height_snaps_as_gpui_lays_text_out() {
        // gpui's `Window::pixel_snap`: to the device pixel, half toward
        // zero.
        assert!(close(snap_line(11.0 * 1.25 / 0.875, 2.0), 15.5));
        assert!(close(snap_line(15.75, 2.0), 15.5));
        assert!(close(snap_line(15.76, 2.0), 16.0));
        assert!(close(snap_line(15.5, 1.0), 15.0));
        assert!(close(snap_line(20.0, 1.0), 20.0));
        assert!(close(snap_line(-3.75, 2.0), -3.5));
        assert!(close(snap_line(15.7, 0.0), 15.7));
        assert!(close(snap_line(15.7, f32::NAN), 15.7));
    }

    #[test]
    fn an_inline_box_is_half_leading_around_its_font() {
        // CSS 2.1 §10.8.1: the leading (line height − A − D) split above
        // and below the glyphs; negative when the line is the shorter.
        let spec = |size| FontSpec {
            mono: false,
            weight: 400.0,
            italic: false,
            size,
        };
        let b = inline_box(ResolvedLineHeight::Factor(1.5), spec(20.0), &Fake(1.0));
        assert_eq!((b.line_height, b.above, b.below), (30.0, 21.0, 9.0));
        let b = inline_box(ResolvedLineHeight::Px(20.0), spec(40.0), &Fake(1.0));
        assert_eq!((b.line_height, b.above, b.below), (20.0, 22.0, -2.0));
        // At the device scale gpui snaps the text's line to.
        let b = inline_box(
            ResolvedLineHeight::Factor(1.25 / 0.875),
            spec(11.0),
            &Fake(2.0),
        );
        assert!(close(b.line_height, 15.5));
        assert!(close(b.above, (15.5 + 8.8 - 2.2) / 2.0));
    }

    #[test]
    fn a_lines_baseline_is_its_tallest_inline_boxes() {
        // CSS 2.1 §10.8.1: the line box spans its inline boxes (and the
        // strut) aligned on their baselines. A one-size paragraph: half
        // the leading, then the ascent.
        let m = Fake(1.0);
        let t = tree("<p>hello</p>");
        let l = para_first_line(first_para(&t), &m);
        assert!(
            close(l.height, 20.0) && close(l.baseline(), (20.0 - 14.0) / 2.0 + 11.2),
            "{l:?}"
        );
        // Its line as tall as gpui lays it out: 15.7 snaps to 15.5 at 2x.
        let t = tree(r#"<p style="line-height:15.7px">hello</p>"#);
        let l = para_first_line(first_para(&t), &Fake(2.0));
        assert!(
            close(l.height, 15.5) && close(l.baseline(), (15.5 - 14.0) / 2.0 + 11.2),
            "{l:?}"
        );
        // A 28 px word: its box (40 tall, 28.4 above) sets the baseline.
        let t = tree(r#"<p>a <span style="font-size:28px">B</span> c</p>"#);
        let l = para_first_line(first_para(&t), &m);
        assert!(close(l.baseline(), 28.4), "{l:?}");
        assert!(close(l.height, 40.0), "{l:?}");
        // A small word lies inside the strut's box: the strut's baseline.
        let t = tree(r#"<p>a <span style="font-size:8px">b</span></p>"#);
        let l = para_first_line(first_para(&t), &m);
        assert!(close(l.baseline(), 14.2) && close(l.height, 20.0), "{l:?}");
        // The first line only, and the box's padding, border and the
        // child's margin above it.
        let t = tree(
            r#"<div style="padding:6px;border:2px solid #000"><p style="margin-top:3px">x<br><span style="font-size:40px">Y</span></p></div>"#,
        );
        let Node::Box(b) = &t.children[0] else {
            panic!("{t:?}")
        };
        let l = box_first_line(b, &m).expect("a line");
        assert!(close(l.baseline(), 2.0 + 6.0 + 3.0 + 14.2), "{l:?}");
        // No line first (an image): none.
        let t = tree(r#"<div><svg width="4" height="4"><rect width="4" height="4"/></svg>x</div>"#);
        let Node::Box(b) = &t.children[0] else {
            panic!("{t:?}")
        };
        assert_eq!(box_first_line(b, &m), None);
    }

    #[test]
    fn an_inline_blocks_baseline_is_its_last_line_or_its_margin_edge() {
        // CSS 2.1 §10.8.1: an inline-block's last line box's baseline,
        // under its padding, border and margin; its bottom margin edge
        // when it has no line or clips (`overflow` not `visible`), as a
        // replaced element's.
        let m = Fake(1.0);
        let t = tree(concat!(
            r#"<p><span style="display:inline-block;padding:4px;border-bottom:2px solid #000;margin-bottom:3px">a<br>b</span>"#,
            r#"<span style="display:inline-block;overflow:hidden;padding:4px">c</span>"#,
            r#"<span style="display:inline-block;width:4px;height:4px;margin-bottom:5px"></span>"#,
            r#"<svg width="4" height="4" style="display:inline-block"><rect width="4" height="4"/></svg>"#,
            r#"<span style="display:inline-block"><span style="display:block;margin-bottom:7px">d</span></span></p>"#
        ));
        let a = atoms(&t);
        assert_eq!(a.len(), 5, "{a:?}");
        // 5.8 below the last line's baseline (20 − 14.2), then 4 + 2 + 3.
        assert!(
            close(atom_depth(&a[0], &m), 5.8 + 4.0 + 2.0 + 3.0),
            "{}",
            atom_depth(&a[0], &m)
        );
        assert!(close(last_depth(&a[0], &m).unwrap_or(0.0), 5.8 + 6.0));
        assert_eq!(atom_depth(&a[1], &m), 0.0);
        assert_eq!(atom_depth(&a[2], &m), 0.0);
        assert_eq!(last_depth(&a[2], &m), None);
        assert_eq!(atom_depth(&a[3], &m), 0.0);
        // The last block's margin counts.
        assert!(close(atom_depth(&a[4], &m), 5.8 + 7.0));
        // A row of words: its last line's lowest box.
        let t = tree(
            r#"<p><span style="display:inline-block">a<br>b <span style="font-size:40px">C</span></span></p>"#,
        );
        let a = atoms(&t);
        // The 40 px word's box: 57 tall (snapped), (57 + 32 − 8) / 2 above.
        let lh = 57.0;
        assert!(
            close(atom_depth(&a[0], &m), lh - (lh + 32.0 - 8.0) / 2.0),
            "{}",
            atom_depth(&a[0], &m)
        );
        // An inline block in that last line hanging below the strut: its
        // margin edge, 5.8 + 10 under its own baseline.
        let t = tree(concat!(
            r#"<p><span style="display:inline-block">a<br>b "#,
            r#"<span style="display:inline-block;padding-bottom:10px">c</span></span></p>"#
        ));
        let a = atoms(&t);
        assert!(
            close(atom_depth(&a[0], &m), 5.8 + 10.0),
            "{}",
            atom_depth(&a[0], &m)
        );
        // CSS Flexbox §8.5 (U08s): an inline-block whose last in-flow child
        // is a flex container sits on that flex container's last baseline.
        let t = tree(
            r#"<p><span style="display:inline-block"><span style="display:flex">e</span></span></p>"#,
        );
        assert!(
            close(atom_depth(&atoms(&t)[0], &m), 5.8),
            "{}",
            atom_depth(&atoms(&t)[0], &m)
        );
    }

    #[test]
    fn inline_block_baseline_uses_last_flex_child_baseline() {
        let m = Fake(1.0);

        // Row flex container with multiple text items, padding, border, margin:
        // uses the last flex item's baseline (28 px -> 40 tall, 28.4 above -> 11.6 below).
        let t = tree(concat!(
            r#"<p><span style="display:inline-block;padding-bottom:3px;margin-bottom:2px">"#,
            r#"<span style="display:flex;padding-bottom:4px;border-bottom:1px solid #000;margin-bottom:5px">"#,
            r#"<span>a</span><span style="font-size:28px;margin-bottom:6px">B</span>"#,
            r#"</span></span></p>"#
        ));
        assert!(
            close(
                atom_depth(&atoms(&t)[0], &m),
                11.6 + 6.0 + 4.0 + 1.0 + 5.0 + 3.0 + 2.0
            ),
            "{}",
            atom_depth(&atoms(&t)[0], &m)
        );

        // Single-line row with align-items: baseline: shared baseline of the
        // baseline-aligned items (even when the taller item comes first).
        let t = tree(concat!(
            r#"<p><span style="display:inline-block">"#,
            r#"<span style="display:flex;align-items:baseline">"#,
            r#"<span style="font-size:28px">B</span><span>a</span>"#,
            r#"</span></span></p>"#
        ));
        assert!(
            close(atom_depth(&atoms(&t)[0], &m), 11.6),
            "{}",
            atom_depth(&atoms(&t)[0], &m)
        );

        // Column flex container: last child's baseline.
        let t = tree(concat!(
            r#"<p><span style="display:inline-block">"#,
            r#"<span style="display:flex;flex-direction:column;padding-bottom:4px">"#,
            r#"<span>a</span><span style="font-size:28px">B</span>"#,
            r#"</span></span></p>"#
        ));
        assert!(
            close(atom_depth(&atoms(&t)[0], &m), 11.6 + 4.0),
            "{}",
            atom_depth(&atoms(&t)[0], &m)
        );

        // Column-reverse flex container: bottom-most item is the first child.
        let t = tree(concat!(
            r#"<p><span style="display:inline-block">"#,
            r#"<span style="display:flex;flex-direction:column-reverse;padding-bottom:4px">"#,
            r#"<span>a</span><span style="font-size:28px">B</span>"#,
            r#"</span></span></p>"#
        ));
        assert!(
            close(atom_depth(&atoms(&t)[0], &m), 5.8 + 4.0),
            "{}",
            atom_depth(&atoms(&t)[0], &m)
        );

        // Recursively nested block -> flex -> flex.
        let t = tree(concat!(
            r#"<p><span style="display:inline-block">"#,
            r#"<span style="display:block;padding-bottom:2px">"#,
            r#"<span style="display:flex;padding-bottom:3px">"#,
            r#"<span style="display:flex;padding-bottom:4px">e</span>"#,
            r#"</span></span></span></p>"#
        ));
        assert!(
            close(atom_depth(&atoms(&t)[0], &m), 5.8 + 4.0 + 3.0 + 2.0),
            "{}",
            atom_depth(&atoms(&t)[0], &m)
        );

        // Flex item with no baseline: synthesized from the item's bottom border edge.
        let t = tree(concat!(
            r#"<p><span style="display:inline-block">"#,
            r#"<span style="display:flex;padding-bottom:4px">"#,
            r#"<span style="width:10px;height:10px"></span>"#,
            r#"</span></span></p>"#
        ));
        assert!(
            close(atom_depth(&atoms(&t)[0], &m), 4.0),
            "{}",
            atom_depth(&atoms(&t)[0], &m)
        );

        // Empty flex container has no baseline: falls back to bottom margin edge.
        let t = tree(
            r#"<p><span style="display:inline-block;padding-bottom:4px"><span style="display:flex"></span></span></p>"#,
        );
        assert_eq!(atom_depth(&atoms(&t)[0], &m), 0.0);

        // Flex container with overflow: hidden clips its baseline: falls back to bottom margin edge.
        let t = tree(
            r#"<p><span style="display:inline-block;padding-bottom:4px"><span style="display:flex;overflow:hidden">e</span></span></p>"#,
        );
        assert_eq!(atom_depth(&atoms(&t)[0], &m), 0.0);
    }

    #[test]
    fn table_borders_inherit_parent_border_color_and_resolve_current_color() {
        // Parent with border-color (even with 0 border-width): table inherits it.
        let t = tree(
            r#"<div style="border-color:#ff0000"><table style="border-width:2px"><tr><td style="border-width:1px">a</td><td>b</td></tr></table></div>"#,
        );
        let tb = table_of(&t);
        assert_eq!(tb.style.border_colors, [Some([255, 0, 0, 255]); 4]);
        // Outer edges come from the table (width 2 > td's 1) -> inherited #ff0000.
        let a = &tb.rows[0].cells[0];
        assert_eq!(a.edges[0].color, Some([255, 0, 0, 255]));
        assert_eq!(a.edges[2].color, Some([255, 0, 0, 255]));
        assert_eq!(a.edges[3].color, Some([255, 0, 0, 255]));
        // Inner right edge comes from `<td>` (not `<table>`) -> page border (`None`).
        assert_eq!(a.edges[1].color, None);

        // Parent with `border-color: currentColor` and `color: #ff0000`:
        // table with `color: #0000ff` resolves inherited `currentColor` to #0000ff.
        let t = tree(
            r#"<div style="color:#ff0000;border-color:currentColor"><table style="color:#0000ff;border-width:1px"><tr><td>a</td></tr></table></div>"#,
        );
        let tb = table_of(&t);
        assert_eq!(tb.style.border_colors, [Some([0, 0, 255, 255]); 4]);
        assert_eq!(
            tb.rows[0].cells[0].cell.style.border_colors,
            [Some([0, 0, 255, 255]); 4]
        );

        // Table with its own border colour keeps it instead of inheriting.
        let t = tree(
            r#"<div style="border-color:#ff0000"><table style="border:1px solid #00ff00"><tr><td>a</td></tr></table></div>"#,
        );
        let tb = table_of(&t);
        assert_eq!(tb.style.border_colors, [Some([0, 255, 0, 255]); 4]);
        assert_eq!(
            tb.rows[0].cells[0].cell.style.border_colors,
            [Some([0, 255, 0, 255]); 4]
        );
    }
}
