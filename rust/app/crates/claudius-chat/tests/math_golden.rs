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
/// 0.19 (`throwOnError`, `strict: "ignore"`, `trust: false`) throws.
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
/// vendored RaTeX patch (U05i, U05j) every box is within 0.002 em (the
/// largest, the 3x3 `bmatrix`'s depth, as before the patch); 0.005 leaves
/// room for rounding, not for a rule.
const TOLERANCE_EM: f64 = 0.005;

/// Formulas past the tolerance, a known gap each: (tex, display). None
/// since `rust/app/vendor/ratex-layout-0.1.16` follows KaTeX's rules for
/// display limits (no two-rule strut), `\left` / `\right` sizing (no floor
/// at the contents' height, stacks stepping by whole repeat pieces) and
/// accents (no 0.78056 em strut, no macron exception): see the tests below.
const BOX_GAPS: &[(&str, bool)] = &[];

#[test]
fn boxes_match_katex_within_tolerance() {
    let mut bad = Vec::new();
    let mut rows = Vec::new();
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
        if out != BOX_GAPS.contains(&(tex, display)) {
            bad.push(format!(
                "  {tex:?} display {display}: height {:.3} vs KaTeX {kh:.3}, depth {:.3} vs {kd:.3}{}",
                m.height,
                m.depth,
                if out { "" } else { " (a listed gap now within tolerance)" }
            ));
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
/// `katex.renderToString` (0.16.47, the copy rehype-katex renders with; the
/// root's 0.19.0 gives the same), rounded to 1e-4 em as the recorder does.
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
/// never shorter than the ends and steps by a repeat (two for a brace). The
/// paren's tall SVG reaches 0.018 em under its box (ink), hence 0.02.
#[test]
fn make_stacked_delim_steps_by_whole_repeat_pieces() {
    assert_katex_boxes(
        "makeStackedDelim",
        0.02,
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
