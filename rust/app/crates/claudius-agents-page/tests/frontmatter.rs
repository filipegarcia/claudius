//! `lib/client/agent-frontmatter.ts` ported: the TS unit tests
//! (tests/unit/agent-frontmatter-isolation.test.ts) one by one, then a
//! corpus of edge cases (line terminators, CRLF, a lone `\r`, the closing
//! `---` mid-line, U+2028, JS whitespace vs NEL, a BOM, non-ASCII) whose
//! answers were taken from the real TS: each row is `[raw,
//! hasIsolationWorktree(raw), setIsolationWorktree(raw, true),
//! setIsolationWorktree(raw, false)]` as node 22 printed them
//! (`--experimental-transform-types`, 2026-12-06).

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

#[test]
fn every_row_answers_as_the_ts_does() {
    for (raw, has, on, off) in ROWS {
        assert_eq!(has_isolation_worktree(raw), *has, "has {raw:?}");
        assert_eq!(set_isolation_worktree(raw, true), *on, "on {raw:?}");
        assert_eq!(set_isolation_worktree(raw, false), *off, "off {raw:?}");
    }
}

const ROWS: &[(&str, bool, &str, &str)] = &[
    (
        "---\nname: a\nisolation: worktree\n---\nBody\n",
        true,
        "---\nname: a\nisolation: worktree\n---\nBody\n",
        "---\nname: a\n---\nBody\n",
    ),
    (
        "---\nname: a\n---\nBody\n",
        false,
        "---\nname: a\nisolation: worktree\n---\nBody\n",
        "---\nname: a\n---\nBody\n",
    ),
    (
        "no frontmatter here\n",
        false,
        "---\nisolation: worktree\n---\nno frontmatter here\n",
        "no frontmatter here\n",
    ),
    (
        "---\n# isolation: worktree\n---\n",
        false,
        "---\n# isolation: worktree\nisolation: worktree\n---\n",
        "---\n# isolation: worktree\n---\n",
    ),
    (
        "---\nisolation: none\n---\n",
        false,
        "---\nisolation: worktree\n---\n",
        "---\n\n---\n",
    ),
    (
        "---\nisolation:worktree\n---\n",
        true,
        "---\nisolation: worktree\n---\n",
        "---\n\n---\n",
    ),
    (
        "---\nisolation:   worktree   \n---\n",
        true,
        "---\nisolation: worktree\n---\n",
        "---\n\n---\n",
    ),
    (
        "---\nisolation: worktree # comment\n---\n",
        false,
        "---\nisolation: worktree\n---\n",
        "---\n\n---\n",
    ),
    (
        "---\nisolation:\n  worktree\n---\n",
        true,
        "---\nisolation: worktree\n  worktree\n---\n",
        "---\n  worktree\n---\n",
    ),
    (
        "---\r\nname: a\r\nisolation: worktree\r\n---\r\nB\r\n",
        true,
        "---\r\nname: a\r\nisolation: worktree\r\n---\r\nB\r\n",
        "---\r\nname: a\r\n---\r\nB\r\n",
    ),
    (
        "---\nname: a\n----\nrest",
        false,
        "---\nname: a\nisolation: worktree\n---\n-\nrest",
        "---\nname: a\n----\nrest",
    ),
    (
        "---\n---\n",
        false,
        "---\nisolation: worktree\n---\n---\n---\n",
        "---\n---\n",
    ),
    (
        "---\n\n---\nbody",
        false,
        "---\nisolation: worktree\n---\nbody",
        "---\n\n---\nbody",
    ),
    (
        "---\nisolation: worktree",
        false,
        "---\nisolation: worktree\n---\n---\nisolation: worktree",
        "---\nisolation: worktree",
    ),
    (
        "\u{feff}---\nisolation: worktree\n---\n",
        false,
        "---\nisolation: worktree\n---\n\u{feff}---\nisolation: worktree\n---\n",
        "\u{feff}---\nisolation: worktree\n---\n",
    ),
    (
        "---\nname: a\n---",
        false,
        "---\nname: a\nisolation: worktree\n---\n",
        "---\nname: a\n---",
    ),
    (
        "---\nname: a\n---\rX",
        false,
        "---\nname: a\nisolation: worktree\n---\nX",
        "---\nname: a\n---\rX",
    ),
    (
        "---\nname: a\u{2028}isolation: worktree\n---\n",
        true,
        "---\nname: a\u{2028}isolation: worktree\n---\n",
        "---\nname: a\u{2028}\n---\n",
    ),
    (
        "---\nname: a\risolation: worktree\n---\n",
        true,
        "---\nname: a\risolation: worktree\n---\n",
        "---\nname: a\r\n---\n",
    ),
    (
        "---\nisolation: worktree\u{a0}\n---\n",
        true,
        "---\nisolation: worktree\n---\n",
        "---\n\n---\n",
    ),
    (
        "---\nisolation: worktree\u{85}\n---\n",
        false,
        "---\nisolation: worktree\n---\n",
        "---\n\n---\n",
    ),
    (
        "---\nisolation: worktree\u{feff}\n---\n",
        true,
        "---\nisolation: worktree\n---\n",
        "---\n\n---\n",
    ),
    (
        "---\nisolation: worktreeX\n---\n",
        false,
        "---\nisolation: worktree\n---\n",
        "---\n\n---\n",
    ),
    (
        "---\nisolation: none\nname: a\n---\nB\n",
        false,
        "---\nisolation: worktree\nname: a\n---\nB\n",
        "---\nname: a\n---\nB\n",
    ),
    (
        "---\nname: a\nisolation: worktree\n---\nB\n",
        true,
        "---\nname: a\nisolation: worktree\n---\nB\n",
        "---\nname: a\n---\nB\n",
    ),
    (
        "---\nisolation: worktree\n---\nB\n",
        true,
        "---\nisolation: worktree\n---\nB\n",
        "---\n\n---\nB\n",
    ),
    (
        "---\nisolation: a\nisolation: b\n---\nB\n",
        false,
        "---\nisolation: worktree\nisolation: b\n---\nB\n",
        "---\nisolation: b\n---\nB\n",
    ),
    (
        "---\r\nisolation: x\r\nname: a\r\n---\r\nB",
        false,
        "---\r\nisolation: worktree\r\nname: a\r\n---\r\nB",
        "---\r\nname: a\r\n---\r\nB",
    ),
    (
        "---\nname: a\r\nmodel: b\n---\nB",
        false,
        "---\r\nname: a\r\nmodel: b\r\nisolation: worktree\r\n---\r\nB",
        "---\nname: a\r\nmodel: b\n---\nB",
    ),
    (
        "body\r\nmore",
        false,
        "---\r\nisolation: worktree\r\n---\r\nbody\r\nmore",
        "body\r\nmore",
    ),
    ("", false, "---\nisolation: worktree\n---\n", ""),
    (
        "---\nkey: v\n---\n---\nsecond\n---\n",
        false,
        "---\nkey: v\nisolation: worktree\n---\n---\nsecond\n---\n",
        "---\nkey: v\n---\n---\nsecond\n---\n",
    ),
    (
        "---\n  isolation: worktree\n---\n",
        false,
        "---\n  isolation: worktree\nisolation: worktree\n---\n",
        "---\n  isolation: worktree\n---\n",
    ),
    (
        "---\nname: a\n---\nisolation: worktree\n",
        false,
        "---\nname: a\nisolation: worktree\n---\nisolation: worktree\n",
        "---\nname: a\n---\nisolation: worktree\n",
    ),
    (
        "---\nisolation: worktree\r\n---\n",
        true,
        "---\r\nisolation: worktree\r\n---\r\n",
        "---\r\n\r\n---\r\n",
    ),
    (
        "---\nname: a\nisolation: worktree\r---\nB",
        false,
        "---\nisolation: worktree\n---\n---\nname: a\nisolation: worktree\r---\nB",
        "---\nname: a\nisolation: worktree\r---\nB",
    ),
    (
        "---\nisolation:\u{2028}worktree\n---\n",
        true,
        "---\nisolation: worktree\u{2028}worktree\n---\n",
        "---\n\u{2028}worktree\n---\n",
    ),
    (
        "---\nisolation: worktree\n\n---\nB",
        true,
        "---\nisolation: worktree\n\n---\nB",
        "---\n\n---\nB",
    ),
    (
        "---\nname: a\nisolation: x\r\rmore: y\n---\nB",
        false,
        "---\nname: a\nisolation: worktree\r\rmore: y\n---\nB",
        "---\nname: a\n\r\rmore: y\n---\nB",
    ),
    (
        "---\nisolation: x\u{2028}tail\n---\nB",
        false,
        "---\nisolation: worktree\u{2028}tail\n---\nB",
        "---\n\u{2028}tail\n---\nB",
    ),
    (
        "--\nname: a\n---\n",
        false,
        "---\nisolation: worktree\n---\n--\nname: a\n---\n",
        "--\nname: a\n---\n",
    ),
    (
        "---\r\rname: a\n---\n",
        false,
        "---\nisolation: worktree\n---\n---\r\rname: a\n---\n",
        "---\r\rname: a\n---\n",
    ),
    (
        "---\nname: \u{e9}t\u{e9} \u{1f600}\nisolation: worktree\n---\n\u{fc}ber\n",
        true,
        "---\nname: \u{e9}t\u{e9} \u{1f600}\nisolation: worktree\n---\n\u{fc}ber\n",
        "---\nname: \u{e9}t\u{e9} \u{1f600}\n---\n\u{fc}ber\n",
    ),
    (
        "---\nname: a\n---\n\n",
        false,
        "---\nname: a\nisolation: worktree\n---\n\n",
        "---\nname: a\n---\n\n",
    ),
    (
        "---\nname: a\n---\r\n\r\nB",
        false,
        "---\r\nname: a\r\nisolation: worktree\r\n---\r\n\r\nB",
        "---\nname: a\n---\r\n\r\nB",
    ),
    (
        "---\nname: my-agent\nmodel: x\n# isolation: worktree         # run the agent\n---\n\nYou are a focused subagent.\n",
        false,
        "---\nname: my-agent\nmodel: x\n# isolation: worktree         # run the agent\nisolation: worktree\n---\n\nYou are a focused subagent.\n",
        "---\nname: my-agent\nmodel: x\n# isolation: worktree         # run the agent\n---\n\nYou are a focused subagent.\n",
    ),
];
