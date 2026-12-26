//! U05z7b: a display formula's line box is Chromium's. In the browser
//! `.katex-display > .katex > .katex-html` is a block, so its line is at
//! least `.katex`'s strut (KaTeX_Main at `line-height: 1.2`) and the strut
//! of every font with a glyph on that line, and reaches past them only
//! where KaTeX's box does. The numbers are headless Chromium's
//! (`rust/scripts/display-math-layout.test.mjs`, Chromium 147, the markup
//! with its own KaTeX 0.16.47 stylesheet), at the reply's 14 px text:
//! 16.94 px per em of the math font.

use claudius_chat::math::{self, KATEX_SCALE};

/// px per em of the math font: `.katex`'s 1.21em of the 14 px text.
fn em() -> f64 {
    f64::from(14. * KATEX_SCALE)
}

/// (TeX, the baseline from the line's top, the line's height), px.
const CHROMIUM: &[(&str, f64, f64)] = &[
    ("1+1=2", 15., 20.3125),
    ("x=1", 15., 21.3125),
    ("a", 15., 21.3125),
    ("x^2", 15., 21.3125),
    ("y_1", 15., 21.3125),
    (r"\frac{a}{b}", 18.765625, 30.375),
    (r"\sqrt{x}", 15., 20.3125),
    (r"\sum_{i=1}^n i", 27.96875, 49.609375),
    (r"\int_0^1 f(x)\,dx", 26.5, 41.9375),
    (r"\left( \frac{a}{b} \right)", 19.484375, 31.09375),
    (r"\smash{x^2}", 15., 20.3125),
    (r"\frac{1}{2}", 22.390625, 34.),
    ("(1)", 15., 20.3125),
    (r"\mathbb{R}", 15., 21.3125),
    (r"\mathcal{A}", 15., 20.3125),
    (r"\mathfrak{g}", 15., 21.3125),
    (r"\mathtt{x}", 15., 21.3125),
    (r"\mathsf{x}", 15., 21.3125),
    (r"\mathscr{L}", 15., 22.3125),
    (r"\boldsymbol{x}", 15., 21.3125),
    (r"\textit{x}", 15., 21.3125),
    (r"\sum", 17.78125, 27.09375),
    (r"\big( x \big)", 15., 21.3125),
    (r"\left( x \right)", 15., 21.3125),
    (r"{\Huge x}", 35., 50.5625),
    (r"{\scriptstyle x}", 15., 20.3125),
    (r"\coloneqq", 15., 20.3125),
    (r"\mathop{\Huge x}", 35., 50.5625),
    (r"\cancel{x}", 15., 20.3125),
    (r"\smash[b]{\rule[-2em]{0.5em}{2em}}", 15., 20.3125),
    (r"\int_0^1 x\,dx = \tfrac12", 26.5, 41.9375),
    (r"\smash{y}", 15., 20.3125),
    (r"\smash y", 15., 20.3125),
    (r"\raisebox{0.5em}{$y$}", 15.75, 21.0625),
    (r"\overbrace{x}^{a}", 26.75, 32.0625),
    (r"\raisebox{-0.25em}{$y$}", 15., 22.515625),
    (r"\hat{x}", 15., 20.3125),
    (r"\begin{pmatrix} a \\ b \end{pmatrix}", 24.5625, 40.640625),
];

/// Chromium rounds KaTeX's struts to 1/64 px; RaTeX's box is exact.
const SLACK: f64 = 1. / 32.;

#[test]
fn a_display_formulas_line_is_chromiums() {
    let mut wrong = Vec::new();
    for &(tex, baseline, line) in CHROMIUM {
        let m = math::layout(tex, true).unwrap_or_else(|e| panic!("{tex}: {e}"));
        let (above, below) = m.display_line(em());
        if (above - baseline).abs() > SLACK || (above + below - line).abs() > SLACK {
            wrong.push(format!(
                "{tex}: {above} / {} want {baseline} / {line}",
                above + below
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// `.katex`'s own strut, alone on the line: KaTeX_Main's hhea 0.903 /
/// 0.272 em, each rounded to a whole px (15 and 5), in a 1.2 em line
/// floored to 1/64 px (20.3125), its half-leading floored to a whole px
/// (0) above the baseline.
#[test]
fn the_root_strut_is_chromiums() {
    let m = math::layout("1", true).expect("laid out");
    assert_eq!(m.display_line(em()), (15., 5.3125));
}
