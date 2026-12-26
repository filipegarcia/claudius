//! A display formula's line box as Chromium lays it out (U05z7b).
//!
//! `.katex-display > .katex > .katex-html` is a block, so its one line is
//! at least the strut of `.katex`'s own font (KaTeX_Main at `line-height:
//! 1.2`), and every run of text on that line (each `.base`'s glyphs that
//! aren't in a `.vlist`: a fraction's, a radical's, the scripts' and the
//! limits', an accent's, a `\smash`'s) brings its own font's strut at its
//! size. The line reaches past those only where KaTeX's box (its
//! `.strut`s) does. Chromium's strut, measured in headless Chromium
//! (`rust/scripts/display-math-layout.test.mjs`), is the font's hhea
//! ascent and descent each rounded to a whole px, the line height floored
//! to 1/64 px, and the half-leading floored to a whole px above the
//! baseline (the rest below): KaTeX_Main at 16.94 px per em (the 14 px
//! text) is 15 px above and 5.3125 below, and a KaTeX_Math italic letter
//! reaches 1 px further down.

use ratex_layout::LayoutBox;
use ratex_layout::layout_box::BoxContent;

/// KaTeX's fonts (RaTeX's `FontId` names) and their hhea ascent and
/// descent in em (`unitsPerEm` 1000), read from KaTeX 0.16.47's TTFs (the
/// root katex 0.19.0 ships the same): what Chromium's line box takes for
/// a run of text in that font.
const HHEA: [(&str, f64, f64); 19] = [
    ("Main-Regular", 0.903, 0.272),
    ("Main-Bold", 0.951, 0.268),
    ("Main-Italic", 0.750, 0.250),
    ("Main-BoldItalic", 0.761, 0.250),
    ("Math-Italic", 0.717, 0.218),
    ("Math-BoldItalic", 0.725, 0.216),
    ("AMS-Regular", 1.003, 0.463),
    ("Caligraphic-Regular", 0.789, 0.143),
    ("Fraktur-Regular", 0.741, 0.257),
    ("Fraktur-Bold", 0.741, 0.242),
    ("SansSerif-Regular", 0.750, 0.250),
    ("SansSerif-Bold", 0.750, 0.250),
    ("SansSerif-Italic", 0.751, 0.250),
    ("Script-Regular", 0.735, 0.314),
    ("Typewriter-Regular", 0.694, 0.229),
    ("Size1-Regular", 0.850, 0.350),
    ("Size2-Regular", 1.360, 0.862),
    ("Size3-Regular", 1.450, 0.950),
    ("Size4-Regular", 1.750, 1.250),
];

/// The largest size (em of the math font) each [`HHEA`] font has a glyph
/// at on the formula's own line, `0.0` where it has none. A strut grows
/// with its size, so the largest one is the one the line holds.
pub type LineFonts = [f64; HHEA.len()];

/// Chromium's strut of a font with hhea `ascent` and `descent` (em) at
/// `px` px per em and `line-height: 1.2`: px above the baseline and below.
pub fn strut(ascent: f64, descent: f64, px: f64) -> (f64, f64) {
    let a = (ascent * px).round();
    let d = (descent * px).round();
    let line = (1.2 * px * 64.).floor() / 64.;
    let above = a + ((line - a - d) / 2.).floor();
    (above, line - above)
}

/// The struts on the line at `px` px per em of the math font: `.katex`'s
/// own (KaTeX_Main) and each of `fonts`', the tallest above and below.
pub fn struts(fonts: &LineFonts, px: f64) -> (f64, f64) {
    let (_, a, d) = HHEA[0];
    let root = strut(a, d, px);
    HHEA.iter()
        .zip(fonts)
        .filter(|(_, size)| **size > 0.)
        .map(|((_, a, d), size)| strut(*a, *d, px * size))
        .fold(root, |(up, down), (a, d)| (up.max(a), down.max(d)))
}

/// Slack for comparing box sizes in em.
const EPS: f64 = 1e-9;

fn add(fonts: &mut LineFonts, name: &str, size: f64) {
    if let Some(i) = HHEA.iter().position(|(n, ..)| *n == name) {
        fonts[i] = fonts[i].max(size);
    }
}

/// The fonts of the glyphs on `b`'s own line at `size` em ([`LineFonts`]):
/// through its horizontal lists, a script's base, a sizing or style
/// change, an operator moved by CSS `top`, and `\left` / `\right`; not
/// into what KaTeX stacks in a `.vlist` (fractions, radicals, scripts,
/// limits, accents, raised and framed boxes, arrays) or a smashed box.
pub fn line_fonts(b: &LayoutBox) -> LineFonts {
    let mut fonts = LineFonts::default();
    walk(b, 1., &mut fonts);
    fonts
}

fn walk(b: &LayoutBox, size: f64, fonts: &mut LineFonts) {
    match &b.content {
        // A list shorter than its content is a `\smash`'s (RaTeX zeroes
        // the box and keeps what is in it, `\smash y`'s too; KaTeX puts it
        // in a `.vlist`, whose glyphs bring no strut).
        BoxContent::HBox(children) => {
            let fits = |c: &LayoutBox| c.height <= b.height + EPS && c.depth <= b.depth + EPS;
            if children.iter().all(fits) {
                for c in children {
                    walk(c, size, fonts);
                }
            }
        }
        BoxContent::Glyph { font_id, .. } => add(fonts, font_id.as_str(), size),
        BoxContent::GlyphRun { glyphs } => {
            for g in glyphs {
                add(fonts, g.font_id.as_str(), size);
            }
        }
        BoxContent::SupSub { base, .. } => walk(base, size, fonts),
        BoxContent::Scaled { body, child_scale } => walk(body, size * child_scale, fonts),
        // KaTeX moves an operator's base with CSS `top`, which leaves its
        // place on the line (and RaTeX its box) where it was; `\raisebox`
        // is a `.vlist`, and its box moves.
        BoxContent::RaiseBox { body, .. }
            if (body.height - b.height).abs() <= EPS && (body.depth - b.depth).abs() <= EPS =>
        {
            walk(body, size, fonts);
        }
        BoxContent::LeftRight { left, right, inner } => {
            for c in [left, inner, right] {
                walk(c, size, fonts);
            }
        }
        _ => {}
    }
}
