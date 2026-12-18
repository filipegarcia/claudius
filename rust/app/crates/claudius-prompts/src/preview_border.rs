//! Box borders as Chromium paints them (U08k): each side in its own line
//! and colour, and `dotted` lines, as marks for the view to paint
//! (`view::preview`'s border canvas).
//!
//! GPUI's own border draws one colour, solid or dashed (in its own dash
//! pattern). A preview box whose drawn sides differ in line or colour, or
//! that is dotted or dashed (U08k1), has its border drawn from these marks
//! instead (the box keeps its border widths for
//! layout, its GPUI border transparent). The rules are Blink's
//! (`third_party/blink/renderer/core/paint/box_border_painter.cc`,
//! `platform/graphics/styled_stroke_data.cc`, read 2026-12-18):
//!
//! - **Square corners** (`BoxBorderPainter::PaintOpacityGroup` /
//!   `PaintSide` / `PaintOneBorderSide`): the visible sides are painted in
//!   order of alpha, then style (dotted and dashed before solid), then
//!   top, bottom, right, left; each side covers its whole edge strip, cut
//!   along the corner's diagonal (outer corner to inner corner: the miter)
//!   where `ComputeMiter` asks for one: the side beside it is present, won't
//!   paint over the corner later (solid and not painted yet), and differs
//!   in colour or style. A transparent side counts as painted already, so
//!   its neighbours are cut beside it.
//! - **Dotted** (`StyledStrokeData::StrokeIsDashed`, `DrawLineWithStyle`):
//!   up to 3 px wide, square dots one width long a width apart from the
//!   line's start, with `EnforceDotsAtEndpoints`'s whole dots at the ends;
//!   wider, round dots one width across, their centres spread evenly from
//!   half a width in from each end (`SelectBestDashGap`).
//! - **Dashed** sides follow `DashLengthRatio` / `DashGapRatio` and
//!   `SelectBestDashGap`, in a box of alike sides too (U08k1): Blink's
//!   `PaintBorderFastPath` takes only solid and double borders.
//! - **Rounded corners** (`kCurved` sides, `ClipBorderSidePolygon`): the
//!   ring between the outer and inner rounded rects is split at each corner
//!   where the sides differ, along the same diagonal; a dotted or dashed
//!   side's pattern runs along the closed path down the middle of the
//!   border (`DrawCurvedDashedDottedBoxSide`), starting where the top edge
//!   leaves its left corner, and each piece keeps its own side's colour.
//!
//! Differences: GPUI antialiases every path, so Chromium's hard
//! (non-antialiased) miters between same-coloured sides of different
//! styles are soft here; corner radii are GPUI's (each clamped to half the
//! box's shorter side, as the box's background is), not CSS's overlap
//! scaling; translucent sides that overlap at a corner blend twice
//! (Chromium paints them in one transparency layer); along a rounded
//! corner a dash is the ring between two cuts square to the path.

use crate::preview_css::Line;

/// A point (or a size), px from the border box's top-left corner.
pub type Pt = [f32; 2];

pub const TOP: usize = 0;
pub const RIGHT: usize = 1;
pub const BOTTOM: usize = 2;
pub const LEFT: usize = 3;

/// One side of a box's border, its colour resolved (`C`: the view's
/// colour type) and its colour's alpha (0..1) alongside.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Side<C> {
    pub width: f32,
    pub line: Line,
    pub color: C,
    pub alpha: f32,
}

impl<C> Side<C> {
    /// `UsedWidth()`: it has a width and a style that draws.
    fn present(&self) -> bool {
        self.width > 0.0 && self.line != Line::None
    }

    /// `ShouldRender()`: present and not fully transparent.
    fn visible(&self) -> bool {
        self.present() && self.alpha > 0.0
    }
}

/// A box's border: its border-box size, sides (top, right, bottom, left)
/// and corner radii (top-left, top-right, bottom-right, bottom-left, px).
#[derive(Clone, Debug, PartialEq)]
pub struct BoxBorder<C> {
    pub size: Pt,
    pub sides: [Side<C>; 4],
    pub radii: [f32; 4],
}

/// What a mark covers.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// An axis-aligned rectangle: its origin and size.
    Rect(Pt, Pt),
    /// A round dot: its centre and diameter.
    Dot(Pt, f32),
    /// Triangles that tile a piece of the border (a mitered end, a ring
    /// piece, a clipped dot).
    Tris(Vec<[Pt; 3]>),
}

/// One painted piece of a side's border, in paint order.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark<C> {
    /// The side it belongs to (a rounded box's ring piece that runs over
    /// several sides of one colour and line: its first, clockwise from
    /// the top).
    pub side: usize,
    pub color: C,
    pub shape: Shape,
}

/// The marks that draw `b`'s border, in paint order.
pub fn marks<C: Copy + PartialEq>(b: &BoxBorder<C>) -> Vec<Mark<C>> {
    // GPUI clamps each corner radius to half the shorter side (its
    // `clamp_radii_for_quad_size`), and so is the box's background.
    let max = b.size[0].min(b.size[1]).max(0.0) / 2.0;
    let radii = b.radii.map(|r| r.clamp(0.0, max));
    if radii.iter().all(|r| *r <= 0.0) {
        straight(b)
    } else {
        rounded(b, radii)
    }
}

// ---------------------------------------------------------------------------
// Lines (Blink's `StyledStrokeData` and `DrawLineWithStyle`).

/// `SelectBestDashGap`: the gap (near `gap`) that fits a whole number of
/// dashes of `dash` into `len`, ending on a dash for an open path.
pub fn select_best_dash_gap(len: f32, dash: f32, gap: f32, closed: bool) -> f32 {
    let available = if closed { len } else { len + gap };
    let min_dashes = (available / (dash + gap)).floor();
    let max_dashes = min_dashes + 1.0;
    let min_gaps = if closed { min_dashes } else { min_dashes - 1.0 };
    let max_gaps = if closed { max_dashes } else { max_dashes - 1.0 };
    let min_gap = (len - min_dashes * dash) / min_gaps;
    let max_gap = (len - max_dashes * dash) / max_gaps;
    if max_gap <= 0.0 || (min_gap - gap).abs() < (max_gap - gap).abs() {
        min_gap
    } else {
        max_gap
    }
}

/// A dash pattern's `(on, off)` intervals over a path of `len` (Blink's
/// `DashEffectFromStrokeStyle` for a dashed or narrow dotted stroke);
/// `None` draws the path solid.
fn intervals(len: f32, dash: f32, gap: f32, adjust: bool, closed: bool) -> Option<(f32, f32)> {
    if len <= dash * 2.0 {
        // No room for dashes.
        return None;
    }
    let mut two = 2.0 * dash + gap;
    if closed {
        two += gap;
    }
    if len <= two {
        // Exactly two dashes, sized in proportion.
        let m = len / two;
        return Some((dash * m, gap * m));
    }
    let gap = if adjust {
        select_best_dash_gap(len, dash, gap, closed)
    } else {
        gap
    };
    Some((dash, gap))
}

/// `[start, end)` runs of `(on, off)` from `from` up to `to`, the last
/// one cut at `to` (Skia's dash path effect, phase 0).
fn runs(from: f32, to: f32, on_off: Option<(f32, f32)>, out: &mut Vec<[f32; 2]>) {
    match on_off {
        None => {
            if to > from {
                out.push([from, to]);
            }
        }
        Some((on, off)) => {
            let mut x = from;
            while x < to {
                out.push([x, (x + on).min(to)]);
                x += on + off;
            }
        }
    }
}

