//! Replays `fixtures/markdown_math_golden.json`, recorded from the real TS
//! by `rust/scripts/markdown-math-golden.mjs`: which TeX `Markdown.tsx`
//! typesets (through `claudius_chat::math` and gpui-base's parser,
//! `markdown-rs`, with its options), whether KaTeX rejects it, and the box
//! KaTeX gives a formula against RaTeX's.

use claudius_chat::math::{self, Formula};
use markdown::ParseOptions;
use markdown::mdast::Node;
use serde_json::Value;

const FIXTURE: &str = include_str!("fixtures/markdown_math_golden.json");

fn section(name: &str) -> Vec<Value> {
    let fixture: Value = serde_json::from_str(FIXTURE).expect("the fixture is JSON");
    let cases = fixture["sections"][name]
        .as_array()
        .unwrap_or_else(|| panic!("no section {name}"))
        .clone();
    assert!(!cases.is_empty(), "section {name} is empty");
    cases
}

fn s(v: &Value) -> &str {
    v.as_str().expect("a string")
}

/// gpui-base's `MarkdownExtensions::parse_options` with the transcript's
/// `raw_html(false)`: GFM, math text (single dollars on) and math flow.
fn options() -> ParseOptions {
    let mut o = ParseOptions::gfm();
    o.constructs.math_text = true;
    o.constructs.math_flow = true;
    o.constructs.html_flow = false;
    o.constructs.html_text = false;
    o
}

/// The formulas the transcript's plugins claim, in document order.
fn formulas(markdown: &str) -> Vec<Formula> {
    fn walk(node: &Node, src: &str, out: &mut Vec<Formula>) {
        let source = node
            .position()
            .and_then(|p| src.get(p.start.offset..p.end.offset));
        if let Some(f) = math::claim(node, source) {
            out.push(f);
            return;
        }
        for child in node.children().into_iter().flatten() {
            walk(child, src, out);
        }
    }
    let root = markdown::to_mdast(markdown, &options()).expect("markdown-rs parses");
    let mut out = Vec::new();
    walk(&root, markdown, &mut out);
    out
}

