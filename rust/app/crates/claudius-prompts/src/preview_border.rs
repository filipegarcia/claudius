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
//!   its neighbours are cut beside it. A side Blink cuts by clipping
//!   (dotted or dashed, or at a hard miter) whose two miters differ in kind
//!   is cut a little past each diagonal, toward its corner (U08k20b3,
//!   [`pushed`]); on a rounded box, so is a curved side with a miter of
//!   each kind.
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
//!   A dash (or square dot) is the ring between two lines square to that
//!   path: Blink strokes it 2.2 times the widest of its side and the two
//!   beside it and clips it to the ring, so it fills the ring where the
//!   widths differ too (U08k6), and a round dot that reaches past the
//!   inner curve is cut by it. A dotted or dashed side whose inner edge
//!   arcs at neither corner (each radius no wider than the border,
//!   `BorderWillArcInnerEdge`) is painted as on a square box instead, cut
//!   by the outer curve (`PaintSide`, U08k5).
//! - **Double** (U08k3; `DrawDoubleBoxSide`, `DrawDoubleBorder`,
//!   `DrawCurvedDoubleBoxSide`): two stripes a third of the width each
//!   (`round(w / 3)`), one at each edge of the border; four alike sides on
//!   square corners are two rings of rects, rounded ones two rings between
//!   rounded rects. Under 3 px a double side is solid
//!   (`BorderEdge::EffectiveStyle`).
//! - **The 3-D styles** (U08k3; `DrawRidgeOrGrooveBoxSide`,
//!   `DrawCurvedRidgeGrooveBoxSide`, `DarkenBoxSide`): `inset` darkens the
//!   top and left sides, `outset` the bottom and right; `groove` is an
//!   `inset` outer half and an `outset` inner half, `ridge` the reverse,
//!   the top or left band `ceil(w / 2)` thick (pixel-snapped down the
//!   middle on a rounded box). Under 2 px a groove or ridge is solid. The
//!   shades ([`tone`]) are Blink's `Color::Dark()` and, on the light side,
//!   the colour itself, or `Color::Light()` of it when it is too dark for
//!   its shadow to show. They paint after dotted, dashed and double sides
//!   and before solid ones (`kStylePriority`), fill their strip (no miter
//!   beside one still to paint), and their shade changes at the top-right
//!   and bottom-left corners (`BorderStyleHasUnmatchedColorsAtCorner`), so
//!   a box of one colour is cut there.
//!
//! Differences: GPUI antialiases every path, so Chromium's hard
//! (non-antialiased) miters between same-coloured sides of different
//! styles are soft here; translucent sides that overlap at a corner blend twice
//! (Chromium paints them in one transparency layer).

use crate::preview_css::{Line, Rgba};

// ---------------------------------------------------------------------------
// Shades (U08k3).

/// A colour a 3-D side can shade (`groove`, `ridge`, `inset`, `outset`).
pub trait Tone: Copy + PartialEq {
    /// This colour as a 3-D side paints it on its darkened (`dark`) or its
    /// light side: [`tone`].
    fn tone(self, dark: bool) -> Self;
}

impl Tone for Rgba {
    fn tone(self, dark: bool) -> Self {
        tone(self, dark)
    }
}

/// `nextafterf(256, 0)`: what Blink scales a 0..1 channel by.
const SCALE: f32 = f32::from_bits(0x437f_ffff);

/// The colour's channels, 0..1.
fn channels(c: Rgba) -> [f32; 3] {
    [c[0], c[1], c[2]].map(|v| f32::from(v) / 255.0)
}

/// Blink's `Color::Dark()`: the channels scaled so the largest drops by
/// 0.33 (black from 0.33 down); alpha kept.
pub fn dark(c: Rgba) -> Rgba {
    let [r, g, b] = channels(c);
    let v = r.max(g).max(b);
    let m = if v == 0.0 {
        0.0
    } else {
        ((v - 0.33) / v).max(0.0)
    };
    let k = |u: f32| (m * u * SCALE) as u8;
    [k(r), k(g), k(b), c[3]]
}

/// Blink's `Color::Light()`: the channels scaled so the largest rises by
/// 0.33 (to at most 1); black turns #545454; alpha kept.
pub fn light(c: Rgba) -> Rgba {
    let [r, g, b] = channels(c);
    let v = r.max(g).max(b);
    if v == 0.0 {
        return [0x54, 0x54, 0x54, c[3]];
    }
    let m = (v + 0.33).min(1.0) / v;
    let k = |u: f32| (m * u * SCALE) as u8;
    [k(r), k(g), k(b), c[3]]
}

