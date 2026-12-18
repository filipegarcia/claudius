//! Stacked stretchy delimiters for `\left`/`\right` when a single Size4 glyph is too short.
//! Mirrors KaTeX `delimiter.ts`: `stackLargeDelimiters` use `makeStackedDelim` past the large-font stage.

use ratex_font::{get_char_metrics, CharMetrics, FontId};
use ratex_types::path_command::PathCommand;

use crate::katex_svg::parse_svg_path_data;
use crate::layout_box::{BoxContent, LayoutBox, VBoxChild, VBoxChildKind};
use crate::layout_options::LayoutOptions;
use crate::vbox::make_vbox;

const LAP: f64 = 0.008;

#[derive(Clone, Copy)]
enum StackDelimKind {
    Brace { open: bool },
    Bracket { open: bool },
    Paren { open: bool },
    LFloor,
    RFloor,
    LCeil,
    RCeil,
}

fn normalize_for_stack(delim: &str) -> &str {
    match delim {
        "{" => "\\{",
        "}" => "\\}",
        _ => delim,
    }
}

fn classify_stackable(delim: &str) -> Option<StackDelimKind> {
    let d = normalize_for_stack(delim);
    match d {
        "\\{" | "\\lbrace" => Some(StackDelimKind::Brace { open: true }),
        "\\}" | "\\rbrace" => Some(StackDelimKind::Brace { open: false }),
        "[" | "\\lbrack" => Some(StackDelimKind::Bracket { open: true }),
        "]" | "\\rbrack" => Some(StackDelimKind::Bracket { open: false }),
        "(" | "\\lparen" => Some(StackDelimKind::Paren { open: true }),
        ")" | "\\rparen" => Some(StackDelimKind::Paren { open: false }),
        "\\lfloor" | "\u{230a}" => Some(StackDelimKind::LFloor),
        "\\rfloor" | "\u{230b}" => Some(StackDelimKind::RFloor),
        "\\lceil" | "\u{2308}" => Some(StackDelimKind::LCeil),
        "\\rceil" | "\u{2309}" => Some(StackDelimKind::RCeil),
        _ => None,
    }
}

/// KaTeX `stackNeverDelimiters`.
pub(crate) fn is_stack_never_delim(delim: &str) -> bool {
    matches!(
        delim,
        "<" | ">"
            | "\\langle"
            | "\\rangle"
            | "/"
            | "\\backslash"
            | "\\lt"
            | "\\gt"
            | "\u{27e8}"
            | "\u{27e9}"
    )
}

fn piece(font_id: FontId, char_code: u32, options: &LayoutOptions) -> LayoutBox {
    let m = get_char_metrics(font_id, char_code).expect("stacked delim piece");
    LayoutBox {
        width: m.width,
        height: m.height,
        depth: m.depth,
        content: BoxContent::Glyph { font_id, char_code },
        color: options.color,
    }
}

fn height_depth(m: &CharMetrics) -> f64 {
    m.height + m.depth
}

/// KaTeX `makeStackedDelim`'s `realHeightTotal`: a stack is its top, bottom
/// (and middle) pieces plus as many whole repeat pieces as reach the
/// requested height (`middle_factor` 2 when a middle splits the repeat), so
/// its size steps by a repeat piece and is never under the pieces' minimum.
fn real_height_total(height_total: f64, min_h: f64, repeat_h: f64, middle_factor: f64) -> f64 {
    let step = middle_factor * repeat_h;
    if step <= 0.0 {
        return height_total.max(min_h);
    }
    min_h + ((height_total - min_h) / step).ceil().max(0.0) * step
}

/// KaTeX innerPath strips, in em, overlapping both end glyphs by LAP.
fn repeat_svg(
    width: f64,
    inner_height_em: f64,
    strips: &[(f64, f64)],
    options: &LayoutOptions,
) -> LayoutBox {
    let mut cmds = Vec::new();
    for &(x0, x1) in strips {
        cmds.extend([
            PathCommand::MoveTo {
                x: x0,
                y: -inner_height_em,
            },
            PathCommand::LineTo {
                x: x1,
                y: -inner_height_em,
            },
            PathCommand::LineTo { x: x1, y: 0.0 },
            PathCommand::LineTo { x: x0, y: 0.0 },
            PathCommand::Close,
        ]);
    }
    LayoutBox {
        width,
        height: inner_height_em,
        depth: 0.0,
        content: BoxContent::SvgPath {
            commands: cmds,
            fill: true,
        },
        color: options.color,
    }
}

const BRACE: &[(f64, f64)] = &[(0.384, 0.504)];
const SINGLE: &[(f64, f64)] = &[(0.312, 0.355)];
const DOUBLE: &[(f64, f64)] = &[(0.257, 0.300), (0.478, 0.521)];

