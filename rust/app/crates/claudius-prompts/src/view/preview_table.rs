//! A preview `<table>`'s columns (U08m), as Chromium's auto table layout
//! sizes them under preflight (`border-collapse: collapse`).
//!
//! Each column has a minimum (its widest unbreakable content: a word, an
//! image, a fixed-width box) and a maximum (its content on one line), from
//! its cells ([`measure`], with the window's text system); a cell spanning
//! several columns spreads what they lack over them. A cell's px `width`
//! makes its column fixed (it doesn't grow) at that width or its minimum;
//! a percent one takes that share of the table.
//!
//! The table is then as wide as its columns' maxima, never wider than its
//! line nor narrower than their minima (or its own `width`). Each row is a
//! flex row whose cells start at their columns' maxima, shrink towards
//! their minima in proportion to what they can give up (`max - min`), and
//! grow in proportion to their maxima: the same numbers in every row, so
//! the columns line up, and the distribution Chromium makes ([`cell_flex`]).
//!
//! The collapsed borders are laid out as halves (U08k12): each cell box
//! holds half of each side's widest edge, the table's box the outer halves
//! of its outer lines. On the device's pixels a line of an odd width can't
//! split evenly; the side after it takes the extra pixel ([`border_share`]),
//! the same at measure and at layout.

use crate::preview_css::{Computed, Px, PxSize};
use crate::preview_layout::{
    BoxNode, FILL_WIDTH, Inline, Natural, Node, Para, Run, SizeSpec, TableNode, img_box,
};

/// How wide `text` draws in `run`'s font.
pub type Measure<'a> = &'a dyn Fn(&str, &Run) -> f32;

/// One column's widths.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Col {
    pub min: f32,
    pub max: f32,
    /// A cell set a px width: the column doesn't grow (unless all do).
    pub fixed: bool,
    /// A cell set a percent width: the column's share of the table.
    pub pct: Option<f32>,
}

/// A table's columns.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TableLayout {
    pub cols: Vec<Col>,
}

impl TableLayout {
    pub fn min(&self) -> f32 {
        self.cols.iter().map(|c| c.min).sum()
    }

    pub fn max(&self) -> f32 {
        self.cols.iter().map(|c| c.max).sum()
    }

    fn all_fixed(&self) -> bool {
        self.cols.iter().all(|c| c.fixed)
    }
}

/// How one cell sits in its row: the flex numbers (see the module doc).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellFlex {
    /// px, or a percent of the row ([`Col::pct`]).
    pub basis: PxSize,
    pub grow: f32,
    /// What it gives up when the row is short, in proportion to the rest.
    pub give: f32,
    pub min: f32,
}

/// The flex numbers of a cell over columns `col .. col + span`.
pub fn cell_flex(t: &TableLayout, col: usize, span: usize) -> CellFlex {
    let cols = t
        .cols
        .get(col..(col + span).min(t.cols.len()))
        .unwrap_or(&[]);
    let min: f32 = cols.iter().map(|c| c.min).sum();
    let max: f32 = cols.iter().map(|c| c.max).sum();
    let pct: Option<f32> = cols
        .iter()
        .map(|c| c.pct)
        .try_fold(0.0, |acc, p| p.map(|p| acc + p));
    let all_fixed = t.all_fixed();
    let grow: f32 = cols
        .iter()
        .filter(|c| all_fixed || !c.fixed)
        .map(|c| c.max)
        .sum();
    match pct {
        Some(p) if !cols.is_empty() => CellFlex {
            basis: PxSize::Pct(p),
            grow: 0.0,
            give: 0.0,
            min,
        },
        _ => CellFlex {
            basis: PxSize::Px(max),
            grow,
            give: (max - min).max(0.0),
            min,
        },
    }
}