#[test]
fn the_delimiter_pass_matches_the_ts() {
    let mut bad = Vec::new();
    let cases = section("rules");
    for case in &cases {
        let input = s(&case["in"]);
        let on = case["mathOn"].as_bool().expect("mathOn");
        if math::has_pathological_dollar_runs(input) == on {
            bad.push(format!("  pathological: {input:?}"));
        }
        if on {
            let got = math::normalize_math_delimiters(input);
            if got != s(&case["normalized"]) {
                bad.push(format!(
                    "  in:   {input:?}\n  want: {:?}\n  got:  {got:?}",
                    s(&case["normalized"])
                ));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "{} of {} cases differ:\n{}",
        bad.len(),
        cases.len(),
        bad.join("\n")
    );
}

#[test]
fn the_same_tex_is_math_as_remark_math_finds() {
    let mut bad = Vec::new();
    let cases = section("rules");
    for case in &cases {
        let input = s(&case["in"]);
        // Math off (pathological dollar runs): every `$` is text, so
        // gpui-base's parser (math always on) finds none either.
        let (text, _) = math::prepare(input);
        let got = formulas(&text);
        let want: Vec<Formula> = case["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .map(|n| Formula {
                tex: s(&n["value"]).to_owned(),
                display: n["display"].as_bool().expect("display"),
            })
            .collect();
        if got != want {
            bad.push(format!(
                "  in:   {input:?}\n  text: {text:?}\n  want: {want:?}\n  got:  {got:?}"
            ));
        }
    }
    assert!(
        bad.is_empty(),
        "{} of {} cases differ:\n{}",
        bad.len(),
        cases.len(),
        bad.join("\n")
    );
}

/// TeX KaTeX and RaTeX disagree on (accepted by one, rejected by the
/// other): (tex, KaTeX's error).
///
/// - `\includegraphics` with `trust: false`: KaTeX draws the command's
///   name in the error color inside the formula; RaTeX rejects the whole
///   formula (shown as its source in the muted color).
/// - A stray `\limits`: KaTeX throws ("Limit controls must follow a math
///   operator"); RaTeX ignores it.
const ERROR_GAPS: &[(&str, bool)] = &[(r"\includegraphics{x.png}", false), (r"\limits", true)];

#[test]
fn invalid_tex_is_an_error_as_katex_says() {
    let mut bad = Vec::new();
    let mut seen = 0;
    for case in section("rules") {
        for n in case["nodes"].as_array().expect("nodes") {
            let tex = s(&n["value"]);
            let display = n["display"].as_bool().expect("display");
            let want = n["error"].as_bool().expect("error");
            seen += 1;
            let got = math::layout(tex, display).is_err();
            if got != want && !ERROR_GAPS.contains(&(tex, want)) {
                bad.push(format!(
                    "  {tex:?} display {display}: KaTeX error {want}, RaTeX {got}"
                ));
            }
        }
    }
    bad.sort();
    bad.dedup();
    assert!(
        bad.is_empty(),
        "{} of {seen} formulas differ:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

/// Edge TeX (bad commands, unbalanced groups, environments, sizes, the
/// macros KaTeX defines or rejects): an error in RaTeX exactly when KaTeX
/// 0.16.47, rehype-katex's (`throwOnError`, `strict: "ignore"`, `trust:
/// false`), throws.
#[test]
fn edge_tex_is_an_error_as_katex_says() {
    let mut bad = Vec::new();
    let cases = section("errors");
    for case in &cases {
        let tex = s(&case["tex"]);
        let display = case["display"].as_bool().expect("display");
        let want = case["error"].as_bool().expect("error");
        let got = math::layout(tex, display).is_err();
        if got != want && !ERROR_GAPS.contains(&(tex, want)) {
            bad.push(format!(
                "  {tex:?} display {display}: KaTeX error {want}, RaTeX {got}"
            ));
        }
    }
    bad.sort();
    bad.dedup();
    assert!(
        bad.is_empty(),
        "{} of {} cases differ:\n{}",
        bad.len(),
        cases.len(),
        bad.join("\n")
    );
}

/// How far RaTeX's height and depth may be from KaTeX's, in em. Since the
/// vendored RaTeX patch (U05i, U05j, U05p, U05q, U05z, U05z6) every box
/// outside [`NON_LAYOUT_GAPS`] is within 0.0011 em (the display `\int`'s;
/// the 3x3 `bmatrix`'s depth and the script-size 4-row `\left[`'s were
/// 0.002 em deep until U05z6 clipped tall delimiters to their SVG
/// viewport); 0.005 leaves room for rounding, not for a rule.
const TOLERANCE_EM: f64 = 0.005;

/// Formulas past the tolerance for a layout rule RaTeX doesn't follow yet,
/// a known gap each: (tex, display). None since
/// `rust/app/vendor/ratex-layout-0.1.16` follows KaTeX's rules for display
/// limits (no two-rule strut), `\left` / `\right` sizing (no floor at the
/// contents' height, stacks stepping by whole repeat pieces, the sequence
/// starting at the current size in em of the text size), accents (no
/// 0.78056 em strut, no macron exception), `\xrightarrow` labels (the
/// baseline 2mu above the arrow), script-size surds (`makeSqrtImage`), `em`
/// in scripts (`calculateSize`), sizing commands (`sizeAtStyle`, delimiters
/// at the base size), `\big` (`makeSizedDelim`), `\underline` (KaTeX's
/// `underline.js` vlist), `\dddot` (KaTeX's `\overset` macro), the axis shift
/// of a one-symbol `\mathop` (`op.js`) and tall delimiters (clipped to
/// their SVG viewport): see the tests below.
const BOX_GAPS: &[(&str, bool)] = &[];

/// Formulas whose box differs from KaTeX's for a reason that isn't a
/// layout rule (U05q): (tex, display, height - KaTeX's, depth - KaTeX's,
/// cause). Each difference is held to its number (within 0.001 em), so a
/// change either way shows.
///
/// - Ink past KaTeX's box that RaTeX's layout boxes: a CJK character's box
///   is an `M`'s in KaTeX (0.683 / 0, `getCharacterMetrics`' text-mode
///   fallback), its system-font ink taller; RaTeX boxes the fallback glyph
///   as its ink (0.92 em). (Ink past a box RaTeX lays out as KaTeX does,
///   `\smash`'s body, a moved `\mathop` glyph or `\cancel`'s stroke, is the
///   raster's, not the box's, since U05z7: see
///   `ink_past_katexs_box_is_the_rasters_not_the_lines`.)
/// - `trust: false` (`Markdown.tsx`): KaTeX draws the command's name in
///   `errorColor` (`formatUnsupportedCmd`, 0.75 / 0.25); RaTeX has no trust
///   setting and draws the link text (`\href`, `\url`) or, for
///   `\htmlClass` / `\htmlId` / `\htmlData`, its parser's macro expands to
///   the content.
/// - `a \\ b` at the top level: KaTeX splits the formula into one line per
///   `\\`, each its own strut (the tallest line's here), stacked by CSS;
///   RaTeX lays the lines out as one box.
/// - `CD`: KaTeX's `parseCD` ends a diagram with an empty row, which adds
///   no box but counts when the array is centred on the axis, so a one-row
///   diagram sits 0.78 em up with no depth (1.702 / 0); RaTeX centres the
///   row on the axis (0.897 / 0.397).
const NON_LAYOUT_GAPS: &[(&str, bool, f64, f64, &str)] = &[
    ("\u{4f60}\u{597d}", true, 0.2367, 0.0, "ink: CJK, not an M"),
    ("\u{4f60}\u{597d}", false, 0.2367, 0.0, "ink: CJK, not an M"),
    (
        r"\href{http://x}{y}",
        true,
        -0.3194,
        -0.0356,
        "trust: `\\href`",
    ),
    (
        r"\href{http://x}{y}",
        false,
        -0.3194,
        -0.0356,
        "trust: `\\href`",
    ),
    (r"\url{http://x}", true, -0.0556, -0.0078, "trust: `\\url`"),
    (r"\url{http://x}", false, -0.0556, -0.0078, "trust: `\\url`"),
    (
        r"\htmlClass{a}{b}",
        true,
        -0.0556,
        -0.25,
        "trust: `\\htmlClass`",
    ),
    (
        r"\htmlClass{a}{b}",
        false,
        -0.0556,
        -0.25,
        "trust: `\\htmlClass`",
    ),
    (r"a \\ b", true, 0.9362, 0.0, "lines: a strut per line"),
    (r"a \\ b", false, 0.9362, 0.0, "lines: a strut per line"),
    (
        r"\begin{CD} A @>a>> B \end{CD}",
        true,
        -0.8056,
        0.3965,
        "CD: the trailing empty row",
    ),
];

/// How far a [`NON_LAYOUT_GAPS`] row may move from its listed difference.
const GAP_DRIFT_EM: f64 = 0.001;

#[test]
fn boxes_match_katex_within_tolerance() {
    let mut bad = Vec::new();
    let mut rows = Vec::new();
    let mut gaps_seen = vec![false; NON_LAYOUT_GAPS.len()];
    let cases = section("katex");
    for case in &cases {
        let tex = s(&case["tex"]);
        let display = case["display"].as_bool().expect("display");
        assert!(
            !case["error"].as_bool().expect("error"),
            "KaTeX rejects {tex}"
        );
        let m = math::layout(tex, display).unwrap_or_else(|e| panic!("{tex}: {e}"));
        let kh = case["height"].as_f64().expect("height");
        let kd = case["depth"].as_f64().expect("depth");
        let (dh, dd) = (m.height - kh, m.depth - kd);
        rows.push(format!(
            "{:>6} {:>6} {:>7.3} {:>7.3} {:>7.3} {:>7.3}  {}",
            if display { "disp" } else { "text" },
            if dh.abs().max(dd.abs()) > TOLERANCE_EM {
                "OUT"
            } else {
                "ok"
            },
            kh,
            dh,
            kd,
            dd,
            tex
        ));
        let out = dh.abs() > TOLERANCE_EM || dd.abs() > TOLERANCE_EM;
        let gap = NON_LAYOUT_GAPS
            .iter()
            .position(|&(t, d, ..)| t == tex && d == display);
        if let Some(i) = gap {
            gaps_seen[i] = true;
            let (_, _, gh, gd, why) = NON_LAYOUT_GAPS[i];
            if !out {
                bad.push(format!(
                    "  {tex:?} display {display}: a listed gap now within tolerance ({why})"
                ));
            } else if (dh - gh).abs() > GAP_DRIFT_EM || (dd - gd).abs() > GAP_DRIFT_EM {
                bad.push(format!(
                    "  {tex:?} display {display}: {dh:+.4} / {dd:+.4} off KaTeX, listed as {gh:+.4} / {gd:+.4} ({why})"
                ));
            }
        } else if out != BOX_GAPS.contains(&(tex, display)) {
            bad.push(format!(
                "  {tex:?} display {display}: height {:.3} vs KaTeX {kh:.3}, depth {:.3} vs {kd:.3}{}",
                m.height,
                m.depth,
                if out { "" } else { " (a listed gap now within tolerance)" }
            ));
        }
    }
    for (&(tex, display, ..), seen) in NON_LAYOUT_GAPS.iter().zip(gaps_seen) {
        if !seen {
            bad.push(format!("  {tex:?} display {display}: listed, not recorded"));
        }
    }
    println!(
        "  mode   fit  katexH    dH    katexD    dD   tex\n{}",
        rows.join("\n")
    );
    assert!(
        bad.is_empty(),
        "{} of {} boxes off by more than {TOLERANCE_EM} em:\n{}",
        bad.len(),
        cases.len(),
        bad.join("\n")
    );
}

/// `(tex, display, height, depth)` as KaTeX draws it: the struts of
/// `katex.renderToString` (0.16.47, the copy rehype-katex renders with and
/// the recorder reads; the root's 0.19.0 gives the same), rounded to 1e-4
/// em as the recorder does.
type KatexBox = (&'static str, bool, f64, f64);

fn assert_katex_boxes(rule: &str, tolerance: f64, cases: &[KatexBox]) {
    let mut bad = Vec::new();
    for &(tex, display, kh, kd) in cases {
        let m = math::layout(tex, display).unwrap_or_else(|e| panic!("{tex}: {e}"));
        if (m.height - kh).abs() > tolerance || (m.depth - kd).abs() > tolerance {
            bad.push(format!(
                "  {tex:?} display {display}: {:.4} / {:.4}, KaTeX {kh} / {kd}",
                m.height, m.depth
            ));
        }
    }
    assert!(bad.is_empty(), "{rule}:\n{}", bad.join("\n"));
}

/// KaTeX `assembleSupSub`: an operator's limits are one vlist, the
/// `bigOpSpacing5` kern outermost, with no strut past it (RaTeX 0.1.16 added
/// `2 * defaultRuleThickness`, 0.08 em, above and below).
#[test]
fn assemble_sup_sub_puts_no_strut_past_the_limits() {
    assert_katex_boxes(
        "assembleSupSub",
        0.001,
        &[
            (r"\sum_{i=1}^{n} x_i", true, 1.6514, 1.2777),
            (r"\lim_{n \to \infty}", true, 0.6944, 0.7),
            (r"\prod^{n} x", true, 1.6514, 0.55),
            (r"\sum\limits_{k} k", false, 0.75, 1.0021),
            (r"\overset{a}{b}", true, 1.2958, 0.0),
        ],
    );
}

/// KaTeX `makeLeftRightDelim`: the delimiter asked for is
/// `max(d / 500 * 901, 2d - 0.5)` em for the contents' larger distance `d`
/// from the axis, never floored at the contents' height plus depth (an
/// inline `\sum`, 1.10 em in all, keeps the 1.0 em text-size `(`).
#[test]
fn make_left_right_delim_asks_by_the_distance_from_the_axis() {
    assert_katex_boxes(
        "makeLeftRightDelim",
        0.001,
        &[
            (
                r"\left( \sum_{i=1}^n a_i b_i \right)",
                false,
                0.8043,
                0.2997,
            ),
            (r"\left( \sum_{i=1}^n a_i b_i \right)", true, 1.75, 1.2777),
            (r"\left( \sqrt{\frac{a}{b}} \right)", false, 0.8602, 0.3798),
            (r"\left( \sqrt{\frac{a}{b}} \right)", true, 1.5447, 0.95),
        ],
    );
}

/// KaTeX `makeStackedDelim`: a stacked delimiter is its end pieces (and a
/// brace's middle) plus whole repeat pieces, `realHeightTotal`, so it is
/// never shorter than the ends and steps by a repeat (two for a brace).
/// The paren's `tallDelim` path reaches 0.018 em past its viewBox, which
/// the `<svg>` viewport cuts off (it was drawn, and held within 0.02,
/// until U05z6).
#[test]
fn make_stacked_delim_steps_by_whole_repeat_pieces() {
    assert_katex_boxes(
        "makeStackedDelim",
        0.001,
        &[
            (r"\left\{ \rule{1pt}{3.9em} \right.", true, 3.9, 3.35),
            (r"\left\{ \rule{1pt}{2.6em} \right.", true, 2.65, 2.15),
            (r"\left( \rule{1pt}{3.9em} \right.", true, 3.9, 3.35),
            (r"\left( \rule{1pt}{2.6em} \right.", true, 2.65, 2.15),
            (r"\left[ \rule{1pt}{3.9em} \right.", true, 3.9, 3.35),
            (r"\left[ \rule{1pt}{2.6em} \right.", true, 2.65, 2.15),
            (r"\left\lgroup \rule{1pt}{3.9em} \right.", true, 3.9, 3.2),
            (r"\left\lfloor \rule{1pt}{3.9em} \right.", true, 3.9, 3.3501),
            (r"\left\lceil \rule{1pt}{3.9em} \right.", true, 3.9, 3.3501),
            (
                r"\begin{bmatrix} 1 & 0 & 0 \\ 0 & 1 & 0 \\ 0 & 0 & 1 \end{bmatrix}",
                true,
                2.05,
                1.55,
            ),
            // At script size: built at the text size, then scaled (U05p).
            (
                r"x_{\left( \begin{matrix} a \\ b \\ c \\ d \end{matrix} \right)}",
                false,
                0.4306,
                3.2552,
            ),
        ],
    );
}

/// KaTeX `accent`: the body, a kern of `-min(body.height, xHeight)`, then
/// the mark, for every glyph accent; the box is as tall as the higher of
/// the body and the mark (RaTeX 0.1.16 floored `\hat` / `\bar` / `\dot` /
/// `\ddot` at 0.78056 em and lifted the macron 0.093 em).
#[test]
fn accent_is_as_tall_as_its_mark() {
    assert_katex_boxes(
        "accent",
        0.001,
        &[
            (r"\hat{x}", false, 0.6944, 0.0),
            (r"\dot{a}", false, 0.6679, 0.0),
            (r"\ddot{x}", true, 0.6679, 0.0),
            (r"\bar{y}", false, 0.5678, 0.1944),
            (r"\bar{A}", true, 0.8201, 0.0),
            (r"\text{\={a}}", false, 0.5678, 0.0),
            (r"\bar{\bar{x}}", true, 0.7046, 0.0),
            (r"\hat{\hat{x}}", true, 0.9579, 0.0),
            (r"\tilde{n}", true, 0.6679, 0.0),
        ],
    );
}

/// KaTeX `makeCustomSizedDelim` / `traverseSequence`: a `\left` /
/// `\right` / `\middle` (or `\binom`) delimiter is asked for in em of the
/// text size, whatever the style ("the size of delimiters is the same,
/// regardless of what style we are in"), and the sequence starts at the
/// current size: a script formula tries the script-size `(`, then the
/// text-size one, then Size1 at the text size. RaTeX 0.1.16 measured and
/// picked in the script's own em, 0.16 em short here.
#[test]
fn make_custom_sized_delim_starts_at_the_current_size() {
    assert_katex_boxes(
        "traverseSequence",
        0.001,
        &[
            (r"x_{\left( \sum_i a_i \right)}", false, 0.4306, 0.6552),
            (r"\frac{\left( \sum_{i} x \right)}{2}", false, 1.31, 0.345),
            (r"x^{y^{\left( \sum_i a \right)}}", false, 1.154, 0.0),
            (r"x_{\left| \sum_i a \right|}", true, 0.4306, 0.6552),
            (
                r"x_{\left\langle \sum_i a \right\rangle}",
                true,
                0.4306,
                0.6552,
            ),
            (
                r"x_{\left( a \middle| \sum_i b \right)}",
                false,
                0.4306,
                0.6552,
            ),
            (
                r"x_{\left\{ \frac{\frac{a}{b}}{\frac{c}{d}} \right\}}",
                false,
                0.4306,
                1.4552,
            ),
            (r"x^{\binom{n}{k}}", false, 1.3078, 0.0),
            // A stack at script size: built at the text size, then scaled.
            (
                r"x_{\left\| \begin{matrix} a \\ b \\ c \end{matrix} \right\|}",
                false,
                0.4306,
                2.2816,
            ),
            // One delimiter each, so its own box shows: `\left`, `\middle`,
            // `\genfrac`'s.
            (r"x_{\left( \sum_i a_i \right.}", false, 0.4306, 0.6552),
            (
                r"x_{\left. a \middle| \sum_i b \right.}",
                false,
                0.4306,
                0.6552,
            ),
            (r"x^{\genfrac(.{0pt}{}{n}{k}}", false, 1.3078, 0.0),
        ],
    );
}

/// KaTeX `xArrow`: the label's baseline sits 2mu above the arrow (its
/// descender in the gap), lifted by its depth only past 0.25 em (or, for
/// `\xleftequilibrium`, always). RaTeX 0.1.16
/// stood the descender on the gap (`\xrightarrow{f}` 0.136 em high).
#[test]
fn x_arrow_sets_the_label_baseline_above_the_arrow() {
    assert_katex_boxes(
        "xArrow",
        0.001,
        &[
            (r"\xrightarrow{f}", false, 1.1081, 0.011),
            (r"\xrightarrow{y}", true, 0.9234, 0.011),
            (r"\xrightarrow[g]{f}", true, 1.1081, 0.5595),
            (r"\xRightarrow{\int_0^1}", false, 1.544, 0.03),
            (r"\xleftequilibrium{x}", false, 1.0204, 0.108),
            // Lifted by its depth however shallow (`\xleftequilibrium`).
            (r"\xleftequilibrium{y}", false, 1.1565, 0.108),
            (r"\xrightleftharpoons{y}", false, 1.0204, 0.108),
        ],
    );
}

/// KaTeX `makeSqrtImage`: the surd is picked at the style's size without
/// sizing commands (`havingBaseSizing`); the small one is drawn at the text
/// size below 1 em, at the script size below 1.4 em, and its vinculum is
/// `sqrtRuleThickness * sizeMultiplier` (0.04 em at the text size), not the
/// script style's 0.049 em `defaultRuleThickness`. RaTeX 0.1.16 used
/// `defaultRuleThickness` and picked the Size1-4 surds in the script's own
/// em (an inline `\frac{\sqrt{\pi}}{2}` sat 0.006 em high).
#[test]
fn make_sqrt_image_picks_the_surd_at_the_base_size() {
    assert_katex_boxes(
        "makeSqrtImage",
        0.001,
        &[
            (
                r"x = \frac{-b \pm \sqrt{b^2-4ac}}{2a}",
                false,
                1.0395,
                0.345,
            ),
            (
                r"\int_0^\infty e^{-x^2}\,dx = \frac{\sqrt{\pi}}{2}",
                false,
                1.038,
                0.3558,
            ),
            // The small surd at the script size (1 to 1.4 em asked).
            (r"x^{\sqrt{\frac{a}{b}}}", false, 1.1274, 0.0),
            // Size2 at the base script size.
            (
                r"x^{\sqrt{\begin{matrix} a \\ b \end{matrix}}}",
                true,
                2.5273,
                0.0,
            ),
            // Past Size4 at the script size: as tall as asked.
            (
                r"x^{\sqrt{\begin{matrix} a \\ b \\ c \\ d \\ e \\ f \end{matrix}}}",
                false,
                5.5638,
                0.0,
            ),
            (r"x^{x^{\sqrt{\frac{a}{b}}}}", false, 1.4484, 0.0),
            // Scriptscript asking 1-1.4 em: the script-size surd.
            (r"x^{x^{\sqrt{\rule{1pt}{0.45em}}}}", false, 1.2832, 0.0),
        ],
    );
}

/// KaTeX `calculateSize`: `em` and `ex` in a script style are the text
/// style's (`havingStyle(style.text())`), absolute units are divided by
/// `sizeMultiplier`, and `\tiny` text's `em` is its scriptscript `quad`
/// (1.472). RaTeX 0.1.16 measured them in the script's own em
/// (`x^{\rule{1em}{1em}}` 0.3 em short).
#[test]
fn calculate_size_measures_em_and_ex_in_the_text_style() {
    assert_katex_boxes(
        "calculateSize",
        0.001,
        &[
            (r"x^{\rule{1em}{1em}}", false, 1.363, 0.0),
            (
                r"x^{x^{\left(\rule{0.1em}{0.68em}\right)}}",
                false,
                1.6384,
                0.0,
            ),
            (r"x^{\rule{1ex}{1ex}}", true, 0.844, 0.0),
            (r"x^{x^{\rule{1em}{1em}}}", false, 1.6647, 0.0),
            (r"x^{\rule{10pt}{10pt}}", false, 1.363, 0.0),
            (r"\tiny \rule{1em}{1em}", false, 0.736, 0.0),
            (r"\large \rule{10pt}{10pt}", false, 1.0, 0.0),
        ],
    );
}

/// KaTeX `sizeAtStyle` and `getGlobalMetrics(size)`: under a sizing
/// command a script is set at the size table's script size (`\large`'s is
/// 0.8, not 0.7 x 1.2), with the sigma table of that size (`\tiny` text
/// uses the scriptscript one, `\Huge` scripts the text one).
#[test]
fn size_at_style_sets_scripts_by_the_size_table() {
    assert_katex_boxes(
        "sizeAtStyle",
        0.001,
        &[
            (r"\large x_{\sum_i a_i}", false, 0.5167, 0.4462),
            (r"\tiny \frac{a}{b}", true, 0.6778, 0.5125),
            (r"\tiny \frac{a}{b}", false, 0.4088, 0.266),
            (r"\Huge x^{y^z}", false, 2.4, 0.0),
            (r"\footnotesize x^{y^z}", true, 0.8601, 0.0),
            (r"\large \sum_{i=1}^n a_i", true, 1.9645, 1.5068),
            // The script's `supDrop` from its own size's table (text at
            // `\Large`), `\scriptstyle` / `\xrightarrow` labels / a nested
            // sizing command in script at the table's size.
            (r"\Large {ab}^{c}", false, 1.0446, 0.0),
            (r"\large {\scriptstyle x^2}", true, 0.7315, 0.0),
            (r"\large \xrightarrow{f}", false, 1.302, 0.0132),
            (r"\large x^{\small y}", false, 0.8231, 0.0),
        ],
    );
}

/// KaTeX `styleWrap` (`havingBaseStyle`): a `\left` / `\right` or `\binom`
/// delimiter is asked for and drawn at the base size whatever sizing
/// command is in force, and centred by `centerSpan` in the current size
/// (`\large \left( x \right)` keeps the normal-size `(`, 0.81 / 0.19);
/// `makeSizedDelim` (`\big` ...) draws at the base text size too, in any
/// style and size, with the stack's own box (RaTeX 0.1.16 drew them in the
/// current size and scaled a stacked `\big|` by 1.2).
#[test]
fn style_wrap_draws_delimiters_at_the_base_size() {
    assert_katex_boxes(
        "styleWrap",
        0.001,
        &[
            (r"\large \left( x \right)", false, 0.81, 0.19),
            (r"\large \binom{a}{b}", true, 1.51, 0.89),
            (
                r"\large x_{\left( \sum_i a_i \right)}",
                false,
                0.5167,
                0.5862,
            ),
            (r"\huge x^{\left| \sum_i a \right|}", false, 2.0235, 0.0),
            (
                r"\small x_{\left( \frac{a}{b} \right)}",
                true,
                0.3875,
                0.6989,
            ),
            (r"\Large \left( \sum_i a_i \right)", true, 2.4599, 1.8346),
            (
                r"\tiny \left( \begin{matrix} a \\ b \\ c \end{matrix} \right)",
                false,
                1.0875,
                0.775,
            ),
            (r"\Bigg| x \Bigg|", true, 1.75, 1.25),
            (r"x^{\big(}", false, 1.3078, 0.0),
            (r"x_{\bigg\{}", true, 0.4306, 2.0552),
            (r"x^{\Big\|}", false, 1.9077, 0.0),
            (r"\large \big( x \big)", false, 0.85, 0.35),
            (r"\tiny \bigg\langle x \bigg\rangle", true, 1.45, 0.95),
        ],
    );
}

/// KaTeX 0.16.47 struts for the Size1 arrows and Size4 brace ends.
/// Fixed sizes use the text axis, stretchy stacks the current axis.
#[test]
fn always_stacked_delimiters_use_whole_repeat_pieces() {
    assert_katex_boxes(
        "makeStackedDelim",
        0.001,
        &[
            (r"\big\uparrow", false, 0.851, 0.35),
            (r"\Big\downarrow", false, 1.151, 0.65),
            (r"\bigg\updownarrow", false, 1.45, 0.95),
            (r"\Bigg\Downarrow", false, 1.751, 1.25),
            (r"\big\Uparrow", false, 0.851, 0.35),
            (r"\Big\Updownarrow", false, 1.15, 0.65),
            (r"\big\lmoustache", false, 1.15, 0.65),
            (r"\Bigg\rmoustache", false, 1.75, 1.25),
            (r"\bigg\lgroup", false, 1.45, 0.95),
            (r"\Bigg\rgroup", false, 1.75, 1.25),
            (r"x^{\big\uparrow}", false, 1.3088, 0.0),
            (r"\left\uparrow \rule{1pt}{2em} \right.", false, 2.051, 1.55),
            (
                r"\left\Updownarrow \rule{1pt}{2em} \right.",
                false,
                2.0501,
                1.55,
            ),
            (
                r"\left\lgroup \rule{1pt}{2em} \right\rgroup",
                false,
                2.0,
                1.4,
            ),
            (
                r"\large \left\lmoustache \rule{1pt}{2em} \right\rmoustache",
                false,
                2.4,
                1.65,
            ),
        ],
    );
}

/// Swapping a pair of ends or dropping a stroke preserves the strut.
#[test]
fn stacked_delimiters_draw_the_requested_ends_and_shafts() {
    use ratex_types::display_item::DisplayItem;
    use ratex_types::path_command::PathCommand;

    for (tex, ends, strokes) in [
        (r"\Bigg\uparrow", "↑⏐", 1),
        (r"\Bigg\downarrow", "⏐↓", 1),
        (r"\Bigg\updownarrow", "↑↓", 1),
        (r"\Bigg\Uparrow", "⇑‖", 2),
        (r"\Bigg\Downarrow", "‖⇓", 2),
        (r"\Bigg\Updownarrow", "⇑⇓", 2),
        (r"\Bigg\lmoustache", "⎧⎭", 1),
        (r"\Bigg\rmoustache", "⎫⎩", 1),
        (r"\Bigg\lgroup", "⎧⎩", 1),
        (r"\Bigg\rgroup", "⎫⎭", 1),
    ] {
        let nodes = ratex_parser::parse(tex).unwrap();
        let layout = ratex_layout::layout(&nodes, &Default::default());
        let mut glyphs = String::new();
        let mut strips = 0;
        for item in ratex_layout::to_display_list(&layout).items {
            match item {
                DisplayItem::GlyphPath { char_code, .. } => {
                    glyphs.push(char::from_u32(char_code).unwrap())
                }
                DisplayItem::Path { commands, .. } => {
                    strips += commands
                        .iter()
                        .filter(|c| matches!(c, PathCommand::Close))
                        .count()
                }
                _ => {}
            }
        }
        assert_eq!(glyphs, ends, "{tex}");
        assert_eq!(strips, strokes, "{tex}");
    }
}

/// KaTeX `underline.js`: under the body a kern of 3r, the r-thick line and
/// a kern of r, so the box is the body's depth plus 5r (RaTeX 0.1.16 ended
/// it at the line, 4.5r, with the line 0.5r lower).
#[test]
fn underline_is_katex_underline_vlist() {
    assert_katex_boxes(
        "underline",
        0.001,
        &[
            (r"\underline{x}", false, 0.4306, 0.2),
            (r"\underline{y}", true, 0.4306, 0.3944),
            (r"\underline{\underline{x}}", false, 0.4306, 0.4),
            (r"\large \underline{x}", true, 0.5167, 0.24),
            (r"x_{\underline{y}}", false, 0.4306, 0.4576),
            (r"\underline{\frac{a}{b}}", true, 1.1076, 0.886),
        ],
    );
}

/// KaTeX's `\dddot` / `\ddddot` macros (`macros.ts`):
/// `{\overset{\raisebox{-0.1ex}{\normalsize ...}}{#1}}`, the periods at
/// the normal size whatever the style or size around them, set as
/// `\overset`'s limit (RaTeX 0.1.16 drew 0.14 em disks 3r above the body:
/// `\dddot{x}` 0.102 em short).
#[test]
fn dddot_is_the_overset_macro() {
    assert_katex_boxes(
        "\\dddot",
        0.001,
        &[
            (r"\dddot{x}", true, 0.793, 0.0),
            (r"\ddddot{A}", false, 1.0458, 0.0),
            (r"x^{\dddot{x}}", false, 0.967, 0.0),
            (r"\Large\dddot{x}", false, 1.0955, 0.0),
            (r"\tiny\dddot{x}", true, 0.4708, 0.0),
            (r"\small x_{\dddot{y}}", true, 0.3875, 0.3373),
            (r"\dddot{\frac{a}{b}}", true, 1.47, 0.686),
        ],
    );
}

/// KaTeX `op.js`: an operator's base is centred on the axis (`baseShift`)
/// only when it is a `SymbolNode`, a symbol operator or a `\mathop` whose
/// body is one symbol (through `\mathrm`, `\color`, a style or a sizing
/// command; an integral with an oval is a vlist, not a symbol),
/// measured on the symbol itself (`=`'s depth is negative). With limits the
/// shift moves the whole stack; without, the glyph moves and its box
/// doesn't (CSS `top`). RaTeX 0.1.16 never shifted a `\mathop` body with
/// limits (`\mathop{x}\limits_a^b` 0.035 em low) and, without limits,
/// shifted every body and grew its box (`\mathop{\rm rank}` 0.097 em low).
#[test]
fn op_base_shift_moves_only_a_symbol_base() {
    assert_katex_boxes(
        "baseShift",
        0.001,
        &[
            (r"\mathop{x}\limits_a^b", true, 1.2514, 0.6653),
            (r"\mathop{1}\limits_a^b", false, 1.3583, 0.7722),
            (r"\mathop{\mathrm{x}}\limits_a^b", false, 1.2514, 0.6653),
            (r"\mathop{\color{red}x}\limits_a^b", true, 1.2514, 0.6653),
            (r"\mathop{\large =}\limits_a^b", false, 1.1764, 0.75),
            (r"\mathop{\scriptstyle x}\limits_a^b", false, 1.1868, 0.6007),
            (r"\mathop{\large\sum}\limits_a^b", false, 1.6361, 1.05),
            (r"\stackrel{a}{=}", false, 0.9683, 0.0),
            (r"\stackrel{a}{x}", true, 1.0667, 0.0),
            // Not one symbol: no shift.
            (r"\mathop{{x}}\limits_a^b", false, 1.2167, 0.7),
            // KaTeX lays an oval over the integral in a vlist.
            (r"\mathop{\large\oiint}\limits_a^b", true, 2.4181, 1.7344),
            (r"\mathop{xy}\limits_a^b", true, 1.2167, 0.8944),
            (r"\operatorname*{x}_a^b", true, 1.2167, 0.7),
            (r"\mathop{\rm rank} A", false, 0.6944, 0.0),
            (r"\mathop{\mathrm{argmax}}_x f", true, 0.6945, 0.2441),
            (r"\mathop{xy}", false, 0.4306, 0.1944),
            // Without limits the box keeps the body's height and depth.
            (r"\sqrt{\vcentcolon}", true, 0.8492, 0.1908),
        ],
    );
}

/// KaTeX `op.ts:126-129` (`slant = base.italic`): a one-symbol `\mathop` with
/// limits takes its horizontal limit slant from the symbol's italic correction,
/// shifting the upper limit right by `+slant/2` and the lower limit left by
/// `-slant/2` in `assembleSupSub` while leaving vertical box height/depth
/// unchanged. Upright zero-italic symbols and multi-symbol `\mathop` bodies
/// keep `slant == 0` (symmetric limits). U05z8.
#[test]
fn mathop_single_symbol_limits_use_symbol_italic_slant() {
    use ratex_layout::layout_box::BoxContent;
    use ratex_types::display_item::DisplayItem;

    // Vertical box height/depth stay identical to KaTeX.
    assert_katex_boxes(
        "mathop slant",
        0.001,
        &[
            (r"\mathop{f}\limits_a^b", true, 1.4805, 0.8944),
            (r"\mathop{f}\limits_a^b", false, 1.4805, 0.8944),
            (r"\mathop{\alpha}\limits_a^b", true, 1.2514, 0.6653),
            (r"\mathop{\mathrm{x}}\limits_a^b", true, 1.2514, 0.6653),
            (r"\mathop{xy}\limits_a^b", true, 1.2167, 0.8944),
        ],
    );

    let inspect_limits = |tex: &str| {
        let nodes = ratex_parser::parse(tex).unwrap_or_else(|e| panic!("{tex}: {e}"));
        let opts = ratex_layout::LayoutOptions::default();
        let lbox = ratex_layout::layout(&nodes, &opts);
        let dl = ratex_layout::to_display_list(&lbox);
        let limits = match &lbox.content {
            BoxContent::OpLimits { .. } => &lbox,
            BoxContent::HBox(children) => children
                .iter()
                .find(|c| matches!(c.content, BoxContent::OpLimits { .. }))
                .unwrap_or_else(|| panic!("{tex}: no OpLimits in HBox")),
            _ => panic!("{tex}: expected OpLimits"),
        };
        let BoxContent::OpLimits {
            sup,
            sub,
            slant,
            sup_scale,
            sub_scale,
            ..
        } = &limits.content
        else {
            unreachable!();
        };
        let sup_w = sup.as_ref().unwrap().width * sup_scale;
        let sub_w = sub.as_ref().unwrap().width * sub_scale;
        let glyph_x = |ch: char| -> f64 {
            dl.items
                .iter()
                .rev()
                .find_map(|item| match item {
                    DisplayItem::GlyphPath { char_code, x, .. } if *char_code == ch as u32 => {
                        Some(*x)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{tex}: glyph '{ch}' not found"))
        };
        (
            *slant,
            limits.width,
            sup_w,
            sub_w,
            glyph_x('b'),
            glyph_x('a'),
        )
    };

    // Single-symbol italic \mathop: f.italic ≈ 0.10764 em.
    let (slant, w, sup_w, sub_w, sup_x, sub_x) = inspect_limits(r"\mathop{f}\limits_a^b");
    assert!((slant - 0.10764).abs() < 0.001, "slant={slant}");
    assert!(
        (sup_x - ((w - sup_w) / 2.0 + slant / 2.0)).abs() < 1e-6,
        "sup_x={sup_x} want {}",
        (w - sup_w) / 2.0 + slant / 2.0
    );
    assert!(
        (sub_x - ((w - sub_w) / 2.0 - slant / 2.0)).abs() < 1e-6,
        "sub_x={sub_x} want {}",
        (w - sub_w) / 2.0 - slant / 2.0
    );

    // Non-italic / upright single-symbol and multi-symbol \mathop keep slant == 0.
    for tex in [
        r"\mathop{\mathrm{x}}\limits_a^b",
        r"\mathop{ab}\limits_a^b",
        r"\sum_a^b",
    ] {
        let (slant, w, sup_w, sub_w, sup_x, sub_x) = inspect_limits(tex);
        assert_eq!(slant, 0.0, "{tex}: expected slant 0, got {slant}");
        assert!(
            (sup_x - (w - sup_w) / 2.0).abs() < 1e-6,
            "{tex}: sup_x={sup_x} not centered"
        );
        assert!(
            (sub_x - (w - sub_w) / 2.0).abs() < 1e-6,
            "{tex}: sub_x={sub_x} not centered"
        );
    }

    // Existing big operator with italic slant (\int\limits_a^b) stays intact.
    let (int_slant, int_w, int_sup_w, int_sub_w, int_sup_x, int_sub_x) =
        inspect_limits(r"\int\limits_a^b");
    assert!((int_slant - 0.44445).abs() < 0.001, "int_slant={int_slant}");
    assert!(
        (int_sup_x - ((int_w - int_sup_w) / 2.0 + int_slant / 2.0)).abs() < 1e-6,
        "int sup_x={int_sup_x}"
    );
    assert!(
        (int_sub_x - ((int_w - int_sub_w) / 2.0 - int_slant / 2.0)).abs() < 1e-6,
        "int sub_x={int_sub_x}"
    );
}

/// RaTeX's own layout box, before `to_display_list` grows the raster to
/// hold ink: (width, height, depth).
fn layout_box(tex: &str, display: bool) -> (f64, f64, f64) {
    let nodes = ratex_parser::parse(tex).unwrap_or_else(|e| panic!("{tex}: {e}"));
    let opts = ratex_layout::LayoutOptions {
        style: if display {
            ratex_types::MathStyle::Display
        } else {
            ratex_types::MathStyle::Text
        },
        ..Default::default()
    };
    let lbox = ratex_layout::layout(&nodes, &opts);
    (lbox.width, lbox.height, lbox.depth)
}

/// Ink KaTeX draws past its box (U05z7): `\smash`'s body (`smash.js`
/// zeroes the box), a one-symbol `\mathop` without limits (`op.js` moves
/// the glyph by CSS `top`; the colons are such `\mathop`s), and
/// `\cancel`'s stroke (`enclose.js` resets the box to the body's,
/// `vlist.height = inner.height`). The box `math::layout` gives, the one
/// the text line holds, is RaTeX's layout box and KaTeX's (0.16.47's
/// struts, measured with `katex.renderToString`); the raster
/// (`ink_height` / `ink_depth`) reaches past it to hold the ink, which
/// paints over the lines around the formula. Until U05z7 the box was the
/// raster's, so these formulas were as tall as their ink in the line.
///
/// `(tex, display, KaTeX's height, depth, the raster's height, depth)`.
#[test]
fn ink_past_katexs_box_is_the_rasters_not_the_lines() {
    let mut bad = Vec::new();
    for &(tex, display, kh, kd, ih, id) in &[
        (r"\smash{x^2}", true, 0.0, 0.0, 0.8641, 0.0),
        (r"\smash{x^2}", false, 0.0, 0.0, 0.8141, 0.0),
        (r"\smash[t]{y}", false, 0.0, 0.1944, 0.4306, 0.1944),
        (r"\smash[b]{x^2}", true, 0.8641, 0.0, 0.8641, 0.0),
        (r"\smash{\rule{0.5em}{2em}}", false, 0.0, 0.0, 2.0, 0.0),
        (
            r"\smash[b]{\rule[-2em]{0.5em}{2em}}",
            true,
            0.0,
            0.0,
            0.0,
            2.0,
        ),
        (r"a\smash{y}", false, 0.4306, 0.0, 0.4306, 0.1944),
        (r"x^{\smash{y}}", true, 0.4306, 0.0, 0.7144, 0.0),
        (
            r"\left( \smash{\frac{a}{b}} \right)",
            true,
            0.75,
            0.25,
            1.1076,
            0.686,
        ),
        (r"\mathop{x}", false, 0.4306, 0.0, 0.4653, 0.0),
        (r"\vcentcolon", true, 0.4306, 0.0, 0.4653, 0.0),
        (r"\coloneqq", false, 0.4306, 0.0, 0.4653, 0.0),
        (r"\Coloneqq", true, 0.4306, 0.0, 0.4653, 0.0),
        (r"\dblcolon", false, 0.4306, 0.0, 0.4653, 0.0),
        (r"x^{\coloneqq}", false, 0.6644, 0.0, 0.6887, 0.0),
        (r"\mathop{\Huge x}", true, 1.0712, 0.0, 1.0712, 0.2856),
        (r"\mathop{\Huge 1}", false, 1.6034, 0.0, 1.6034, 0.5517),
        (r"\cancel{x}", true, 0.4306, 0.0, 0.6306, 0.2),
        (r"\cancel{y}", false, 0.4306, 0.1944, 0.6306, 0.3944),
        (r"\bcancel{x}", false, 0.4306, 0.0, 0.6306, 0.2),
        (r"\xcancel{y}", true, 0.4306, 0.1944, 0.6306, 0.3944),
        // No ink past the box: the raster is the box.
        (r"a \coloneqq b", false, 0.6944, 0.0, 0.6944, 0.0),
        (r"\frac{a}{b}", true, 1.1076, 0.686, 1.1076, 0.686),
    ] {
        let m = math::layout(tex, display).unwrap_or_else(|e| panic!("{tex}: {e}"));
        let off = |a: f64, b: f64| (a - b).abs() > 0.001;
        if off(m.height, kh) || off(m.depth, kd) || off(m.ink_height, ih) || off(m.ink_depth, id) {
            bad.push(format!(
                "  {tex:?} display {display}: box {:.4} / {:.4}, ink {:.4} / {:.4}; \
                 KaTeX {kh} / {kd}, ink {ih} / {id}",
                m.height, m.depth, m.ink_height, m.ink_depth
            ));
        }
        let (w, h, d) = layout_box(tex, display);
        if (m.width, m.height, m.depth) != (w, h, d) {
            bad.push(format!(
                "  {tex:?} display {display}: {m:?}, not the layout box {w} x {h} / {d}"
            ));
        }
    }
    assert!(
        bad.is_empty(),
        "the box and the raster:\n{}",
        bad.join("\n")
    );
    // A zero-width formula keeps its 0 em layout width while the raster
    // holds its ink and `ink_left` records the left overhang shift (U05z7a).
    for (tex, want_left) in [
        (r"\mathllap{x}", 0.5715),
        (r"\mathrlap{x}", 0.0),
        (r"\mathclap{x}", 0.5715 / 2.0),
    ] {
        let m = math::layout(tex, false).expect("lays out");
        assert_eq!(layout_box(tex, false).0, 0.0, "{tex}");
        assert_eq!(m.width, 0.0, "{tex}: {m:?}");
        assert!((m.ink_width - 0.5715).abs() < 0.001, "{tex}: {m:?}");
        assert!((m.ink_left - want_left).abs() < 0.001, "{tex}: {m:?}");
    }
}