/// A dotted line `w` (1-3) px wide and `len` px long as Chromium draws it:
/// `[start, end)` runs along the line (each one `w` thick). The pattern is
/// one width on, one off from the start; `EnforceDotsAtEndpoints` then
/// moves the start (and maybe the end) so both ends get a whole dot.
pub fn square_dots(len: i32, w: i32) -> Vec<[f32; 2]> {
    let on_off = intervals(len as f32, w as f32, w as f32, false, false);
    let (mod4, mod6) = (len.rem_euclid(4), len.rem_euclid(6));
    let (mut start_dot, mut start_growth, mut start_offset) = (false, 0, 0);
    let (mut end_dot, mut end_growth) = (false, 0);
    if (w == 1 && len % 2 == 0) || (w == 3 && mod6 == 0) {
        // One more pixel on the first dot.
        start_dot = true;
        start_growth = 1;
        start_offset = 1;
    }
    if (w == 2 && (mod4 == 0 || mod4 == 1)) || (w == 3 && (mod6 == 1 || mod6 == 2)) {
        // One pixel less in the first gap.
        start_dot = true;
        start_offset = -1;
    }
    if (w == 2 && mod4 == 0) || (w == 3 && mod6 == 1) {
        // One pixel less in the last gap.
        end_dot = true;
    }
    if (w == 2 && mod4 == 3) || (w == 3 && (mod6 == 4 || mod6 == 5)) {
        // One more pixel in the first gap.
        start_dot = true;
        start_offset = 1;
    }
    if w == 3 && mod6 == 5 {
        end_dot = true;
    } else if w == 3 && mod6 == 0 {
        end_dot = true;
        end_growth = 1;
    }
    let mut out = Vec::new();
    let (mut p1, mut p2) = (0, len);
    if start_dot {
        out.push([0.0, (w + start_growth) as f32]);
        p1 = 2 * w + start_offset;
    }
    if end_dot {
        out.push([(len - w - end_growth) as f32, len as f32]);
        p2 = len - (w + end_growth + 1);
    }
    runs(p1 as f32, p2 as f32, on_off, &mut out);
    out
}

/// A dotted line `w` (> 3) px wide and `len` px long: its round dots'
/// centres along the line (each `w` across). The caps' half widths come
/// off both ends; the centres spread evenly over what is left, about two
/// widths apart.
pub fn round_dots(len: i32, w: i32) -> Vec<f32> {
    let (l, w) = (len as f32, w as f32);
    let (from, to) = (w / 2.0, l - w / 2.0);
    if l < 2.0 * w {
        // Not enough room for two: one dot.
        return vec![from];
    }
    // The epsilon is Blink's: it keeps the end dot from rounding away.
    let step = select_best_dash_gap(l, w, w, false) + w - 0.01;
    let mut out = Vec::new();
    let mut x = from;
    while x <= to + 1e-3 {
        out.push(x);
        x += step;
    }
    out
}

/// A dashed line `w` px wide and `len` px long: `[start, end)` dashes,
/// three widths on and two off (two on and one off from 3 px up), the gap
/// stretched to end on a whole dash.
pub fn dashes(len: i32, w: i32) -> Vec<[f32; 2]> {
    let (l, wf) = (len as f32, w as f32);
    let (dash, gap) = dash_lengths(wf);
    let mut out = Vec::new();
    runs(0.0, l, intervals(l, dash, gap, true, false), &mut out);
    out
}

/// `DashLengthRatio` / `DashGapRatio`.
fn dash_lengths(w: f32) -> (f32, f32) {
    if w >= 3.0 {
        (2.0 * w, w)
    } else {
        (3.0 * w, 2.0 * w)
    }
}

// ---------------------------------------------------------------------------
// Square corners.

/// kStylePriority: dotted and dashed paint before solid.
fn style_priority(l: Line) -> u8 {
    match l {
        Line::Solid => 3,
        Line::Dashed | Line::Dotted => 1,
        Line::None => 0,
    }
}

/// kSidePriority: top, bottom, right, left.
const SIDE_PRIORITY: [u8; 4] = [0, 2, 1, 3];

/// The two sides beside `side`, by the corner they share: the first one
/// at the side's start (left of the top and bottom, top of the sides).
fn adjacent(side: usize) -> [usize; 2] {
    match side {
        TOP | BOTTOM => [LEFT, RIGHT],
        _ => [TOP, BOTTOM],
    }
}

/// The corner (top-left 0, clockwise) two sides share.
fn corner_of(a: usize, b: usize) -> usize {
    match (a.min(b), a.max(b)) {
        (TOP, LEFT) => 0,
        (TOP, RIGHT) => 1,
        (RIGHT, BOTTOM) => 2,
        _ => 3,
    }
}

/// The present widths (0 where a side draws nothing).
fn widths<C>(sides: &[Side<C>; 4]) -> [f32; 4] {
    std::array::from_fn(|i| {
        if sides[i].present() {
            sides[i].width
        } else {
            0.0
        }
    })
}

/// Corner `c`'s miter line: its outer corner and the inner (padding-box)
/// corner, which every corner's cut runs through.
fn miter_line(c: usize, size: Pt, w: [f32; 4]) -> (Pt, Pt) {
    let [width, height] = size;
    match c {
        0 => ([0.0, 0.0], [w[LEFT], w[TOP]]),
        1 => ([width, 0.0], [width - w[RIGHT], w[TOP]]),
        2 => ([width, height], [width - w[RIGHT], height - w[BOTTOM]]),
        _ => ([0.0, height], [w[LEFT], height - w[BOTTOM]]),
    }
}

/// Which side of corner `c`'s miter line `p` is on: positive toward the
/// side before the corner (clockwise), negative toward the one after.
fn miter_side(line: (Pt, Pt), p: Pt) -> f32 {
    let (o, i) = line;
    (i[0] - o[0]) * (p[1] - o[1]) - (i[1] - o[1]) * (p[0] - o[0])
}

/// A half-plane: points where `sign * miter_side(line, p) >= 0`.
#[derive(Clone, Copy, Debug)]
struct Half {
    line: (Pt, Pt),
    sign: f32,
}

impl Half {
    /// The part of corner `c`'s neighbourhood that belongs to `side`.
    fn of(c: usize, side: usize, size: Pt, w: [f32; 4]) -> Half {
        // The side after the corner (clockwise) is side `c`.
        Half {
            line: miter_line(c, size, w),
            sign: if side == c { -1.0 } else { 1.0 },
        }
    }

    fn eval(&self, p: Pt) -> f32 {
        self.sign * miter_side(self.line, p)
    }
}

/// `ComputeMiter`: whether `side` is cut along its corner with `adj`.
fn miter<C: PartialEq>(sides: &[Side<C>; 4], side: usize, adj: usize, done: &[bool; 4]) -> bool {
    let (s, a) = (&sides[side], &sides[adj]);
    if !a.present() {
        return false;
    }
    // A solid side still to come paints over the corner.
    if !done[adj] && a.line == Line::Solid {
        return false;
    }
    let colors_match = a.visible() && s.color == a.color;
    let dotted_or_dashed = |l: Line| matches!(l, Line::Dotted | Line::Dashed);
    !colors_match || dotted_or_dashed(s.line) != dotted_or_dashed(a.line) || s.line != a.line
}