/// The table's width rule: its own px or percent width (never under its
/// columns' minima), else its columns' maxima capped to the line; each
/// with the outer halves of its collapsed side lines (its border box).
pub fn table_width(t: &TableNode, l: &TableLayout, scale: f32) -> (PxSize, f32) {
    let b = table_borders(&t.style, scale);
    let edge = b[1] + b[3];
    let min = l.min() + edge;
    match t.style.width {
        PxSize::Px(w) => (PxSize::Px(w.max(min)), min),
        PxSize::Pct(p) => (PxSize::Pct(p), min),
        PxSize::Auto => (PxSize::Px((l.max() + edge).max(min)), min),
    }
}

/// One side's share of a collapsed border line at `scale` device px per
/// px (U08k12): `half` is half the line's width, what the layout gives
/// each side of it (Blink's `GetCellBorders`). The line covers a whole
/// number of device px; when that number is odd, the side `after` the
/// line takes the extra one, where the layer's edge, centred on the line
/// and snapped half up (Blink's `ToPixelSnappedRect`), lies. At 2x a
/// whole-px line splits evenly.
pub fn border_share(half: f32, after: bool, scale: f32) -> f32 {
    if half <= 0.0 || scale <= 0.0 {
        return half.max(0.0);
    }
    let whole = (2.0 * half * scale).round();
    let before = (whole / 2.0).floor();
    (if after { whole - before } else { before }) / scale
}

/// A table cell's collapsed border widths at `scale` ([`border_share`]):
/// its top and left come after their lines, its right and bottom before.
pub fn cell_borders(st: &Computed, scale: f32) -> [f32; 4] {
    let w = st.border_width;
    [
        border_share(w[0], true, scale),
        border_share(w[1], false, scale),
        border_share(w[2], false, scale),
        border_share(w[3], true, scale),
    ]
}

/// A table's own border widths at `scale`: the outer halves of its first
/// lines come before them, of its last ones after.
pub fn table_borders(st: &Computed, scale: f32) -> [f32; 4] {
    let w = st.border_width;
    [
        border_share(w[0], false, scale),
        border_share(w[1], true, scale),
        border_share(w[2], true, scale),
        border_share(w[3], false, scale),
    ]
}

fn px(p: Px) -> f32 {
    match p {
        Px::Px(v) => v,
        Px::Pct(_) => 0.0,
    }
}

fn px_size(p: PxSize) -> f32 {
    match p {
        PxSize::Px(v) => v,
        _ => 0.0,
    }
}

/// A box's horizontal padding and border, and its margins.
fn extras(st: &Computed) -> (f32, f32) {
    (
        px(st.padding[1]) + px(st.padding[3]) + st.border_width[1] + st.border_width[3],
        px_size(st.margin[1]) + px_size(st.margin[3]),
    )
}