/// KaTeX makeStackedDelim for the two-ended stack-always delimiters.
/// A moustache swaps one end of a group. One-way arrows use the shaft
/// glyph for the end without a head, including its full height and depth.
pub(crate) fn make_end_stack(
    delim: &str,
    requested: f64,
    center: bool,
    options: &LayoutOptions,
) -> Option<LayoutBox> {
    use FontId::{Size1Regular as Arrow, Size4Regular as Group};
    let (font, top, repeat, bottom, strips) = match delim {
        "\\uparrow" | "↑" => (Arrow, '↑', '⏐', '⏐', SINGLE),
        "\\downarrow" | "↓" => (Arrow, '⏐', '⏐', '↓', SINGLE),
        "\\updownarrow" | "↕" => (Arrow, '↑', '⏐', '↓', SINGLE),
        "\\Uparrow" | "⇑" => (Arrow, '⇑', '‖', '‖', DOUBLE),
        "\\Downarrow" | "⇓" => (Arrow, '‖', '‖', '⇓', DOUBLE),
        "\\Updownarrow" | "⇕" => (Arrow, '⇑', '‖', '⇓', DOUBLE),
        "\\lgroup" | "⟮" => (Group, '⎧', '⎪', '⎩', BRACE),
        "\\rgroup" | "⟯" => (Group, '⎫', '⎪', '⎭', BRACE),
        "\\lmoustache" | "⎰" => (Group, '⎧', '⎪', '⎭', BRACE),
        "\\rmoustache" | "⎱" => (Group, '⎫', '⎪', '⎩', BRACE),
        _ => return None,
    };
    let mut top = piece(font, top as u32, options);
    let mut bottom = piece(font, bottom as u32, options);
    let rep = get_char_metrics(font, repeat as u32)?;
    let min = (top.height + top.depth) + (bottom.height + bottom.depth);
    let total = real_height_total(requested, min, height_depth(&rep), 1.0);
    // KaTeX measures the raw pieces above, then makeGlyphSpan clamps
    // negative depths (the one-way arrow shaft has depth -0.00099).
    // Only the ascent grows: the vlist keeps its computed depth.
    top.depth = top.depth.max(0.0);
    bottom.depth = bottom.depth.max(0.0);
    let inner = repeat_svg(rep.width, total - min + 2.0 * LAP, strips, options);
    let bx = |b| VBoxChild {
        kind: VBoxChildKind::Box(Box::new(b)),
        shift: 0.0,
    };
    let lap = || VBoxChild {
        kind: VBoxChildKind::Kern(-LAP),
        shift: 0.0,
    };
    let axis = options.metrics().axis_height
        * if center {
            options.size_multiplier()
        } else {
            1.0
        };
    let mut stack = crate::vbox::make_vbox_with_depth(
        vec![bx(top), lap(), bx(inner), lap(), bx(bottom)],
        total / 2.0 - axis,
    );
    stack.color = options.color;
    Some(stack)
}

fn axis_center_stacked_vbox(body: LayoutBox, options: &LayoutOptions) -> LayoutBox {
    let h_vis = body.height + body.depth;
    let axis = options.metrics().axis_height * options.size_multiplier();
    let shift = axis - h_vis / 2.0;
    let depth = (h_vis / 2.0 - axis).max(0.0);
    LayoutBox {
        width: body.width,
        height: h_vis / 2.0 + axis,
        depth,
        content: BoxContent::RaiseBox {
            body: Box::new(body),
            shift,
        },
        color: options.color,
    }
}