fn straight<C: Copy + PartialEq>(b: &BoxBorder<C>) -> Vec<Mark<C>> {
    let s = &b.sides;
    let w = widths(s);
    let [width, height] = b.size;
    let mut order: Vec<usize> = (0..4).filter(|i| s[*i].visible()).collect();
    order.sort_by(|x, y| {
        let key = |i: usize| (style_priority(s[i].line), SIDE_PRIORITY[i]);
        s[*x]
            .alpha
            .total_cmp(&s[*y].alpha)
            .then(key(*x).cmp(&key(*y)))
    });
    // Missing and transparent sides count as painted already.
    let mut done: [bool; 4] = std::array::from_fn(|i| !s[i].visible());
    let mut out = Vec::new();
    for side in order {
        let clips: Vec<Half> = adjacent(side)
            .into_iter()
            .filter(|a| miter(s, side, *a, &done))
            .map(|a| Half::of(corner_of(side, a), side, b.size, w))
            .collect();
        let t = w[side];
        // The side's strip: the whole edge, corners included.
        let (origin, size) = match side {
            TOP => ([0.0, 0.0], [width, t]),
            BOTTOM => ([0.0, height - t], [width, t]),
            LEFT => ([0.0, 0.0], [t, height]),
            _ => ([width - t, 0.0], [t, height]),
        };
        let shapes = match s[side].line {
            Line::Solid => vec![Shape::Rect(origin, size)],
            line => line_shapes(side, origin, size, line, t),
        };
        out.extend(shapes.into_iter().filter_map(|shape| {
            clip(shape, &clips).map(|shape| Mark {
                side,
                color: s[side].color,
                shape,
            })
        }));
        done[side] = true;
    }
    out
}

/// A dotted or dashed side's strip `origin` / `size`, `t` thick, as the
/// shapes of its line (drawn left to right, top to bottom).
fn line_shapes(side: usize, origin: Pt, size: Pt, line: Line, t: f32) -> Vec<Shape> {
    let across = side == TOP || side == BOTTOM;
    let len = if across { size[0] } else { size[1] }.round() as i32;
    let w = t.round().max(1.0) as i32;
    let along = |a: f32, b: f32| -> Shape {
        if across {
            Shape::Rect([origin[0] + a, origin[1]], [b - a, t])
        } else {
            Shape::Rect([origin[0], origin[1] + a], [t, b - a])
        }
    };
    match line {
        Line::Dotted if w > 3 => round_dots(len, w)
            .into_iter()
            .map(|x| {
                let c = if across {
                    [origin[0] + x, origin[1] + t / 2.0]
                } else {
                    [origin[0] + t / 2.0, origin[1] + x]
                };
                Shape::Dot(c, w as f32)
            })
            .collect(),
        Line::Dotted => square_dots(len, w)
            .into_iter()
            .map(|[a, b]| along(a, b))
            .collect(),
        _ => dashes(len, w)
            .into_iter()
            .map(|[a, b]| along(a, b))
            .collect(),
    }
}

// ---------------------------------------------------------------------------
// Clipping.

/// The corners of a dot's outline (enough for a few px across).
const DOT_SIDES: usize = 24;

fn polygon(shape: &Shape) -> Vec<Pt> {
    match shape {
        Shape::Rect([x, y], [w, h]) => vec![[*x, *y], [x + w, *y], [x + w, y + h], [*x, y + h]],
        Shape::Dot([x, y], d) => (0..DOT_SIDES)
            .map(|k| {
                let a = k as f32 / DOT_SIDES as f32 * std::f32::consts::TAU;
                [x + d / 2.0 * a.cos(), y + d / 2.0 * a.sin()]
            })
            .collect(),
        Shape::Tris(_) => Vec::new(),
    }
}

/// `shape` cut to the half-planes (each a miter): itself when wholly
/// inside, `None` when wholly outside, else the part inside as triangles.
fn clip(shape: Shape, clips: &[Half]) -> Option<Shape> {
    if clips.is_empty() {
        return Some(shape);
    }
    let pts = match &shape {
        Shape::Tris(tris) => {
            let tris: Vec<[Pt; 3]> = tris
                .iter()
                .flat_map(|t| fan(&clip_polygon(t.to_vec(), clips)))
                .collect();
            return (!tris.is_empty()).then_some(Shape::Tris(tris));
        }
        _ => polygon(&shape),
    };
    let inside = |p: &Pt| clips.iter().all(|h| h.eval(*p) >= 0.0);
    let all_in = match &shape {
        // A dot is wholly inside when its centre is a radius in.
        Shape::Dot(c, d) => clips.iter().all(|h| {
            let (o, i) = h.line;
            let len = ((i[0] - o[0]).powi(2) + (i[1] - o[1]).powi(2)).sqrt();
            len > 0.0 && h.eval(*c) / len >= d / 2.0
        }),
        _ => pts.iter().all(inside),
    };
    if all_in {
        return Some(shape);
    }
    let tris = fan(&clip_polygon(pts, clips));
    (!tris.is_empty()).then_some(Shape::Tris(tris))
}

/// Sutherland-Hodgman: `pts` (convex) cut to each half-plane in turn.
fn clip_polygon(mut pts: Vec<Pt>, clips: &[Half]) -> Vec<Pt> {
    for h in clips {
        if pts.is_empty() {
            break;
        }
        let mut next = Vec::with_capacity(pts.len() + 2);
        for k in 0..pts.len() {
            let (a, b) = (pts[k], pts[(k + 1) % pts.len()]);
            let (fa, fb) = (h.eval(a), h.eval(b));
            if fa >= 0.0 {
                next.push(a);
            }
            if (fa >= 0.0) != (fb >= 0.0) {
                let t = fa / (fa - fb);
                next.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
            }
        }
        pts = next;
    }
    pts
}

/// A convex polygon as a triangle fan (degenerate triangles dropped).
fn fan(pts: &[Pt]) -> Vec<[Pt; 3]> {
    (1..pts.len().saturating_sub(1))
        .map(|k| [pts[0], pts[k], pts[k + 1]])
        .filter(|t| area(t).abs() > 1e-6)
        .collect()
}

/// A triangle's signed area.
pub fn area(t: &[Pt; 3]) -> f32 {
    ((t[1][0] - t[0][0]) * (t[2][1] - t[0][1]) - (t[2][0] - t[0][0]) * (t[1][1] - t[0][1])) / 2.0
}

// ---------------------------------------------------------------------------
// Rounded corners.

/// A rounded rect: its edges (left, top, right, bottom) and each corner's
/// `(rx, ry)` (top-left, clockwise).
#[derive(Clone, Copy, Debug)]
struct RRect {
    edges: [f32; 4],
    radii: [Pt; 4],
}

impl RRect {
    /// Corner `c`'s arc at `t` (0: where it leaves the side before it,
    /// clockwise; 1: where it meets the side after).
    fn at(&self, c: usize, t: f32) -> Pt {
        let [x0, y0, x1, y1] = self.edges;
        let [rx, ry] = self.radii[c];
        let a = t * std::f32::consts::FRAC_PI_2;
        let (s, k) = a.sin_cos();
        match c {
            0 => [x0 + rx - rx * k, y0 + ry - ry * s],
            1 => [x1 - rx + rx * s, y0 + ry - ry * k],
            2 => [x1 - rx + rx * k, y1 - ry + ry * s],
            _ => [x0 + rx - rx * s, y1 - ry + ry * k],
        }
    }

    /// How many segments corner `c`'s arc gets: about 0.05 px off the true
    /// curve.
    fn segments(&self, c: usize) -> usize {
        let r = self.radii[c][0].max(self.radii[c][1]);
        if r <= 0.0 {
            return 1;
        }
        ((std::f32::consts::FRAC_PI_2 / (0.4 / r).sqrt()).ceil() as usize).clamp(1, 64)
    }