/// The columns of `t`, from its cells, at `scale` device px per px (the
/// cells' collapsed borders split on the device's pixels: [`cell_borders`]).
pub fn measure_table(t: &TableNode, m: Measure, scale: f32) -> TableLayout {
    let mut cols = vec![Col::default(); t.columns];
    let mut spans = Vec::new();
    // The columns some cell starts in. One no cell starts in (Blink's
    // mergeable column, `table_layout_utils.cc`:32) takes nothing from the
    // cells spanning it: it stays as narrow as it can be (U08k15).
    let mut starts = vec![false; t.columns];
    for row in &t.rows {
        for c in row.cells.iter().filter(|c| !c.placeholder) {
            if let Some(s) = starts.get_mut(c.col) {
                *s = true;
            }
            // A cell's own width doesn't raise its column's minimum: a
            // fixed column wider than the line shrinks to its content, as
            // Chromium's auto layout (U08p: else the pane would scroll).
            let (mn, mx) = boxed_with(&c.cell, m, false, scale);
            // Its side borders as the layout splits them, not the halves.
            let st = &c.cell.style;
            let b = cell_borders(st, scale);
            let split = b[1] + b[3] - st.border_width[1] - st.border_width[3];
            let (mn, mut mx) = (mn + split, mx + split);
            if let PxSize::Px(w) = c.width {
                mx = w.max(mn);
            }
            if c.colspan == 1 {
                let Some(col) = cols.get_mut(c.col) else {
                    continue;
                };
                col.min = col.min.max(mn);
                col.max = col.max.max(mx);
                match c.width {
                    PxSize::Px(_) => col.fixed = true,
                    PxSize::Pct(p) => col.pct = Some(col.pct.map_or(p, |q| q.max(p))),
                    PxSize::Auto => {}
                }
            } else {
                spans.push((c.col, c.colspan, mn, mx));
            }
        }
    }
    // A spanning cell spreads what its columns lack over the ones cells
    // start in, in proportion to their maxima (evenly when they have none).
    for (col, span, mn, mx) in spans {
        let end = (col + span).min(cols.len());
        let (Some(range), Some(open)) = (cols.get_mut(col..end), starts.get(col..end)) else {
            continue;
        };
        let n = open.iter().filter(|o| **o).count().max(1) as f32;
        let have_max: f32 = range.iter().map(|c| c.max).sum();
        let shares: Vec<f32> = range
            .iter()
            .zip(open)
            .map(|(c, open)| match (*open, have_max > 0.0) {
                (false, _) => 0.0,
                (true, true) => c.max / have_max,
                (true, false) => 1.0 / n,
            })
            .collect();
        let have_min: f32 = range.iter().map(|c| c.min).sum();
        if mn > have_min {
            let extra = mn - have_min;
            for (c, s) in range.iter_mut().zip(&shares) {
                c.min += extra * s;
            }
        }
        if mx > have_max {
            let extra = mx - have_max;
            for (c, s) in range.iter_mut().zip(&shares) {
                c.max += extra * s;
            }
        }
    }
    for c in &mut cols {
        // Chromium's `LayoutUnit` (1/64 px), rounded up (U08k17).
        c.min = layout_unit_ceil(c.min);
        c.max = layout_unit_ceil(c.max.max(c.min));
    }
    TableLayout { cols }
}

/// Chromium's `LayoutUnit::FromFloatCeil`: 1/64 px, rounded up (U08k17).
pub fn layout_unit_ceil(v: f32) -> f32 {
    if !v.is_finite() || v <= 0.0 {
        return 0.0;
    }
    (v * 64.0).ceil() / 64.0
}

/// A node's (min-content, max-content) width, margins included, at
/// `scale` device px per px (a table's collapsed borders: [`border_share`]).
pub fn measure(n: &Node, m: Measure, scale: f32) -> (f32, f32) {
    match n {
        Node::Box(b) => boxed(b, m, scale),
        Node::Para(p) => para(p, m, scale),
        Node::Table(t) => {
            let l = measure_table(t, m, scale);
            let (_, margin) = extras(&t.style);
            let b = table_borders(&t.style, scale);
            let (min, max) = (l.min() + b[1] + b[3], l.max() + b[1] + b[3]);
            let (min, max) = match t.style.width {
                PxSize::Px(w) => (w.max(min), w.max(min)),
                _ => (min, max),
            };
            (min + margin, max + margin)
        }
        Node::Svg(s) => {
            let (_, margin) = extras(&s.style);
            let w = match s.width {
                SizeSpec::Px(w) => w,
                SizeSpec::Fill => 0.0,
            };
            (w + margin, w.max(if w == 0.0 { 300.0 } else { w }) + margin)
        }
        Node::Image(i) => {
            // Preflight's `max-width: 100%` makes an image compressible:
            // it gives its minimum up (CSS Sizing's compressible replaced
            // elements).
            let (_, margin) = extras(&i.style);
            let natural = image::ImageReader::with_format(std::io::Cursor::new(&i.bytes), i.format)
                .into_dimensions()
                .ok()
                .filter(|(w, h)| *w > 0 && *h > 0)
                .map(|(w, h)| Natural::Size(w as f32, h as f32));
            let w = match img_box(i.width, i.height, &i.style, natural).0 {
                SizeSpec::Px(w) => w,
                SizeSpec::Fill => FILL_WIDTH.min(300.0),
            };
            (margin, w + margin)
        }
    }
}

fn boxed(b: &BoxNode, m: Measure, scale: f32) -> (f32, f32) {
    boxed_with(b, m, true, scale)
}