fn tall_delim_svg_path(label: &str, mid_th: i64) -> String {
    let m = mid_th;
    match label {
        "lbrack" => format!(
            "M403 1759 V84 H666 V0 H319 V1759 v{m} v1759 h347 v-84 H403z M403 1759 V0 H319 V1759 v{m} v1759 h84z"
        ),
        "rbrack" => format!(
            "M347 1759 V0 H0 V84 H263 V1759 v{m} v1759 H0 v84 H347z M347 1759 V0 H263 V1759 v{m} v1759 h84z"
        ),
        "lfloor" => format!(
            "M319 602 V0 H403 V602 v{m} v1715 h263 v84 H319z M319 602 V0 H403 V602 v{m} v1715 H319z"
        ),
        "rfloor" => format!(
            "M319 602 V0 H403 V602 v{m} v1799 H0 v-84 H319z M319 602 V0 H403 V602 v{m} v1715 H319z"
        ),
        "lceil" => format!(
            "M403 1759 V84 H666 V0 H319 V1759 v{m} v602 h84z M403 1759 V0 H319 V1759 v{m} v602 h84z"
        ),
        "rceil" => format!(
            "M347 1759 V0 H0 V84 H263 V1759 v{m} v602 h84z M347 1759 V0 h-84 V1759 v{m} v602 h84z"
        ),
        "lparen" => {
            let m84 = m + 84;
            let m92 = m + 92;
            format!(
                "M863,9c0,-2,-2,-5,-6,-9c0,0,-17,0,-17,0c-12.7,0,-19.3,0.3,-20,1c-5.3,5.3,-10.3,11,-15,17c-242.7,294.7,-395.3,682,-458,1162c-21.3,163.3,-33.3,349,-36,557 l0,{m84}c0.2,6,0,26,0,60c2,159.3,10,310.7,24,454c53.3,528,210,949.7,470,1265c4.7,6,9.7,11.7,15,17c0.7,0.7,7,1,19,1c0,0,18,0,18,0c4,-4,6,-7,6,-9c0,-2.7,-3.3,-8.7,-10,-18c-135.3,-192.7,-235.5,-414.3,-300.5,-665c-65,-250.7,-102.5,-544.7,-112.5,-882c-2,-104,-3,-167,-3,-189 l0,-{m92}c0,-162.7,5.7,-314,17,-454c20.7,-272,63.7,-513,129,-723c65.3,-210,155.3,-396.3,270,-559c6.7,-9.3,10,-15.3,10,-18z"
            )
        }
        "rparen" => {
            let m9 = m + 9;
            let m144 = m + 144;
            format!(
                "M76,0c-16.7,0,-25,3,-25,9c0,2,2,6.3,6,13c21.3,28.7,42.3,60.3,63,95c96.7,156.7,172.8,332.5,228.5,527.5c55.7,195,92.8,416.5,111.5,664.5c11.3,139.3,17,290.7,17,454c0,28,1.7,43,3.3,45l0,{m9}c-3,4,-3.3,16.7,-3.3,38c0,162,-5.7,313.7,-17,455c-18.7,248,-55.8,469.3,-111.5,664c-55.7,194.7,-131.8,370.3,-228.5,527c-20.7,34.7,-41.7,66.3,-63,95c-2,3.3,-4,7,-6,11c0,7.3,5.7,11,17,11c0,0,11,0,11,0c9.3,0,14.3,-0.3,15,-1c5.3,-5.3,10.3,-11,15,-17c242.7,-294.7,395.3,-681.7,458,-1161c21.3,-164.7,33.3,-350.7,36,-558 l0,-{m144}c-2,-159.3,-10,-310.7,-24,-454c-53.3,-528,-210,-949.7,-470,-1265c-4.7,-6,-9.7,-11.7,-15,-17c-0.7,-0.7,-6.7,-1,-18,-1z"
            )
        }
        _ => String::new(),
    }
}

fn svg_label_for(kind: StackDelimKind) -> &'static str {
    match kind {
        StackDelimKind::Bracket { open: true } => "lbrack",
        StackDelimKind::Bracket { open: false } => "rbrack",
        StackDelimKind::Paren { open: true } => "lparen",
        StackDelimKind::Paren { open: false } => "rparen",
        StackDelimKind::LFloor => "lfloor",
        StackDelimKind::RFloor => "rfloor",
        StackDelimKind::LCeil => "lceil",
        StackDelimKind::RCeil => "rceil",
        _ => "",
    }
}

fn width_em_for_label(label: &str) -> f64 {
    match label {
        "lparen" | "rparen" => 0.875,
        _ => 0.667,
    }
}

fn shift_path_y(cmds: Vec<PathCommand>, dy: f64) -> Vec<PathCommand> {
    cmds.into_iter()
        .map(|c| match c {
            PathCommand::MoveTo { x, y } => PathCommand::MoveTo { x, y: y + dy },
            PathCommand::LineTo { x, y } => PathCommand::LineTo { x, y: y + dy },
            PathCommand::CubicTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => PathCommand::CubicTo {
                x1,
                y1: y1 + dy,
                x2,
                y2: y2 + dy,
                x,
                y: y + dy,
            },
            PathCommand::QuadTo { x1, y1, x, y } => PathCommand::QuadTo {
                x1,
                y1: y1 + dy,
                x,
                y: y + dy,
            },
            PathCommand::Close => PathCommand::Close,
        })
        .collect()
}

fn scale_path_to_em(cmds: &[PathCommand]) -> Vec<PathCommand> {
    let s = 0.001;
    cmds.iter()
        .map(|c| match *c {
            PathCommand::MoveTo { x, y } => PathCommand::MoveTo { x: x * s, y: y * s },
            PathCommand::LineTo { x, y } => PathCommand::LineTo { x: x * s, y: y * s },
            PathCommand::CubicTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => PathCommand::CubicTo {
                x1: x1 * s,
                y1: y1 * s,
                x2: x2 * s,
                y2: y2 * s,
                x: x * s,
                y: y * s,
            },
            PathCommand::QuadTo { x1, y1, x, y } => PathCommand::QuadTo {
                x1: x1 * s,
                y1: y1 * s,
                x: x * s,
                y: y * s,
            },
            PathCommand::Close => PathCommand::Close,
        })
        .collect()
}

