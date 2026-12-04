//! Replays `fixtures/markdown_prepass_golden.json`, recorded from the real TS
//! by `rust/scripts/markdown-prepass-golden.mjs`, through the markdown
//! pre-passes (`claudius_chat::prepass`).

use claudius_chat::prepass::{
    MAX_MARKDOWN_NESTING, is_markdown_too_deep, keep_literal_asterisks, markdown_nesting_depth,
    preserve_lone_backslashes, split_compact_summary_tools,
};
use serde_json::Value;

const FIXTURE: &str = include_str!("fixtures/markdown_prepass_golden.json");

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

/// Runs `f` over a `{ in, out }` section and fails with every mismatch.
fn strings(name: &str, f: impl Fn(&str) -> String) {
    let mut bad = Vec::new();
    let cases = section(name);
    for case in &cases {
        let input = s(&case["in"]);
        let got = f(input);
        if got != s(&case["out"]) {
            bad.push(format!(
                "  in:   {input:?}\n  want: {:?}\n  got:  {got:?}",
                s(&case["out"])
            ));
        }
    }
    assert!(
        bad.is_empty(),
        "{name}: {} of {} cases differ:\n{}",
        bad.len(),
        cases.len(),
        bad.join("\n")
    );
}

#[test]
fn keep_literal_asterisks_matches_the_ts() {
    strings("keepLiteralAsterisks", keep_literal_asterisks);
}

#[test]
fn preserve_lone_backslashes_matches_the_ts() {
    strings("preserveLoneBackslashes", preserve_lone_backslashes);
}

#[test]
fn the_user_prompt_order_matches_the_ts() {
    strings("userPrompt", |t| {
        preserve_lone_backslashes(&keep_literal_asterisks(t))
    });
}

#[test]
fn markdown_nesting_matches_the_ts() {
    let mut bad = Vec::new();
    let cases = section("markdownNesting");
    for case in &cases {
        let input = s(&case["in"]);
        let want = (
            case["depth"].as_u64().expect("a depth") as usize,
            case["depth64"].as_u64().expect("a depth") as usize,
            case["tooDeep"].as_bool().expect("a bool"),
        );
        let got = (
            markdown_nesting_depth(input, usize::MAX),
            markdown_nesting_depth(input, MAX_MARKDOWN_NESTING),
            is_markdown_too_deep(input),
        );
        if got != want {
            let head: String = input.chars().take(120).collect();
            bad.push(format!("  in: {head:?}…\n  want {want:?}, got {got:?}"));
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
fn split_compact_summary_tools_matches_the_ts() {
    let mut bad = Vec::new();
    let cases = section("splitCompactSummaryTools");
    for case in &cases {
        let input = s(&case["in"]);
        let want_tools: Vec<&str> = case["tools"]
            .as_array()
            .expect("a list")
            .iter()
            .map(s)
            .collect();
        let got = split_compact_summary_tools(input);
        if got.tools != want_tools || got.body != s(&case["body"]) {
            bad.push(format!(
                "  in: {input:?}\n  want {want_tools:?} {:?}\n  got  {:?} {:?}",
                s(&case["body"]),
                got.tools,
                got.body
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