/// A colour's relative luminance (sRGB, WCAG), its alpha ignored.
fn luminance(c: Rgba) -> f32 {
    let lin = |v: u8| {
        let u = f32::from(v) / 255.0;
        if u <= 0.04045 {
            u / 12.92
        } else {
            ((u + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

/// The WCAG contrast ratio between two colours (1 to 21).
fn contrast(a: Rgba, b: Rgba) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// The contrast between a colour and its [`dark`] shade below which the
/// light side is [`light`]ened: Blink's `kMinimumBorderEdgeContrastRatio`
/// (Chromium 147 and 148, Electron 42's; later Chromium compares the
/// colour's luminance against fixed thresholds instead). Measured on
/// Chromium's shots of 8 px `outset` boxes (U08k3): all of 16 colours at
/// ratios 1.742 to 1.7485 are lightened, none of 16 at 1.7515 to 1.757
/// (nor #373737 at 1.764), while #363636 (1.738) and #800000 (1.732) are.
const MIN_SHADE_CONTRAST: f32 = 1.75;

/// The shade a 3-D side paints `c` in (Blink's `CalculateInsetOutsetColor`
/// as of Chromium 147 / 148): [`dark`] on its darkened side; on its light
/// side `c` itself, or [`light`] of it when its darkened shade is too close
/// to it ([`MIN_SHADE_CONTRAST`]). Measured on Chromium's shot of 8 px
/// boxes in eight colours: #c96442 is #753a26 and itself, #1a1a1a black
/// and #6e6e6e, #f0f0f0 #9c9c9c and itself.
pub fn tone(c: Rgba, dark_side: bool) -> Rgba {
    let d = dark(c);
    if dark_side {
        d
    } else if contrast(c, d) < MIN_SHADE_CONTRAST {
        light(c)
    } else {
        c
    }
}

/// Blink's `DarkenBoxSide`: whether `style` (`inset` or `outset`) darkens
/// `side`: `inset` the top and left, `outset` the bottom and right.
fn darkened(side: usize, style: Line) -> bool {
    (side == TOP || side == LEFT) == (style == Line::Inset)
}

/// A `groove`'s or `ridge`'s halves: the outer one's style, then the inner
/// one's (`DrawRidgeOrGrooveBoxSide`'s `s1`, `s2`).
fn halves(line: Line) -> (Line, Line) {
    if line == Line::Groove {
        (Line::Inset, Line::Outset)
    } else {
        (Line::Outset, Line::Inset)
    }
}

/// A double line's stripe: a third of its width (Blink's `(w + 1) / 3`,
/// and `DoubleStripeOutsets`' `round(w / 3)`: the same for whole px).
fn stripe(w: f32) -> f32 {
    (w / 3.0).round()
}

/// Where a groove or ridge side splits, from its strip's top or left edge:
/// the first band is the larger (`(y1 + y2 + 1) / 2`).
fn half_cut(w: f32) -> f32 {
    (w / 2.0).ceil().min(w)
}

/// `BorderEdge::EffectiveStyle`: a `double` side under 3 px and a `groove`
/// or `ridge` one under 2 px draw solid (Chromium's shots: a 2 px double
/// is one 2 px line, a 1 px groove the plain colour).
fn effective(line: Line, width: f32) -> Line {
    match line {
        Line::Double if width < 3.0 => Line::Solid,
        Line::Groove | Line::Ridge if width < 2.0 => Line::Solid,
        l => l,
    }
}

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
    pub radii: [Pt; 4],
}

/// What a mark covers.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// An axis-aligned rectangle: its origin and size.
    Rect(Pt, Pt),
    /// A round dot: its centre and diameter.
    Dot(Pt, f32),
    /// Triangles that tile a piece of the border (a mitered end, a ring
    /// piece).
    Tris(Vec<[Pt; 3]>),
    /// The part of a round dot left where something cuts it (a miter, an
    /// edge of the ring: U08k13): its [`dot_wedges`] cut there, each
    /// corner with its position and its `st`, so the rim left keeps its
    /// antialiasing.
    DotPart(Vec<[(Pt, Pt); 3]>),
}

/// How many wedges [`dot_wedges`] draws a round dot in.
pub const DOT_WEDGES: usize = 16;

/// How far past a round dot's rim its wedges reach (px): past the
/// antialiased ramp, half a device px wide outside the rim at any scale
/// from 1.
pub const DOT_PAD: f32 = 1.0;

/// A round dot at `c`, `d` across, as path triangles, each corner with
/// its position and its `st` (U08k4). Skia draws the dot antialiased at
/// its exact centre (a round-capped dash of length 0). A GPUI quad would
/// round its bounds to device pixels (`Window::snap_bounds`), half a
/// device px off at worst; a path keeps its points where they are.
///
/// GPUI's path shader (gpui-pre-apple 0.3.12, `shaders.metal`
/// `path_rasterization_fragment`) fills a triangle whose `st` doesn't vary
/// solid; where it varies, the triangle's coverage is
/// `clamp(0.5 - f / |grad f|)` with `f = s^2 - t`, a ramp one device px
/// wide across the curve `f = 0`, as a quad's rounded corner is shaded.
/// So the dot is a fan of [`DOT_WEDGES`] wedges from its centre, each
/// reaching `pad` px past the rim, whose `st` puts `f = 0` on a parabola
/// through the ends of its arc and the meeting point of the tangents
/// there (`st` (0, 0), (1/2, 0) and (1, 1), as `Path::curve_to` sets
/// them). The parabola strays from the circle by under 0.02% of the
/// radius; the wedges, wider than `curve_to`'s hull, keep all of the
/// ramp outside the rim.
pub fn dot_wedges(c: Pt, d: f32, pad: f32) -> Vec<[(Pt, Pt); 3]> {
    let r = d / 2.0;
    if r.is_nan() || r <= 0.0 {
        return Vec::new();
    }
    let half = std::f32::consts::PI / DOT_WEDGES as f32;
    let at = |a: f32, l: f32| [c[0] + l * a.cos(), c[1] + l * a.sin()];
    let sub = |a: Pt, b: Pt| [a[0] - b[0], a[1] - b[1]];
    // The wedge's outer side, a chord, clears the rim by `pad`.
    let far = (r + pad.max(0.0)) / half.cos();
    (0..DOT_WEDGES)
        .map(|k| {
            let a0 = 2.0 * half * k as f32;
            let a1 = a0 + 2.0 * half;
            let p0 = at(a0, r);
            let u = sub(at(a0 + half, r / half.cos()), p0);
            let v = sub(at(a1, r), p0);
            let det = u[0] * v[1] - u[1] * v[0];
            // p = p0 + i u + j v: s = i / 2 + j, t = j.
            let st = |p: Pt| {
                let q = sub(p, p0);
                let i = (q[0] * v[1] - q[1] * v[0]) / det;
                let j = (u[0] * q[1] - u[1] * q[0]) / det;
                [0.5 * i + j, j]
            };
            let (a, b) = (at(a0, far), at(a1, far));
            [(c, st(c)), (a, st(a)), (b, st(b))]
        })
        .collect()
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

/// The marks that draw `b`'s border, in paint order, on a 1x canvas.
pub fn marks<C: Tone>(b: &BoxBorder<C>) -> Vec<Mark<C>> {
    marks_at(b, 1.0)
}

/// The marks that draw `b`'s border, in paint order, on a canvas of
/// `scale` device px to the px: Skia measures a rounded dotted or dashed
/// border's curves finer the larger the scale (U08k2, [`Measure`]).
pub fn marks_at<C: Tone>(b: &BoxBorder<C>, scale: f32) -> Vec<Mark<C>> {
    // Thin double, groove and ridge sides are solid from the start: their
    // paint order and miters too.
    let mut b = b.clone();
    for s in &mut b.sides {
        s.line = effective(s.line, s.width);
    }
    let radii = fit_radii(b.size, b.radii);
    if radii == [[0.; 2]; 4] {
        straight(&b, scale)
    } else {
        rounded(&b, radii, scale)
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

/// kStylePriority: dotted, dashed and double paint first, then the 3-D
/// styles, then solid.
fn style_priority(l: Line) -> u8 {
    match l {
        Line::Solid => 3,
        Line::Groove | Line::Ridge | Line::Inset | Line::Outset => 2,
        Line::Dashed | Line::Dotted | Line::Double => 1,
        Line::None | Line::Hidden => 0,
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

/// `MiterType`: how a side is cut at its corner with the side beside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Miter {
    /// Not cut.
    None,
    /// Cut antialiased (`kSoftMiter`): the colour changes there.
    Soft,
    /// Cut without antialiasing in Chromium (`kHardMiter`; antialiased
    /// here, see the module docs): one colour, styles that still need it.
    Hard,
}

/// `ComputeMiter`: how `side` is cut along its corner with `adj` (a
/// straight side, `PaintOneBorderSide`'s `kStraight` branch).
fn miter_kind<C: PartialEq>(
    sides: &[Side<C>; 4],
    side: usize,
    adj: usize,
    done: &[bool; 4],
) -> Miter {
    let (s, a) = (&sides[side], &sides[adj]);
    if !a.present() {
        return Miter::None;
    }
    // `WillOverdraw`: a side still to come that fills its strip (solid or
    // 3-D) paints over the corner.
    if !done[adj] && fills_border_area(a.line) {
        return Miter::None;
    }
    if !colors_match(sides, side, adj) {
        Miter::Soft
    } else if styles_require_miter(side, adj, s.line, a.line) {
        Miter::Hard
    } else {
        Miter::None
    }
}

/// `ComputeMiter`: whether `side` is cut along its corner with `adj`.
#[cfg(test)]
fn miter<C: PartialEq>(sides: &[Side<C>; 4], side: usize, adj: usize, done: &[bool; 4]) -> bool {
    miter_kind(sides, side, adj, done) != Miter::None
}

/// `ColorsMatchAtCorner`: `adj` is drawn, in `side`'s colour, and a 3-D
/// `side` keeps its shade round the corner.
fn colors_match<C: PartialEq>(sides: &[Side<C>; 4], side: usize, adj: usize) -> bool {
    let (s, a) = (&sides[side], &sides[adj]);
    a.visible() && s.color == a.color && !unmatched_at_corner(s.line, side, adj)
}

/// `MitersRequireClipping`: whether Chromium cuts a straight side by
/// clipping it to its polygon (`ClipBorderSidePolygon`): a hard miter, or
/// any miter on a dotted or dashed side (drawn by a stroke). Otherwise the
/// side draws its own mitered polygon, cut exactly on the diagonal.
fn clipped(kinds: [Miter; 2], line: Line) -> bool {
    kinds.contains(&Miter::Hard)
        || (kinds != [Miter::None; 2] && matches!(line, Line::Dotted | Line::Dashed))
}

/// `kExtensionLength` (`ClipBorderSidePolygon`): where a clipped side's
/// two miters differ in kind, Chromium clips it once per miter, each clip
/// pushed this far (px) along the side toward its corner "to ensure
/// overlap" (U08k20b3).
const EXTENSION: f32 = 0.1;

/// Corner line `line` of `side`, at its corner with `adj`, pushed
/// [`EXTENSION`] along the side toward that corner, as Chromium paints it
/// on a canvas of `scale` device px to the px (U08k20b3, measured in
/// Chromium 147 at 1x to 4x: sides 1 to 8 px wide beside 1 to 6 px). Along
/// a top or bottom side the push is 0.1 px at every scale. Along a left or
/// right side it is vertical, and Skia's analytic antialiasing rounds an
/// edge's ends to a quarter device px vertically (`SnapY`): no push at 1x,
/// a quarter device px at 2x and 3x, half one at 4x (the box's edges on
/// whole device px).
fn pushed(line: (Pt, Pt), side: usize, adj: usize, scale: f32) -> (Pt, Pt) {
    let vertical = matches!(side, LEFT | RIGHT);
    let toward = if matches!(adj, LEFT | TOP) {
        -EXTENSION
    } else {
        EXTENSION
    };
    let shift = if vertical {
        (toward * scale * 4.0 + 0.5).floor() / 4.0 / scale
    } else {
        toward
    };
    let axis = usize::from(vertical);
    let (mut a, mut b) = line;
    a[axis] += shift;
    b[axis] += shift;
    (a, b)
}

/// `BorderStyleFillsBorderArea`: every style but dotted, dashed and double
/// covers its whole strip.
fn fills_border_area(l: Line) -> bool {
    !matches!(l, Line::Dotted | Line::Dashed | Line::Double)
}

/// `BorderStyleHasUnmatchedColorsAtCorner` (U08k3): a 3-D side's shade
/// changes at the top-right and bottom-left corners.
fn unmatched_at_corner(style: Line, side: usize, adj: usize) -> bool {
    style.is_3d() && matches!(corner_of(side, adj), 1 | 3)
}

/// `BorderStylesRequireMiter`: whether two sides of one colour are still
/// cut at their corner.
fn styles_require_miter(side: usize, adj: usize, style: Line, adj_style: Line) -> bool {
    if style == Line::Double || matches!(adj_style, Line::Double | Line::Groove | Line::Ridge) {
        return true;
    }
    let dotted_or_dashed = |l: Line| matches!(l, Line::Dotted | Line::Dashed);
    dotted_or_dashed(style) != dotted_or_dashed(adj_style)
        || style != adj_style
        || unmatched_at_corner(style, side, adj)
}

fn straight<C: Tone>(b: &BoxBorder<C>, scale: f32) -> Vec<Mark<C>> {
    if let Some(rings) = double_rings(b) {
        return rings;
    }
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
        let adj = adjacent(side);
        let kinds = adj.map(|a| miter_kind(s, side, a, &done));
        // U08k20b3: a side clipped at two kinds of miter (a transparent or
        // differently coloured neighbour at one end, none or a hard one at
        // the other) is cut a little past each diagonal; one clipped at
        // alike miters (transparent on both sides), and a solid side with
        // soft miters only (its own polygon), exactly on them.
        let push = clipped(kinds, s[side].line) && kinds[0] != kinds[1];
        let clips: Vec<Half> = adj
            .into_iter()
            .zip(kinds)
            .filter(|(_, k)| *k != Miter::None)
            .map(|(a, _)| {
                let mut cut = Half::of(corner_of(side, a), side, b.size, w);
                if push {
                    cut.line = pushed(cut.line, side, a, scale);
                }
                cut
            })
            .collect();
        let t = w[side];
        // The side's strip: the whole edge, corners included.
        let (origin, size) = match side {
            TOP => ([0.0, 0.0], [width, t]),
            BOTTOM => ([0.0, height - t], [width, t]),
            LEFT => ([0.0, 0.0], [t, height]),
            _ => ([width - t, 0.0], [t, height]),
        };
        let pieces = side_pieces(side, origin, size, s[side].line, t, s[side].color);
        out.extend(pieces.into_iter().filter_map(|(shape, color)| {
            clip(shape, &clips).map(|shape| Mark { side, color, shape })
        }));
        done[side] = true;
    }
    out
}

/// `DrawDoubleBorder` on square corners (U08k3): four visible double sides
/// of one colour are two rings (from the border box a stripe in, and from a
/// stripe short of the padding box to it), each four rects, uncut.
fn double_rings<C: Tone>(b: &BoxBorder<C>) -> Option<Vec<Mark<C>>> {
    let s = &b.sides;
    let alike = s
        .iter()
        .all(|x| x.visible() && x.line == Line::Double && x.color == s[0].color);
    if !alike {
        return None;
    }
    let w = widths(s);
    let t = w.map(stripe);
    let [width, height] = b.size;
    let mut out = Vec::new();
    for (from, to) in [([0.0; 4], t), (std::array::from_fn(|i| w[i] - t[i]), w)] {
        // The ring between the insets `from` and `to` (top, right, bottom,
        // left): the top and bottom full width, the sides between.
        let (x0, y0, x1, y1) = (
            from[LEFT],
            from[TOP],
            width - from[RIGHT],
            height - from[BOTTOM],
        );
        let (i0, j0, i1, j1) = (to[LEFT], to[TOP], width - to[RIGHT], height - to[BOTTOM]);
        for (side, origin, size) in [
            (TOP, [x0, y0], [x1 - x0, j0 - y0]),
            (BOTTOM, [x0, j1], [x1 - x0, y1 - j1]),
            (RIGHT, [i1, j0], [x1 - i1, j1 - j0]),
            (LEFT, [x0, j0], [i0 - x0, j1 - j0]),
        ] {
            if size[0] > 0.0 && size[1] > 0.0 {
                out.push(Mark {
                    side,
                    color: s[0].color,
                    shape: Shape::Rect(origin, size),
                });
            }
        }
    }
    Some(out)
}

/// Side `side`'s strip `origin` / `size` (`t` thick) drawn in `line`, as
/// shapes with their colours, before any miter: solid whole; double its
/// two stripes; inset / outset whole in its shade; groove / ridge two
/// bands in their shades; dotted and dashed their marks.
fn side_pieces<C: Tone>(
    side: usize,
    origin: Pt,
    size: Pt,
    line: Line,
    t: f32,
    color: C,
) -> Vec<(Shape, C)> {
    let across = side == TOP || side == BOTTOM;
    // The band `[a, b)` across the strip's thickness, from its top or left.
    let band = |a: f32, b: f32| -> Shape {
        if across {
            Shape::Rect([origin[0], origin[1] + a], [size[0], b - a])
        } else {
            Shape::Rect([origin[0] + a, origin[1]], [b - a, size[1]])
        }
    };
    let mut out = match line {
        Line::None | Line::Hidden => Vec::new(),
        Line::Solid => vec![(Shape::Rect(origin, size), color)],
        Line::Inset | Line::Outset => {
            vec![(Shape::Rect(origin, size), color.tone(darkened(side, line)))]
        }
        Line::Double => {
            let s = stripe(t);
            vec![(band(0.0, s), color), (band(t - s, t), color)]
        }
        Line::Groove | Line::Ridge => {
            // The top and left sides' top / left band is their outer half;
            // the bottom and right sides' is their inner one.
            let (outer, inner) = halves(line);
            let (first, second) = if side == TOP || side == LEFT {
                (outer, inner)
            } else {
                (inner, outer)
            };
            let cut = half_cut(t);
            vec![
                (band(0.0, cut), color.tone(darkened(side, first))),
                (band(cut, t), color.tone(darkened(side, second))),
            ]
        }
        Line::Dotted | Line::Dashed => line_shapes(side, origin, size, line, t)
            .into_iter()
            .map(|s| (s, color))
            .collect(),
    };
    out.retain(|(s, _)| !matches!(s, Shape::Rect(_, [w, h]) if *w <= 0.0 || *h <= 0.0));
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
        Shape::Tris(_) | Shape::DotPart(_) => Vec::new(),
    }
}

/// `shape` cut to the half-planes (each a miter): itself when wholly
/// inside, `None` when wholly outside, else the part inside as triangles
/// (a dot's as its wedges' part, [`Shape::DotPart`]; whether any of it is
/// left is judged on its outline, [`polygon`]).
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
        Shape::DotPart(wedges) => {
            let wedges = clip_wedges(wedges, clips);
            return (!wedges.is_empty()).then_some(Shape::DotPart(wedges));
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
    if tris.is_empty() {
        return None;
    }
    match shape {
        // U08k13: the dot's wedges, cut, keep its rim's antialiasing.
        Shape::Dot(c, d) => {
            let wedges = clip_wedges(&dot_wedges(c, d, DOT_PAD), clips);
            (!wedges.is_empty()).then_some(Shape::DotPart(wedges))
        }
        _ => Some(Shape::Tris(tris)),
    }
}

/// A corner of a polygon [`clip_polygon`] cuts: a point, or a point and
/// its `st` (a dot's wedge), which a cut interpolates along the side as
/// GPUI interpolates it across a triangle.
trait Corner: Copy {
    fn at(&self) -> Pt;
    /// The corner `t` of the way to `to`.
    fn toward(&self, to: &Self, t: f32) -> Self;
}

impl Corner for Pt {
    fn at(&self) -> Pt {
        *self
    }

    fn toward(&self, to: &Self, t: f32) -> Self {
        lerp(*self, *to, t)
    }
}

impl Corner for (Pt, Pt) {
    fn at(&self) -> Pt {
        self.0
    }

    fn toward(&self, to: &Self, t: f32) -> Self {
        (lerp(self.0, to.0, t), lerp(self.1, to.1, t))
    }
}

/// Sutherland-Hodgman: `pts` (convex) cut to each half-plane in turn.
fn clip_polygon<V: Corner>(mut pts: Vec<V>, clips: &[Half]) -> Vec<V> {
    for h in clips {
        if pts.is_empty() {
            break;
        }
        let mut next = Vec::with_capacity(pts.len() + 2);
        for k in 0..pts.len() {
            let (a, b) = (pts[k], pts[(k + 1) % pts.len()]);
            let (fa, fb) = (h.eval(a.at()), h.eval(b.at()));
            if fa >= 0.0 {
                next.push(a);
            }
            if (fa >= 0.0) != (fb >= 0.0) {
                next.push(a.toward(&b, fa / (fa - fb)));
            }
        }
        pts = next;
    }
    pts
}

/// A convex polygon as a triangle fan (degenerate triangles dropped).
fn fan<V: Corner>(pts: &[V]) -> Vec<[V; 3]> {
    (1..pts.len().saturating_sub(1))
        .map(|k| [pts[0], pts[k], pts[k + 1]])
        .filter(|t| area(&t.map(|v| v.at())).abs() > 1e-6)
        .collect()
}

/// A dot's wedges ([`dot_wedges`]) cut to the half-planes, `st` and all
/// (U08k13): GPUI's path shader then antialiases what is left of the rim
/// as on a whole dot, and the cuts are the triangles' edges.
fn clip_wedges(wedges: &[[(Pt, Pt); 3]], clips: &[Half]) -> Vec<[(Pt, Pt); 3]> {
    wedges
        .iter()
        .flat_map(|w| fan(&clip_polygon(w.to_vec(), clips)))
        .collect()
}

/// U08k20b2. Keep the existing miter and ring cuts, then trim the
/// padded wedges to the ink. In shader coordinates the inside is t >= s².
/// Eight chords per wedge approximate the rim (128 per circle). Swap
/// coordinates for clipping so the cuts interpolate screen positions.
pub(crate) fn dot_ink(wedges: &[[(Pt, Pt); 3]]) -> Vec<[Pt; 3]> {
    let rim: [Half; 8] = std::array::from_fn(|i| {
        let a = i as f32 / 8.;
        let b = a + 0.125;
        Half {
            line: ([a, a * a], [b, b * b]),
            sign: 1.,
        }
    });
    wedges
        .iter()
        .flat_map(|w| {
            let pts = clip_polygon(w.map(|(p, st)| (st, p)).to_vec(), &rim);
            fan(&pts.into_iter().map(|(_, p)| p).collect::<Vec<_>>())
        })
        .collect()
}

/// A triangle's signed area.
pub fn area(t: &[Pt; 3]) -> f32 {
    ((t[1][0] - t[0][0]) * (t[2][1] - t[0][1]) - (t[2][0] - t[0][0]) * (t[1][1] - t[0][1])) / 2.0
}

/// A convex polygon's sides (clockwise) as the half-planes inside them.
fn halves_of(poly: &[Pt]) -> Vec<Half> {
    let n = poly.len();
    (0..n)
        .map(|k| (poly[k], poly[(k + 1) % n]))
        .filter(|(a, b)| dist(*a, *b) > 1e-6)
        .map(|line| Half { line, sign: 1.0 })
        .collect()
}

/// The sides of the convex polygon `edge` (clockwise) that `shape`
/// reaches past, as the half-planes to clip it to: a dot by more than 0.1
/// px (the edge's chords may cut into a dot that only touches the curve),
/// anything else by any corner (a dot's part by its wedges', which reach
/// past its rim: the edge cuts the ramp there, as Chromium's clip does).
fn reaching(edge: &[Pt], shape: &Shape) -> Vec<Half> {
    halves_of(edge)
        .into_iter()
        .filter(|h| {
            let len = dist(h.line.0, h.line.1);
            match shape {
                Shape::Dot(c, d) => h.eval(*c) / len < d / 2.0 - 0.1,
                Shape::Rect(..) => polygon(shape).iter().any(|p| h.eval(*p) / len < -1e-4),
                Shape::Tris(t) => t.iter().flatten().any(|p| h.eval(*p) / len < -1e-4),
                Shape::DotPart(t) => t.iter().flatten().any(|(p, _)| h.eval(*p) / len < -1e-4),
            }
        })
        .collect()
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

/// CSS Backgrounds §4.5: if any pair overlaps, shrink every radius by
/// the same factor. A zero on either axis makes the corner square.
fn fit_radii([w, h]: Pt, radii: [Pt; 4]) -> [Pt; 4] {
    let r = radii.map(|p| if p[0] > 0. && p[1] > 0. { p } else { [0.; 2] });
    let mut factor = 1.0_f32;
    for (i, len) in [w, h, w, h].into_iter().enumerate() {
        let sum = r[i][i % 2] + r[(i + 1) % 4][i % 2];
        if sum > len {
            factor = factor.min(len.max(0.) / sum);
        }
    }
    r.map(|p| p.map(|x| x * factor))
}

/// Fill the same outer contour as the border, including under translucent sides.
pub fn background(size: Pt, radii: [Pt; 4]) -> Shape {
    let outer = inset_rrect(size, [0.; 4], fit_radii(size, radii));
    Shape::Tris(fan(&rim(&outer)))
}

/// The rounded rect `ins` px (top, right, bottom, left) inside the border
/// box: each corner's radii less the insets of its two sides.
fn inset_rrect(size: Pt, ins: [f32; 4], radii: [Pt; 4]) -> RRect {
    let [width, height] = size;
    let e = [
        ins[LEFT],
        ins[TOP],
        (width - ins[RIGHT]).max(ins[LEFT]),
        (height - ins[BOTTOM]).max(ins[TOP]),
    ];
    let (h, v) = ([LEFT, RIGHT, RIGHT, LEFT], [TOP, TOP, BOTTOM, BOTTOM]);
    RRect {
        edges: e,
        radii: std::array::from_fn(|c| {
            [
                (radii[c][0] - ins[h[c]]).max(0.0),
                (radii[c][1] - ins[v[c]]).max(0.0),
            ]
        }),
    }
}

/// A rounded rect's edge as a convex polygon, clockwise from where the
/// right edge leaves the top-right corner.
fn rim(r: &RRect) -> Vec<Pt> {
    let mut edge: Vec<Pt> = Vec::new();
    for c in [1, 2, 3, 0] {
        let n = r.segments(c);
        for j in 0..=n {
            let p = r.at(c, j as f32 / n as f32);
            if edge.last().is_none_or(|q| dist(*q, p) > 1e-4) {
                edge.push(p);
            }
        }
    }
    if edge.len() > 1 && dist(edge[0], edge[edge.len() - 1]) <= 1e-4 {
        edge.pop();
    }
    edge
}

/// The sides' outer, inner and centre rounded rects.
fn rrects(size: Pt, w: [f32; 4], radii: [Pt; 4]) -> [RRect; 3] {
    [
        inset_rrect(size, [0.0; 4], radii),
        inset_rrect(size, w, radii),
        inset_rrect(size, w.map(|v| v / 2.0), radii),
    ]
}

/// What makes consecutive sides `ia` and `ib` one piece of a rounded
/// border: present, with the same line, colour and (when patterned)
/// width; a 3-D line in the same shade (top and left, or bottom and right).
fn same<C: PartialEq>(a: &Side<C>, b: &Side<C>, ia: usize, ib: usize) -> bool {
    let top_left = |i: usize| i == TOP || i == LEFT;
    a.present()
        && b.present()
        && a.line == b.line
        && a.color == b.color
        && (!matches!(a.line, Line::Dotted | Line::Dashed) || a.width.round() == b.width.round())
        && (!a.line.is_3d() || top_left(ia) == top_left(ib))
}

/// A run of sides that share one piece: from corner `from` (its first
/// side's start) clockwise through `count` sides; `closed` when it is the
/// whole ring.
#[derive(Clone, Debug, PartialEq)]
struct Run {
    from: usize,
    count: usize,
    closed: bool,
}

/// `BorderWillArcInnerEdge` for corner `c` (box_border_painter.cc:98-101):
/// the inner rounded rect keeps a radius there, either way (`gfx::SizeF`
/// clamps a radius taken down to 0 or below to 0; `IsZero()` is both 0).
fn arcs_inside(inner: &RRect, c: usize) -> bool {
    let [rx, ry] = inner.radii[c];
    rx > 0.0 || ry > 0.0
}

/// Which sides of a rounded box Blink paints straight (U08k5): dotted or
/// dashed ones whose inner edge arcs at neither of their corners (`inner`
/// the padding box's rounded rect; side `i` runs from corner `i` to corner
/// `i + 1`). Every other line fills the ring alike either way.
fn painted_straight<C>(s: &[Side<C>; 4], inner: &RRect) -> [bool; 4] {
    std::array::from_fn(|i| {
        matches!(s[i].line, Line::Dotted | Line::Dashed)
            && !arcs_inside(inner, i)
            && !arcs_inside(inner, (i + 1) % 4)
    })
}

/// Which sides of a rounded box Blink paints curved (`PaintSide`'s
/// `is_curved`): a double, groove or ridge side, or one whose inner edge
/// arcs at either of its corners (`BorderWillArcInnerEdge`). A dotted or
/// dashed side is curved exactly where it isn't [`painted_straight`].
fn painted_curved<C>(s: &[Side<C>; 4], inner: &RRect) -> [bool; 4] {
    std::array::from_fn(|i| {
        matches!(s[i].line, Line::Double | Line::Groove | Line::Ridge)
            || arcs_inside(inner, i)
            || arcs_inside(inner, (i + 1) % 4)
    })
}

/// The corner lines that cut a piece of a rounded box's ring (`run`), its
/// ends pushed out as Chromium clips the side there (U08k20b3): a side it
/// paints curved is cut at both corners, hard where the neighbour matches
/// its colour and soft where not (`PaintOneBorderSide`'s `kCurved`
/// branch), so one with a miter of each kind is cut a little past both
/// diagonals ([`pushed`]). A side Blink paints straight keeps its
/// diagonal here (its miters are `straight`'s; a solid one is clipped only
/// at a hard miter, beside a side of its own colour).
fn piece_lines<C: PartialEq>(
    s: &[Side<C>; 4],
    lines: &[(Pt, Pt); 4],
    run: &Run,
    curved: &[bool; 4],
    scale: f32,
) -> [(Pt, Pt); 4] {
    let mut out = *lines;
    let end = (run.from + run.count) % 4;
    if run.closed || end == run.from {
        return out;
    }
    let last = (end + 3) % 4;
    // The first side at its start corner, the last at its end one.
    for (c, side, adj) in [(run.from, run.from, (run.from + 3) % 4), (end, last, end)] {
        let [a, b] = adjacent(side).map(|n| colors_match(s, side, n));
        if curved[side] && a != b {
            out[c] = pushed(lines[c], side, adj, scale);
        }
    }
    out
}

/// A dotted or dashed run less its sides painted straight (`flat`,
/// U08k5): each stretch of curved sides, not closed when a straight one
/// breaks the ring.
fn curved_parts(run: &Run, flat: &[bool; 4]) -> Vec<Run> {
    let side = |k: usize| (run.from + k) % 4;
    let Some(first) = (0..run.count).find(|k| flat[side(*k)]) else {
        return vec![run.clone()];
    };
    // A closed ring starts past a straight side, so no stretch wraps.
    let start = if run.closed { first + 1 } else { 0 };
    let mut out: Vec<Run> = Vec::new();
    let mut open = false;
    for k in 0..run.count {
        let i = side(start + k);
        if flat[i] {
            open = false;
        } else if let (true, Some(r)) = (open, out.last_mut()) {
            r.count += 1;
        } else {
            out.push(Run {
                from: i,
                count: 1,
                closed: false,
            });
            open = true;
        }
    }
    out
}

/// The corners where the border is cut: the sides on either side differ.
fn runs_of<C: PartialEq>(sides: &[Side<C>; 4]) -> Vec<Run> {
    let cut = |c: usize| !same(&sides[(c + 3) % 4], &sides[c], (c + 3) % 4, c);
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

fn rounded<C: Tone>(b: &BoxBorder<C>, radii: [Pt; 4], scale: f32) -> Vec<Mark<C>> {
    let s = &b.sides;
    let w = widths(s);
    let [outer, inner, centre] = rrects(b.size, w, radii);
    let lines: [(Pt, Pt); 4] = std::array::from_fn(|c| miter_line(c, b.size, w));
    // U08k5: a dotted or dashed side whose inner edge arcs at neither
    // corner is painted straight (`PaintSide`'s `is_curved`,
    // box_border_painter.cc:1607-1690 at Chromium 148): its strip as on a
    // square box (`straight`'s miters and paint order), clipped to the
    // outer curve (Paint()'s clip, :1456-1468). Painted before the rest:
    // where it isn't mitered, a side beside it paints over it, or is of
    // its colour and line.
    let flat = painted_straight(s, &inner);
    let curved = painted_curved(s, &inner);
    let mut out = Vec::new();
    if flat.contains(&true) {
        let edge = rim(&outer);
        for m in straight(b, scale).into_iter().filter(|m| flat[m.side]) {
            let cuts = reaching(&edge, &m.shape);
            if let Some(shape) = clip(m.shape, &cuts) {
                out.push(Mark { shape, ..m });
            }
        }
    }
    for run in runs_of(s) {
        let side = run.from;
        if !s[side].visible() {
            continue;
        }
        let color = s[side].color;
        let run_lines = piece_lines(s, &lines, &run, &curved, scale);
        // The run's piece of the ring between two rounded rects.
        let mut ring_mark = |from: &RRect, to: &RRect, color: C| {
            let tris = ring(from, to, &run_lines, &run);
            if !tris.is_empty() {
                out.push(Mark {
                    side,
                    color,
                    shape: Shape::Tris(tris),
                });
            }
        };
        match s[side].line {
            Line::None | Line::Hidden => {}
            Line::Solid => ring_mark(&outer, &inner, color),
            Line::Inset | Line::Outset => {
                ring_mark(&outer, &inner, color.tone(darkened(side, s[side].line)));
            }
            Line::Double => {
                // `DrawDoubleBorder` / `DrawCurvedDoubleBoxSide`: the rings
                // a stripe in from the border box and a stripe out from the
                // padding box.
                let t = w.map(stripe);
                let outer_third = inset_rrect(b.size, t, radii);
                let inner_third = inset_rrect(b.size, std::array::from_fn(|i| w[i] - t[i]), radii);
                ring_mark(&outer, &outer_third, color);
                ring_mark(&inner_third, &inner, color);
            }
            Line::Groove | Line::Ridge => {
                // `DrawCurvedRidgeGrooveBoxSide`: the outer half to the
                // pixel-snapped middle (the larger half on the top and
                // left), then the inner half.
                let mid = inset_rrect(
                    b.size,
                    [
                        half_cut(w[TOP]),
                        w[RIGHT] - half_cut(w[RIGHT]),
                        w[BOTTOM] - half_cut(w[BOTTOM]),
                        half_cut(w[LEFT]),
                    ],
                    radii,
                );
                let (o, i) = halves(s[side].line);
                ring_mark(&outer, &mid, color.tone(darkened(side, o)));
                ring_mark(&mid, &inner, color.tone(darkened(side, i)));
            }
            line @ (Line::Dotted | Line::Dashed) => {
                // The run's curved sides, in pieces between its straight
                // ones (each cut at its corners' miters, as Blink clips a
                // curved side to its quad).
                let parts = curved_parts(&run, &flat);
                if parts.is_empty() {
                    continue;
                }
                let path = Loop::new(&centre, &outer, &inner, w, scale);
                for part in parts {
                    let part_lines = piece_lines(s, &lines, &part, &curved, scale);
                    for shape in path_shapes(&path, &part_lines, &part, line, w[side]) {
                        out.push(Mark {
                            side: part.from,
                            color,
                            shape,
                        });
                    }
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

// ---------------------------------------------------------------------------
// Skia's path measure (U08k2).
//
// Blink strokes a rounded dotted or dashed side along its centre path
// (`DrawCurvedDashedDottedBoxSide`, box_border_painter.cc:1805-1840), and
// Skia's dash effect lays the pattern out by `SkContourMeasure`
// (SkDashPath.cpp:391-447), which measures each corner's conic by chords:
// a little short of the true arc, the shorter the coarser the canvas's
// scale. Sources read 2026-12-18 (google/skia, chromium/chromium main).

/// `kMaxTValue` (SkContourMeasure.cpp:27): a curve's t in fixed point.
const MAX_T: u32 = 0x3FFF_FFFF;

/// `tValue2Scalar` (SkContourMeasure.cpp:29-34).
fn t_scalar(t: u32) -> f32 {
    t as f32 * (1.0 / MAX_T as f32)
}

/// One piece of a rounded rect's path as Skia's `addRRect` lays it.
#[derive(Clone, Copy, Debug)]
enum Piece {
    /// The straight run along side `side`.
    Line { side: usize, from: Pt, to: Pt },
    /// Corner `corner`'s quarter: a conic from `p[0]` to `p[2]`, its
    /// control point the rect's corner, its weight √2/2.
    Conic { corner: usize, p: [Pt; 3] },
}

/// `SkConic::evalAt` (SkGeometry.cpp:1367; `SkConicCoeff`,
/// SkGeometry.h:457-483) for a quarter's weight, `SK_ScalarRoot2Over2`.
fn conic_at(p: &[Pt; 3], t: f32) -> Pt {
    let w = std::f32::consts::FRAC_1_SQRT_2;
    let numer = |i: usize| {
        let p1w = p[1][i] * w;
        let a = p[2][i] - (p1w + p1w) + p[0][i];
        let b = (p1w - p[0][i]) + (p1w - p[0][i]);
        (a * t + b) * t + p[0][i]
    };
    let db = (w - 1.0) + (w - 1.0);
    let denom = ((0.0 - db) * t + db) * t + 1.0;
    [numer(0) / denom, numer(1) / denom]
}

/// `SkConic::evalTangentAt` (SkGeometry.cpp:1371-1391) for a quarter's
/// weight: the derivative's direction, or the chord's where it vanishes
/// at an end.
fn conic_tangent(p: &[Pt; 3], t: f32) -> Pt {
    if (t == 0.0 && p[0] == p[1]) || (t == 1.0 && p[1] == p[2]) {
        return [p[2][0] - p[0][0], p[2][1] - p[0][1]];
    }
    let w = std::f32::consts::FRAC_1_SQRT_2;
    let coeff = |i: usize| {
        let p20 = p[2][i] - p[0][i];
        let p10 = p[1][i] - p[0][i];
        let c = w * p10;
        let a = w * p20 - p20;
        let b = p20 - c - c;
        (a * t + b) * t + c
    };
    [coeff(0), coeff(1)]
}

/// `SkScalarInterp`.
fn lerp(a: Pt, b: Pt, t: f32) -> Pt {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

/// A segment of a measure (`SkContourMeasure::Segment`): the distance at
/// its end, its piece, and the piece's t there.
#[derive(Clone, Copy, Debug)]
struct Seg {
    at: f32,
    piece: usize,
    t: u32,
}

/// A rounded rect's path as `SkContourMeasure` measures it: built as
/// Skia's `addRRect` builds it for Blink's `AddRoundedRect` (clockwise
/// from index 0, where the top edge leaves the top-left corner:
/// path_builder.cc:353-361, SkPathRawShapes.cpp:110-160,
/// SkPathMakers.h:69-88), and cut into chords at a canvas scale.
#[derive(Clone, Debug)]
struct Measure {
    pieces: Vec<Piece>,
    segs: Vec<Seg>,
    /// `CHEAP_DIST_LIMIT` over the scale (SkContourMeasure.cpp:147, 196).
    tol: f32,
}

impl Measure {
    fn new(r: &RRect, scale: f32) -> Measure {
        // `ComputeResScaleForStroking` (SkMatrix.cpp:1801-1812): 1 unless
        // a finite positive scale.
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        let [l, t, right, b] = r.edges;
        let rad = r.radii;
        // `SkPath_RRectPointIterator` and `SkPath_RectPointIterator`.
        let pts = [
            [l + rad[0][0], t],
            [right - rad[1][0], t],
            [right, t + rad[1][1]],
            [right, b - rad[2][1]],
            [right - rad[2][0], b],
            [l + rad[3][0], b],
            [l, b - rad[3][1]],
            [l, t + rad[0][1]],
        ];
        let rect = [[l, t], [right, t], [right, b], [l, b]];
        let mut m = Measure {
            pieces: Vec::with_capacity(8),
            segs: Vec::new(),
            tol: 0.5 * (1.0 / scale),
        };
        // Each side, then the corner after it (`buildSegments`,
        // SkContourMeasure.cpp:362-457). `close()` adds nothing: the last
        // corner ends where the path starts.
        let mut distance = 0.0f32;
        let mut cur = pts[0];
        for side in [TOP, RIGHT, BOTTOM, LEFT] {
            let to = pts[2 * side + 1];
            m.pieces.push(Piece::Line {
                side,
                from: cur,
                to,
            });
            distance = m.line_seg(cur, to, distance);
            let corner = (side + 1) % 4;
            let end = pts[(2 * side + 2) % 8];
            m.pieces.push(Piece::Conic {
                corner,
                p: [to, rect[corner], end],
            });
            distance = m.conic_segs(distance, (0, to), (MAX_T, end), 0);
            cur = end;
        }
        m
    }

    /// `compute_line_seg` (SkContourMeasure.cpp:307-321).
    fn line_seg(&mut self, a: Pt, b: Pt, distance: f32) -> f32 {
        let d = distance + dist(a, b);
        if d > distance {
            self.segs.push(Seg {
                at: d,
                piece: self.pieces.len() - 1,
                t: MAX_T,
            });
        }
        d
    }

    /// `compute_conic_segs` (SkContourMeasure.cpp:252-279): halve the
    /// conic while its middle strays more than the tolerance from its
    /// chord's (`conic_too_curvy`, :161-168), the span is at least 1024
    /// (`tspan_big_enough`, :139-142) and the depth under 8
    /// (`kMaxRecursionDepth`, :191); each chord a segment.
    fn conic_segs(&mut self, distance: f32, lo: (u32, Pt), hi: (u32, Pt), depth: u32) -> f32 {
        let piece = self.pieces.len() - 1;
        let Piece::Conic { p, .. } = self.pieces[piece] else {
            return distance;
        };
        let half = (lo.0 + hi.0) >> 1;
        let mid = conic_at(&p, t_scalar(half));
        if !(mid[0].is_finite() && mid[1].is_finite()) {
            return distance;
        }
        let ends = [(lo.1[0] + hi.1[0]) * 0.5, (lo.1[1] + hi.1[1]) * 0.5];
        let curvy = (mid[0] - ends[0]).abs().max((mid[1] - ends[1]).abs()) > self.tol;
        if depth < 8 && (hi.0 - lo.0) >> 10 != 0 && curvy {
            let distance = self.conic_segs(distance, lo, (half, mid), depth + 1);
            return self.conic_segs(distance, (half, mid), hi, depth + 1);
        }
        let d = distance + dist(lo.1, hi.1);
        if d > distance {
            self.segs.push(Seg {
                at: d,
                piece,
                t: hi.0,
            });
        }
        d
    }

    fn len(&self) -> f32 {
        self.segs.last().map_or(0.0, |s| s.at)
    }

    /// The piece `d` along lands on and its t there (`distanceToSegment`,
    /// SkContourMeasure.cpp:552-604, `d` pinned to the path as
    /// `getPosTan` pins it): t interpolated linearly within the chord.
    fn locate(&self, d: f32) -> Option<(usize, f32)> {
        let last = self.segs.len().checked_sub(1)?;
        let d = d.clamp(0.0, self.segs[last].at);
        // `SkTKSearch`: the first segment ending at or past `d`.
        let (mut lo, mut hi) = (0, last);
        while lo < hi {
            let mid = (lo + hi) >> 1;
            if self.segs[mid].at < d {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let k = if self.segs[hi].at < d { hi + 1 } else { hi };
        let seg = self.segs[k];
        let (mut start_t, mut start_d) = (0.0, 0.0);
        if k > 0 {
            start_d = self.segs[k - 1].at;
            if self.segs[k - 1].piece == seg.piece {
                start_t = t_scalar(self.segs[k - 1].t);
            }
        }
        let t = start_t + (t_scalar(seg.t) - start_t) * (d - start_d) / (seg.at - start_d);
        Some((seg.piece, t))
    }

    /// The point `d` along (`getPosTan`'s position, :606-631): on the
    /// curve itself.
    fn pos(&self, d: f32) -> Pt {
        let Some((k, t)) = self.locate(d) else {
            return [0.0, 0.0];
        };
        match &self.pieces[k] {
            Piece::Line { from, to, .. } => lerp(*from, *to, t),
            Piece::Conic { p, .. } => conic_at(p, t),
        }
    }

    /// The way the path runs `d` along (`getPosTan`'s tangent, normalized:
    /// SkContourMeasure.cpp:465-488), which a dash's butt end there is
    /// square to (U08k6).
    fn tan(&self, d: f32) -> Pt {
        let Some((k, t)) = self.locate(d) else {
            return [1.0, 0.0];
        };
        let v = match &self.pieces[k] {
            Piece::Line { from, to, .. } => [to[0] - from[0], to[1] - from[1]],
            Piece::Conic { p, .. } => conic_tangent(p, t),
        };
        unit(v).unwrap_or([1.0, 0.0])
    }
}

/// Blink's centre path for a rounded border's pattern
/// (`BoxBorderPainter::CenterOutsets`, box_border_painter.cc:2432-2439):
/// the outer rounded rect inset by half each side's width in whole px
/// (`gfx::Outsets::set_top(int)`, insets_outsets_base.h:66, truncates
/// `UsedWidth() * 0.5`), each radius less the same
/// (`FloatRoundedRect::Radii::Outset`, float_rounded_rect.cc:114-131), a
/// corner with either radius gone square (`clamp_to_zero`,
/// SkRRect.cpp:95-110).
fn blink_centre(outer: &RRect, w: [f32; 4]) -> RRect {
    let k = w.map(|v| (v.round() * 0.5).floor());
    let [x0, y0, x1, y1] = outer.edges;
    let edges = [
        x0 + k[LEFT],
        y0 + k[TOP],
        (x1 - k[RIGHT]).max(x0 + k[LEFT]),
        (y1 - k[BOTTOM]).max(y0 + k[TOP]),
    ];
    let (h, v) = ([LEFT, RIGHT, RIGHT, LEFT], [TOP, TOP, BOTTOM, BOTTOM]);
    let radii = std::array::from_fn(|c| {
        let [rx, ry] = outer.radii[c];
        let r = [(rx - k[h[c]]).max(0.0), (ry - k[v[c]]).max(0.0)];
        if r[0] > 0.0 && r[1] > 0.0 {
            r
        } else {
            [0.0, 0.0]
        }
    });
    RRect { edges, radii }
}

/// How far round corner `c` of `r` (0 to 1, as [`RRect::at`]'s `t`) the
/// point `p` on its arc is: its angle about the corner's centre.
fn corner_angle(r: &RRect, c: usize, p: Pt) -> f32 {
    let [x0, y0, x1, y1] = r.edges;
    let [rx, ry] = r.radii[c];
    if rx <= 0.0 || ry <= 0.0 {
        return 0.0;
    }
    let (sin, cos) = match c {
        0 => ((y0 + ry - p[1]) / ry, (x0 + rx - p[0]) / rx),
        1 => ((p[0] - (x1 - rx)) / rx, (y0 + ry - p[1]) / ry),
        2 => ((p[1] - (y1 - ry)) / ry, (p[0] - (x1 - rx)) / rx),
        _ => ((x0 + rx - p[0]) / rx, (p[1] - (y1 - ry)) / ry),
    };
    (sin.atan2(cos) / std::f32::consts::FRAC_PI_2).clamp(0.0, 1.0)
}

/// The closed path down the middle of a rounded border, clockwise from
/// where the top edge leaves the top-left corner, with each point's
/// distance along it; and Blink's centre path, which the pattern is laid
/// along (U08k2): its own place, whole px in, and Skia's lengths.
struct Loop {
    pts: Vec<Pt>,
    at: Vec<f32>,
    /// Each point's rung across the ring (U08k6): the outer and inner
    /// rounded rects' points at its place round its corner (or at its
    /// side's end), so consecutive rungs bound convex tiles that cover
    /// the ring.
    rungs: Vec<[Pt; 2]>,
    /// Each corner's span of points.
    corner: [(usize, usize); 4],
    /// Blink's centre path ([`blink_centre`]).
    blink: RRect,
    /// Blink's centre path as Skia's dash effect measures it, at the
    /// canvas's scale.
    skia: Measure,
    /// The length Blink picks the pattern from:
    /// `static_cast<int>(centerline_path.length())`
    /// (box_border_painter.cc:1832-1834), `Path::length` measuring
    /// without a scale (path.cc:259-267).
    plen: f32,
    /// The outer edge, a convex polygon clockwise: Blink clips a rounded
    /// border to it (box_border_painter.cc:1456-1464).
    outer: Vec<Pt>,
    /// The inner edge, likewise: Blink clips it out (:1466-1468).
    inner: Vec<Pt>,
}

impl Loop {
    /// The middle path of `r` (drawn), with Blink's centre path for the
    /// `outer` rounded rect and side widths `w`, measured at `scale`, and
    /// the ring between `outer` and `inner`.
    fn new(r: &RRect, outer: &RRect, inner: &RRect, w: [f32; 4], scale: f32) -> Loop {
        let blink = blink_centre(outer, w);
        let skia = Measure::new(&blink, scale);
        let plen = Measure::new(&blink, 1.0).len().trunc();
        let mut pts = vec![r.at(0, 1.0)];
        let mut rungs = vec![[outer.at(0, 1.0), inner.at(0, 1.0)]];
        let mut corner = [(0, 0); 4];
        for c in [1, 2, 3, 0] {
            // Fine enough for the outer edge's curve too.
            let n = r.segments(c).max(outer.segments(c));
            let start = pts.len();
            for j in 0..=n {
                let t = j as f32 / n as f32;
                pts.push(r.at(c, t));
                rungs.push([outer.at(c, t), inner.at(c, t)]);
            }
            corner[c] = (start, pts.len() - 1);
        }
        let mut at = vec![0.0];
        for k in 1..pts.len() {
            at.push(at[k - 1] + dist(pts[k - 1], pts[k]));
        }
        Loop {
            pts,
            at,
            rungs,
            corner,
            blink,
            skia,
            plen,
            outer: rim(outer),
            inner: rim(inner),
        }
    }

    fn len(&self) -> f32 {
        *self.at.last().unwrap_or(&0.0)
    }

    /// How far along this loop the point lies that Skia puts `d` along
    /// Blink's centre path: on a side, at the same place along it; on a
    /// corner, at the same angle round it (the two paths' corners share
    /// their centres, so a dash end square to one is square to the other).
    fn along(&self, d: f32) -> f32 {
        let Some((k, t)) = self.skia.locate(d) else {
            return 0.0;
        };
        match &self.skia.pieces[k] {
            Piece::Line { side, from, to } => {
                // This loop's run along `side`: from the corner before it
                // to the one after (the loop starts on the top's run).
                let a = if *side == TOP {
                    0
                } else {
                    self.corner[*side].1
                };
                let b = self.corner[(side + 1) % 4].0;
                let (pa, pb) = (self.pts[a], self.pts[b]);
                let p = lerp(*from, *to, t);
                match unit([pb[0] - pa[0], pb[1] - pa[1]]) {
                    Some(u) => {
                        let s = (p[0] - pa[0]) * u[0] + (p[1] - pa[1]) * u[1];
                        self.at[a] + s.clamp(0.0, self.at[b] - self.at[a])
                    }
                    None => self.at[a],
                }
            }
            Piece::Conic { corner, p } => {
                let u = corner_angle(&self.blink, *corner, conic_at(p, t));
                let (from, to) = self.corner[*corner];
                let n = to - from;
                if n == 0 {
                    return self.at[from];
                }
                let x = u * n as f32;
                let j = (x.floor() as usize).min(n - 1);
                let f = x - j as f32;
                let (a, b) = (self.at[from + j], self.at[from + j + 1]);
                a + (b - a) * f
            }
        }
    }

    /// The ring's tile `k` (it wraps): the convex quad between rungs `k`
    /// and `k + 1`, clockwise.
    fn tile(&self, k: usize) -> [Pt; 4] {
        let k = k % (self.rungs.len() - 1);
        let ([o0, i0], [o1, i1]) = (self.rungs[k], self.rungs[k + 1]);
        [o0, o1, i1, i0]
    }

    /// The ring's tiles between `a` and `b` along this loop (it wraps), in
    /// order, and on past either end while `more` holds for the next one:
    /// where the sides differ in width a rung leans far from the line
    /// square to Blink's path, so a piece reaches tiles past its span.
    fn tiles(&self, a: f32, b: f32, more: impl Fn(&[Pt; 4]) -> bool) -> Vec<[Pt; 4]> {
        let n = self.rungs.len().saturating_sub(1);
        let l = self.len();
        let hit: Vec<bool> = (0..n)
            .map(|k| {
                let (s0, s1) = (self.at[k], self.at[k + 1]);
                [-l, 0.0, l].iter().any(|d| s1 + d > a && s0 + d < b)
            })
            .collect();
        let mut count = hit.iter().filter(|h| **h).count();
        let Some(mut first) = (0..n).find(|k| hit[*k] && !hit[(k + n - 1) % n]) else {
            // None, or the whole ring.
            return (0..count).map(|k| self.tile(k)).collect();
        };
        while count < n && more(&self.tile(first + n - 1)) {
            first = (first + n - 1) % n;
            count += 1;
        }
        while count < n && more(&self.tile(first + count)) {
            count += 1;
        }
        (first..first + count).map(|k| self.tile(k)).collect()
    }

    /// The half-plane past (`forward`) or short of the line square to
    /// Blink's path `d` along it (Skia's place and tangent there): where a
    /// stroke's butt end there cuts it.
    fn square(&self, d: f32, forward: bool) -> Half {
        let p = self.skia.pos(d);
        let t = self.skia.tan(d);
        // `Half::eval` is then the distance past `p` along `t`.
        Half {
            line: (p, [p[0] + t[1], p[1] - t[0]]),
            sign: if forward { 1.0 } else { -1.0 },
        }
    }

    /// Whether a dot `d` across at `c` reaches into the inner rounded
    /// rect (by more than its edge's sampling).
    fn reaches_in(&self, c: Pt, d: f32) -> bool {
        let inside = halves_of(&self.inner);
        inside.len() >= 3
            && !fan(&clip_polygon(polygon(&Shape::Dot(c, d - 0.2)), &inside)).is_empty()
    }

    /// The part in the ring of a dot `d` across at `c`, `at` along this
    /// loop, cut by `clips` too: its wedges' part of each tile its rim or
    /// the ramp half a px outside it meets (U08k13: `st` and all, so the
    /// rim left keeps its antialiasing).
    fn ring_dot(&self, c: Pt, d: f32, at: f32, clips: &[Half]) -> Vec<[(Pt, Pt); 3]> {
        let reach = polygon(&Shape::Dot(c, d + DOT_PAD));
        let wedges = dot_wedges(c, d, DOT_PAD);
        let meets = |q: &[Pt; 4]| !fan(&clip_polygon(reach.clone(), &halves_of(q))).is_empty();
        self.tiles(at - d / 2.0, at + d / 2.0, meets)
            .iter()
            .flat_map(|q| {
                let mut hs = halves_of(q);
                hs.extend_from_slice(clips);
                clip_wedges(&wedges, &hs)
            })
            .collect()
    }

    /// The point `s` along.
    #[cfg(test)]
    fn pos(&self, s: f32) -> Pt {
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
        lerp(a, b, f)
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
) -> Vec<Shape> {
    let l = path.len();
    let t = width.round().max(1.0);
    // The pattern as Blink picks it, from the path's length in whole px
    // at 1x (`DashEffectFromStrokeStyle`, styled_stroke_data.cc), laid
    // along Blink's centre path as Skia's dash effect lays it
    // (`SkDashPath::InternalFilter`, SkDashPath.cpp:391-447): from 0, in
    // double precision, while short of the length Skia measures at the
    // canvas's scale. The closed path's first piece is drawn last, where
    // it was; the last one may sit right before it.
    let (plen, total) = (path.plen, path.skia.len());
    // `[a, b)` spans along Blink's path, or dot centres.
    let mut spans: Vec<[f32; 2]> = Vec::new();
    let mut dots = Vec::new();
    let on_off = match line {
        Line::Dotted if t > 3.0 => {
            let step = if plen < 2.0 * t {
                // Not enough room for two: a gap past the length.
                2.0 * t
            } else {
                select_best_dash_gap(plen, t, t, true) + t - 0.01
            };
            Some((0.0, step))
        }
        Line::Dotted => intervals(plen, t, t, false, true),
        _ => {
            let (dash, gap) = dash_lengths(t);
            intervals(plen, dash, gap, true, true)
        }
    };
    match on_off {
        None => spans.push([0.0, total]),
        Some((on, off)) => {
            let mut d = 0.0f64;
            while d < f64::from(total) {
                if on > 0.0 {
                    spans.push([d as f32, ((d + f64::from(on)) as f32).min(total)]);
                } else {
                    dots.push(d as f32);
                }
                d += f64::from(on);
                d += f64::from(off);
            }
        }
    }
    // The run's span along the path, and the cuts at its ends.
    let (lo, hi, ends) = if run.closed {
        (0.0, l, Vec::new())
    } else {
        let end = (run.from + run.count) % 4;
        let lo = path.cut(run.from, lines[run.from]);
        let mut hi = path.cut(end, lines[end]);
        if hi <= lo {
            hi += l;
        }
        // `Half::of` the first side at its start corner and the last at
        // its end one, on the run's (maybe pushed) corner lines.
        let ends = vec![
            Half {
                line: lines[run.from],
                sign: -1.0,
            },
            Half {
                line: lines[end],
                sign: 1.0,
            },
        ];
        (lo, hi, ends)
    };
    // Where a piece `[a, b]` falls: outside the run (`None`), or inside
    // it, with the miters of the ends it is across to cut it at (only
    // those: a run of several sides is not on one side of its far end's
    // miter line).
    let place = |a: f32, b: f32| -> Option<Vec<Half>> {
        if run.closed {
            return Some(Vec::new());
        }
        let (mut first, mut last) = (false, false);
        let mut seen = false;
        for shift in [-l, 0.0, l] {
            let (a, b) = (a + shift, b + shift);
            if b <= lo || a >= hi {
                continue;
            }
            seen = true;
            first |= a < lo;
            last |= b > hi;
        }
        let picked = [first, last];
        seen.then(|| {
            ends.iter()
                .zip(picked)
                .filter_map(|(h, p)| p.then_some(*h))
                .collect()
        })
    };
    let mut out = Vec::new();
    for [a, b] in spans {
        // U08k6: a dash (or square dot) is the ring between the lines
        // square to Blink's path at its ends. The painter strokes it 2.2
        // times the widest of its side and the two beside it, butt-ended,
        // and clips that to the ring (box_border_painter.cc:1745-1764,
        // 1833-1867 at Chromium 148; Paint()'s clips, :1456-1468), which
        // the stroke spans even where the sides beside differ in width.
        let Some(clips) = place(path.along(a), path.along(b)) else {
            continue;
        };
        let tris = dash(path, a, b);
        if !tris.is_empty() {
            out.extend(clip(Shape::Tris(tris), &clips));
        }
    }
    for s in dots {
        let at = path.along(s);
        let Some(clips) = place(at - t / 2.0, at + t / 2.0) else {
            continue;
        };
        // On Blink's path, whole px in: an odd width's dot reaches half a
        // px past the outer edge, which cuts it; where the sides beside
        // differ in width, one may reach into the inner edge, which cuts
        // it too (U08k6): then it is the dot's part of each of the ring's
        // tiles.
        let c = path.skia.pos(s);
        if path.reaches_in(c, t) {
            let part = path.ring_dot(c, t, at, &clips);
            if !part.is_empty() {
                out.push(Shape::DotPart(part));
            }
            continue;
        }
        let mut cuts = reaching(&path.outer, &Shape::Dot(c, t));
        cuts.extend_from_slice(&clips);
        out.extend(clip(Shape::Dot(c, t), &cuts));
    }
    out
}

/// The ring between the lines square to Blink's path at `a` and `b`
/// (Skia's distances along it), as triangles: the ring's tiles near the
/// piece, cut at its ends. The whole ring when the piece is the whole
/// path.
fn dash(path: &Loop, a: f32, b: f32) -> Vec<[Pt; 3]> {
    if b - a >= path.skia.len() {
        return path
            .tiles(0.0, path.len(), |_| false)
            .iter()
            .flat_map(|q| fan(q))
            .collect();
    }
    if b <= a {
        return Vec::new();
    }
    let ends = [path.square(a, true), path.square(b, false)];
    let cut = |q: &[Pt; 4]| fan(&clip_polygon(q.to_vec(), &ends));
    path.tiles(path.along(a), path.along(b), |q| !cut(q).is_empty())
        .iter()
        .flat_map(cut)
        .collect()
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
            radii: [[radius; 2]; 4],
        }
    }

    /// The area a mark covers.
    fn mark_area(m: &Mark<C>) -> f32 {
        match &m.shape {
            Shape::Rect(_, [w, h]) => w * h,
            Shape::Dot(_, d) => std::f32::consts::PI * d * d / 4.0,
            Shape::Tris(t) => t.iter().map(|t| area(t).abs()).sum(),
            Shape::DotPart(t) => ink_area(t),
        }
    }

    /// `st` at `p` in the triangle `t` (corners and their `st`), as GPUI
    /// interpolates it; `None` outside the triangle.
    fn st_at(t: &[(Pt, Pt); 3], p: Pt) -> Option<Pt> {
        let [(a, sa), (b, sb), (c, sc)] = *t;
        let det = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
        if det.abs() < 1e-12 {
            return None;
        }
        let wb = ((p[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (p[1] - a[1])) / det;
        let wc = ((b[0] - a[0]) * (p[1] - a[1]) - (p[0] - a[0]) * (b[1] - a[1])) / det;
        let wa = 1.0 - wb - wc;
        let e = -1e-6;
        (wa >= e && wb >= e && wc >= e)
            .then(|| std::array::from_fn(|k| sa[k] * wa + sb[k] * wb + sc[k] * wc))
    }

    #[test]
    fn clipped_dot_triangles_keep_half_the_disc_without_shader_padding() {
        let half = Half {
            line: ([0., 0.], [2., 3.]),
            sign: 1.,
        };
        let wedges = clip_wedges(&dot_wedges([0., 0.], 6., DOT_PAD), &[half]);
        let tiles = dot_ink(&wedges);
        assert!(tiles.iter().flatten().all(|p| half.eval(*p) >= -1e-5));
        let ink: f32 = tiles.iter().map(|t| area(t).abs()).sum();
        assert!((ink - 4.5 * std::f32::consts::PI).abs() < 0.01, "{ink}");
    }

    /// The area of a dot's wedges, whole or cut, inside its rim: where
    /// GPUI's path shader puts the middle of its ramp or in (`s^2 <= t`).
    /// In each triangle's `st`, the part above the parabola (64 chords),
    /// scaled to the triangle's area.
    fn ink_area(wedges: &[[(Pt, Pt); 3]]) -> f32 {
        wedges
            .iter()
            .map(|w| {
                let st = w.map(|v| v.1);
                let whole = area(&st).abs();
                if whole < 1e-12 {
                    return 0.0;
                }
                let (lo, hi) = st
                    .iter()
                    .fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p[0]), h.max(p[0])));
                let n = 64;
                let s = |k: usize| lo + (hi - lo) * k as f32 / n as f32;
                let above: Vec<Half> = (0..n)
                    .map(|k| Half {
                        line: ([s(k), s(k) * s(k)], [s(k + 1), s(k + 1) * s(k + 1)]),
                        sign: 1.0,
                    })
                    .collect();
                let inside: f32 = fan(&clip_polygon(st.to_vec(), &above))
                    .iter()
                    .map(|t| area(t).abs())
                    .sum();
                inside / whole * area(&w.map(|v| v.0)).abs()
            })
            .sum()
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
            // Inside the rim.
            Shape::DotPart(t) => t
                .iter()
                .any(|t| st_at(t, p).is_some_and(|st| st[0] * st[0] <= st[1])),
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

    /// U08k20b3, measured in Chromium 147 at 1x to 4x (sides 1 to 8 px
    /// beside transparent ones 1 to 6 px wide): Blink clips a dotted or
    /// dashed side whose two miters differ in kind (`ClipBorderSidePolygon`)
    /// once per miter, each clip pushed `kExtensionLength` (0.1 px) along
    /// the side toward its corner. Beside one transparent side (the other
    /// end uncut) the cut moves 0.1 px into it along a top or bottom side;
    /// along a left or right side Skia rounds the push to a quarter device
    /// px (none at 1x, 0.125 px at 2x and 4x, 0.083 at 3x). Between two
    /// transparent sides (two soft miters) and on a solid side (its own
    /// polygon) the cut stays on the diagonal.
    #[test]
    fn a_clip_beside_one_transparent_side_is_pushed_into_it() {
        // The point `delta` px short of `cut`'s diagonal with transparent
        // side `clear` (`a` px wide) in a 36 px square, 3 px into `cut`.
        let probe = |cut: usize, clear: usize, a: f32, delta: f32| -> Pt {
            let along = if matches!(clear, LEFT | TOP) {
                a / 2. - delta
            } else {
                36. - a / 2. + delta
            };
            let across = if matches!(cut, TOP | LEFT) { 3. } else { 33. };
            if matches!(cut, TOP | BOTTOM) {
                [along, across]
            } else {
                [across, along]
            }
        };
        for scale in [1., 2., 3., 4.] {
            for a in [1., 2., 4., 6.] {
                for clear in [TOP, RIGHT, BOTTOM, LEFT] {
                    for line in [Line::Dashed, Line::Dotted, Line::Solid] {
                        for both in [false, true] {
                            let mut sides = [side(6., line, BLUE); 4];
                            sides[clear] = side(a, Line::Solid, CLEAR);
                            if both {
                                sides[(clear + 2) % 4] = side(a, Line::Solid, CLEAR);
                            }
                            let ms = marks_at(&boxed([36., 36.], sides, 0.), scale);
                            // The cut sides run across `clear`.
                            let vertical = matches!(clear, TOP | BOTTOM);
                            let push = if line == Line::Solid || both {
                                0.
                            } else if vertical {
                                [0., 0.125, 0.25 / 3., 0.125][scale as usize - 1]
                            } else {
                                0.1
                            };
                            for cut in adjacent(clear) {
                                for delta in [push - 0.02, push + 0.02] {
                                    let p = probe(cut, clear, a, delta);
                                    assert_eq!(
                                        color_at(&ms, p).is_some(),
                                        delta < push,
                                        "{line:?} {scale}x, {a} px clear side {clear} \
                                         (both: {both}), side {cut} at {p:?}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// U08k20b3: the push follows the miters' kinds, not transparency. A
    /// differently coloured dashed neighbour (soft) at one end and none at
    /// the other pushes the cut; differently coloured neighbours at both
    /// ends (two soft miters) don't; a same-coloured dotted neighbour (a
    /// hard miter) beside an uncut end pushes it too.
    #[test]
    fn the_push_follows_the_kinds_of_the_two_miters() {
        let dashed = |c| side(6., Line::Dashed, c);
        let top_cut_x = |sides: [Side<C>; 4]| {
            let ms = marks_at(&boxed([36., 36.], sides, 0.), 2.);
            let top: Vec<_> = ms.iter().filter(|m| m.side == TOP).cloned().collect();
            // Where the top's ink starts on the row 3 px down (its diagonal
            // with a 6 px left side crosses there at x = 3).
            (0..=400)
                .map(|k| 2.5 + k as f32 * 0.0025)
                .find(|x| color_at(&top, [*x, 3.]).is_some())
                .expect("the top's ink")
        };
        let near = |x: f32, want: f32| (x - want).abs() < 0.01;
        let x = top_cut_x([dashed(BLUE), dashed(BLUE), dashed(BLUE), dashed(RED)]);
        assert!(near(x, 2.9), "{x}");
        let x = top_cut_x([dashed(BLUE), dashed(RED), dashed(BLUE), dashed(RED)]);
        assert!(near(x, 3.0), "{x}");
        let dotted = side(6., Line::Dotted, BLUE);
        let x = top_cut_x([dashed(BLUE), dashed(BLUE), dashed(BLUE), dotted]);
        assert!(near(x, 2.9), "{x}");
        assert_eq!(
            [LEFT, RIGHT].map(|a| miter_kind(
                &[dashed(BLUE), dashed(BLUE), dashed(BLUE), dotted],
                TOP,
                a,
                &[true; 4]
            )),
            [Miter::Hard, Miter::None]
        );
    }

    /// U08k20b3: on a rounded box Blink paints a side curved with a miter
    /// at each corner, hard beside its own colour and soft beside another
    /// (or a transparent side), so a curved side beside one transparent
    /// side is pushed into it, solid too (Chromium 147 at 2x reads 207
    /// where the diagonal's coverage is 168). Beside two it isn't.
    #[test]
    fn a_curved_side_beside_one_transparent_side_is_pushed_into_it() {
        for line in [Line::Solid, Line::Dashed] {
            for both in [false, true] {
                let mut sides = [side(6., line, BLUE); 4];
                sides[LEFT] = side(4., Line::Solid, CLEAR);
                if both {
                    sides[RIGHT] = side(4., Line::Solid, CLEAR);
                }
                let ms = marks_at(&boxed([48., 40.], sides, 12.), 2.);
                // On the ring near the inner corner: the top's diagonal from
                // (0, 0) to (4, 6) crosses y = 5.4 at x = 3.6.
                let push = if both { 0. } else { 0.1 };
                for delta in [push - 0.02, push + 0.02] {
                    assert_eq!(
                        color_at(&ms, [3.6 - delta, 5.4]).is_some(),
                        delta < push,
                        "{line:?} (both: {both}) {delta}"
                    );
                }
            }
        }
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
        assert!(matches!(first.shape, Shape::DotPart(_)));
        // U08k20b3: pushed 0.1 px left (a soft miter, the other end
        // uncut): the band 0.1 / √2 px wide across the dot's 6 px too.
        let half = std::f32::consts::PI * 9.0 / 2.0 + 6.0 * 0.1 / 2f32.sqrt();
        assert!(
            (mark_area(first) - half).abs() < 0.05,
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
        // Each dash is the line's full width across: 2 x 2.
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
        // Blink's path (96 x 36, radius 6) is 252.74 px as Skia measures
        // it at 1x: 252 in whole px, 32 gaps of 3.875, a dot every 7.865
        // while short of 252.74. 33: Skia keeps the last one, 1.06 px
        // before the first.
        assert_eq!(ms.len(), 33);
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

    /// The ring's rungs run straight out of its arcs (a corner's outer,
    /// middle and inner points on one ray from its centre), and its
    /// tiles, clockwise and convex, cover the ring (U08k6).
    #[test]
    fn the_ring_s_rungs_run_out_of_its_arcs_and_tile_it() {
        let [outer, inner, centre] = rrects([40.0, 20.0], [2.0; 4], [[8.0; 2]; 4]);
        let path = Loop::new(&centre, &outer, &inner, [2.0; 4], 1.0);
        // The top-left arc: radii 8, 7 and 6 about (8, 8).
        let (from, to) = path.corner[0];
        assert!(to > from + 2, "{from}..{to}");
        for k in from..=to {
            let [o, i] = path.rungs[k];
            let ray = |p: Pt| unit([p[0] - 8.0, p[1] - 8.0]).expect("off the centre");
            assert!((dist(o, [8.0, 8.0]) - 8.0).abs() < 1e-4, "{k}: {o:?}");
            assert!((dist(i, [8.0, 8.0]) - 6.0).abs() < 1e-4, "{k}: {i:?}");
            assert!(dist(ray(o), ray(path.pts[k])) < 1e-4, "{k}");
            assert!(dist(ray(i), ray(path.pts[k])) < 1e-4, "{k}");
        }
        // Every tile's triangles turn clockwise; together they are the
        // ring: 40 x 20 at radius 8 less 36 x 16 at radius 6, each
        // corner 8 chords of its arc.
        let tris: Vec<[Pt; 3]> = path
            .tiles(0.0, path.len(), |_| false)
            .iter()
            .flat_map(|q| fan(q))
            .collect();
        assert!(tris.iter().all(|t| area(t) > 0.0));
        assert_eq!(to - from, 8);
        let corners = |r: f32| 4.0 * 8.0 * r * r / 2.0 * (std::f32::consts::PI / 16.0).sin();
        let ring = (800.0 - 4.0 * 64.0 + corners(8.0)) - (576.0 - 4.0 * 36.0 + corners(6.0));
        let got: f32 = tris.iter().map(area).sum();
        assert!((got - ring).abs() < 0.01, "{got} vs {ring}");
        // A stretch takes the tiles it touches, across the start too.
        let l = path.len();
        let none = |_: &[Pt; 4]| false;
        assert_eq!(path.tiles(1.0, 2.0, none).len(), 1);
        assert_eq!(path.tiles(-0.5, 0.5, none).len(), 2);
        assert_eq!(path.tiles(l - 0.5, l + 0.5, none).len(), 2);
        // And on past either end while the next one is wanted (here back
        // round the top-left corner to where its outer edge drops below
        // y = 1), never past the whole ring.
        let near = |q: &[Pt; 4]| q.iter().any(|p| p[1] < 1.0 && p[0] < 30.0);
        let core = path.tiles(10.0, 11.0, none);
        let got = path.tiles(10.0, 11.0, near);
        assert_eq!(core.len(), 1);
        assert!(got.len() > 2, "{}", got.len());
        assert_eq!(got.last(), core.last());
        assert!(got[..got.len() - 1].iter().all(near));
        assert!(got[0].iter().all(|p| p[0] < 8.0));
        assert_eq!(path.tiles(1.0, 2.0, |_| true).len(), path.pts.len() - 1);
    }

    /// Blink paints a rounded box's dotted or dashed side straight when
    /// its inner edge arcs at neither corner (U08k5): each radius no wider
    /// than the border on its own axis.
    #[test]
    fn a_dotted_or_dashed_side_is_straight_where_its_inner_edge_doesn_t_arc() {
        let flat = |line: Line, w: [f32; 4], radii: [f32; 4]| {
            let s = std::array::from_fn(|i| side(w[i], line, RED));
            let [_, inner, _] = rrects([104.0, 56.0], w, radii.map(|r| [r; 2]));
            painted_straight(&s, &inner)
        };
        let (dot, dash) = (Line::Dotted, Line::Dashed);
        assert_eq!(flat(dot, [6.0; 4], [6.0; 4]), [true; 4]);
        assert_eq!(flat(dash, [6.0; 4], [6.0; 4]), [true; 4]);
        assert_eq!(flat(dot, [5.0; 4], [4.0; 4]), [true; 4]);
        // A radius past the width arcs inside.
        assert_eq!(flat(dot, [6.0; 4], [7.0; 4]), [false; 4]);
        assert_eq!(flat(dash, [3.0; 4], [4.0; 4]), [false; 4]);
        // Either corner arcing curves the side.
        assert_eq!(
            flat(dot, [6.0; 4], [4.0, 4.0, 20.0, 20.0]),
            [true, false, false, false]
        );
        assert_eq!(
            flat(dash, [6.0; 4], [4.0, 4.0, 4.0, 20.0]),
            [true, true, false, false]
        );
        // Each axis's radius less its own side's width: 6 px top and
        // bottom, 4 px left and right; at 5 px the corners arc across.
        assert_eq!(flat(dot, [6.0, 4.0, 6.0, 4.0], [4.0; 4]), [true; 4]);
        assert_eq!(flat(dot, [6.0, 4.0, 6.0, 4.0], [5.0; 4]), [false; 4]);
        // Every other line fills the ring either way.
        for line in [Line::Solid, Line::Double, Line::Groove, Line::Inset] {
            assert_eq!(flat(line, [6.0; 4], [6.0; 4]), [false; 4], "{line:?}");
        }
        // Each side by its own line.
        let s = [
            side(6.0, dot, RED),
            side(6.0, Line::Solid, RED),
            side(6.0, dash, BLUE),
            side(6.0, Line::Solid, RED),
        ];
        let [_, inner, _] = rrects([104.0, 56.0], [6.0; 4], [[6.0; 2]; 4]);
        assert_eq!(painted_straight(&s, &inner), [true, false, true, false]);
    }

    /// A dotted or dashed run less its straight sides: the stretches of
    /// curved ones, in order, none closed.
    #[test]
    fn a_run_s_curved_parts_lie_between_its_straight_sides() {
        let run = |from, count, closed| Run {
            from,
            count,
            closed,
        };
        let ring = run(0, 4, true);
        assert_eq!(curved_parts(&ring, &[false; 4]), vec![ring.clone()]);
        assert_eq!(curved_parts(&ring, &[true; 4]), vec![]);
        assert_eq!(
            curved_parts(&ring, &[true, false, false, false]),
            vec![run(1, 3, false)]
        );
        assert_eq!(
            curved_parts(&ring, &[false, true, false, false]),
            vec![run(2, 3, false)]
        );
        assert_eq!(
            curved_parts(&ring, &[false, true, false, true]),
            vec![run(2, 1, false), run(0, 1, false)]
        );
        // An open run, from the left side round to the right.
        let open = run(3, 3, false);
        assert_eq!(
            curved_parts(&open, &[true, false, false, false]),
            vec![run(3, 1, false), run(1, 1, false)]
        );
        assert_eq!(
            curved_parts(&open, &[false, false, true, false]),
            vec![open]
        );
    }

    /// A side painted straight is the square box's side (its dots or
    /// dashes, miters and paint order) cut by the outer curve (U08k5).
    #[test]
    fn a_straight_side_is_the_square_box_s_cut_by_the_outer_curve() {
        let (size, r) = ([104.0, 56.0], 6.0);
        for (line, colors) in [
            (Line::Dotted, [RED; 4]),
            (Line::Dashed, [RED, BLUE, GREEN, BLUE]),
            // Corner dots cut on the miter, then by the curve (U08k13).
            (Line::Dotted, [RED, BLUE, RED, BLUE]),
        ] {
            let sides = colors.map(|c| side(6.0, line, c));
            // Dots as the wedges the clipped ones are cut from (U08k13).
            let drawn = |b: BoxBorder<C>| -> Vec<Mark<C>> {
                marks(&b)
                    .into_iter()
                    .map(|m| match m.shape {
                        Shape::Dot(c, d) => Mark {
                            shape: Shape::DotPart(dot_wedges(c, d, DOT_PAD)),
                            ..m
                        },
                        _ => m,
                    })
                    .collect()
            };
            let round = drawn(boxed(size, sides, r));
            let square = drawn(boxed(size, sides, 0.0));
            // How far inside the outer curve (on a corner).
            let inside = |p: Pt| {
                let c = [p[0].clamp(r, size[0] - r), p[1].clamp(r, size[1] - r)];
                r - dist(p, c)
            };
            let mut cut = 0;
            // A grid off the miter lines (where the sides meet, either may
            // cover a point).
            for j in 0..(4.0 * size[1]) as usize {
                for i in 0..(4.0 * size[0]) as usize {
                    let p = [(i as f32 + 0.3) / 4.0, (j as f32 + 0.6) / 4.0];
                    if p[0] > 8.0 && p[0] < 96.0 && p[1] > 8.0 && p[1] < 48.0 {
                        continue;
                    }
                    let (got, want) = (color_at(&round, p), color_at(&square, p));
                    let d = inside(p);
                    if d > 0.15 {
                        assert_eq!(got, want, "{line:?} at {p:?}");
                    } else if d < -0.15 {
                        assert_eq!(got, None, "{line:?} at {p:?}");
                        cut += usize::from(want.is_some());
                    }
                }
            }
            assert!(cut > 20, "{line:?}: {cut}");
        }
        // The corner's dot and dash, cut.
        let ms = marks(&boxed(size, [side(6.0, Line::Dashed, RED); 4], r));
        for p in [[3.5, 2.5], [5.0, 1.0], [1.0, 5.0], [2.0, 2.0]] {
            assert_eq!(color_at(&ms, p), Some(RED), "{p:?}");
        }
        for p in [[1.5, 0.5], [0.5, 1.5], [1.2, 1.2]] {
            assert_eq!(color_at(&ms, p), None, "{p:?}");
        }
    }

    /// Where a straight side breaks a ring, the curved sides left run
    /// from corner to corner, each end cut by its own miter only: the
    /// left side's dot at a straight top's corner stays (U08k5).
    #[test]
    fn a_curved_stretch_is_cut_at_its_own_ends() {
        let b = BoxBorder {
            size: [104.0, 56.0],
            sides: [side(6.0, Line::Dotted, RED); 4],
            radii: [4.0, 4.0, 20.0, 20.0].map(|r| [r; 2]),
        };
        let ms = marks(&b);
        // The top's corner dots, straight, then the rest from the right.
        assert!(ms.iter().filter(|m| m.side == TOP).count() >= 9);
        assert!(ms.iter().all(|m| m.side == TOP || m.side == RIGHT));
        let curved: Vec<_> = ms.iter().filter(|m| m.side == RIGHT).cloned().collect();
        for p in [[3.0, 6.5], [101.0, 6.5]] {
            assert_eq!(color_at(&curved, p), Some(RED), "{p:?}");
        }
        // Each stays on its side of the miter.
        for m in &curved {
            let Shape::Tris(t) = &m.shape else { continue };
            for p in t.iter().flatten() {
                assert!(p[1] >= p[0].min(104.0 - p[0]) - 0.05, "{p:?}");
            }
        }
    }

    /// Round a corner between sides of different widths a dash fills the
    /// ring between the lines square to Blink's path at its ends (U08k6):
    /// Blink strokes it 2.2 times the widest width, butt-ended, and clips
    /// it to the ring.
    #[test]
    fn a_dash_round_a_corner_between_widths_fills_the_ring_between_its_ends() {
        let w = [6.0, 2.0, 6.0, 2.0];
        let [outer, inner, centre] = rrects([104.0, 56.0], w, [[12.0; 2]; 4]);
        let path = Loop::new(&centre, &outer, &inner, w, 2.0);
        // Inside the outer curve (radius 12 about (12, 12)) and outside
        // the inner one (radii 10 and 6), by `m`.
        let in_ring = |p: Pt, m: f32| {
            let (dx, dy) = ((12.0 - p[0]).max(0.0), (12.0 - p[1]).max(0.0));
            let inner = p[0] < 2.0 - m
                || p[1] < 6.0 - m
                || (dx / (10.0 + m)).powi(2) + (dy / (6.0 + m)).powi(2) > 1.0;
            dist(p, [p[0].max(12.0), p[1].max(12.0)]) < 12.0 - m && inner
        };
        // 3 px dashes from the left side round the top-left corner (the
        // path's last piece: Blink's centre path there has radii 11 and
        // 9, about 15.7 px long), every half px.
        let total = path.skia.len();
        for k in 0..27 {
            let a = total - 16.0 + k as f32 * 0.5;
            let b = a + 3.0;
            let mark = Mark {
                side: TOP,
                color: RED,
                shape: Shape::Tris(dash(&path, a, b)),
            };
            let Shape::Tris(tris) = &mark.shape else {
                unreachable!()
            };
            assert!(!tris.is_empty(), "{a}");
            for p in tris.iter().flatten() {
                assert!(in_ring(*p, -0.1), "{a}: {p:?}");
            }
            // Across the ring at each end: covered just inside, not
            // outside.
            for (d, into) in [(a, 1.0), (b, -1.0)] {
                let (p, t) = (path.skia.pos(d), path.skia.tan(d));
                let n = [t[1], -t[0]];
                let mut seen = 0;
                for k in -160..=160 {
                    let s = k as f32 * 0.05;
                    let q = [p[0] + n[0] * s, p[1] + n[1] * s];
                    if !in_ring(q, 0.15) {
                        continue;
                    }
                    seen += 1;
                    let step = |e: f32| [q[0] + t[0] * e * into, q[1] + t[1] * e * into];
                    assert!(covers(&mark, step(0.1)), "{a}..{b} at {d}: {q:?}");
                    assert!(!covers(&mark, step(-0.1)), "{a}..{b} at {d}: {q:?}");
                }
                // Across 2 to 6 px of ring.
                assert!(seen >= 25, "{a}..{b} at {d}: {seen}");
            }
        }
    }

    /// A dot reaches into the inner rounded rect when it crosses the
    /// inner edge by more than the edge's sampling; one that only grazes
    /// it stays a round dot.
    #[test]
    fn a_dot_reaches_in_past_the_inner_edge_s_sampling() {
        let w = [8.0, 3.0, 8.0, 3.0];
        let [outer, inner, centre] = rrects([104.0, 56.0], w, [[16.0; 2]; 4]);
        let path = Loop::new(&centre, &outer, &inner, w, 2.0);
        // The inner edge's top runs along y = 8.
        assert!(!path.reaches_in([50.0, 4.0], 8.0));
        assert!(!path.reaches_in([50.0, 4.05], 8.0));
        assert!(path.reaches_in([50.0, 4.3], 8.0));
        assert!(path.reaches_in([50.0, 6.0], 8.0));
    }

    /// A dot that reaches into the inner rounded rect is its part of the
    /// ring: the tiles it meets, however far its rungs lean (U08k6).
    #[test]
    fn a_dot_cut_by_the_inner_curve_is_its_part_of_the_ring() {
        let area_of = |t: &[[Pt; 3]]| t.iter().map(|t| area(t).abs()).sum::<f32>();
        for (w, d) in [([8.0, 3.0, 8.0, 3.0], 8.0), ([6.0, 2.0, 6.0, 2.0], 6.0)] {
            let [outer, inner, centre] = rrects([104.0, 56.0], w, [[16.0; 2]; 4]);
            let path = Loop::new(&centre, &outer, &inner, w, 2.0);
            let mut cut = 0;
            for k in 0..(path.skia.len() / 0.25) as usize {
                let s = k as f32 * 0.25;
                let c = path.skia.pos(s);
                if !path.reaches_in(c, d) {
                    continue;
                }
                cut += 1;
                let got = ink_area(&path.ring_dot(c, d, path.along(s), &[]));
                // The disc, finer than `polygon`'s.
                let dot: Vec<Pt> = (0..256)
                    .map(|k| {
                        let a = k as f32 / 256.0 * std::f32::consts::TAU;
                        [c[0] + d / 2.0 * a.cos(), c[1] + d / 2.0 * a.sin()]
                    })
                    .collect();
                let part =
                    |edge: &[Pt]| area_of(&fan(&clip_polygon(dot.clone(), &halves_of(edge))));
                let want = part(&path.outer) - part(&path.inner);
                assert!((got - want).abs() < 0.1, "{w:?} at {s}: {got} vs {want}");
            }
            assert!(cut > 20, "{w:?}: {cut}");
        }
    }

    /// A round dot round a corner between sides of different widths that
    /// reaches past the inner curve is cut by it (U08k6): no mark reaches
    /// into the padding box, and a dot runs right up to its edge.
    #[test]
    fn a_dot_round_a_corner_between_widths_is_cut_by_the_inner_curve() {
        let size = [104.0, 56.0];
        let w = [8.0, 3.0, 8.0, 3.0];
        let b = BoxBorder {
            size,
            sides: std::array::from_fn(|i| side(w[i], Line::Dotted, RED)),
            radii: [[16.0; 2]; 4],
        };
        let ms = marks_at(&b, 2.0);
        // The inner rounded rect: (3, 8) to (101, 48), radii 13 and 8.
        let past_inner = |p: Pt, m: f32| {
            let dx = (16.0 - p[0]).max(p[0] - 88.0).max(0.0);
            let dy = (16.0 - p[1]).max(p[1] - 40.0).max(0.0);
            p[0] > 3.0 + m
                && p[0] < 101.0 - m
                && p[1] > 8.0 + m
                && p[1] < 48.0 - m
                && (dx / (13.0 - m)).powi(2) + (dy / (8.0 - m)).powi(2) < 1.0
        };
        let mut edge = 0;
        for j in 0..4 * 56 {
            for i in 0..4 * 104 {
                let p = [(i as f32 + 0.5) / 4.0, (j as f32 + 0.5) / 4.0];
                let hit = color_at(&ms, p).is_some();
                if past_inner(p, 0.15) {
                    assert!(!hit, "{p:?}");
                } else if hit && past_inner(p, -0.3) && (p[0] < 16.0 || p[0] > 88.0) {
                    edge += 1;
                }
            }
        }
        // Ink along the corners' inner curves (in the ring, within 0.3 px
        // of the edge).
        assert!(edge > 10, "{edge}");
    }

    const ACCENT: C = [0xc9, 0x64, 0x42, 255];
    const ACCENT_DARK: C = [0x75, 0x3a, 0x26, 255];
    const BLACK: C = [0, 0, 0, 255];

    fn hex(v: u32) -> C {
        [(v >> 16) as u8, (v >> 8) as u8, v as u8, 255]
    }

    /// Blink's `Color::Dark()` / `Light()`: every pair is Chromium's, read
    /// off its shot of 8 px `outset` boxes in each colour (U08k3; the
    /// lightened ones are the colours too dark to shade).
    #[test]
    fn dark_and_light_are_blinks() {
        for (c, d) in [
            (0xc96442, 0x753a26),
            (0x2563eb, 0x173f97),
            (0x808080, 0x2c2c2c),
            (0xe0e0e0, 0x8c8c8c),
            (0xf0f0f0, 0x9c9c9c),
            (0xffffff, 0xababab),
            (0xfefefe, 0xaaaaaa),
            (0xff0000, 0xab0000),
            (0x565656, 0x010101),
            (0x333333, 0x000000),
            (0x000000, 0x000000),
        ] {
            assert_eq!(dark(hex(c)), hex(d), "Dark(#{c:06x})");
        }
        for (c, l) in [
            (0x000000, 0x545454),
            (0x1a1a1a, 0x6e6e6e),
            (0x333333, 0x878787),
            (0x202020, 0x747474),
            (0x500000, 0xa40000),
            (0x003000, 0x008400),
            (0x003c4b, 0x007f9f),
            (0x0000f0, 0x0000ff),
        ] {
            assert_eq!(light(hex(c)), hex(l), "Light(#{c:06x})");
        }
        // Alpha is kept.
        assert_eq!(dark([255, 255, 255, 128]), [0xab, 0xab, 0xab, 128]);
        assert_eq!(light([0, 0, 0, 128]), [0x54, 0x54, 0x54, 128]);
    }

    /// The light side is the colour itself unless its darkened shade is
    /// too close to it (contrast under 1.75): then it is lightened. Each
    /// pair is Chromium's in its shots of 8 px outset boxes (U08k3).
    #[test]
    fn the_light_side_lightens_only_colours_too_dark_to_shade() {
        for (c, light_side) in [
            // Lightened (ratio under 1.75).
            (0x000000, 0x545454),
            (0x333333, 0x878787),
            (0x363636, 0x8a8a8a),
            (0x800000, 0xd40000),
            (0x004000, 0x009400),
            (0x0000f8, 0x0000ff),
            (0x003c4b, 0x007f9f),
            (0x033f28, 0x07935d),
            // As is (1.75 and over).
            (0x373737, 0x373737),
            (0x535353, 0x535353),
            (0x840000, 0x840000),
            (0x004200, 0x004200),
            (0x0042a5, 0x0042a5),
            (0x033c4b, 0x033c4b),
            (0x2563eb, 0x2563eb),
            (0xc96442, 0xc96442),
            (0xf0f0f0, 0xf0f0f0),
        ] {
            assert_eq!(tone(hex(c), false), hex(light_side), "#{c:06x}");
            assert_eq!(tone(hex(c), true), dark(hex(c)), "#{c:06x} dark");
        }
        // The test ignores alpha, the shade keeps it.
        assert_eq!(tone([0, 0, 0, 128], false), [0x54, 0x54, 0x54, 128]);
        assert_eq!(ACCENT.tone(true), ACCENT_DARK);
        assert_eq!(ACCENT.tone(false), ACCENT);
    }

    /// The colour of side `side`'s marks covering `p`.
    fn color_of(ms: &[Mark<C>], side: usize, p: Pt) -> Option<C> {
        ms.iter()
            .rev()
            .find(|m| m.side == side && covers(m, p))
            .map(|m| m.color)
    }

    /// A double side is two stripes a third of its width, one at each of
    /// its edges (Chromium's: 3 px 1-1-1, 4 px 1-2-1, 5 px 2-1-2, 6 px
    /// 2-2-2, 7 px 2-3-2, 8 px 3-2-3, 9 px 3-3-3); under 3 px it is solid.
    /// Four alike sides on square corners are two rings of rects that go
    /// square round the corners.
    #[test]
    fn double_sides_are_two_stripes_a_third_wide() {
        let ring = |w: f32| marks(&boxed([100.0, 30.0], [side(w, Line::Double, RED); 4], 0.0));
        for (w, stripes) in [
            (3.0, [(0.0, 1.0), (2.0, 3.0)]),
            (4.0, [(0.0, 1.0), (3.0, 4.0)]),
            (5.0, [(0.0, 2.0), (3.0, 5.0)]),
            (6.0, [(0.0, 2.0), (4.0, 6.0)]),
            (7.0, [(0.0, 2.0), (5.0, 7.0)]),
            (8.0, [(0.0, 3.0), (5.0, 8.0)]),
            (9.0, [(0.0, 3.0), (6.0, 9.0)]),
        ] {
            let ms = ring(w);
            assert!(ms.iter().all(|m| matches!(m.shape, Shape::Rect(..))), "{w}");
            assert_eq!(ms.len(), 8, "{w}: two rings of four");
            // Down the top and across the left: inside each stripe, a
            // quarter px from either edge, and inside the gap.
            for [a, b] in stripes.map(|(a, b)| [a, b]) {
                for at in [a + 0.25, b - 0.25] {
                    assert_eq!(color_at(&ms, [50.0, at]), Some(RED), "{w} top at {at}");
                    assert_eq!(color_at(&ms, [at, 15.0]), Some(RED), "{w} left at {at}");
                    assert_eq!(color_at(&ms, [50.0, 30.0 - at]), Some(RED), "{w} bottom");
                    assert_eq!(color_at(&ms, [100.0 - at, 15.0]), Some(RED), "{w} right");
                }
            }
            for at in [stripes[0].1 + 0.25, stripes[1].0 - 0.25] {
                assert_eq!(color_at(&ms, [50.0, at]), None, "{w} gap at {at}");
                assert_eq!(color_at(&ms, [at, 15.0]), None, "{w} left gap at {at}");
                assert_eq!(color_at(&ms, [50.0, 30.0 - at]), None, "{w} bottom gap");
                assert_eq!(color_at(&ms, [100.0 - at, 15.0]), None, "{w} right gap");
            }
            let gap = (stripes[0].1 + stripes[1].0) / 2.0;
            // Round the corner: outer stripe, gap, inner stripe.
            let (o, i) = (stripes[0].1 / 2.0, (stripes[1].0 + w) / 2.0);
            assert_eq!(color_at(&ms, [o, o]), Some(RED), "{w} corner outer");
            assert_eq!(color_at(&ms, [gap, gap]), None, "{w} corner gap");
            assert_eq!(color_at(&ms, [i, i]), Some(RED), "{w} corner inner");
            assert_eq!(
                color_at(&ms, [i, o]),
                Some(RED),
                "{w} the top's outer stripe"
            );
            assert_eq!(color_at(&ms, [gap, i]), None, "{w} the left's gap");
        }
        // 1 and 2 px: one solid line.
        for w in [1.0, 2.0] {
            let ms = ring(w);
            assert_eq!(ms.len(), 4, "{w}");
            assert_eq!(color_at(&ms, [50.0, w / 2.0]), Some(RED), "{w}");
            assert!(ms.iter().all(|m| match m.shape {
                Shape::Rect(_, [a, b]) => a.min(b) == w,
                _ => false,
            }));
        }
    }

    /// Double sides that differ in colour are cut on the corners'
    /// diagonals, stripe by stripe (Chromium's red-top box); a solid side
    /// beside a double one is cut too, and the double side's gap stays
    /// clear in its half of the corner (its 9 px solid box with a double
    /// top).
    #[test]
    fn a_double_side_beside_others_is_cut_on_the_diagonal() {
        let mut sides = [side(9.0, Line::Double, BLUE); 4];
        sides[TOP].color = RED;
        let ms = marks(&boxed([100.0, 30.0], sides, 0.0));
        for (p, want) in [
            ([2.5, 0.5], Some(RED)),
            ([0.5, 2.5], Some(BLUE)),
            ([8.5, 6.5], Some(RED)),
            ([6.5, 8.5], Some(BLUE)),
            ([50.0, 4.5], None),
            ([97.5, 0.5], Some(RED)),
            ([99.5, 2.5], Some(BLUE)),
            ([4.5, 15.0], None),
        ] {
            assert_eq!(color_at(&ms, p), want, "{p:?}");
        }
        // A double top over black solid sides: painted first (style
        // priority), whole; the sides cut on the diagonals over it.
        let mut sides = [side(9.0, Line::Solid, BLACK); 4];
        sides[TOP].line = Line::Double;
        let ms = marks(&boxed([100.0, 50.0], sides, 0.0));
        assert_eq!(ms[0].side, TOP);
        for (p, want) in [
            ([50.0, 4.5], None),
            ([50.0, 1.5], Some(BLACK)),
            ([50.0, 7.5], Some(BLACK)),
            // In the top's half of the corner, its gap; in the left's,
            // the solid left.
            ([6.0, 4.5], None),
            ([3.0, 4.5], Some(BLACK)),
            ([94.0, 4.5], None),
            ([97.0, 4.5], Some(BLACK)),
        ] {
            assert_eq!(color_at(&ms, p), want, "{p:?}");
        }
        assert_eq!(color_of(&ms, LEFT, [6.0, 4.5]), None, "the left is cut");
    }

    /// The 3-D styles' shades side by side and half by half (Chromium's
    /// 8 px boxes in #c96442): groove's outer halves dark on the top and
    /// left, light on the bottom and right, its inner halves the reverse;
    /// ridge the opposite; inset dark on the top and left; outset dark on
    /// the bottom and right. The shade changes on the top-right and
    /// bottom-left diagonals.
    #[test]
    fn the_3d_styles_shade_their_halves_and_sides() {
        let (d, l) = (ACCENT_DARK, ACCENT);
        for (line, t_out, t_in, b_out, b_in) in [
            (Line::Groove, d, l, l, d),
            (Line::Ridge, l, d, d, l),
            (Line::Inset, d, d, l, l),
            (Line::Outset, l, l, d, d),
        ] {
            let ms = marks(&boxed([60.0, 40.0], [side(8.0, line, ACCENT); 4], 0.0));
            for (p, want, what) in [
                ([30.0, 2.0], t_out, "top outer"),
                ([30.0, 6.0], t_in, "top inner"),
                ([2.0, 20.0], t_out, "left outer"),
                ([6.0, 20.0], t_in, "left inner"),
                ([30.0, 38.0], b_out, "bottom outer"),
                ([30.0, 34.0], b_in, "bottom inner"),
                ([58.0, 20.0], b_out, "right outer"),
                ([54.0, 20.0], b_in, "right inner"),
                ([55.0, 1.5], t_out, "top-right, the top's half"),
                ([58.5, 5.0], b_out, "top-right, the right's half"),
                ([1.5, 35.0], t_out, "bottom-left, the left's half"),
                ([5.0, 38.5], b_out, "bottom-left, the bottom's half"),
            ] {
                assert_eq!(color_at(&ms, p), Some(want), "{line:?} {what}");
            }
            // Paint order: top, bottom, then the sides cut over them
            // (`WillOverdraw` spares the top and bottom their miters).
            let order: Vec<usize> = ms.iter().map(|m| m.side).collect();
            assert_eq!(order.first(), Some(&TOP), "{line:?}");
            assert_eq!(order.last(), Some(&LEFT), "{line:?}");
            let top = ms.iter().filter(|m| m.side == TOP);
            assert!(
                top.clone().all(|m| matches!(m.shape, Shape::Rect(..))),
                "{line:?}"
            );
            let right = ms.iter().filter(|m| m.side == RIGHT);
            assert!(
                right.clone().all(|m| matches!(m.shape, Shape::Tris(_))),
                "{line:?}"
            );
        }
        // A groove's top / left band is the larger: 3 px splits 2 and 1, 5
        // px 3 and 2; the bottom's and right's inner band is the larger.
        for (w, cut) in [(3.0, 2.0), (5.0, 3.0), (7.0, 4.0)] {
            let ms = marks(&boxed(
                [60.0, 30.0],
                [side(w, Line::Groove, ACCENT); 4],
                0.0,
            ));
            assert_eq!(color_at(&ms, [30.0, cut - 0.5]), Some(d), "{w} top");
            assert_eq!(color_at(&ms, [30.0, cut + 0.5]), Some(l), "{w} top");
            assert_eq!(color_at(&ms, [cut - 0.5, 15.0]), Some(d), "{w} left");
            let b = 30.0 - w + cut;
            assert_eq!(color_at(&ms, [30.0, b - 0.5]), Some(d), "{w} bottom inner");
            assert_eq!(color_at(&ms, [30.0, b + 0.5]), Some(l), "{w} bottom outer");
        }
        // Under 2 px a groove or ridge is solid, the plain colour; an
        // inset or outset is shaded at 1 px.
        for line in [Line::Groove, Line::Ridge] {
            let ms = marks(&boxed([60.0, 30.0], [side(1.0, line, ACCENT); 4], 0.0));
            assert!(ms.iter().all(|m| m.color == ACCENT), "{line:?}");
        }
        let ms = marks(&boxed(
            [60.0, 30.0],
            [side(1.0, Line::Inset, ACCENT); 4],
            0.0,
        ));
        assert_eq!(color_at(&ms, [30.0, 0.5]), Some(d));
        assert_eq!(color_at(&ms, [30.0, 29.5]), Some(l));
        // A colour too dark to shade: its light side lightened.
        let ms = marks(&boxed(
            [60.0, 40.0],
            [side(8.0, Line::Outset, hex(0x1a1a1a)); 4],
            0.0,
        ));
        assert_eq!(color_at(&ms, [30.0, 2.0]), Some(hex(0x6e6e6e)));
        assert_eq!(color_at(&ms, [30.0, 38.0]), Some(BLACK));
    }

    /// Blink's miter rules for the new styles: a 3-D or solid side still
    /// to paint fills its strip (no miter beside it), a double one doesn't;
    /// a 3-D side is cut at its top-right and bottom-left corners even
    /// beside a side of its own colour and style; a groove, ridge or
    /// double neighbour always cuts.
    #[test]
    fn the_new_styles_miter_as_blinks_do() {
        let done = [false; 4];
        let s = |l: Line| side(4.0, l, RED);
        // Beside a 3-D side not painted yet: no miter; beside a double
        // one: a miter.
        assert!(!miter(
            &[
                s(Line::Solid),
                s(Line::Inset),
                s(Line::Solid),
                s(Line::Solid)
            ],
            TOP,
            RIGHT,
            &done
        ));
        assert!(miter(
            &[
                s(Line::Solid),
                s(Line::Double),
                s(Line::Solid),
                s(Line::Solid)
            ],
            TOP,
            RIGHT,
            &done
        ));
        // Painted already, one colour and style: inset is cut at the
        // top-right and bottom-left corners only.
        let inset = [s(Line::Inset); 4];
        assert!(miter(&inset, RIGHT, TOP, &[true; 4]));
        assert!(miter(&inset, LEFT, BOTTOM, &[true; 4]));
        assert!(!miter(&inset, LEFT, TOP, &[true; 4]));
        assert!(!miter(&inset, RIGHT, BOTTOM, &[true; 4]));
        // A groove neighbour always cuts; two solid ones don't.
        let groove = [s(Line::Groove); 4];
        assert!(miter(&groove, LEFT, TOP, &[true; 4]));
        assert!(!miter(&[s(Line::Solid); 4], LEFT, TOP, &[true; 4]));
        // A double side always cuts against a painted neighbour.
        let double = [s(Line::Double); 4];
        assert!(miter(&double, LEFT, TOP, &[true; 4]));
        // Its paint order: dotted / dashed / double, then 3-D, then solid.
        assert!(style_priority(Line::Double) < style_priority(Line::Inset));
        assert_eq!(style_priority(Line::Double), style_priority(Line::Dotted));
        assert!(style_priority(Line::Ridge) < style_priority(Line::Solid));
    }

    /// Rounded: a double's stripes are rings between rounded rects a
    /// stripe in from the border box and from the padding box; a ridge's
    /// halves meet on the middle rounded rect, and the ring splits where
    /// the shade changes (top-right and bottom-left). The geometry; the
    /// pixel test `a_rounded_double_and_ridge_follow_the_curve` holds it to
    /// Chromium's shot.
    #[test]
    fn rounded_double_and_3d_borders_are_rings() {
        let ms = marks(&boxed(
            [100.0, 50.0],
            [side(6.0, Line::Double, BLUE); 4],
            14.0,
        ));
        // One closed run: two rings.
        assert_eq!(ms.len(), 2);
        for (p, want) in [
            ([50.0, 1.0], Some(BLUE)),
            ([50.0, 3.0], None),
            ([50.0, 5.0], Some(BLUE)),
            ([4.9, 4.9], Some(BLUE)),
            ([6.0, 6.0], None),
            ([7.3, 7.3], Some(BLUE)),
            ([2.6, 2.6], None),
            ([9.0, 9.0], None),
        ] {
            assert_eq!(color_at(&ms, p), want, "double {p:?}");
        }
        let (d, l) = (ACCENT_DARK, ACCENT);
        let ms = marks(&boxed(
            [100.0, 50.0],
            [side(8.0, Line::Ridge, ACCENT); 4],
            14.0,
        ));
        // Two runs (right + bottom, left + top), two halves each.
        assert_eq!(ms.len(), 4);
        for (p, want) in [
            ([50.0, 2.0], Some(l)),
            ([50.0, 6.0], Some(d)),
            ([93.0, 25.0], Some(l)),
            ([97.0, 25.0], Some(d)),
            ([92.0, 2.0], Some(l)),
            ([86.0, 3.0], Some(l)),
            ([93.0, 9.0], Some(l)),
            ([7.0, 44.0], Some(d)),
            ([11.0, 49.0], Some(d)),
            ([3.0, 39.0], Some(l)),
            ([2.0, 47.0], None),
        ] {
            assert_eq!(color_at(&ms, p), want, "ridge {p:?}");
        }
        // An inset ring splits at the same two corners.
        let ms = marks(&boxed(
            [100.0, 50.0],
            [side(8.0, Line::Inset, ACCENT); 4],
            14.0,
        ));
        assert_eq!(ms.len(), 2);
        assert_eq!(color_at(&ms, [50.0, 4.0]), Some(d));
        assert_eq!(color_at(&ms, [96.0, 25.0]), Some(l));
    }

    #[test]
    fn ellipse_background_and_border_share_the_outer_arc() {
        let b = BoxBorder {
            size: [100., 40.],
            sides: [side(2., Line::Solid, RED); 4],
            radii: [[50., 20.]; 4],
        };
        let bg = [Mark {
            side: TOP,
            color: BLUE,
            shape: background(b.size, b.radii),
        }];
        let border = marks(&b);
        for p in [[10., 6.], [25., 1.]] {
            assert_eq!(color_at(&bg, p), None);
            assert_eq!(color_at(&border, p), None);
        }
        assert_eq!(color_at(&bg, [10., 9.]), Some(BLUE));
        assert_eq!(color_at(&border, [10., 9.]), Some(RED));
        assert_eq!(color_at(&bg, [10., 13.]), Some(BLUE));
        assert_eq!(color_at(&border, [10., 13.]), None);
        assert_eq!(
            fit_radii([100., 40.], [[80., 60.], [20., 10.], [10., 0.], [8., 20.]]),
            [[40., 30.], [10., 5.], [0., 0.], [4., 10.]]
        );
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
            radii: [[9999.0; 2]; 4],
        };
        let ms = marks(&b);
        // A pill: the left end's leftmost point is (0, 10).
        assert_eq!(color_at(&ms, [0.3, 10.0]), Some(BLUE));
        assert_eq!(color_at(&ms, [0.3, 2.0]), None);
    }

    // U08k2: Skia's measure of Blink's centre path. The expected numbers
    // come from Skia's own code transcribed in float32
    // (`par/cl-U08k2/scratch/cpp/skmeasure.cpp`), and the marks from the
    // same rules, which put every dot and dash of Chromium's 2x shot of
    // these boxes within 0.1 px past every corner
    // (`scratch/py/proto.py`).

    fn rr(edges: [f32; 4], r: Pt) -> RRect {
        RRect {
            edges,
            radii: [r; 4],
        }
    }

    /// Each piece's length in a measure: its chords summed.
    fn piece_lens(m: &Measure) -> Vec<f32> {
        let mut out = vec![0.0; m.pieces.len()];
        let mut prev = 0.0;
        for s in &m.segs {
            out[s.piece] += s.at - prev;
            prev = s.at;
        }
        out
    }

    fn chords(m: &Measure, piece: usize) -> usize {
        m.segs.iter().filter(|s| s.piece == piece).count()
    }

    /// A corner measures as Skia's chords of its conic, which fall short
    /// of the arc: halved while a chord's middle is more than half a
    /// device px off the conic's, so a 2x canvas cuts finer than 1x.
    #[test]
    fn skia_measures_a_corner_by_its_conic_s_chords() {
        let ellipse = RRect {
            edges: [1.0, 3.0, 103.0, 53.0],
            radii: [[11.0, 9.0]; 4],
        };
        // Blink's centre paths of 104 x 56 boxes: 1 px at radius 6, 3 px
        // at 12, 6 px at 24, and 6 / 2 px at 12.
        let r6 = rr([0.0, 0.0, 104.0, 56.0], [6.0; 2]);
        let r11 = rr([1.0, 1.0, 103.0, 55.0], [11.0; 2]);
        let r21 = rr([3.0, 3.0, 101.0, 53.0], [21.0; 2]);
        // (path, scale, total, the top-right corner, its chords, the arc)
        let cases = [
            (r6, 2.0, 309.4561, 9.364, 4, 9.4248),
            (r6, 1.0, 308.7376, 9.1844, 2, 9.4248),
            (r11, 2.0, 292.6697, 17.1674, 4, 17.2788),
            (r11, 1.0, 292.6697, 17.1674, 4, 17.2788),
            (r21, 2.0, 259.7337, 32.9334, 8, 32.9867),
            (r21, 1.0, 259.0966, 32.7742, 4, 32.9867),
            (ellipse, 2.0, 286.584, 15.646, 4, 15.744),
        ];
        for (r, scale, total, corner, n, arc) in cases {
            let m = Measure::new(&r, scale);
            let what = format!("{:?} at {scale}x", r.radii[1]);
            assert!((m.len() - total).abs() < 1e-3, "{what}: {}", m.len());
            // The pieces: top, top-right, right, ..., top-left.
            let lens = piece_lens(&m);
            assert!((lens[1] - corner).abs() < 1e-3, "{what}: {}", lens[1]);
            assert_eq!(chords(&m, 1), n, "{what}");
            assert!(
                lens[1] < arc - 0.05,
                "{what}: {} vs the arc's {arc}",
                lens[1]
            );
            // The sides are exact.
            assert!((lens[0] - (r.edges[2] - r.edges[0] - 2.0 * r.radii[0][0])).abs() < 1e-4);
        }
        // A scale that isn't one measures as 1x.
        let r = rr([0.0, 0.0, 104.0, 56.0], [6.0; 2]);
        assert_eq!(Measure::new(&r, 0.0).len(), Measure::new(&r, 1.0).len());
    }

    /// A distance lands on the conic itself, at the t Skia interpolates
    /// within its chord (`getPosTan`).
    #[test]
    fn a_distance_lands_on_the_conic_where_skia_puts_it() {
        let r = rr([0.0, 0.0, 104.0, 56.0], [6.0; 2]);
        let near = |p: Pt, want: Pt| dist(p, want) < 1e-3;
        let m = Measure::new(&r, 2.0);
        for (d, want) in [
            (0.0, [6.0, 0.0]),
            (96.0, [101.7233, 1.295]),
            (100.0, [103.8507, 4.67]),
            (101.3, [103.9997, 5.9395]),
            (110.0, [104.0, 14.636]),
        ] {
            assert!(near(m.pos(d), want), "{d}: {:?} vs {want:?}", m.pos(d));
        }
        // On the arc (radius 6 about (98, 6)), not on a chord.
        for d in [93.0, 95.0, 96.0, 98.5, 100.0] {
            let off = (dist(m.pos(d), [98.0, 6.0]) - 6.0).abs();
            assert!(off < 1e-4, "{d}: {off}");
        }
        // At 1x the coarser chords put the same distance elsewhere.
        let m = Measure::new(&r, 1.0);
        assert!(near(m.pos(96.0), [101.7665, 1.3295]), "{:?}", m.pos(96.0));
        assert!(near(m.pos(100.0), [103.8932, 4.8729]), "{:?}", m.pos(100.0));
        // An elliptical corner: on its ellipse, about (92, 12).
        let e = RRect {
            edges: [1.0, 3.0, 103.0, 53.0],
            radii: [[11.0, 9.0]; 4],
        };
        let m = Measure::new(&e, 2.0);
        assert!(near(m.pos(95.0), [102.9745, 11.3879]), "{:?}", m.pos(95.0));
        let p = m.pos(85.0);
        let on = ((p[0] - 92.0) / 11.0).powi(2) + ((p[1] - 12.0) / 9.0).powi(2);
        assert!((on - 1.0).abs() < 1e-4, "{p:?}: {on}");
    }

    /// Blink's centre path is half each width in, in whole px, its radii
    /// less the same; a corner left with one radius is square.
    #[test]
    fn blink_s_centre_path_is_whole_px_in() {
        let outer = rr([0.0, 0.0, 104.0, 56.0], [12.0; 2]);
        let c = blink_centre(&outer, [6.0, 2.0, 5.0, 1.0]);
        assert_eq!(c.edges, [0.0, 3.0, 103.0, 54.0]);
        assert_eq!(
            c.radii,
            [[12.0, 9.0], [11.0, 9.0], [11.0, 10.0], [12.0, 10.0]]
        );
        let c = blink_centre(&rr([0.0, 0.0, 40.0, 40.0], [3.0; 2]), [6.0, 2.0, 6.0, 2.0]);
        assert_eq!(c.radii[0], [0.0, 0.0]);
    }

    /// The pattern runs along Blink's path at Skia's lengths: whole-px
    /// centre, the gap from its length in whole px at 1x, the dashes at
    /// the canvas's scale, and Skia's last piece kept.
    #[test]
    fn a_rounded_pattern_follows_blink_s_path_and_skia_s_lengths() {
        let at = |w: f32, line: Line, r: f32, scale: f32| {
            marks_at(&boxed([104.0, 56.0], [side(w, line, RED); 4], r), scale)
        };
        let on = |ms: &[Mark<C>], p: Pt| color_at(ms, p) == Some(RED);
        // 3 px dotted, radius 12 (a centre radius of 11, not 10.5): 49
        // dots; past the first corner the right edge's first whole one
        // spans 16.83 to 19.83, past three the left edge's 38.50 to 41.50.
        let ms = at(3.0, Line::Dotted, 12.0, 2.0);
        assert_eq!(ms.len(), 49);
        for (inside, outside) in [
            ([102.5, 17.0], [102.5, 16.6]),
            ([102.5, 19.6], [102.5, 20.1]),
            ([74.0, 54.5], [73.1, 54.5]),
            ([1.5, 38.7], [1.5, 38.3]),
            ([1.5, 41.3], [1.5, 41.7]),
        ] {
            assert!(
                on(&ms, inside) && !on(&ms, outside),
                "{inside:?} / {outside:?}"
            );
        }
        // 5 px dotted, radius 24: 28 round dots, the last 1.25 px before
        // the first (Skia draws it); centred 2 px in (5 / 2 in whole px),
        // so cut by the outer edge.
        let ms = at(5.0, Line::Dotted, 24.0, 2.0);
        assert_eq!(ms.len(), 28);
        // A cut dot about `c`: its rim, where it isn't cut, on the circle
        // of radius 2.5 about it (the wedges' part, U08k13).
        let dot_at = |m: &Mark<C>, c: Pt| {
            assert!(
                matches!(m.shape, Shape::DotPart(_)),
                "not cut: {:?}",
                m.shape
            );
            let n = 64;
            let mut kept = 0;
            for k in 0..n {
                let a = k as f32 / n as f32 * std::f32::consts::TAU;
                let at = |r: f32| [c[0] + r * a.cos(), c[1] + r * a.sin()];
                kept += usize::from(covers(m, at(2.49)));
                assert!(!covers(m, at(2.51)), "{c:?}: ink past the rim at {a}");
            }
            assert!((40..n).contains(&kept), "{c:?}: {kept} of {n}");
        };
        // On the top-right curve (radius 22 about (80, 24)), the right
        // edge, the bottom, the first and the last.
        for (k, c) in [
            (9, [101.8872, 21.7750]),
            (10, [102.0, 31.5465]),
            (19, [26.7119, 54.0]),
            (0, [24.0, 2.0]),
            (27, [22.7513, 2.0355]),
        ] {
            dot_at(&ms[k], c);
        }
        // Cut at the outer edge, half a px short of the inner one.
        assert!(on(&ms, [99.7, 31.55]) && on(&ms, [103.9, 31.55]));
        assert!(!on(&ms, [104.2, 31.55]) && !on(&ms, [99.3, 31.55]));
        // An even width's dots touch the edge and stay whole.
        let ms = at(6.0, Line::Dotted, 24.0, 2.0);
        assert!(
            ms.iter()
                .all(|m| matches!(m.shape, Shape::Dot(_, d) if d == 6.0))
        );
        // 2 px dashed, radius 24: Skia's chords at 2x leave the left
        // edge's dash from 29.36 up to 23.38; at 1x, from 28.83.
        let ms = at(2.0, Line::Dashed, 24.0, 2.0);
        assert_eq!(ms.len(), 28);
        assert!(on(&ms, [1.0, 29.2]) && !on(&ms, [1.0, 29.6]));
        let ms = at(2.0, Line::Dashed, 24.0, 1.0);
        assert!(!on(&ms, [1.0, 29.2]) && on(&ms, [1.0, 28.6]));
        // 3 px dashed, radius 12: the gap from 292 (the length in whole
        // px), 3.125; from 292.67 it would be 2.87.
        let ms = at(3.0, Line::Dashed, 12.0, 2.0);
        assert_eq!(ms.len(), 33);
        for (inside, outside) in [
            ([102.0, 15.4], [102.0, 15.0]),
            ([102.0, 21.0], [102.0, 21.4]),
            ([1.5, 17.1], [1.5, 16.7]),
            ([1.5, 22.7], [1.5, 23.1]),
        ] {
            assert!(
                on(&ms, inside) && !on(&ms, outside),
                "{inside:?} / {outside:?}"
            );
        }
        // 1 px dotted, radius 6: the centre path is the outer edge (half
        // of 1 is 0 in whole px); the right edge's first dot spans 6.64
        // to 7.64 at 2x, 6.82 to 7.82 at 1x.
        let ms = at(1.0, Line::Dotted, 6.0, 2.0);
        assert_eq!(ms.len(), 155);
        assert!(on(&ms, [103.5, 6.7]) && !on(&ms, [103.5, 6.55]));
        let ms = at(1.0, Line::Dotted, 6.0, 1.0);
        assert!(!on(&ms, [103.5, 6.7]) && on(&ms, [103.5, 7.7]));
    }

    /// A dash maps onto the drawn middle path at the same place along a
    /// side and the same angle round a corner.
    #[test]
    fn skia_s_distances_map_onto_the_drawn_path() {
        let size = [104.0, 56.0];
        let w = [3.0; 4];
        let [outer, inner, centre] = rrects(size, w, [[12.0; 2]; 4]);
        let path = Loop::new(&centre, &outer, &inner, w, 2.0);
        // Distance 0: where the top edge leaves the top-left corner, on
        // both paths; the whole of Skia's path is the whole loop.
        assert!(path.along(0.0).abs() < 1e-4);
        assert!((path.along(path.skia.len()) - path.len()).abs() < 1e-3);
        // Along the top: the same x.
        let d = 30.0;
        let p = path.pos(path.along(d));
        assert!((p[0] - path.skia.pos(d)[0]).abs() < 1e-3, "{p:?}");
        // Round a corner: the same angle about the shared centre (92, 12).
        for d in [82.0, 85.0, 90.0, 95.0] {
            let q = path.skia.pos(d);
            let p = path.pos(path.along(d));
            let (a, b) = (
                unit([q[0] - 92.0, q[1] - 12.0]),
                unit([p[0] - 92.0, p[1] - 12.0]),
            );
            let (Some(a), Some(b)) = (a, b) else { panic!() };
            assert!(dist(a, b) < 2e-3, "{d}: {q:?} vs {p:?}");
            // Blink's point is half a px out from the drawn path's (whose
            // chords sit up to 0.05 px inside its arc).
            let out = dist(q, [92.0, 12.0]) - dist(p, [92.0, 12.0]);
            assert!((0.49..0.56).contains(&out), "{d}: {out}");
        }
        // Monotonic all the way round.
        let mut last = -1.0;
        let mut d = 0.0;
        while d <= path.skia.len() {
            let s = path.along(d);
            assert!(s >= last - 1e-4, "{d}: {s} after {last}");
            last = s;
            d += 0.25;
        }
    }

    /// What GPUI's path shader covers of a pixel whose middle is at `p` in
    /// the triangle `tri` (corners and their `st`) on a canvas of `scale`
    /// device px to the px: gpui-pre-apple 0.3.12 `shaders.metal`
    /// `path_rasterization_fragment` (`st` interpolated across the
    /// triangle; `dfdx` / `dfdy` its change per device px), solid when `s`
    /// changes by under 0.001 a device px.
    fn shader_cover(tri: &[(Pt, Pt); 3], p: Pt, scale: f32) -> f32 {
        let [(a, sa), (b, sb), (c, sc)] = *tri;
        let det = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
        // Barycentric weights of `p`, and their change along x and y.
        let wb = ((p[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (p[1] - a[1])) / det;
        let wc = ((b[0] - a[0]) * (p[1] - a[1]) - (p[0] - a[0]) * (b[1] - a[1])) / det;
        let (bx, by) = ((c[1] - a[1]) / det, -(c[0] - a[0]) / det);
        let (cx, cy) = (-(b[1] - a[1]) / det, (b[0] - a[0]) / det);
        let st = |k: usize| sa[k] + (sb[k] - sa[k]) * wb + (sc[k] - sa[k]) * wc;
        let dx = |k: usize| ((sb[k] - sa[k]) * bx + (sc[k] - sa[k]) * cx) / scale;
        let dy = |k: usize| ((sb[k] - sa[k]) * by + (sc[k] - sa[k]) * cy) / scale;
        if dx(0).hypot(dy(0)) < 0.001 {
            return 1.0;
        }
        let (s, t) = (st(0), st(1));
        let gradient = (2.0 * s * dx(0) - dx(1)).hypot(2.0 * s * dy(0) - dy(1));
        (0.5 - (s * s - t) / gradient).clamp(0.0, 1.0)
    }

    /// U08k4: a round dot is a fan of wedges from its exact centre whose
    /// rim GPUI's path shader antialiases where the circle is, across one
    /// device px, as Skia antialiases its dot; the wedges reach far
    /// enough past the rim to hold all of the ramp.
    #[test]
    fn a_dot_s_wedges_put_its_rim_on_the_circle_at_any_offset() {
        let pad = 1.0;
        for (c, d, scale) in [
            ([10.37, 4.81], 4.0, 2.0),
            ([101.316, 136.751], 4.0, 2.0),
            ([3.5, 120.25], 8.0, 2.0),
            ([7.0, 7.0], 5.0, 1.0),
            ([50.123, 60.877], 6.0, 1.5),
            ([0.0, 0.0], 40.0, 2.0),
        ] {
            let r: f32 = d / 2.0;
            let wedges = dot_wedges(c, d, pad);
            assert_eq!(wedges.len(), DOT_WEDGES);
            for (k, w) in wedges.iter().enumerate() {
                // From the centre, each wedge's sides the next's, round
                // the whole dot clockwise (on screen) without overlap.
                assert_eq!(w[0].0, c, "{c:?} wedge {k}");
                let next = &wedges[(k + 1) % DOT_WEDGES];
                assert!(dist(w[2].0, next[1].0) < 1e-3, "{c:?} wedge {k}");
                let t = [w[0].0, w[1].0, w[2].0];
                assert!(area(&t) > 0.0, "{c:?} wedge {k}: {t:?}");
                // The outer side clears the rim by `pad`.
                let (a, b) = (w[1].0, w[2].0);
                let m = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
                assert!(dist(m, c) >= r + pad - 1e-3, "{c:?} wedge {k}");
                // Solid at the centre, clear at the outer corners.
                assert_eq!(shader_cover(w, c, scale), 1.0, "{c:?} wedge {k}");
                assert_eq!(shader_cover(w, a, scale), 0.0, "{c:?} wedge {k}");
                assert_eq!(shader_cover(w, b, scale), 0.0, "{c:?} wedge {k}");
            }
            let total: f32 = wedges.iter().map(|w| area(&[w[0].0, w[1].0, w[2].0])).sum();
            let half = std::f32::consts::PI / DOT_WEDGES as f32;
            let fan =
                DOT_WEDGES as f32 * ((r + pad) / half.cos()).powi(2) * half.sin() * half.cos();
            assert!((total - fan).abs() < 1e-2 * fan, "{c:?}: {total} vs {fan}");
            // Across the rim, at every angle: the ramp of an exact circle
            // of radius r about c, half a device px either side.
            for a in 0..360 {
                let a = (a as f32 + 0.37).to_radians();
                let (cos, sin) = (a.cos(), a.sin());
                let k = (a / (2.0 * half)) as usize % DOT_WEDGES;
                for step in -8..=8 {
                    let off = step as f32 / 8.0 / scale;
                    let p = [c[0] + (r + off) * cos, c[1] + (r + off) * sin];
                    let want = (0.5 - off * scale).clamp(0.0, 1.0);
                    let got = shader_cover(&wedges[k], p, scale);
                    assert!(
                        (got - want).abs() < 0.01,
                        "{c:?} {d} at {scale}x, angle {a}, {off} px out: {got} vs {want}"
                    );
                }
            }
        }
        // No dot, no wedges.
        assert!(dot_wedges([1.0, 1.0], 0.0, pad).is_empty());
        assert!(dot_wedges([1.0, 1.0], f32::NAN, pad).is_empty());
    }

    /// U08k13: what a cut leaves of a round dot keeps its wedges' rim.
    /// Through GPUI's path shader ([`shader_cover`]) the coverage across
    /// the rim left is an exact circle's one-device-px ramp, as on a whole
    /// dot; nothing is drawn past the cut; the part's area is the disc's.
    /// Cut by a miter (a half-plane, at any offset from the centre) and by
    /// the ring's inner curve (U08k6); the outer edge's cut is
    /// `a_rounded_pattern_follows_blink_s_path_and_skia_s_lengths`'.
    #[test]
    fn a_cut_dot_keeps_its_rim_where_it_isn_t_cut() {
        let scale = 2.0;
        // GPUI's coverage of `part` at `p`: none off its triangles.
        let cover = |part: &[[(Pt, Pt); 3]], p: Pt| {
            part.iter()
                .find(|t| st_at(t, p).is_some())
                .map_or(0.0, |t| shader_cover(t, p, scale))
        };
        // Across the rim, at each degree where `kept` holds for a device
        // px either side of it: the ramp of the circle of diameter `d`
        // about `c`. How many degrees that was.
        let ramp = |part: &[[(Pt, Pt); 3]], c: Pt, d: f32, kept: &dyn Fn(Pt) -> bool| {
            let mut n = 0;
            for deg in 0..360 {
                let a = (deg as f32 + 0.37).to_radians();
                let at = |o: f32| {
                    let l = d / 2.0 + o / scale;
                    [c[0] + l * a.cos(), c[1] + l * a.sin()]
                };
                if !(-8..=8).all(|k| kept(at(k as f32 / 8.0))) {
                    continue;
                }
                n += 1;
                for k in -8..=8 {
                    let o = k as f32 / 8.0;
                    let (got, want) = (cover(part, at(o)), (0.5 - o).clamp(0.0, 1.0));
                    assert!(
                        (got - want).abs() < 0.01,
                        "{c:?} at {deg} deg, {o} device px out: {got} vs {want}"
                    );
                }
            }
            n
        };
        // A miter `off` px from a 6 px dot's centre (the centre on the
        // side kept when positive), square to the angle `deg`.
        let (c, r) = ([10.37, 4.81], 3.0);
        for (deg, off) in [
            (45.0f32, 0.0f32),
            (30.0, 1.3),
            (200.0, -1.1),
            (90.0, 2.4),
            (300.0, -1.9),
        ] {
            let n = [deg.to_radians().cos(), deg.to_radians().sin()];
            let o = [c[0] - n[0] * off, c[1] - n[1] * off];
            // `eval` is the distance along `n` past the line.
            let h = Half {
                line: (o, [o[0] - n[1], o[1] + n[0]]),
                sign: -1.0,
            };
            let what = format!("cut at {deg} deg, {off} px");
            let Some(Shape::DotPart(part)) = clip(Shape::Dot(c, 2.0 * r), &[h]) else {
                panic!("{what}: not a dot's part");
            };
            let kept = |p: Pt| h.eval(p) >= 0.05;
            let seen = ramp(&part, c, 2.0 * r, &kept);
            assert!(seen > 20, "{what}: {seen} degrees");
            // Nothing past the cut.
            for j in 0..80 {
                for i in 0..80 {
                    let p = [
                        c[0] - r - 1.0 + i as f32 / 10.0,
                        c[1] - r - 1.0 + j as f32 / 10.0,
                    ];
                    if h.eval(p) <= -0.01 {
                        assert_eq!(cover(&part, p), 0.0, "{what}: {p:?}");
                    }
                }
            }
            // The disc less the cap past the cut.
            let cap = r * r * (off / r).acos() - off * (r * r - off * off).sqrt();
            let want = std::f32::consts::PI * r * r - cap;
            let got = ink_area(&part);
            assert!((got - want).abs() < 0.03, "{what}: {got} vs {want}");
        }
        // Clear of the miter, the dot is whole; past it, gone.
        let h = |off: f32| Half {
            line: ([c[0], c[1] + off], [c[0] + 1.0, c[1] + off]),
            sign: 1.0,
        };
        assert_eq!(
            clip(Shape::Dot(c, 6.0), &[h(-3.01)]),
            Some(Shape::Dot(c, 6.0))
        );
        assert_eq!(clip(Shape::Dot(c, 6.0), &[h(3.01)]), None);
        // Round an 8px 3px r16 ring's corners, a dot that reaches past
        // the inner curve: the rim left, kept off the inner edge and in
        // the outer one.
        let w = [8.0, 3.0, 8.0, 3.0];
        let [outer, inner, centre] = rrects([104.0, 56.0], w, [[16.0; 2]; 4]);
        let path = Loop::new(&centre, &outer, &inner, w, scale);
        let past = |poly: &[Pt], p: Pt| {
            halves_of(poly)
                .iter()
                .map(|h| h.eval(p) / dist(h.line.0, h.line.1))
                .fold(f32::MAX, f32::min)
        };
        let mut cut = 0;
        for k in 0..(path.skia.len() / 2.0) as usize {
            let s = k as f32 * 2.0;
            let c = path.skia.pos(s);
            if !path.reaches_in(c, 8.0) {
                continue;
            }
            cut += 1;
            let part = path.ring_dot(c, 8.0, path.along(s), &[]);
            let kept = |p: Pt| past(&path.outer, p) >= 0.15 && past(&path.inner, p) <= -0.15;
            assert!(ramp(&part, c, 8.0, &kept) > 30, "{s}");
            for j in 0..50 {
                for i in 0..50 {
                    let p = [c[0] - 5.0 + i as f32 / 5.0, c[1] - 5.0 + j as f32 / 5.0];
                    // (The ring's tiles sample the inner curve apart
                    // from `path.inner`: 0.15 px, as U08k6's tests.)
                    if past(&path.inner, p) >= 0.15 {
                        assert_eq!(cover(&part, p), 0.0, "{s}: {p:?}");
                    }
                }
            }
        }
        assert!(cut > 5, "{cut}");
    }
}