/// A path segment from `from`: a line or a cubic (a quadratic is raised to
/// one), the shapes `tallDelim` and `parse_svg_path_data` produce.
#[derive(Clone, Copy, Debug)]
enum Segment {
    Line([f64; 2], [f64; 2]),
    Cubic([f64; 2], [f64; 2], [f64; 2], [f64; 2]),
}

impl Segment {
    fn start(&self) -> [f64; 2] {
        match *self {
            Segment::Line(p, _) | Segment::Cubic(p, ..) => p,
        }
    }

    fn y_at(&self, t: f64) -> f64 {
        let u = 1.0 - t;
        match *self {
            Segment::Line(a, b) => u * a[1] + t * b[1],
            Segment::Cubic(a, b, c, d) => {
                u * u * u * a[1]
                    + 3.0 * u * u * t * b[1]
                    + 3.0 * u * t * t * c[1]
                    + t * t * t * d[1]
            }
        }
    }

    /// The part of the segment from `t0` to `t1` (de Casteljau).
    fn part(&self, t0: f64, t1: f64) -> Segment {
        let lerp =
            |a: [f64; 2], b: [f64; 2], t: f64| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
        match *self {
            Segment::Line(a, b) => Segment::Line(lerp(a, b, t0), lerp(a, b, t1)),
            Segment::Cubic(a, b, c, d) => {
                // Split at t1 and keep the head, then split the head at t0 / t1.
                let split = |a, b, c, d, t| {
                    let (ab, bc, cd) = (lerp(a, b, t), lerp(b, c, t), lerp(c, d, t));
                    let (abc, bcd) = (lerp(ab, bc, t), lerp(bc, cd, t));
                    let m = lerp(abc, bcd, t);
                    ([a, ab, abc, m], [m, bcd, cd, d])
                };
                let [a, b, c, d] = split(a, b, c, d, t1).0;
                let s = if t1 > 0.0 { t0 / t1 } else { 0.0 };
                let [a, b, c, d] = split(a, b, c, d, s).1;
                Segment::Cubic(a, b, c, d)
            }
        }
    }

