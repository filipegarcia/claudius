//! `lib/client/agent-frontmatter.ts` ported: the TS unit tests
//! (tests/unit/agent-frontmatter-isolation.test.ts) one by one, then a
//! corpus of edge cases (line terminators, CRLF, a lone `\r`, the closing
//! `---` mid-line, U+2028, JS whitespace vs NEL, a BOM, non-ASCII) replayed
//! from `tests/fixtures/agent_frontmatter.json`: each row is `{raw, has, on,
//! off}`, `hasIsolationWorktree(raw)`, `setIsolationWorktree(raw, true)` and
//! `setIsolationWorktree(raw, false)` as the real TS answers them under node
//! 22 (`rust/scripts/agent-frontmatter-golden.mjs` records it).

use claudius_agents_page::frontmatter::{
    has_isolation_worktree, isolation_line, isolation_worktree_line, set_isolation_worktree,
};
use claudius_agents_page::types::TEMPLATE;

// ---- agent-frontmatter-isolation.test.ts --------------------------------------

#[test]
fn has_isolation_worktree_detects_the_flag_and_ignores_absent_body_only_files() {
    assert!(has_isolation_worktree(
        "---\nname: a\nisolation: worktree\n---\nBody\n"
    ));
    assert!(!has_isolation_worktree("---\nname: a\n---\nBody\n"));
    assert!(!has_isolation_worktree("no frontmatter here\n"));
    // A commented-out template line must NOT count as enabled.
    assert!(!has_isolation_worktree("---\n# isolation: worktree\n---\n"));
    // A different isolation value is not "worktree".
    assert!(!has_isolation_worktree("---\nisolation: none\n---\n"));
}

#[test]
fn set_on_appends_the_flag_and_preserves_existing_keys() {
    let raw = "---\nname: a\nmodel: claude-opus-4-7\n---\nBody.\n";
    let out = set_isolation_worktree(raw, true);
    assert!(has_isolation_worktree(&out));
    assert_eq!(
        out,
        "---\nname: a\nmodel: claude-opus-4-7\nisolation: worktree\n---\nBody.\n"
    );
}

#[test]
fn turning_it_off_removes_only_the_isolation_line_and_leaves_a_clean_block() {
    let raw = "---\nname: a\nisolation: worktree\nmodel: x\n---\nBody.\n";
    let out = set_isolation_worktree(raw, false);
    assert_eq!(out, "---\nname: a\nmodel: x\n---\nBody.\n");
    assert!(!has_isolation_worktree(&out));
}

#[test]
fn toggling_on_and_off_round_trips_back_to_the_original_text() {
    let raw = "---\nname: a\nmodel: x\n---\nBody.\n";
    assert_eq!(
        set_isolation_worktree(&set_isolation_worktree(raw, true), false),
        raw
    );
}

#[test]
fn set_is_idempotent_and_replaces_a_stale_isolation_value_in_place() {
    let on_twice = set_isolation_worktree(
        &set_isolation_worktree("---\nname: a\n---\nB\n", true),
        true,
    );
    assert_eq!(on_twice, "---\nname: a\nisolation: worktree\n---\nB\n");
    let replaced = set_isolation_worktree("---\nisolation: none\nname: a\n---\nB\n", true);
    assert_eq!(replaced, "---\nisolation: worktree\nname: a\n---\nB\n");
}

#[test]
fn a_body_only_file_gains_a_block_when_enabled_and_is_a_no_op_when_disabled() {
    let body = "Just a prompt.\n";
    assert_eq!(set_isolation_worktree(body, false), body);
    let out = set_isolation_worktree(body, true);
    assert_eq!(out, "---\nisolation: worktree\n---\nJust a prompt.\n");
    assert!(has_isolation_worktree(&out));
}

#[test]
fn preserves_crlf_line_endings() {
    let raw = "---\r\nname: a\r\n---\r\nBody.\r\n";
    let out = set_isolation_worktree(raw, true);
    assert_eq!(
        out,
        "---\r\nname: a\r\nisolation: worktree\r\n---\r\nBody.\r\n"
    );
    assert!(has_isolation_worktree(&out));
}

// ---- the template -------------------------------------------------------------

#[test]
fn the_template_starts_unisolated_and_its_commented_line_survives_the_toggle() {
    assert!(!has_isolation_worktree(TEMPLATE));
    let on = set_isolation_worktree(TEMPLATE, true);
    assert!(has_isolation_worktree(&on));
    // Appended before the closing `---`; the comment stays as it was.
    assert!(on.contains("#     args: [./server.js]\nisolation: worktree\n---\n\nYou are"));
    assert!(on.contains("# isolation: worktree         # run the agent"));
    assert_eq!(set_isolation_worktree(&on, false), TEMPLATE);
}

// ---- the regexes alone --------------------------------------------------------

#[test]
fn the_flag_regex_crosses_lines_and_stops_at_a_non_space() {
    assert!(isolation_worktree_line("isolation: worktree"));
    assert!(isolation_worktree_line("a\nisolation:\n\n worktree \n b"));
    assert!(isolation_worktree_line("isolation: worktree \t\u{2028}x"));
    assert!(!isolation_worktree_line("isolation: worktree x"));
    assert!(!isolation_worktree_line(" isolation: worktree"));
    assert!(!isolation_worktree_line("isolation: worktrees"));
    // NEL isn't JS whitespace; a BOM is.
    assert!(!isolation_worktree_line("isolation: worktree\u{85}"));
    assert!(isolation_worktree_line(
        "isolation:\u{feff}worktree\u{feff}"
    ));
}

#[test]
fn the_line_regex_ends_before_any_line_terminator() {
    assert_eq!(isolation_line("isolation: x"), Some(0..12));
    assert_eq!(isolation_line("a\nisolation: x\r\nb"), Some(2..14));
    assert_eq!(isolation_line("a\u{2029}isolation:\u{2028}"), Some(4..14));
    assert_eq!(isolation_line("a: isolation: x"), None);
}

// ---- the TS's answers ---------------------------------------------------------

/// `tests/fixtures/agent_frontmatter.json`, recorded from the real TS by
/// `rust/scripts/agent-frontmatter-golden.mjs`.
fn rows() -> Vec<(String, bool, String, String)> {
    let rows: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("fixtures/agent_frontmatter.json"))
            .expect("fixture parses");
    let text = |row: &serde_json::Value, key: &str| -> String {
        row[key]
            .as_str()
            .unwrap_or_else(|| panic!("{key} is a string in {row}"))
            .to_owned()
    };
    rows.iter()
        .map(|row| {
            let has = row["has"]
                .as_bool()
                .unwrap_or_else(|| panic!("has is a bool in {row}"));
            (text(row, "raw"), has, text(row, "on"), text(row, "off"))
        })
        .collect()
}

#[test]
fn the_fixture_holds_the_whole_corpus() {
    let rows = rows();
    assert_eq!(rows.len(), 46);
    // Both answers of the flag appear, and the toggle changes some rows.
    assert!(rows.iter().any(|r| r.1) && rows.iter().any(|r| !r.1));
    assert!(rows.iter().any(|r| r.2 != r.0) && rows.iter().any(|r| r.3 != r.0));
}

#[test]
fn every_row_answers_as_the_ts_does() {
    for (raw, has, on, off) in rows() {
        assert_eq!(has_isolation_worktree(&raw), has, "has {raw:?}");
        assert_eq!(set_isolation_worktree(&raw, true), on, "on {raw:?}");
        assert_eq!(set_isolation_worktree(&raw, false), off, "off {raw:?}");
    }
}