    /// Where corner `c`'s arc crosses its miter line `line` (the arc's
    /// side of the line changes once, from the side before to the side
    /// after).
    fn cut(&self, c: usize, line: (Pt, Pt)) -> f32 {
        let after = |t: f32| miter_side(line, self.at(c, t)) <= 0.0;
        if after(0.0) {
            return 0.0;
        }
        if !after(1.0) {
            return 1.0;
        }
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        for _ in 0..40 {
            let mid = (lo + hi) / 2.0;
            if after(mid) {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        hi
    }
}

/// The sides' outer, inner and centre rounded rects.
fn rrects(size: Pt, w: [f32; 4], radii: [f32; 4]) -> [RRect; 3] {
    let [width, height] = size;
    let inset = |k: f32| -> RRect {
        let e = [
            w[LEFT] * k,
            w[TOP] * k,
            (width - w[RIGHT] * k).max(w[LEFT] * k),
            (height - w[BOTTOM] * k).max(w[TOP] * k),
        ];
        // Each corner's radius less the widths of its two sides.
        let (h, v) = ([LEFT, RIGHT, RIGHT, LEFT], [TOP, TOP, BOTTOM, BOTTOM]);
        RRect {
            edges: e,
            radii: std::array::from_fn(|c| {
                [
                    (radii[c] - w[h[c]] * k).max(0.0),
                    (radii[c] - w[v[c]] * k).max(0.0),
                ]
            }),
        }
    };
    [inset(0.0), inset(1.0), inset(0.5)]
}

/// What makes consecutive sides one piece of a rounded border: present,
/// with the same line, colour and (when patterned) width.
fn same<C: PartialEq>(a: &Side<C>, b: &Side<C>) -> bool {
    a.present()
        && b.present()
        && a.line == b.line
        && a.color == b.color
        && (a.line == Line::Solid || a.width.round() == b.width.round())
}

/// A run of sides that share one piece: from corner `from` (its first
/// side's start) clockwise through `count` sides; `closed` when it is the
/// whole ring.
struct Run {
    from: usize,
    count: usize,
    closed: bool,
}

/// The corners where the border is cut: the sides on either side differ.
fn runs_of<C: PartialEq>(sides: &[Side<C>; 4]) -> Vec<Run> {
    let cut = |c: usize| !same(&sides[(c + 3) % 4], &sides[c]);
    let cuts: Vec<usize> = (0..4).filter(|c| cut(*c)).collect();
    if cuts.is_empty() {
        return vec![Run {
            from: 0,
            count: 4,
            closed: true,
        }];
    }
    cuts.iter()
        .enumerate()
        .map(|(k, &c)| {
            let next = cuts[(k + 1) % cuts.len()];
            let count = (next + 4 - c - 1) % 4 + 1;
            Run {
                from: c,
                count,
                closed: false,
            }
        })
        .collect()
}

fn rounded<C: Copy + PartialEq>(b: &BoxBorder<C>, radii: [f32; 4]) -> Vec<Mark<C>> {
    let s = &b.sides;
    let w = widths(s);
    let [outer, inner, centre] = rrects(b.size, w, radii);
    let lines: [(Pt, Pt); 4] = std::array::from_fn(|c| miter_line(c, b.size, w));
    let mut out = Vec::new();
    for run in runs_of(s) {
        let side = run.from;
        if !s[side].visible() {
            continue;
        }
        let color = s[side].color;
        match s[side].line {
            Line::Solid => {
                let tris = ring(&outer, &inner, &lines, &run);
                if !tris.is_empty() {
                    out.push(Mark {
                        side,
                        color,
                        shape: Shape::Tris(tris),
                    });
                }
            }
            line => {
                let path = Loop::new(&centre);
                for shape in path_shapes(&path, &lines, &run, line, w[side], b.size, w) {
                    out.push(Mark { side, color, shape });
                }
            }
        }
    }
    out
}

/// A run's piece of the ring between `outer` and `inner`, as triangles.
fn ring(outer: &RRect, inner: &RRect, lines: &[(Pt, Pt); 4], run: &Run) -> Vec<[Pt; 3]> {
    // Each corner the run passes: its arc span on both rects, sampled at
    // the same count so the samples pair up.
    let mut o: Vec<Pt> = Vec::new();
    let mut i: Vec<Pt> = Vec::new();
    let corners = if run.closed { 4 } else { run.count + 1 };
    for k in 0..corners {
        let c = (run.from + k) % 4;
        let (to, ti) = (outer.cut(c, lines[c]), inner.cut(c, lines[c]));
        // The run's start corner from its cut on; its end corner up to it.
        let (o0, o1, i0, i1) = if run.closed {
            (0.0, 1.0, 0.0, 1.0)
        } else if k == 0 {
            (to, 1.0, ti, 1.0)
        } else if k == corners - 1 {
            (0.0, to, 0.0, ti)
        } else {
            (0.0, 1.0, 0.0, 1.0)
        };
        let n = outer.segments(c).max(inner.segments(c));
        for j in 0..=n {
            let f = j as f32 / n as f32;
            o.push(outer.at(c, o0 + (o1 - o0) * f));
            i.push(inner.at(c, i0 + (i1 - i0) * f));
        }
    }
    if run.closed {
        o.push(o[0]);
        i.push(i[0]);
    }
    let mut tris = Vec::new();
    for k in 0..o.len().saturating_sub(1) {
        for t in [[o[k], o[k + 1], i[k + 1]], [o[k], i[k + 1], i[k]]] {
            if area(&t).abs() > 1e-6 {
                tris.push(t);
            }
        }
    }
    tris
}

/// The closed path down the middle of a rounded border, clockwise from
/// where the top edge leaves the top-left corner, with each point's
/// distance along it.
struct Loop {
    pts: Vec<Pt>,
    at: Vec<f32>,
    /// Each point's outward normal (its two segments' averaged).
    nrm: Vec<Pt>,
    /// Each corner's span of points.
    corner: [(usize, usize); 4],
}

impl Loop {
    fn new(r: &RRect) -> Loop {
        let mut pts = vec![r.at(0, 1.0)];
        let mut corner = [(0, 0); 4];
        for c in [1, 2, 3, 0] {
            let n = r.segments(c);
            let start = pts.len();
            for j in 0..=n {
                pts.push(r.at(c, j as f32 / n as f32));
            }
            corner[c] = (start, pts.len() - 1);
        }
        let mut at = vec![0.0];
        for k in 1..pts.len() {
            at.push(at[k - 1] + dist(pts[k - 1], pts[k]));
        }
        // Clockwise in y-down space: outward is the direction turned left.
        let segs = pts.len() - 1;
        let seg_normal = |k: usize| -> Option<Pt> {
            let (a, b) = (pts[k], pts[k + 1]);
            let d = dist(a, b);
            (d > 1e-6).then(|| [(b[1] - a[1]) / d, -(b[0] - a[0]) / d])
        };
        let near = |from: usize, step: usize| -> Pt {
            (0..segs)
                .map(|j| (from + step * j) % segs)
                .find_map(seg_normal)
                .unwrap_or([0.0, -1.0])
        };
        let nrm = (0..pts.len())
            .map(|v| {
                // The segments before and after the point (the loop wraps).
                let before = near((v + segs - 1) % segs, segs - 1);
                let after = near(v % segs, 1);
                unit([before[0] + after[0], before[1] + after[1]]).unwrap_or(after)
            })
            .collect();
        Loop {
            pts,
            at,
            nrm,
            corner,
        }
    }

    fn len(&self) -> f32 {
        *self.at.last().unwrap_or(&0.0)
    }

    /// The point `s` along, and the outward normal there.
    fn point(&self, s: f32) -> (Pt, Pt) {
        let l = self.len();
        let s = if l > 0.0 { s.rem_euclid(l) } else { 0.0 };
        let k = self
            .at
            .partition_point(|a| *a <= s)
            .clamp(1, self.pts.len().max(2) - 1);
        let (a, b) = (self.pts[k - 1], self.pts[k]);
        let seg = self.at[k] - self.at[k - 1];
        let f = if seg > 0.0 {
            (s - self.at[k - 1]) / seg
        } else {
            0.0
        };
        let p = [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f];
        let (na, nb) = (self.nrm[k - 1], self.nrm[k]);
        let n = unit([na[0] + (nb[0] - na[0]) * f, na[1] + (nb[1] - na[1]) * f]).unwrap_or(na);
        (p, n)
    }

    /// How far along the path corner `c`'s miter line crosses it.
    fn cut(&self, c: usize, line: (Pt, Pt)) -> f32 {
        let (from, to) = self.corner[c];
        for k in from..to {
            let (fa, fb) = (
                miter_side(line, self.pts[k]),
                miter_side(line, self.pts[k + 1]),
            );
            if fa > 0.0 && fb <= 0.0 {
                let t = fa / (fa - fb);
                return self.at[k] + (self.at[k + 1] - self.at[k]) * t;
            }
        }
        if miter_side(line, self.pts[from]) <= 0.0 {
            self.at[from]
        } else {
            self.at[to]
        }
    }
}

fn dist(a: Pt, b: Pt) -> f32 {
    ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt()
}

fn unit(v: Pt) -> Option<Pt> {
    let d = dist([0.0, 0.0], v);
    (d > 1e-6).then(|| [v[0] / d, v[1] / d])
}

/// A dotted or dashed run of a rounded border: its line's pattern over the
/// whole middle path (`width` its first side's), the pieces outside the
/// run dropped and those across its cuts cut along the miter.
fn path_shapes(
    path: &Loop,
    lines: &[(Pt, Pt); 4],
    run: &Run,
    line: Line,
    width: f32,
    size: Pt,
    w: [f32; 4],
) -> Vec<Shape> {
    let l = path.len();
    let t = width.round().max(1.0);
    // `[a, b)` spans along the path, or dot centres.
    let mut spans = Vec::new();
    let mut dots = Vec::new();
    match line {
        Line::Dotted if t > 3.0 => {
            if l < 2.0 * t {
                dots.push(0.0);
            } else {
                let step = select_best_dash_gap(l, t, t, true) + t - 0.01;
                let mut s = 0.0;
                // Skia's last dot lands on the first one again: left out.
                while s < l - step / 2.0 {
                    dots.push(s);
                    s += step;
                }
            }
        }
        Line::Dotted => runs(0.0, l, intervals(l, t, t, false, true), &mut spans),
        _ => {
            let (dash, gap) = dash_lengths(t);
            runs(0.0, l, intervals(l, dash, gap, true, true), &mut spans);
        }
    }
    // The run's span along the path, and the cuts at its ends.
    let (lo, hi, clips) = if run.closed {
        (0.0, l, Vec::new())
    } else {
        let end = (run.from + run.count) % 4;
        let lo = path.cut(run.from, lines[run.from]);
        let mut hi = path.cut(end, lines[end]);
        if hi <= lo {
            hi += l;
        }
        let first = run.from;
        let last = (run.from + run.count - 1) % 4;
        let clips = vec![
            Half::of(run.from, first, size, w),
            Half::of(end, last, size, w),
        ];
        (lo, hi, clips)
    };
    // Where a piece `[a, b]` falls: inside the run, outside, or across
    // one of its ends.
    let place = |a: f32, b: f32| -> Option<bool> {
        if run.closed {
            return Some(false);
        }
        let mut across = false;
        let mut seen = false;
        for shift in [-l, 0.0, l] {
            let (a, b) = (a + shift, b + shift);
            if b <= lo || a >= hi {
                continue;
            }
            seen = true;
            across |= a < lo || b > hi;
        }
        seen.then_some(across)
    };
    let mut out = Vec::new();
    for [a, b] in spans {
        let Some(across) = place(a, b) else { continue };
        let shape = Shape::Tris(ribbon(path, a, b, t / 2.0));
        let shape = if across {
            clip(shape, &clips)
        } else {
            Some(shape)
        };
        out.extend(shape);
    }
    for s in dots {
        let Some(across) = place(s - t / 2.0, s + t / 2.0) else {
            continue;
        };
        let dot = Shape::Dot(path.point(s).0, t);
        let shape = if across { clip(dot, &clips) } else { Some(dot) };
        out.extend(shape);
    }
    out
}

/// The band `half` either side of `path` from `a` to `b`, as triangles.
fn ribbon(path: &Loop, a: f32, b: f32, half: f32) -> Vec<[Pt; 3]> {
    let mut at = vec![a];
    // The path's own points in between keep the band on the curve.
    let l = path.len();
    for k in 0..path.at.len() {
        for shift in [0.0, l] {
            let s = path.at[k] + shift;
            if s > a && s < b {
                at.push(s);
            }
        }
    }
    at.push(b);
    at.sort_by(f32::total_cmp);
    at.dedup();
    let side = |s: f32, k: f32| {
        let (p, n) = path.point(s);
        [p[0] + n[0] * half * k, p[1] + n[1] * half * k]
    };
    let mut tris = Vec::new();
    for pair in at.windows(2) {
        let (o0, o1) = (side(pair[0], 1.0), side(pair[1], 1.0));
        let (i0, i1) = (side(pair[0], -1.0), side(pair[1], -1.0));
        for t in [[o0, o1, i1], [o0, i1, i0]] {
            if area(&t).abs() > 1e-6 {
                tris.push(t);
            }
        }
    }
    tris
}

#[cfg(test)]
mod tests {
    use super::*;

    type C = [u8; 4];
    const RED: C = [255, 0, 0, 255];
    const BLUE: C = [0, 0, 255, 255];
    const GREEN: C = [0, 128, 0, 255];
    const CLEAR: C = [0, 0, 255, 0];

    fn side(width: f32, line: Line, color: C) -> Side<C> {
        Side {
            width,
            line,
            color,
            alpha: f32::from(color[3]) / 255.0,
        }
    }

    fn boxed(size: Pt, sides: [Side<C>; 4], radius: f32) -> BoxBorder<C> {
        BoxBorder {
            size,
            sides,
            radii: [radius; 4],
        }
    }

    /// The area a mark covers.
    fn mark_area(m: &Mark<C>) -> f32 {
        match &m.shape {
            Shape::Rect(_, [w, h]) => w * h,
            Shape::Dot(_, d) => std::f32::consts::PI * d * d / 4.0,
            Shape::Tris(t) => t.iter().map(|t| area(t).abs()).sum(),
        }
    }

    /// Whether `p` is covered by `m`.
    fn covers(m: &Mark<C>, p: Pt) -> bool {
        match &m.shape {
            Shape::Rect([x, y], [w, h]) => {
                p[0] >= *x && p[0] <= x + w && p[1] >= *y && p[1] <= y + h
            }
            Shape::Dot(c, d) => dist(*c, p) <= d / 2.0,
            Shape::Tris(t) => t.iter().any(|t| {
                let s =
                    |a: Pt, b: Pt| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
                let (d1, d2, d3) = (s(t[0], t[1]), s(t[1], t[2]), s(t[2], t[0]));
                !((d1 < 0.0 || d2 < 0.0 || d3 < 0.0) && (d1 > 0.0 || d2 > 0.0 || d3 > 0.0))
            }),
        }
    }

    /// The colour painted last at `p`.
    fn color_at(ms: &[Mark<C>], p: Pt) -> Option<C> {
        ms.iter().rev().find(|m| covers(m, p)).map(|m| m.color)
    }

    #[test]
    fn the_dash_gap_fits_whole_dashes() {
        // 454 px of 1-px dashes: 228 dashes, gaps a hair under 1.
        let g = select_best_dash_gap(454.0, 1.0, 1.0, false);
        assert!((g - 226.0 / 227.0).abs() < 1e-5, "{g}");
        // 450 px of 4-px dots: 57 of them, 56 gaps.
        let g = select_best_dash_gap(454.0, 4.0, 4.0, false);
        assert!((g - 226.0 / 56.0).abs() < 1e-4, "{g}");
        // Closed: as many gaps as dashes; 13 dashes (gap 3.69) beat 12
        // (gap 4.33).
        let g = select_best_dash_gap(100.0, 4.0, 4.0, true);
        assert!((g - 48.0 / 13.0).abs() < 1e-5, "{g}");
    }

    /// Chromium's dotted lines, measured on its screenshots of 1, 2 and
    /// 3 px dotted boxes (U08k): positions along the side from the box's
    /// edge.
    #[test]
    fn narrow_dots_are_squares_with_whole_dots_at_the_ends() {
        // 1 px, an even length: the first dot is two pixels, then every
        // other pixel from 3 on.
        let d = square_dots(454, 1);
        assert_eq!(d[0], [0.0, 2.0]);
        assert_eq!(d[1], [3.0, 4.0]);
        assert_eq!(d.last(), Some(&[453.0, 454.0]));
        assert_eq!(d.len(), 1 + 226);
        // An odd length: no fix needed.
        let d = square_dots(453, 1);
        assert_eq!((d[0], d[1], d.len()), ([0.0, 1.0], [2.0, 3.0], 227));
        // 2 px, 454 = 4·113 + 2: the pattern alone ends on a dot.
        let d = square_dots(454, 2);
        assert_eq!((d[0], d[1], d.len()), ([0.0, 2.0], [4.0, 6.0], 114));
        assert_eq!(d.last(), Some(&[452.0, 454.0]));
        // 2 px, 36 (a multiple of 4): a dot at each end, the gaps next to
        // them one pixel short.
        let d = square_dots(36, 2);
        assert_eq!(d[0], [0.0, 2.0]);
        assert_eq!(d[1], [34.0, 36.0]);
        assert_eq!(d[2], [3.0, 5.0]);
        assert_eq!(d.last(), Some(&[31.0, 33.0]));
        assert_eq!(d.len(), 2 + 8);
        // 3 px, 6k: the first dot grows a pixel, the last one too.
        let d = square_dots(36, 3);
        assert_eq!((d[0], d[1]), ([0.0, 4.0], [32.0, 36.0]));
        assert_eq!(d[2], [7.0, 10.0]);
        // Too short for a gap: the end dot alone.
        assert_eq!(square_dots(3, 2), vec![[0.0, 2.0]]);
        assert_eq!(square_dots(2, 1), vec![[0.0, 2.0]]);
    }

    /// 3 px at every length mod 6, as Chromium draws boxes 98 to 103 px
    /// wide: the dots in order along the side.
    #[test]
    fn three_px_dots_follow_chromium_at_every_length() {
        let sorted = |n: i32| {
            let mut d = square_dots(n, 3);
            d.sort_by(|a, b| a[0].total_cmp(&b[0]));
            d
        };
        // A first dot, `n` dots 6 apart from `from`, a last dot.
        let want = |head: Option<[f32; 2]>, from: f32, n: usize, tail: Option<[f32; 2]>| {
            let mid = (0..n).map(|k| from + 6.0 * k as f32).map(|a| [a, a + 3.0]);
            head.into_iter().chain(mid).chain(tail).collect::<Vec<_>>()
        };
        assert_eq!(sorted(98), want(Some([0.0, 3.0]), 5.0, 16, None));
        assert_eq!(sorted(99), want(None, 0.0, 17, None));
        assert_eq!(sorted(100), want(Some([0.0, 3.0]), 7.0, 16, None));
        assert_eq!(
            sorted(101),
            want(Some([0.0, 3.0]), 7.0, 15, Some([98.0, 101.0]))
        );
        assert_eq!(
            sorted(102),
            want(Some([0.0, 4.0]), 7.0, 15, Some([98.0, 102.0]))
        );
        assert_eq!(
            sorted(103),
            want(Some([0.0, 3.0]), 5.0, 16, Some([100.0, 103.0]))
        );
    }

    /// Up to 3 px a dotted side is square dots; from 4 px, round ones
    /// (Blink's `StrokeIsDashed`).
    #[test]
    fn dots_turn_round_past_three_px() {
        let shapes = |w: f32| marks(&boxed([101.0, 24.0], [side(w, Line::Dotted, RED); 4], 0.0));
        let three = shapes(3.0);
        assert!(!three.is_empty());
        assert!(three.iter().all(|m| matches!(m.shape, Shape::Rect(..))));
        let four = shapes(4.0);
        assert!(!four.is_empty());
        assert!(
            four.iter()
                .all(|m| matches!(m.shape, Shape::Dot(_, d) if d == 4.0))
        );
    }

    #[test]
    fn wide_dots_are_round_and_spread_evenly() {
        // 4 px over 454: 57 dots from 2 to 452, 8.0357 apart (Chromium's
        // shot: centres at 2, 10, 18.07 .. 452).
        let d = round_dots(454, 4);
        assert_eq!(d.len(), 57);
        assert_eq!(d[0], 2.0);
        assert!((d[1] - 10.0357).abs() < 0.02, "{}", d[1]);
        assert!((d[56] - 452.0).abs() < 0.6, "{}", d[56]);
        // 4 px over 40 (the box's side): 6 dots, 7.2 apart.
        let d = round_dots(40, 4);
        assert_eq!(d.len(), 6);
        assert!((d[5] - 38.0).abs() < 0.1, "{}", d[5]);
        // 6 px over 44: 4 dots.
        assert_eq!(round_dots(44, 6).len(), 4);
        // Shorter than two dots: one, half a width in.
        assert_eq!(round_dots(7, 4), vec![2.0]);
    }

    #[test]
    fn dashes_follow_chromiums_ratios() {
        // 1 px: 3 on, 2 off, the gap stretched to end on a dash.
        let d = dashes(100, 1);
        assert_eq!(d[0], [0.0, 3.0]);
        assert!((d.last().unwrap()[1] - 100.0).abs() < 1e-3);
        // 3 px: 6 on, 3 off.
        let d = dashes(60, 3);
        assert_eq!(d[0], [0.0, 6.0]);
        // Too short: solid.
        assert_eq!(dashes(5, 1), vec![[0.0, 5.0]]);
    }

    /// Four colours, square corners: top and bottom are painted first and
    /// whole, the sides over them cut along the corners' diagonals.
    #[test]
    fn each_side_paints_its_own_colour_mitered_at_the_corners() {
        let orange = [255, 165, 0, 255];
        let b = boxed(
            [100.0, 40.0],
            [
                side(6.0, Line::Solid, RED),
                side(6.0, Line::Solid, GREEN),
                side(6.0, Line::Solid, BLUE),
                side(6.0, Line::Solid, orange),
            ],
            0.0,
        );
        let ms = marks(&b);
        assert_eq!(
            ms.iter().map(|m| m.side).collect::<Vec<_>>(),
            [TOP, BOTTOM, RIGHT, LEFT]
        );
        assert_eq!(ms[0].shape, Shape::Rect([0.0, 0.0], [100.0, 6.0]));
        // The right side: its strip less two corner triangles (18 each).
        assert!((mark_area(&ms[2]) - (6.0 * 40.0 - 36.0)).abs() < 1e-3);
        assert_eq!(color_at(&ms, [50.0, 1.0]), Some(RED));
        assert_eq!(color_at(&ms, [99.0, 20.0]), Some(GREEN));
        assert_eq!(color_at(&ms, [50.0, 39.0]), Some(BLUE));
        assert_eq!(color_at(&ms, [1.0, 20.0]), Some(orange));
        // Corners split on the diagonal: just above it the top, below it
        // the left.
        assert_eq!(color_at(&ms, [3.0, 2.0]), Some(RED));
        assert_eq!(color_at(&ms, [2.0, 3.0]), Some(orange));
        assert_eq!(color_at(&ms, [97.0, 2.0]), Some(RED));
        assert_eq!(color_at(&ms, [98.0, 3.0]), Some(GREEN));
        assert_eq!(color_at(&ms, [3.0, 38.0]), Some(BLUE));
        assert_eq!(color_at(&ms, [2.0, 37.0]), Some(orange));
        assert_eq!(color_at(&ms, [50.0, 20.0]), None);
    }

    /// Unequal widths: the diagonal runs from the outer corner to the
    /// inner one.
    #[test]
    fn the_miter_runs_corner_to_corner() {
        let b = boxed(
            [100.0, 40.0],
            [
                side(2.0, Line::Solid, RED),
                side(0.0, Line::None, RED),
                side(2.0, Line::Solid, RED),
                side(8.0, Line::Solid, BLUE),
            ],
            0.0,
        );
        let ms = marks(&b);
        // The top (red) is whole at the right, where nothing is beside it.
        assert_eq!(color_at(&ms, [99.5, 1.0]), Some(RED));
        // The inner corner is (8, 2): the cut runs from (0, 0) through
        // it, y = x / 4; below it the left side's, above it the top's.
        assert_eq!(color_at(&ms, [6.0, 1.8]), Some(BLUE));
        assert_eq!(color_at(&ms, [6.0, 1.2]), Some(RED));
        assert_eq!(color_at(&ms, [2.0, 1.5]), Some(BLUE));
        assert_eq!(color_at(&ms, [2.0, 0.3]), Some(RED));
    }

    /// The same colour all round but one side dotted: the solid sides
    /// paint over the dotted one's corner dots only up to the miter.
    #[test]
    fn same_colour_different_style_is_cut_at_the_miter() {
        let b = boxed(
            [60.0, 20.0],
            [
                side(2.0, Line::Dotted, RED),
                side(2.0, Line::Solid, RED),
                side(2.0, Line::Solid, RED),
                side(2.0, Line::Solid, RED),
            ],
            0.0,
        );
        let ms = marks(&b);
        // Dotted first (style priority), then the solid sides.
        assert_eq!(ms[0].side, TOP);
        assert!(ms.iter().take_while(|m| m.side == TOP).count() > 10);
        let right = ms.iter().find(|m| m.side == RIGHT).unwrap();
        assert!(matches!(right.shape, Shape::Tris(_)), "{:?}", right.shape);
        // The bottom meets solid sides of its colour: one whole strip.
        let bottoms: Vec<_> = ms.iter().filter(|m| m.side == BOTTOM).collect();
        assert_eq!(bottoms.len(), 1);
        assert_eq!(bottoms[0].shape, Shape::Rect([0.0, 18.0], [60.0, 2.0]));
    }

    /// A transparent side draws nothing, and its neighbours are cut beside
    /// it (it counts as painted).
    #[test]
    fn a_transparent_side_cuts_its_neighbours() {
        let b = boxed(
            [50.0, 30.0],
            [
                side(2.0, Line::Solid, BLUE),
                side(2.0, Line::Solid, BLUE),
                side(2.0, Line::Solid, CLEAR),
                side(2.0, Line::Solid, BLUE),
            ],
            0.0,
        );
        let ms = marks(&b);
        assert!(ms.iter().all(|m| m.side != BOTTOM));
        // The right side's bottom end is cut: (49.5, 29.8) is below the
        // diagonal from (50, 30) to (48, 28).
        assert_eq!(color_at(&ms, [49.8, 29.0]), Some(BLUE));
        assert_eq!(color_at(&ms, [49.0, 29.8]), None);
    }

    /// Dotted sides of one colour overlap at the corners uncut; a
    /// differently coloured neighbour cuts a corner dot in two.
    #[test]
    fn corner_dots_are_cut_only_where_the_colour_changes() {
        let dotted = |c| side(2.0, Line::Dotted, c);
        let b = boxed([40.0, 20.0], [dotted(RED); 4], 0.0);
        let ms = marks(&b);
        assert!(ms.iter().all(|m| matches!(m.shape, Shape::Rect(..))));
        // Top: 40 = 4·10, a dot at each end and 9 between; the sides: 20
        // = 4·5, a dot at each end and 4 between.
        assert_eq!(ms.iter().filter(|m| m.side == TOP).count(), 11);
        assert_eq!(ms.iter().filter(|m| m.side == LEFT).count(), 6);
        let b = boxed(
            [40.0, 20.0],
            [dotted(RED), dotted(RED), dotted(RED), dotted(BLUE)],
            0.0,
        );
        let ms = marks(&b);
        // The top-left corner dot is split along the diagonal: the top's
        // half above it, the left's below; the top-right one is whole.
        let cut = |side: usize| {
            ms.iter()
                .filter(|m| m.side == side && matches!(m.shape, Shape::Tris(_)))
                .count()
        };
        assert_eq!((cut(TOP), cut(LEFT), cut(RIGHT), cut(BOTTOM)), (1, 2, 0, 1));
        assert_eq!(color_at(&ms, [1.5, 0.5]), Some(RED));
        assert_eq!(color_at(&ms, [0.5, 1.5]), Some(BLUE));
        assert_eq!(color_at(&ms, [0.5, 18.5]), Some(BLUE));
        assert_eq!(color_at(&ms, [1.5, 19.5]), Some(RED));
    }

    /// A round corner dot between two colours is cut on the diagonal, as
    /// Chromium draws it: the top's half red, the left's blue.
    #[test]
    fn a_round_corner_dot_is_cut_where_the_colour_changes() {
        let dotted = |c| side(6.0, Line::Dotted, c);
        let b = boxed(
            [60.0, 30.0],
            [dotted(RED), dotted(RED), dotted(RED), dotted(BLUE)],
            0.0,
        );
        let ms = marks(&b);
        // The top's first dot is centred on the diagonal: half of it.
        let first = ms.iter().find(|m| m.side == TOP).expect("a top dot");
        assert!(matches!(first.shape, Shape::Tris(_)));
        let half = std::f32::consts::PI * 9.0 / 2.0;
        assert!(
            (mark_area(first) - half).abs() < 0.3,
            "{}",
            mark_area(first)
        );
        assert_eq!(color_at(&ms, [4.0, 1.5]), Some(RED));
        assert_eq!(color_at(&ms, [1.5, 4.0]), Some(BLUE));
        // One colour round the top-right corner: whole dots.
        let last = ms.iter().rfind(|m| m.side == TOP).expect("a top dot");
        assert!(matches!(last.shape, Shape::Dot(..)));
    }

    /// Clipping keeps a shape's corners that lie on the cut (the side
    /// strips' corners sit on their miter lines).
    #[test]
    fn clipping_keeps_corners_on_the_cut() {
        // x >= at: the line down through (at, 0) and (at, 1).
        let right_of = |at: f32| Half {
            line: ([at, 0.0], [at, 1.0]),
            sign: -1.0,
        };
        let square = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let kept = |at: f32| -> f32 {
            fan(&clip_polygon(square.clone(), &[right_of(at)]))
                .iter()
                .map(|t| area(t).abs())
                .sum()
        };
        assert!((kept(0.0) - 100.0).abs() < 1e-3, "{}", kept(0.0));
        assert!((kept(5.0) - 50.0).abs() < 1e-3, "{}", kept(5.0));
        assert!(kept(10.0).abs() < 1e-3, "{}", kept(10.0));
    }

    /// Round corners: each colour gets its piece of the ring, split along
    /// the corner's diagonal; nothing lands inside the inner curve.
    #[test]
    fn a_rounded_ring_is_split_where_the_colour_changes() {
        let b = boxed(
            [80.0, 40.0],
            [
                side(4.0, Line::Solid, RED),
                side(4.0, Line::Solid, GREEN),
                side(4.0, Line::Solid, RED),
                side(4.0, Line::Solid, GREEN),
            ],
            10.0,
        );
        let ms = marks(&b);
        assert_eq!(ms.len(), 4);
        assert_eq!(color_at(&ms, [40.0, 2.0]), Some(RED));
        assert_eq!(color_at(&ms, [78.0, 20.0]), Some(GREEN));
        // The ring's area: (outer - inner) rounded rects.
        let rr = |w: f32, h: f32, r: f32| w * h - (4.0 - std::f32::consts::PI) * r * r;
        let ring = rr(80.0, 40.0, 10.0) - rr(72.0, 32.0, 6.0);
        let total: f32 = ms.iter().map(mark_area).sum();
        assert!((total - ring).abs() < ring * 0.01, "{total} vs {ring}");
        // Outside the curve and inside the inner one: nothing.
        assert_eq!(color_at(&ms, [0.5, 0.5]), None);
        assert_eq!(color_at(&ms, [6.0, 6.0]), None);
        // The top-left corner: the diagonal from (0, 0) to (4, 4).
        assert_eq!(color_at(&ms, [5.0, 2.5]), Some(RED));
        assert_eq!(color_at(&ms, [2.5, 5.0]), Some(GREEN));
        // A transparent side draws nothing, rounded too.
        let b = boxed(
            [80.0, 40.0],
            [
                side(4.0, Line::Solid, RED),
                side(4.0, Line::Solid, RED),
                side(4.0, Line::Solid, CLEAR),
                side(4.0, Line::Solid, RED),
            ],
            10.0,
        );
        let ms = marks(&b);
        assert_eq!(ms.len(), 1);
        assert!(ms.iter().all(|m| m.color == RED));
        assert_eq!(color_at(&ms, [40.0, 38.0]), None);
    }

    /// One colour and one line all round is one closed piece (no seams).
    #[test]
    fn a_uniform_rounded_dotted_border_runs_one_pattern() {
        let b = boxed([100.0, 40.0], [side(2.0, Line::Dotted, RED); 4], 8.0);
        let ms = marks(&b);
        // The middle path: 98 x 38 with radius 7: 2·(98 + 38) - 8·7 + 2π·7.
        let l = 2.0 * (98.0 + 38.0) - 56.0 + std::f32::consts::TAU * 7.0;
        assert_eq!(ms.len(), (l / 4.0).ceil() as usize);
        // The first dash starts where the top edge leaves the corner.
        assert_eq!(color_at(&ms, [9.0, 1.0]), Some(RED));
        assert_eq!(color_at(&ms, [11.0, 1.0]), None);
        assert_eq!(color_at(&ms, [13.0, 1.0]), Some(RED));
        // Each dash is the line's full width across: 2 x 2 (the first
        // one a hair less: it starts on the corner's averaged normal).
        assert!(
            (mark_area(&ms[0]) - 4.0).abs() < 0.02,
            "{}",
            mark_area(&ms[0])
        );
        assert_eq!(color_at(&ms, [9.0, 0.2]), Some(RED));
        assert_eq!(color_at(&ms, [9.0, 1.8]), Some(RED));
        // 4 px dotted: round dots, evenly spaced along the whole path.
        let b = boxed([100.0, 40.0], [side(4.0, Line::Dotted, BLUE); 4], 8.0);
        let ms = marks(&b);
        assert!(
            ms.iter()
                .all(|m| matches!(m.shape, Shape::Dot(_, d) if d == 4.0))
        );
        let l = 2.0 * (96.0 + 36.0) - 48.0 + std::f32::consts::TAU * 6.0;
        assert_eq!(ms.len(), (l / 8.0).round() as usize);
    }

    /// A rounded box whose top is dotted and the rest solid: the top's
    /// dots stay on its side of the corner diagonals, the solid sides are
    /// one piece.
    #[test]
    fn a_rounded_mixed_border_keeps_each_style_on_its_sides() {
        let b = boxed(
            [100.0, 40.0],
            [
                side(3.0, Line::Dotted, RED),
                side(3.0, Line::Solid, BLUE),
                side(3.0, Line::Solid, BLUE),
                side(3.0, Line::Solid, BLUE),
            ],
            8.0,
        );
        let ms = marks(&b);
        let solid: Vec<_> = ms.iter().filter(|m| m.color == BLUE).collect();
        assert_eq!(solid.len(), 1);
        assert_eq!(solid[0].side, RIGHT);
        for m in ms.iter().filter(|m| m.color == RED) {
            assert_eq!(m.side, TOP);
            // Every dot is above both diagonals' cuts (y < x·3/3 near the
            // left corner; the middle path is at y = 1.5).
            let Shape::Tris(t) = &m.shape else { panic!() };
            for p in t.iter().flatten() {
                assert!(p[1] <= p[0] + 0.05 && p[1] <= 100.0 - p[0] + 0.05, "{p:?}");
            }
        }
        assert_eq!(color_at(&ms, [99.0, 20.0]), Some(BLUE));
        assert_eq!(color_at(&ms, [50.0, 39.0]), Some(BLUE));
    }

    /// The middle path's normals point straight out of its arcs (each
    /// point's two segments averaged), so a dash on a curve is square to
    /// it.
    #[test]
    fn the_middle_path_s_normals_point_out_of_the_arcs() {
        let [_, _, centre] = rrects([40.0, 20.0], [2.0; 4], [8.0; 4]);
        let path = Loop::new(&centre);
        // The top-left arc: radius 7 about (8, 8).
        let (from, to) = path.corner[0];
        assert!(to > from + 2, "{from}..{to}");
        for k in from + 1..to {
            let p = path.pts[k];
            let want = unit([p[0] - 8.0, p[1] - 8.0]).expect("off the centre");
            assert!(
                dist(path.nrm[k], want) < 1e-3,
                "{k}: {:?} vs {want:?}",
                path.nrm[k]
            );
        }
    }

    #[test]
    fn rounded_radii_clamp_to_half_the_shorter_side() {
        let b = BoxBorder {
            size: [100.0, 20.0],
            sides: [
                side(2.0, Line::Solid, RED),
                side(2.0, Line::Solid, BLUE),
                side(2.0, Line::Solid, RED),
                side(2.0, Line::Solid, BLUE),
            ],
            radii: [9999.0; 4],
        };
        let ms = marks(&b);
        // A pill: the left end's leftmost point is (0, 10).
        assert_eq!(color_at(&ms, [0.3, 10.0]), Some(BLUE));
        assert_eq!(color_at(&ms, [0.3, 2.0]), None);
    }
}