    /// The parameters in (0, 1) where the segment crosses `y = limit`.
    fn crossings(&self, limit: f64) -> Vec<f64> {
        let f = |t: f64| self.y_at(t) - limit;
        // Monotone pieces between the extrema of y(t), each bisected.
        let mut knots = vec![0.0];
        if let Segment::Cubic(a, b, c, d) = *self {
            // y'(t) / 3 = A t^2 + B t + C.
            let (p, q, r) = (b[1] - a[1], c[1] - b[1], d[1] - c[1]);
            let (qa, qb, qc) = (p - 2.0 * q + r, 2.0 * (q - p), p);
            let mut roots = Vec::new();
            if qa.abs() < 1e-12 {
                if qb.abs() > 1e-12 {
                    roots.push(-qc / qb);
                }
            } else {
                let disc = qb * qb - 4.0 * qa * qc;
                if disc >= 0.0 {
                    let sq = disc.sqrt();
                    roots.push((-qb - sq) / (2.0 * qa));
                    roots.push((-qb + sq) / (2.0 * qa));
                }
            }
            roots.retain(|t| *t > 0.0 && *t < 1.0);
            roots.sort_by(f64::total_cmp);
            knots.extend(roots);
        }
        knots.push(1.0);
        let mut out = Vec::new();
        for w in knots.windows(2) {
            let (mut lo, mut hi) = (w[0], w[1]);
            let (flo, fhi) = (f(lo), f(hi));
            if flo == 0.0 || fhi == 0.0 || (flo < 0.0) == (fhi < 0.0) {
                continue;
            }
            for _ in 0..64 {
                let mid = 0.5 * (lo + hi);
                if (f(mid) < 0.0) == (flo < 0.0) {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            out.push(0.5 * (lo + hi));
        }
        out
    }

    fn command(&self) -> PathCommand {
        match *self {
            Segment::Line(_, [x, y]) => PathCommand::LineTo { x, y },
            Segment::Cubic(_, [x1, y1], [x2, y2], [x, y]) => PathCommand::CubicTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            },
        }
    }
}

/// `cmds` clipped to the half-plane `y <= limit` (`below`) or `y >= limit`:
/// each closed subpath keeps its parts inside, and a run outside becomes a
/// straight edge along `y = limit` from where it left to where it came back.
fn clip_path_y(cmds: &[PathCommand], limit: f64, below: bool) -> Vec<PathCommand> {
    let inside = |y: f64| if below { y <= limit } else { y >= limit };
    let mut subpaths: Vec<Vec<Segment>> = Vec::new();
    let (mut start, mut at) = ([0.0, 0.0], [0.0, 0.0]);
    let close = |subpaths: &mut Vec<Vec<Segment>>, at: [f64; 2], start: [f64; 2]| {
        if let Some(sub) = subpaths.last_mut() {
            if !sub.is_empty() && at != start {
                sub.push(Segment::Line(at, start));
            }
        }
    };
    for cmd in cmds {
        match *cmd {
            PathCommand::MoveTo { x, y } => {
                close(&mut subpaths, at, start);
                subpaths.push(Vec::new());
                start = [x, y];
                at = start;
            }
            PathCommand::LineTo { x, y } => {
                if let Some(sub) = subpaths.last_mut() {
                    sub.push(Segment::Line(at, [x, y]));
                }
                at = [x, y];
            }
            PathCommand::QuadTo { x1, y1, x, y } => {
                let c = [x1, y1];
                let b = [
                    at[0] + 2.0 / 3.0 * (c[0] - at[0]),
                    at[1] + 2.0 / 3.0 * (c[1] - at[1]),
                ];
                let d = [x + 2.0 / 3.0 * (c[0] - x), y + 2.0 / 3.0 * (c[1] - y)];
                if let Some(sub) = subpaths.last_mut() {
                    sub.push(Segment::Cubic(at, b, d, [x, y]));
                }
                at = [x, y];
            }
            PathCommand::CubicTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => {
                if let Some(sub) = subpaths.last_mut() {
                    sub.push(Segment::Cubic(at, [x1, y1], [x2, y2], [x, y]));
                }
                at = [x, y];
            }
            PathCommand::Close => {
                close(&mut subpaths, at, start);
                at = start;
            }
        }
    }
    close(&mut subpaths, at, start);

    let mut out = Vec::new();
    for sub in subpaths {
        let first = out.len();
        let mut started = false;
        let mut left = false;
        for seg in sub {
            let mut ts = seg.crossings(limit);
            ts.insert(0, 0.0);
            ts.push(1.0);
            for w in ts.windows(2) {
                let part = seg.part(w[0], w[1]);
                if !inside(part.y_at(0.5)) {
                    left = true;
                    continue;
                }
                let [x, y] = part.start();
                if !started {
                    out.push(PathCommand::MoveTo { x, y });
                    started = true;
                } else if left {
                    out.push(PathCommand::LineTo { x, y });
                }
                left = false;
                out.push(part.command());
            }
        }
        if started {
            // The closing edge back to the start is the `Close` itself.
            if let (
                Some(&PathCommand::MoveTo { x, y }),
                Some(&PathCommand::LineTo { x: lx, y: ly }),
            ) = (out.get(first), out.last())
            {
                if (x, y) == (lx, ly) {
                    out.pop();
                }
            }
            out.push(PathCommand::Close);
        }
    }
    out
}

fn make_tall_svg_delim(
    kind: StackDelimKind,
    height_total: f64,
    options: &LayoutOptions,
) -> Option<LayoutBox> {
    let label = svg_label_for(kind);
    if label.is_empty() {
        return None;
    }

    // (top, repeat, bottom), as KaTeX's `makeStackedDelim` picks them.
    let (top_c, rep_c, bot_c) = match kind {
        StackDelimKind::Bracket { open: true } => (0x23a1u32, 0x23a2, 0x23a3),
        StackDelimKind::Bracket { open: false } => (0x23a4, 0x23a5, 0x23a6),
        StackDelimKind::Paren { open: true } => (0x239b, 0x239c, 0x239d),
        StackDelimKind::Paren { open: false } => (0x239e, 0x239f, 0x23a0),
        StackDelimKind::LFloor => (0x23a2, 0x23a2, 0x23a3),
        StackDelimKind::RFloor => (0x23a5, 0x23a5, 0x23a6),
        StackDelimKind::LCeil => (0x23a1, 0x23a2, 0x23a2),
        StackDelimKind::RCeil => (0x23a4, 0x23a5, 0x23a5),
        _ => return None,
    };

    let piece = |c: u32| {
        get_char_metrics(FontId::Size4Regular, c)
            .map(|m| height_depth(&m))
            .unwrap_or(0.0)
    };
    let (top_m, bot_m) = (piece(top_c), piece(bot_c));
    let min_h = top_m + bot_m;
    let height_total = real_height_total(height_total, min_h, piece(rep_c), 1.0);
    let mid_em = (height_total - min_h).max(0.0);
    let mid_th = (mid_em * 1000.0).round() as i64;

    let d = tall_delim_svg_path(label, mid_th);
    let raw = parse_svg_path_data(&d);
    if raw.is_empty() {
        return None;
    }
    // The KaTeX SVG paths use a top-origin coordinate system (y=0 at top, y=height_total
    // at bottom).  RaTeX places SvgPath items at the box baseline, so y=0 maps to the
    // baseline and positive y extends downward.  Shift every y by -height_total so the
    // path spans [-height_total, 0] (above baseline to baseline), matching the declared
    // LayoutBox dimensions (height=height_total, depth=0).
    let cmds_raw = scale_path_to_em(&raw);
    let cmds = shift_path_y(cmds_raw, -height_total);
    // KaTeX draws the path in an `<svg>` as tall as the stack, and an inline
    // svg clips to its viewport (the UA stylesheet's `svg:not(:root) {
    // overflow: hidden }`): the paren's tip, which `tallDelim` takes 0.018
    // em past the bottom of its viewBox, is cut off there, so the ink stays
    // in the box KaTeX gives it (RaTeX drew the tip and grew the formula's
    // depth by it). No path crosses the top of its viewBox.
    let cmds = clip_path_y(&cmds, 0.0, true);
    let w = width_em_for_label(label);
    let inner = LayoutBox {
        width: w,
        height: height_total,
        depth: 0.0,
        content: BoxContent::SvgPath {
            commands: cmds,
            fill: true,
        },
        color: options.color,
    };
    Some(axis_center_stacked_vbox(inner, options))
}

fn make_glyph_stack_delim(
    kind: StackDelimKind,
    height_total: f64,
    options: &LayoutOptions,
) -> Option<LayoutBox> {
    let lap_kern = |k: f64| VBoxChild {
        kind: VBoxChildKind::Kern(-k),
        shift: 0.0,
    };
    let bx = |lb: LayoutBox| VBoxChild {
        kind: VBoxChildKind::Box(Box::new(lb)),
        shift: 0.0,
    };

    match kind {
        StackDelimKind::Brace { open } => {
            let (top_c, mid_c, bot_c, rep_c) = if open {
                (0x23a7u32, 0x23a8, 0x23a9, 0x23aa)
            } else {
                (0x23abu32, 0x23ac, 0x23ad, 0x23aa)
            };
            let top = get_char_metrics(FontId::Size4Regular, top_c)?;
            let mid = get_char_metrics(FontId::Size4Regular, mid_c)?;
            let bot = get_char_metrics(FontId::Size4Regular, bot_c)?;
            let rep = get_char_metrics(FontId::Size4Regular, rep_c)?;
            let top_ht = height_depth(&top);
            let mid_ht = height_depth(&mid);
            let bot_ht = height_depth(&bot);
            let min_h = top_ht + mid_ht + bot_ht;
            let height_total = real_height_total(height_total, min_h, height_depth(&rep), 2.0);
            let inner_h = ((height_total - min_h) / 2.0).max(0.0) + 2.0 * LAP;

            let ch: Vec<VBoxChild> = vec![
                bx(piece(FontId::Size4Regular, top_c, options)),
                lap_kern(LAP),
                bx(repeat_svg(rep.width, inner_h, BRACE, options)),
                lap_kern(LAP),
                bx(piece(FontId::Size4Regular, mid_c, options)),
                lap_kern(LAP),
                bx(repeat_svg(rep.width, inner_h, BRACE, options)),
                lap_kern(LAP),
                bx(piece(FontId::Size4Regular, bot_c, options)),
            ];

            Some(axis_center_stacked_vbox(make_vbox(ch), options))
        }
        _ => None,
    }
}

/// If fixed-size glyphs cannot reach `total_height`, build a stacked / SVG delimiter.
pub(crate) fn make_stacked_delim_if_needed(
    delim: &str,
    total_height: f64,
    best_glyph_total: f64,
    options: &LayoutOptions,
) -> Option<LayoutBox> {
    if best_glyph_total + 1e-6 >= total_height {
        return None;
    }
    make_stacked_delim(delim, total_height, options)
}

/// KaTeX `makeStackedDelim` (centred) for the stackable delimiters RaTeX
/// draws (`( ) [ ] \{ \} \lfloor \rfloor \lceil \rceil \lgroup \rgroup`):
/// at least `total_height` tall, centred on `axisHeight * sizeMultiplier`.
/// Arrows and moustaches use the same end stacks as fixed sizes.
pub(crate) fn make_stacked_delim(
    delim: &str,
    total_height: f64,
    options: &LayoutOptions,
) -> Option<LayoutBox> {
    if is_stack_never_delim(delim) {
        return None;
    }
    if let Some(stack) = make_end_stack(delim, total_height, true, options) {
        return Some(stack);
    }
    let kind = classify_stackable(delim)?;

    match kind {
        StackDelimKind::Brace { .. } => make_glyph_stack_delim(kind, total_height, options),
        StackDelimKind::Bracket { .. }
        | StackDelimKind::Paren { .. }
        | StackDelimKind::LFloor
        | StackDelimKind::RFloor
        | StackDelimKind::LCeil
        | StackDelimKind::RCeil => make_tall_svg_delim(kind, total_height, options),
    }
}

#[cfg(test)]
mod tests {
    use super::real_height_total;

