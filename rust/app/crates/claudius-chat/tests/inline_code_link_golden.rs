//! Replays `fixtures/inline_code_link_golden.json`, recorded from the real TS
//! by `rust/scripts/inline-code-link-golden.mjs`, through the inline-code
//! file links (U21p11): `tool_text::looks_like_file_path` and
//! `parse_line_suffix` (`lib/client/file-paths.ts`), and `Markdown.tsx`'s
//! `InlineCode` drawn under `FileLinkProvider` through
//! [`InlineLinkBase::link`]; `styles` is the link's classes, which the
//! native chip mirrors (`view::inline_code_view`).

use claudius_chat::inline_code::InlineLinkBase;
use claudius_chat::tool_text::{looks_like_file_path, parse_line_suffix};
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/inline_code_link_golden.json");

fn section(name: &str) -> Vec<Value> {
    let fixture: Value = serde_json::from_str(FIXTURE).expect("the fixture parses");
    fixture["sections"][name]
        .as_array()
        .unwrap_or_else(|| panic!("no section {name}"))
        .clone()
}

fn arg(case: &Value, i: usize) -> &str {
    case["args"][i].as_str().expect("a string arg")
}

/// Runs `f` over every case, collecting the mismatches.
fn replay(name: &str, f: impl Fn(&Value) -> Value) {
    let cases = section(name);
    assert!(!cases.is_empty(), "{name} has cases");
    let bad: Vec<String> = cases
        .iter()
        .filter_map(|case| {
            let got = f(case);
            (got != case["out"])
                .then(|| format!("{}: want {} got {got}", case["args"], case["out"]))
        })
        .collect();
    assert!(
        bad.is_empty(),
        "{name}: {} of {} differ\n{}",
        bad.len(),
        cases.len(),
        bad.join("\n")
    );
}

#[test]
fn looks_like_file_path_matches_the_ts() {
    replay("looksLikeFilePath", |c| {
        json!(looks_like_file_path(arg(c, 0)))
    });
}

#[test]
fn parse_line_suffix_matches_the_ts() {
    replay("parseLineSuffix", |c| {
        let t = parse_line_suffix(arg(c, 0));
        let mut out = json!({ "path": t.path });
        if let Some(line) = t.line {
            out["line"] = json!(line);
        }
        if let Some(col) = t.col {
            out["col"] = json!(col);
        }
        out
    });
}

#[test]
fn inline_code_links_match_the_drawn_ts() {
    replay("inlineCode", |c| {
        let base = InlineLinkBase {
            workspace_id: "ws1".into(),
            cwd: arg(c, 1).to_owned(),
            agent_cwd: c["args"][2].as_str().map(str::to_owned),
        };
        match base.link(arg(c, 0)) {
            Some(l) => json!({ "href": l.href, "title": l.title, "text": l.text }),
            None => Value::Null,
        }
    });
}

#[test]
fn the_link_is_the_code_chip_in_the_accent_underlined_on_hover() {
    let styles = section("styles");
    let class = |i: usize| -> Vec<String> {
        styles[i]["out"]["class"]
            .as_str()
            .unwrap()
            .split(' ')
            .map(str::to_owned)
            .collect()
    };
    let (link, code) = (class(0), class(1));
    assert_eq!(styles[0]["out"]["tag"], "a");
    assert_eq!(styles[1]["out"]["tag"], "code");
    // Same window (no `target`), left to right like the code chip.
    assert_eq!(styles[0]["out"]["target"], Value::Null);
    assert_eq!(styles[0]["out"]["dir"], "ltr");
    // The chip's box and font (`INLINE_CODE_CLASS`), then the accent text
    // and the underline on hover the native chip adds.
    assert_eq!(
        code,
        [
            "rounded",
            "bg-[var(--panel-2)]",
            "px-1",
            "py-0.5",
            "font-mono",
            "text-[0.85em]"
        ]
    );
    assert_eq!(link[..code.len()], code[..]);
    assert_eq!(
        link[code.len()..],
        [
            "text-[var(--accent)]",
            "underline-offset-2",
            "hover:underline"
        ]
    );
}
