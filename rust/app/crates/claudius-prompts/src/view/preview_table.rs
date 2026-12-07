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
/// columns' minima), else its columns' maxima capped to the line.
pub fn table_width(t: &TableNode, l: &TableLayout) -> (PxSize, f32) {
    let min = l.min();
    match t.style.width {
        PxSize::Px(w) => (PxSize::Px(w.max(min)), min),
        PxSize::Pct(p) => (PxSize::Pct(p), min),
        PxSize::Auto => (PxSize::Px(l.max().max(min)), min),
    }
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

/// The columns of `t`, from its cells.
pub fn measure_table(t: &TableNode, m: Measure) -> TableLayout {
    let mut cols = vec![Col::default(); t.columns];
    let mut spans = Vec::new();
    for row in &t.rows {
        for c in row.cells.iter().filter(|c| !c.placeholder) {
            // A cell's own width doesn't raise its column's minimum: a
            // fixed column wider than the line shrinks to its content, as
            // Chromium's auto layout (U08p: else the pane would scroll).
            let (mn, mut mx) = boxed_with(&c.cell, m, false);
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
    // A spanning cell spreads what its columns lack over them, in
    // proportion to their maxima (evenly when they have none).
    for (col, span, mn, mx) in spans {
        let end = (col + span).min(cols.len());
        let Some(range) = cols.get_mut(col..end) else {
            continue;
        };
        let n = range.len().max(1) as f32;
        let have_max: f32 = range.iter().map(|c| c.max).sum();
        let share = |c: &Col| {
            if have_max > 0.0 {
                c.max / have_max
            } else {
                1.0 / n
            }
        };
        let have_min: f32 = range.iter().map(|c| c.min).sum();
        if mn > have_min {
            let extra = mn - have_min;
            let shares: Vec<f32> = range.iter().map(share).collect();
            for (c, s) in range.iter_mut().zip(shares) {
                c.min += extra * s;
            }
        }
        if mx > have_max {
            let extra = mx - have_max;
            let shares: Vec<f32> = range.iter().map(share).collect();
            for (c, s) in range.iter_mut().zip(shares) {
                c.max += extra * s;
            }
        }
    }
    for c in &mut cols {
        // Whole pixels, rounded up: the layout snaps boxes to pixels, and
        // a line that fits by a fraction mustn't wrap.
        c.min = c.min.ceil();
        c.max = c.max.max(c.min).ceil();
    }
    TableLayout { cols }
}

/// A node's (min-content, max-content) width, margins included.
pub fn measure(n: &Node, m: Measure) -> (f32, f32) {
    match n {
        Node::Box(b) => boxed(b, m),
        Node::Para(p) => para(p, m),
        Node::Table(t) => {
            let l = measure_table(t, m);
            let (_, margin) = extras(&t.style);
            let (min, max) = match t.style.width {
                PxSize::Px(w) => (w.max(l.min()), w.max(l.min())),
                _ => (l.min(), l.max()),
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

fn boxed(b: &BoxNode, m: Measure) -> (f32, f32) {
    boxed_with(b, m, true)
}

/// [`boxed`], its own px width counted or not (a table cell's isn't its
/// minimum).
fn boxed_with(b: &BoxNode, m: Measure, own_width: bool) -> (f32, f32) {
    let st = &b.style;
    let (inner, margin) = extras(st);
    if own_width && let PxSize::Px(w) = st.width {
        // `box-sizing: border-box` (preflight): the width holds the
        // padding and border.
        return (w + margin, w + margin);
    }
    let kids: Vec<(f32, f32)> = b.children.iter().map(|c| measure(c, m)).collect();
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

fn para(p: &Para, m: Measure) -> (f32, f32) {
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
                let (amin, amax) = measure(n, m);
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
        let l = measure_table(&t, &seven);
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
        let l = measure_table(&t, &seven);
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
        let l = measure_table(&t, &seven);
        // 140 over 14 + 42: in proportion to the maxima (1 : 3).
        assert_eq!((l.cols[0].max, l.cols[1].max), (35.0, 105.0));
        assert_eq!((l.cols[0].min, l.cols[1].min), (35.0, 105.0));
        let f = cell_flex(&l, 0, 2);
        assert_eq!((f.basis, f.min), (PxSize::Px(140.0), 140.0));
    }

    #[test]
    fn the_table_is_its_maxima_capped_or_its_own_width() {
        let t = first_table("<table><tr><td>abc</td><td>de</td></tr></table>");
        let l = measure_table(&t, &seven);
        assert_eq!(table_width(&t, &l), (PxSize::Px(35.0), 35.0));
        let t = first_table("<table style=\"width:100%\"><tr><td>abc</td></tr></table>");
        assert_eq!(
            table_width(&t, &measure_table(&t, &seven)).0,
            PxSize::Pct(100.0)
        );
        let t = first_table("<table style=\"width:10px\"><tr><td>abc</td></tr></table>");
        assert_eq!(
            table_width(&t, &measure_table(&t, &seven)).0,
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
        let l = measure_table(&t, &seven);
        assert_eq!(l.cols[0].max, 21.0 + 10.0 + 2.0 + 6.0);
        assert_eq!((l.cols[1].min, l.cols[1].max), (50.0, 50.0));
        assert_eq!((l.cols[2].min, l.cols[2].max), (32.0, 32.0));
        assert_eq!((l.cols[3].min, l.cols[3].max), (21.0, 21.0));
    }
}