    // Ends of 1.5 em each and a 0.5 em repeat piece: exact in binary, so
    // the steps compare with `==`.
    const MIN: f64 = 3.0;
    const REP: f64 = 0.5;

    /// KaTeX `makeStackedDelim`: `minHeight + repeatCount * middleFactor *
    /// repeatHeightTotal`, `repeatCount = ceil((heightTotal - minHeight) /
    /// (middleFactor * repeatHeightTotal))`.
    #[test]
    fn make_stacked_delim_real_height_total_steps_by_whole_repeat_pieces() {
        assert_eq!(real_height_total(3.0, MIN, REP, 1.0), 3.0);
        assert_eq!(real_height_total(3.1, MIN, REP, 1.0), 3.5);
        assert_eq!(real_height_total(3.5, MIN, REP, 1.0), 3.5);
        assert_eq!(real_height_total(3.6, MIN, REP, 1.0), 4.0);
        // A middle piece (`\{`, `\}`) splits the repeat: a step is two.
        assert_eq!(real_height_total(3.1, MIN, REP, 2.0), 4.0);
        assert_eq!(real_height_total(4.1, MIN, REP, 2.0), 5.0);
    }

    /// KaTeX `makeStackedDelim`: `repeatCount = Math.max(0, ...)`, a stack
    /// is never shorter than its end pieces.
    #[test]
    fn make_stacked_delim_real_height_total_is_never_under_the_end_pieces() {
        assert_eq!(real_height_total(2.9, MIN, REP, 1.0), 3.0);
        assert_eq!(real_height_total(1.0, MIN, REP, 1.0), 3.0);
        assert_eq!(real_height_total(0.0, MIN, REP, 2.0), 3.0);
    }