/// [`boxed`], its own px width counted or not (a table cell's isn't its
/// minimum).
fn boxed_with(b: &BoxNode, m: Measure, own_width: bool, scale: f32) -> (f32, f32) {
    let st = &b.style;
    let (inner, margin) = extras(st);
    if own_width && let PxSize::Px(w) = st.width {
        // `box-sizing: border-box` (preflight): the width holds the
        // padding and border.
        return (w + margin, w + margin);
    }
    let kids: Vec<(f32, f32)> = b.children.iter().map(|c| measure(c, m, scale)).collect();
    let row = st.display.is_flex()
        && matches!(
            st.direction,
            crate::preview_css::Direction::Row | crate::preview_css::Direction::RowReverse
        );
    let (mut min, mut max) = if row {
        let gaps = px(st.column_gap) * kids.len().saturating_sub(1) as f32;
        let max = kids.iter().map(|k| k.1).sum::<f32>() + gaps;
        let min = if st.wrap {
            kids.iter().map(|k| k.0).fold(0.0, f32::max)
        } else {
            kids.iter().map(|k| k.0).sum::<f32>() + gaps
        };
        (min, max)
    } else {
        (
            kids.iter().map(|k| k.0).fold(0.0, f32::max),
            kids.iter().map(|k| k.1).fold(0.0, f32::max),
        )
    };
    if let PxSize::Px(mw) = st.min_width {
        min = min.max(mw - inner);
        max = max.max(mw - inner);
    }
    if let Some(Px::Px(mw)) = st.max_width {
        max = max.min((mw - inner).max(0.0)).max(min.min(mw - inner));
    }
    (min + inner + margin, max.max(min) + inner + margin)
}

