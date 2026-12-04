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

/// How far RaTeX's height and depth may be from KaTeX's, in em.
const TOLERANCE_EM: f64 = 0.05;

/// Formulas past the tolerance, a known gap each: (tex, display).
///
/// - Operators with limits in display style (`\sum`, `\prod`, `\lim`) are
///   0.08 em taller and deeper: RaTeX 0.1.16's `layout_op_limits_inner`
///   adds a `2 * default_rule_thickness` "DOM strut" above and below that
///   KaTeX 0.19's struts don't have. With it removed (tried on a patched
///   copy), these and the display `\left( \sum … \right)` cases are within
///   tolerance: the `\left(` picks a delimiter 0.55 em too deep only
///   because its contents are 0.08 em too deep.
/// - Inline `\left( \sum … \right)^2`: the delimiter is 0.05 em taller.
/// - `\hat`… `\dot`: one accent sits 0.067 em higher.
const BOX_GAPS: &[(&str, bool)] = &[
    (r"\left( \sum_{i=1}^n a_i b_i \right)^2", true),
    (r"\left( \sum_{i=1}^n a_i b_i \right)^2", false),
    (
        r"\left( \sum_{i=1}^n a_i^2 \right)\left( \sum_{i=1}^n b_i^2 \right)",
        true,
    ),
    (r"\hat{x} + \bar{y} + \vec{v} + \tilde{n} + \dot{a}", true),
    (r"\hat{x} + \bar{y} + \vec{v} + \tilde{n} + \dot{a}", false),
    (r"\sum_{k=1}^{n} k^2", true),
    (r"\prod_{i=1}^{n} x_i", true),
    (r"\lim_{x \to 0} \frac{\sin x}{x}", true),
];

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