    /// No repeat metrics (a font without the piece): the request, at least
    /// the end pieces, rather than a NaN height.
    #[test]
    fn real_height_total_without_a_repeat_piece_keeps_the_request() {
        assert_eq!(real_height_total(4.2, MIN, 0.0, 1.0), 4.2);
        assert_eq!(real_height_total(2.0, MIN, 0.0, 2.0), 3.0);
    }
}

#[cfg(test)]
mod svg_viewport_clip_tests {
    use super::*;

    /// Every point of `cmds`, control points included: a Bezier lies in
    /// the hull of its points, so these bound the ink.
    fn points(cmds: &[PathCommand]) -> Vec<(f64, f64)> {
        let mut out = Vec::new();
        for cmd in cmds {
            match *cmd {
                PathCommand::MoveTo { x, y } | PathCommand::LineTo { x, y } => out.push((x, y)),
                PathCommand::CubicTo {
                    x1,
                    y1,
                    x2,
                    y2,
                    x,
                    y,
                } => out.extend([(x1, y1), (x2, y2), (x, y)]),
                PathCommand::QuadTo { x1, y1, x, y } => out.extend([(x1, y1), (x, y)]),
                PathCommand::Close => {}
            }
        }
        out
    }

    fn y_range(cmds: &[PathCommand]) -> (f64, f64) {
        points(cmds)
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &(_, y)| {
                (lo.min(y), hi.max(y))
            })
    }

    /// Twice the signed area of a polygon (lines only).
    fn area2(cmds: &[PathCommand]) -> f64 {
        let p = points(cmds);
        (0..p.len())
            .map(|i| {
                let (a, b) = (p[i], p[(i + 1) % p.len()]);
                a.0 * b.1 - b.0 * a.1
            })
            .sum()
    }

    #[test]
    fn a_contour_crossing_the_limit_is_cut_along_it() {
        // A 2 x 2 square from y = -1 to y = 1, clipped to y <= 0 and y >= 0.
        let square = [
            PathCommand::MoveTo { x: 0.0, y: -1.0 },
            PathCommand::LineTo { x: 2.0, y: -1.0 },
            PathCommand::LineTo { x: 2.0, y: 1.0 },
            PathCommand::LineTo { x: 0.0, y: 1.0 },
            PathCommand::Close,
        ];
        let upper = clip_path_y(&square, 0.0, true);
        assert_eq!(y_range(&upper), (-1.0, 0.0));
        assert!((area2(&upper).abs() - 4.0).abs() < 1e-9);
        let lower = clip_path_y(&square, 0.0, false);
        assert_eq!(y_range(&lower), (0.0, 1.0));
        assert!((area2(&lower).abs() - 4.0).abs() < 1e-9);
        // Wholly inside: unchanged, closed.
        assert_eq!(clip_path_y(&square, 2.0, true), square.to_vec());
        // Wholly outside: nothing.
        assert!(clip_path_y(&square, -2.0, true).is_empty());
    }

