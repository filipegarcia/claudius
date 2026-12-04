//! Replays `fixtures/git_u12b_golden.json`, recorded from the real TS by
//! `rust/scripts/git-u12b-golden.mjs`, through the U12b rules: the editor's
//! stripes, line map, "was here before" lines and line count, the context
//! menu's mode label and position, the console's time, the shell quoting,
//! the "does this command change the repo" test and the binary size.

use claudius_git::changes::DiffMode;
use claudius_git::console::{MUTATING_GIT_SUBCOMMANDS, format_time_in, mutates_git};
use claudius_git::editor::{
    LineMap, added_line_numbers, count_lines, format_size, removed_by_new_line,
    removed_line_numbers,
};
use claudius_git::menu::{clamp, mode_label, sh_quote};
use claudius_git::types::js_trim;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/git_u12b_golden.json");

fn s(v: &Value) -> &str {
    v.as_str().expect("a string arg")
}

/// A JS number as JSON writes it (`4000`, not `4000.0`); NaN as `null`.
fn num(n: f64) -> Value {
    if !n.is_finite() {
        Value::Null
    } else if n.fract() == 0.0 && n.abs() < 1e18 {
        json!(n as i64)
    } else {
        json!(n)
    }
}

/// `null` (a NaN arg, after `JSON.stringify`) as NaN.
fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

fn nums(xs: &[f64]) -> Value {
    xs.iter().map(|n| num(*n)).collect()
}

fn mode(v: &Value) -> DiffMode {
    DiffMode::parse(s(v)).expect("a mode")
}

fn replay(section: &str, run: impl Fn(&[Value]) -> Value) -> usize {
    let fixture: Value = serde_json::from_str(FIXTURE).expect("the fixture");
    let cases = fixture["sections"][section]
        .as_array()
        .unwrap_or_else(|| panic!("no section {section}"));
    assert!(!cases.is_empty(), "{section} is empty");
    for (i, case) in cases.iter().enumerate() {
        let args = case["args"].as_array().expect("args");
        let got = run(args);
        assert_eq!(got, case["out"], "{section}[{i}] {args:?}");
    }
    cases.len()
}

#[test]
fn the_editors_stripes_match_the_ts() {
    // FileEditor.tsx:94 addedLineNumbers, :142 removedLineNumbers.
    replay("addedLineNumbers", |a| nums(&added_line_numbers(s(&a[0]))));
    replay("removedLineNumbers", |a| {
        nums(&removed_line_numbers(s(&a[0])))
    });
}

#[test]
fn the_was_here_before_lines_match_the_ts() {
    // FileEditor.tsx:274 removedByNewLine, the shared-array quirk included.
    replay("removedByNewLine", |a| {
        removed_by_new_line(s(&a[0]))
            .into_iter()
            .map(|(n, removed)| json!([num(n), removed]))
            .collect()
    });
}

#[test]
fn the_split_line_map_matches_the_ts() {
    // FileEditor.tsx:196 buildLineMap.
    replay("buildLineMap", |a| {
        let m = LineMap::new(s(&a[0]), f(&a[1]), f(&a[2]));
        a[3].as_array()
            .expect("probes")
            .iter()
            .map(|l| {
                let l = f(l);
                json!([num(m.old_to_new(l)), num(m.new_to_old(l))])
            })
            .collect()
    });
}

#[test]
fn the_line_count_matches_the_ts() {
    // FileEditor.tsx:1128 countLines.
    replay("countLines", |a| num(count_lines(s(&a[0]))));
}

#[test]
fn the_menus_label_and_position_match_the_ts() {
    // ChangeContextMenu.tsx:606 modeLabel, :610 clamp (node's 1024 x 768).
    replay("modeLabel", |a| json!(mode_label(mode(&a[0]))));
    replay("clamp", |a| {
        let (left, top) = clamp(f(&a[0]), f(&a[1]), f(&a[2]), f(&a[3]), 1024., 768.);
        json!({ "left": num(left), "top": num(top) })
    });
}

#[test]
fn the_consoles_time_matches_the_ts() {
    // GitConsole.tsx:63 formatTime, recorded with TZ=UTC.
    replay("formatTime", |a| {
        json!(format_time_in(f(&a[0]), &chrono::Utc))
    });
}

#[test]
fn the_shell_quoting_and_the_refresh_test_match_the_ts() {
    // page.tsx:105 shQuote, :966 the `git <subcommand>` test, :52 the set.
    replay("shQuote", |a| json!(sh_quote(s(&a[0]))));
    replay("mutatesGit", |a| {
        let trimmed = js_trim(s(&a[0]));
        json!({ "trimmed": trimmed, "mutatesGit": mutates_git(trimmed) })
    });
    replay("mutatingSet", |_| json!(MUTATING_GIT_SUBCOMMANDS));
}

#[test]
fn the_binary_size_matches_the_ts() {
    // BinaryFilePlaceholder.tsx:5 formatSize.
    replay("formatSize", |a| json!(format_size(f(&a[0]))));
}