fn para(p: &Para, m: Measure, scale: f32) -> (f32, f32) {
    let mut max: f32 = 0.0;
    let mut line: f32 = 0.0;
    let mut min: f32 = 0.0;
    let mut word: f32 = 0.0;
    for item in &p.items {
        match item {
            Inline::Run(r) => {
                line += m(&r.text, r);
                for (i, piece) in r.text.split(' ').enumerate() {
                    if i > 0 {
                        // A space: the word before it ends.
                        min = min.max(word);
                        word = 0.0;
                    }
                    if !piece.is_empty() {
                        word += m(piece, r);
                    }
                }
            }
            Inline::Break => {
                max = max.max(line);
                line = 0.0;
                min = min.max(word);
                word = 0.0;
            }
            Inline::Atom(n) => {
                let (amin, amax) = measure(n, m, scale);
                line += amax;
                min = min.max(word).max(amin);
                word = 0.0;
            }
        }
    }
    max = max.max(line);
    min = min.max(word);
    if p.text.nowrap {
        min = max;
    }
    (min, max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview_html::sanitize;
    use crate::preview_layout::build;

    /// 7 px per character, any font: enough to check the rules.
    fn seven(s: &str, _: &Run) -> f32 {
        s.chars().count() as f32 * 7.0
    }

    fn first_table(raw: &str) -> TableNode {
        let mut found = None;
        build(&sanitize(raw)).walk(&mut |n| {
            if let Node::Table(t) = n
                && found.is_none()
            {
                found = Some(t.clone());
            }
        });
        found.expect("a table")
    }

    #[test]
    fn a_column_is_its_widest_word_to_its_longest_line() {
        let t = first_table(
            "<table><tr><td>ab cdef</td><td style=\"padding:0 4px\">x</td></tr><tr><td>abcdefgh</td><td><b>yy</b> z</td></tr></table>",
        );
        let l = measure_table(&t, &seven, 2.0);
        assert_eq!(
            l.cols,
            [
                Col {
                    min: 56.0,
                    max: 56.0,
                    fixed: false,
                    pct: None
                },
                // `yy z`: 2 words; padding 8 on the first row's cell.
                Col {
                    min: 15.0,
                    max: 28.0,
                    fixed: false,
                    pct: None
                },
            ]
        );
        assert_eq!((l.min(), l.max()), (71.0, 84.0));
    }

    #[test]
    fn widths_fix_or_share_their_columns() {
        let t = first_table(
            "<table><tr><td width=\"100\">a</td><td style=\"width:30%\">b</td><td>long words here</td></tr></table>",
        );
        let l = measure_table(&t, &seven, 2.0);
        assert_eq!(
            (l.cols[0].min, l.cols[0].max, l.cols[0].fixed),
            (7.0, 100.0, true)
        );
        assert_eq!(l.cols[1].pct, Some(30.0));
        // A fixed column doesn't grow; a percent one is that share.
        assert_eq!(cell_flex(&l, 0, 1).grow, 0.0);
        assert_eq!(cell_flex(&l, 1, 1).basis, PxSize::Pct(30.0));
        let auto = cell_flex(&l, 2, 1);
        assert_eq!(
            (auto.basis, auto.grow, auto.give, auto.min),
            (PxSize::Px(105.0), 105.0, 70.0, 35.0)
        );
    }

    #[test]
    fn a_spanning_cell_spreads_what_its_columns_lack() {
        let t = first_table(
            "<table><tr><td colspan=\"2\">abcdefghijklmnopqrst</td></tr><tr><td>ab</td><td>abcdef</td></tr></table>",
        );
        let l = measure_table(&t, &seven, 2.0);
        // 140 over 14 + 42: in proportion to the maxima (1 : 3).
        assert_eq!((l.cols[0].max, l.cols[1].max), (35.0, 105.0));
        assert_eq!((l.cols[0].min, l.cols[1].min), (35.0, 105.0));
        let f = cell_flex(&l, 0, 2);
        assert_eq!((f.basis, f.min), (PxSize::Px(140.0), 140.0));
    }

    #[test]
    fn the_table_is_its_maxima_capped_or_its_own_width() {
        let t = first_table("<table><tr><td>abc</td><td>de</td></tr></table>");
        let l = measure_table(&t, &seven, 2.0);
        assert_eq!(table_width(&t, &l, 2.0), (PxSize::Px(35.0), 35.0));
        let t = first_table("<table style=\"width:100%\"><tr><td>abc</td></tr></table>");
        assert_eq!(
            table_width(&t, &measure_table(&t, &seven, 2.0), 2.0).0,
            PxSize::Pct(100.0)
        );
        let t = first_table("<table style=\"width:10px\"><tr><td>abc</td></tr></table>");
        assert_eq!(
            table_width(&t, &measure_table(&t, &seven, 2.0), 2.0).0,
            PxSize::Px(21.0)
        );
    }

    #[test]
    fn boxes_add_their_padding_border_and_margins() {
        let t = first_table(
            "<table><tr><td><div style=\"padding:0 5px;border-left:2px solid red;margin:0 3px\">abc</div></td>\
             <td><div style=\"width:50px;padding:9px\">x</div></td>\
             <td><div style=\"display:flex;gap:4px\"><span style=\"color:red\">ab</span><span style=\"color:red\">cd</span></div></td>\
             <td style=\"white-space:nowrap\">a b</td></tr></table>",
        );
        let l = measure_table(&t, &seven, 2.0);
        assert_eq!(l.cols[0].max, 21.0 + 10.0 + 2.0 + 6.0);
        assert_eq!((l.cols[1].min, l.cols[1].max), (50.0, 50.0));
        assert_eq!((l.cols[2].min, l.cols[2].max), (32.0, 32.0));
        assert_eq!((l.cols[3].min, l.cols[3].max), (21.0, 21.0));
    }

    /// U08k12: a collapsed line splits between the sides beside it, half
    /// each where the device's pixels allow; an odd number of device px
    /// leaves the extra one to the side after the line (a cell's top and
    /// left, the table's bottom and right), so the two shares always make
    /// the whole line.
    #[test]
    fn a_collapsed_line_splits_on_the_device_pixels() {
        assert_eq!(border_share(1.5, false, 2.0), 1.5);
        assert_eq!(border_share(1.5, true, 2.0), 1.5);
        assert_eq!(border_share(1.5, false, 1.0), 1.0);
        assert_eq!(border_share(1.5, true, 1.0), 2.0);
        assert_eq!(border_share(0.5, false, 1.0), 0.0);
        assert_eq!(border_share(0.5, true, 1.0), 1.0);
        assert_eq!(border_share(4.0, false, 1.0), 4.0);
        assert_eq!(border_share(0.0, true, 1.0), 0.0);
        // 5 px at 3x: 15 device px, 7 before and 8 after.
        let device = |after| (border_share(2.5, after, 3.0) * 3.0).round();
        assert_eq!((device(false), device(true)), (7.0, 8.0));
        // A cell takes the share after its top and left lines and before
        // its right and bottom ones; the table the other way round.
        let t = first_table("<table><tr><td style=\"border:3px solid red\">a</td></tr></table>");
        let cell = &t.rows[0].cells[0].cell.style;
        assert_eq!(cell_borders(cell, 1.0), [2.0, 1.0, 1.0, 2.0]);
        assert_eq!(table_borders(&t.style, 1.0), [1.0, 2.0, 2.0, 1.0]);
        assert_eq!(cell_borders(cell, 2.0), [1.5; 4]);
        assert_eq!(table_borders(&t.style, 2.0), [1.5; 4]);
    }

    /// U08k12: a cell's columns hold half of each collapsed line beside it
    /// and the table the outer halves (Chromium's `m01-2468`: 2, 4, 6 and
    /// 8 px cells), split as the layout splits them at 1x.
    #[test]
    fn collapsed_lines_measure_as_halves() {
        let t = first_table(
            "<table><tr><td style=\"border:8px solid red\">abc</td><td style=\"border:2px solid red\">de</td></tr></table>",
        );
        let l = measure_table(&t, &seven, 2.0);
        // 21 + the 8 px left line's half + the 8 px middle one's; 14 + the
        // middle's half + the 2 px right line's.
        assert_eq!((l.cols[0].max, l.cols[1].max), (29.0, 19.0));
        assert_eq!(table_width(&t, &l, 2.0), (PxSize::Px(53.0), 53.0));
        let t = first_table("<table><tr><td style=\"border:3px solid red\">abc</td></tr></table>");
        let l = measure_table(&t, &seven, 1.0);
        assert_eq!(l.cols[0].max, 21.0 + 2.0 + 1.0);
        assert_eq!(table_width(&t, &l, 1.0).0, PxSize::Px(21.0 + 3.0 + 3.0));
        let (mn, mx) = measure(&Node::Table(t.clone()), &seven, 1.0);
        assert_eq!((mn, mx), (27.0, 27.0));
        // An even line before the cell and an odd one after it: at 1x it
        // holds 1 of each (not 1 and 1.5), as the layout gives it.
        let t = first_table(
            "<table><tr><td style=\"border-left:2px solid red;border-right:3px solid red\">abc</td></tr></table>",
        );
        assert_eq!(measure_table(&t, &seven, 1.0).cols[0].max, 21.0 + 1.0 + 1.0);
        assert_eq!(measure_table(&t, &seven, 2.0).cols[0].max, 21.0 + 1.0 + 1.5);
    }

    /// U08k17: column widths round up to Chromium's `LayoutUnit` (1/64 px)
    /// rather than whole CSS pixels, avoiding up to 1 px bloat per column.
    #[test]
    fn columns_round_up_to_layout_unit_64ths_not_whole_px() {
        assert_eq!(layout_unit_ceil(0.0), 0.0);
        assert_eq!(layout_unit_ceil(-1.0), 0.0);
        assert_eq!(layout_unit_ceil(15.9375), 15.9375);
        assert_eq!(layout_unit_ceil(15.93), 15.9375);
        assert_eq!(layout_unit_ceil(7.1), (7.1_f32 * 64.0).ceil() / 64.0);

        let frac = |s: &str, _: &Run| s.chars().count() as f32 * 7.1;
        let t = first_table("<table><tr><td>a</td><td>ab</td><td>abc</td></tr></table>");
        let l = measure_table(&t, &frac, 2.0);
        let expected = [
            layout_unit_ceil(7.1),
            layout_unit_ceil(14.2),
            layout_unit_ceil(21.3),
        ];
        assert_eq!(l.cols.iter().map(|c| c.max).collect::<Vec<_>>(), expected);
        // Whole-px ceil would bloat this 3-column table to 8 + 15 + 22 = 45 px;
        // 1/64 px stays within 3/64 px of the exact sum (42.6 px).
        let total = l.max();
        assert!((total - 42.6).abs() < 3.0 / 64.0, "total={total}");
        assert_eq!(table_width(&t, &l, 2.0), (PxSize::Px(total), total));
    }

    /// U08k17: a `width: 100%` table's `flex_grow` ratios stay in 1/64 px,
    /// avoiding the ~0.5 px column drift from whole-px ceiling.
    #[test]
    fn full_width_table_flex_grow_keeps_exact_fractional_ratios() {
        let frac = |s: &str, _: &Run| s.chars().count() as f32 * 7.78;
        let t = first_table(
            "<table style=\"width:100%\"><tr><td>aaaa</td><td>aaaaaaaaaaaa</td></tr></table>",
        );
        let l = measure_table(&t, &frac, 2.0);
        let f0 = cell_flex(&l, 0, 1);
        let f1 = cell_flex(&l, 1, 1);
        // 4 * 7.78 = 31.12 -> 31.125; 12 * 7.78 = 93.36 -> 93.375: exact 1 : 3.
        assert_eq!(f0.grow, 31.125);
        assert_eq!(f1.grow, 93.375);
        assert_eq!(f1.grow / f0.grow, 3.0);
    }

    /// U08k17: a spanning cell distributes missing width in 1/64 px without
    /// accumulating whole-px rounding per spanned column.
    #[test]
    fn spanning_cells_distribute_in_fractional_layout_units() {
        let frac = |s: &str, _: &Run| s.chars().count() as f32 * 7.1;
        let t = first_table(
            "<table><tr><td colspan=\"2\" style=\"border:3px solid red\">abcdefghij</td></tr>\
             <tr><td style=\"border:3px solid red\">a</td><td style=\"border:3px solid red\">abc</td></tr></table>",
        );
        let l = measure_table(&t, &frac, 2.0);
        // Span needs 71.0 + 3.0 = 74.0; single cols have 7.1 + 3.0 = 10.1 and
        // 21.3 + 3.0 = 24.3 (sum 34.4), so 39.6 is split in proportion 10.1 : 24.3.
        let span = cell_flex(&l, 0, 2);
        let PxSize::Px(span_basis) = span.basis else {
            panic!("expected px basis");
        };
        assert_eq!(span_basis, l.cols[0].max + l.cols[1].max);
        assert!(
            (span_basis - 74.0).abs() <= 2.0 / 64.0,
            "span_basis={span_basis}"
        );
    }

    /// U08k15: a column no cell starts in (one only spanning cells cross:
    /// Blink's mergeable column) takes nothing from the spans; the
    /// columns cells start in share what they lack.
    #[test]
    fn a_column_only_spans_cross_takes_nothing_from_them() {
        let t = first_table(
            "<table><tr><td colspan=\"2\">abcdefghij</td><td>x</td></tr><tr><td colspan=\"3\">y</td></tr></table>",
        );
        assert_eq!(t.columns, 3);
        let l = measure_table(&t, &seven, 2.0);
        assert_eq!(
            l.cols.iter().map(|c| c.max).collect::<Vec<_>>(),
            [70.0, 0.0, 7.0]
        );
        // Empty columns share a span evenly, but for the one no cell
        // starts in.
        let t = first_table(
            "<table><tr><td colspan=\"3\">abcdefghijklmn</td><td>x</td></tr><tr><td colspan=\"2\"></td><td></td></tr></table>",
        );
        let l = measure_table(&t, &seven, 2.0);
        assert_eq!(
            l.cols.iter().map(|c| c.max).collect::<Vec<_>>(),
            [49.0, 0.0, 49.0, 7.0]
        );
    }
}