    #[test]
    fn a_cubic_is_split_where_it_crosses_the_limit() {
        // A bump below y = 0 (y down), closed along the x axis.
        let bump = [
            PathCommand::MoveTo { x: 0.0, y: 0.0 },
            PathCommand::CubicTo {
                x1: 0.0,
                y1: 1.0,
                x2: 1.0,
                y2: 1.0,
                x: 1.0,
                y: 0.0,
            },
            PathCommand::Close,
        ];
        let clipped = clip_path_y(&bump, 0.5, true);
        let (lo, hi) = y_range(&clipped);
        assert_eq!(lo, 0.0);
        assert!((hi - 0.5).abs() < 1e-9, "{hi}");
        // The bump peaks at 0.75 (t = 0.5) and crosses 0.5 at t = 1/2 -+
        // sqrt(3)/6: the curve's pieces meet the cut there.
        let t = 0.5 - 3f64.sqrt() / 6.0;
        let x = 3.0 * (1.0 - t) * t * t + t * t * t;
        let on_cut: Vec<f64> = points(&clipped)
            .iter()
            .filter(|p| (p.1 - 0.5).abs() < 1e-9)
            .map(|p| p.0)
            .collect();
        assert!(on_cut.iter().any(|&cx| (cx - x).abs() < 1e-9), "{on_cut:?}");
        assert!(
            on_cut.iter().any(|&cx| (cx - (1.0 - x)).abs() < 1e-9),
            "{on_cut:?}"
        );
        // The other side keeps the middle piece, the bump's cap: from the
        // first crossing to the second, through the peak.
        let cap = clip_path_y(&bump, 0.5, false);
        let [PathCommand::MoveTo { x: x0, y: y0 }, PathCommand::CubicTo {
            x1,
            y1,
            x2,
            y2,
            x: x3,
            y: y3,
        }, PathCommand::Close] = cap[..]
        else {
            panic!("{cap:?}");
        };
        assert!((x0 - x).abs() < 1e-9 && (y0 - 0.5).abs() < 1e-9, "{cap:?}");
        assert!(
            (x3 - (1.0 - x)).abs() < 1e-9 && (y3 - 0.5).abs() < 1e-9,
            "{cap:?}"
        );
        let mid = Segment::Cubic([x0, y0], [x1, y1], [x2, y2], [x3, y3]);
        assert!((mid.y_at(0.5) - 0.75).abs() < 1e-9, "{cap:?}");
    }

    #[test]
    fn a_quadratic_is_clipped_as_its_cubic() {
        // y = 2t(1 - t) peaks at 0.5; x = t. It crosses 0.25 at
        // t = (1 -+ sqrt(1/2)) / 2.
        let bump = [
            PathCommand::MoveTo { x: 0.0, y: 0.0 },
            PathCommand::QuadTo {
                x1: 0.5,
                y1: 1.0,
                x: 1.0,
                y: 0.0,
            },
            PathCommand::Close,
        ];
        let clipped = clip_path_y(&bump, 0.25, true);
        let on_cut: Vec<f64> = points(&clipped)
            .iter()
            .filter(|p| (p.1 - 0.25).abs() < 1e-9)
            .map(|p| p.0)
            .collect();
        let t = (1.0 - 0.5f64.sqrt()) / 2.0;
        for x in [t, 1.0 - t] {
            assert!(
                on_cut.iter().any(|&cx| (cx - x).abs() < 1e-9),
                "{x}: {on_cut:?}"
            );
        }
    }

    /// KaTeX's `tallDelim` paren reaches 0.018 em past the bottom of its
    /// viewBox; the `<svg>` viewport cuts it off, so the ink keeps to the
    /// stack's box (`realHeightTotal`, centred on the axis). No path
    /// crosses the top of its viewBox.
    #[test]
    fn a_tall_paren_is_clipped_to_its_svg_viewport() {
        let options = LayoutOptions::default();
        for kind in [
            StackDelimKind::Paren { open: true },
            StackDelimKind::Paren { open: false },
            StackDelimKind::Bracket { open: true },
            StackDelimKind::Bracket { open: false },
            StackDelimKind::LFloor,
            StackDelimKind::RFloor,
            StackDelimKind::LCeil,
            StackDelimKind::RCeil,
        ] {
            for request in [3.7, 5.0, 7.3] {
                let stack = make_tall_svg_delim(kind, request, &options).unwrap();
                let BoxContent::RaiseBox { body, .. } = &stack.content else {
                    panic!("a raised stack");
                };
                let BoxContent::SvgPath { commands, .. } = &body.content else {
                    panic!("one svg path");
                };
                let (top, bottom) = y_range(commands);
                let label = svg_label_for(kind);
                assert!(top >= -body.height - 1e-9, "{label} {request}: top {top}");
                assert!(bottom <= 1e-9, "{label} {request}: bottom {bottom}");
                if matches!(kind, StackDelimKind::Paren { .. }) {
                    // Both ends reach the box: the tip is cut at its bottom.
                    assert!(
                        (top + body.height).abs() < 1e-9,
                        "{label} {request}: top {top}"
                    );
                    assert!(bottom.abs() < 1e-9, "{label} {request}: bottom {bottom}");
                }
            }
        }
    }
}
