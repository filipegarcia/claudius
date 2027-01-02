//! U47a Git page parity tests:
//! - Hunk-aware unified-diff parsing keeping blank lines (`diff.suppressBlankEmpty`)
//!   and `++`/`--` content lines (`27a832bd`).
//! - Large-diff paging with row count, warning before "Show all", and
//!   preserved paged-in state across same-file refreshes (`f0dd86a2`, `5b8a6057`).
//! - Branch-behind-base and PR-new-commits chips, refreshed explicitly and
//!   every minute while visible (`01155ad0`, `943dad22`).

use claudius_git::changes::{DiffMode, DiffSelection};
use claudius_git::diff::{
    DIFF_ROW_PAGE, DIFF_SHOW_ALL_WARN_THRESHOLD, Line, combined_hunk_header, format_row_count,
    hunk_header, page_diff_rows, parse_unified_diff,
};
use claudius_git::editor::{
    LineMap, added_line_numbers, removed_by_new_line, removed_line_numbers,
};
use claudius_git::page::{GitPage, Out, PR_STATUS_REPOLL_MS, Reply, Req, Scope};
use claudius_git::pr_badge::{base_divergence_chip, base_divergence_label};
use claudius_git::types::{
    BaseDivergence, DiffPayload, GitFileChange, GitStatusPayload, PrBadge, PrStatusPayload,
};

fn scope() -> Scope {
    Scope {
        id: "wks_u47a".into(),
        name: "claudius".into(),
        root_path: "/Users/demo/src/claudius".into(),
        commit_prefix: None,
    }
}

fn status(branch: &str, ahead: f64, behind: f64, files: Vec<GitFileChange>) -> GitStatusPayload {
    GitStatusPayload {
        is_repo: true,
        repo_root: Some("/Users/demo/src/claudius".into()),
        branch: Some(branch.into()),
        head: Some("abc1234".into()),
        ahead: Some(ahead),
        behind: Some(behind),
        operation: None,
        more: Default::default(),
        files,
    }
}

fn ticket(outs: &[Out], pred: impl Fn(&Req) -> bool) -> u64 {
    outs.iter()
        .find_map(|o| match o {
            Out::Send(t, r) if pred(r) => Some(*t),
            _ => None,
        })
        .expect("expected matching request")
}

fn reqs(outs: &[Out]) -> Vec<Req> {
    outs.iter()
        .filter_map(|o| match o {
            Out::Send(_, r) => Some(r.clone()),
            _ => None,
        })
        .collect()
}

fn pr_timer(outs: &[Out]) -> Option<(u64, f64)> {
    outs.iter().find_map(|o| match o {
        Out::ArmPr { timer, ms } => Some((*timer, *ms)),
        _ => None,
    })
}

// ---- 1. Hunk-aware unified-diff parsing (27a832bd) -------------------------

/// The added and removed lines the viewer draws: `git diff --numstat`'s
/// counts for a text diff (`countDiffLines`).
fn count_diff_lines(diff: &str) -> (usize, usize) {
    let rows = parse_unified_diff(diff);
    let count = |is: fn(&Line) -> bool| rows.iter().filter(|r| is(r)).count();
    (
        count(|r| matches!(r, Line::Add { .. })),
        count(|r| matches!(r, Line::Del { .. })),
    )
}

#[test]
fn hunk_aware_parser_keeps_blank_context_lines_and_line_numbers() {
    // Under git's `diff.suppressBlankEmpty = true`, blank context lines are
    // emitted as `""` instead of `" "`.
    let diff = concat!(
        "diff --git a/a.rs b/a.rs\n",
        "--- a/a.rs\n",
        "+++ b/a.rs\n",
        "@@ -10,4 +10,5 @@\n",
        " line10\n",
        "\n",
        "+inserted\n",
        "\n",
        " line13\n",
    );
    let rows = parse_unified_diff(diff);
    assert_eq!(
        rows,
        vec![
            Line::Meta {
                text: "diff --git a/a.rs b/a.rs".into()
            },
            Line::Meta {
                text: "--- a/a.rs".into()
            },
            Line::Meta {
                text: "+++ b/a.rs".into()
            },
            Line::Hunk {
                text: "@@ -10,4 +10,5 @@".into()
            },
            Line::Ctx {
                text: "line10".into(),
                ln: 10.,
                rn: 10.
            },
            Line::Ctx {
                text: "".into(),
                ln: 11.,
                rn: 11.
            },
            Line::Add {
                text: "inserted".into(),
                n: 12.
            },
            Line::Ctx {
                text: "".into(),
                ln: 12.,
                rn: 13.
            },
            Line::Ctx {
                text: "line13".into(),
                ln: 13.,
                rn: 14.
            },
        ]
    );
    assert_eq!(count_diff_lines(diff), (1, 0));
    assert_eq!(added_line_numbers(diff), vec![12.]);
    let map = LineMap::new(diff, 20., 21.);
    assert_eq!(map.old_to_new(11.), 11.);
    assert_eq!(map.old_to_new(12.), 13.);
    assert_eq!(map.old_to_new(13.), 14.);
}

#[test]
fn hunk_aware_parser_keeps_plus_plus_and_minus_minus_content_lines() {
    let diff = concat!(
        "diff --git a/q.sql b/q.sql\n",
        "--- a/q.sql\n",
        "+++ b/q.sql\n",
        "@@ -1,3 +1,3 @@\n",
        "--- old sql comment\n",
        "+++ ++x\n",
        " SELECT 1;\n",
        "--- another\n",
        "+++ another\n",
    );
    let rows = parse_unified_diff(diff);
    let content: Vec<&Line> = rows
        .iter()
        .filter(|r| matches!(r, Line::Add { .. } | Line::Del { .. } | Line::Ctx { .. }))
        .collect();
    assert_eq!(
        content,
        vec![
            &Line::Del {
                text: "-- old sql comment".into(),
                n: 1.
            },
            &Line::Add {
                text: "++ ++x".into(),
                n: 1.
            },
            &Line::Ctx {
                text: "SELECT 1;".into(),
                ln: 2.,
                rn: 2.
            },
            &Line::Del {
                text: "-- another".into(),
                n: 3.
            },
            &Line::Add {
                text: "++ another".into(),
                n: 3.
            },
        ]
    );
    assert_eq!(count_diff_lines(diff), (2, 2));
    assert_eq!(added_line_numbers(diff), vec![1., 3.]);
    assert_eq!(removed_line_numbers(diff), vec![1., 3.]);
    assert_eq!(
        removed_by_new_line(diff),
        vec![
            (1., vec!["-- old sql comment".into()]),
            (3., vec!["-- another".into()]),
        ]
    );
}

#[test]
fn hunk_aware_parser_handles_no_newline_marker_missing_counts_and_combined_hunks() {
    assert_eq!(hunk_header("@@ -1 +1 @@"), Some((1., 1., 1., 1.)));
    assert_eq!(hunk_header("@@ -0,0 +1,2 @@"), Some((0., 0., 1., 2.)));
    assert_eq!(hunk_header("@@@ -1,2 -1,2 +1,3 @@@"), None);

    let no_nl =
        "@@ -1 +1 @@\n-old\n\\ No newline at end of file\n+new\n\\ No newline at end of file\n";
    let rows = parse_unified_diff(no_nl);
    assert_eq!(
        rows,
        vec![
            Line::Hunk {
                text: "@@ -1 +1 @@".into()
            },
            Line::Del {
                text: "old".into(),
                n: 1.
            },
            Line::Meta {
                text: "\\ No newline at end of file".into()
            },
            Line::Add {
                text: "new".into(),
                n: 1.
            },
            Line::Meta {
                text: "\\ No newline at end of file".into()
            },
        ]
    );
    assert_eq!(
        removed_by_new_line(no_nl),
        vec![(1., vec!["old".into()])],
        "meta marker does not flush the replacement clump"
    );

    // Blank context line under suppressBlankEmpty DOES flush the clump.
    let two_clumps = "@@ -1,3 +1,3 @@\n-a\n+b\n\n-c\n+d\n";
    assert_eq!(
        removed_by_new_line(two_clumps),
        vec![(1., vec!["a".into()]), (3., vec!["c".into()])]
    );

    // Combined diff (diff --cc) opens a combined hunk with N-1 prefix columns
    // (3a1cb9bd, R14z10).
    let combined = "@@@ -0,0 -0,0 +1,1 @@@\n++both\n";
    let rows = parse_unified_diff(combined);
    assert_eq!(
        rows,
        vec![
            Line::Hunk {
                text: "@@@ -0,0 -0,0 +1,1 @@@".into()
            },
            Line::Add {
                text: "both".into(),
                n: 1.
            },
        ]
    );
}

// ---- 1b. Combined (`diff --cc`) hunks & CC 2.1.335 full spec (3a1cb9bd) ----

#[test]
fn combined_diff_unmerged_conflict_parses_against_first_parent_and_result() {
    // Real `git diff-files -p` output for an unmerged path (both sides edited line 2).
    let cc = concat!(
        "diff --cc f\n",
        "index af70335,f794161..0000000\n",
        "--- a/f\n",
        "+++ b/f\n",
        "@@@ -1,3 -1,3 +1,7 @@@\n",
        "  a\n",
        "++<<<<<<< HEAD\n",
        " +MAIN\n",
        "++=======\n",
        "+ SIDE\n",
        "++>>>>>>> side\n",
        "  c\n",
    );
    let rows = parse_unified_diff(cc);
    let added_lines: Vec<f64> = rows
        .iter()
        .filter_map(|r| match r {
            Line::Add { n, .. } => Some(*n),
            _ => None,
        })
        .collect();
    assert_eq!(added_lines, vec![2., 3., 4., 5., 6.]);
    assert!(
        rows.iter()
            .any(|r| matches!(r, Line::Add { text, n } if text == "MAIN" && *n == 3.))
    );
    assert_eq!(
        rows.last(),
        Some(&Line::Ctx {
            text: "c".into(),
            ln: 3.,
            rn: 7.,
        })
    );
    assert_eq!(count_diff_lines(cc), (5, 0));

    // Editor helpers parse through `parse_unified_diff`.
    assert_eq!(added_line_numbers(cc), vec![2., 3., 4., 5., 6.]);
    assert!(removed_line_numbers(cc).is_empty());
    assert!(removed_by_new_line(cc).is_empty());
    let map = LineMap::new(cc, 3., 7.);
    assert_eq!(map.old_to_new(1.), 1.);
    assert_eq!(map.old_to_new(3.), 7.);
    assert_eq!(map.new_to_old(7.), 3.);
}

#[test]
fn combined_diff_lines_dropped_from_parents_become_del_rows() {
    let cc = concat!(
        "diff --cc f.txt\n",
        "index 1,2..3\n",
        "--- a/f.txt\n",
        "+++ b/f.txt\n",
        "@@@ -1,1 -1,1 +1,1 @@@\n",
        "- ours\n",
        " -theirs\n",
        "++merged\n",
    );
    let rows = parse_unified_diff(cc);
    let kinds: Vec<&str> = rows.iter().map(Line::kind).collect();
    assert_eq!(
        kinds,
        vec!["meta", "meta", "meta", "meta", "hunk", "del", "del", "add"]
    );
    assert_eq!(
        rows[5],
        Line::Del {
            text: "ours".into(),
            n: 1.,
        }
    );
    assert_eq!(
        rows[6],
        Line::Del {
            text: "theirs".into(),
            n: 2.,
        }
    );
    assert_eq!(
        rows[7],
        Line::Add {
            text: "merged".into(),
            n: 1.,
        }
    );
    assert_eq!(count_diff_lines(cc), (1, 2));

    // Editor helpers on combined del + add clump.
    assert_eq!(added_line_numbers(cc), vec![1.]);
    assert_eq!(removed_line_numbers(cc), vec![1., 2.]);
    assert_eq!(
        removed_by_new_line(cc),
        vec![(1., vec!["ours".into(), "theirs".into()])]
    );
}

#[test]
fn combined_diff_edge_cases_octopus_blank_no_newline_and_plain_followup() {
    // Header parsing: 3+ `@` signs, omitted counts, trailing context, mismatched closing `@`s.
    assert_eq!(
        combined_hunk_header("@@@ -1,3 -1,3 +1,7 @@@"),
        Some((2, 1., 3., 1., 7.))
    );
    assert_eq!(
        combined_hunk_header("@@@@ -1,2 -3,4 -5,6 +7,8 @@@@ fn()"),
        Some((3, 1., 2., 7., 8.))
    );
    assert_eq!(
        combined_hunk_header("@@@ -1 -2 +3 @@@"),
        Some((2, 1., 1., 3., 1.))
    );
    assert_eq!(combined_hunk_header("@@@ -1,1 -1,1 +1,1 @@"), None);
    assert_eq!(combined_hunk_header("@@ -1,1 +1,1 @@"), None);

    // 3-parent octopus merge (4 `@` -> 3 prefix columns), blank context line
    // under suppressBlankEmpty, `\ No newline` meta, mixed `+-` prefix, and a
    // subsequent plain `@@` hunk (cols resets to 0).
    let mixed = concat!(
        "@@@@ -1,3 -1,3 -1,3 +1,4 @@@@\n",
        "   ctx1\n",
        "\n",
        "++-from-p3\n",
        "\\ No newline at end of file\n",
        "   ctx3\n",
        "diff --git a/plain.txt b/plain.txt\n",
        "--- a/plain.txt\n",
        "+++ b/plain.txt\n",
        "@@ -1,1 +1,1 @@\n",
        "-old\n",
        "+new\n",
    );
    let rows = parse_unified_diff(mixed);
    assert_eq!(
        rows,
        vec![
            Line::Hunk {
                text: "@@@@ -1,3 -1,3 -1,3 +1,4 @@@@".into()
            },
            Line::Ctx {
                text: "ctx1".into(),
                ln: 1.,
                rn: 1.
            },
            Line::Ctx {
                text: "".into(),
                ln: 2.,
                rn: 2.
            },
            Line::Add {
                text: "from-p3".into(),
                n: 3.
            },
            Line::Meta {
                text: "\\ No newline at end of file".into()
            },
            Line::Ctx {
                text: "ctx3".into(),
                ln: 3.,
                rn: 4.
            },
            Line::Meta {
                text: "diff --git a/plain.txt b/plain.txt".into()
            },
            Line::Meta {
                text: "--- a/plain.txt".into()
            },
            Line::Meta {
                text: "+++ b/plain.txt".into()
            },
            Line::Hunk {
                text: "@@ -1,1 +1,1 @@".into()
            },
            Line::Del {
                text: "old".into(),
                n: 1.
            },
            Line::Add {
                text: "new".into(),
                n: 1.
            },
        ]
    );

    // Early hunk termination on a multi-byte UTF-8 line must not panic.
    let truncated_utf8 = "@@@ -1,2 -1,2 +1,2 @@@\n€not-a-prefix\n";
    assert_eq!(
        parse_unified_diff(truncated_utf8),
        vec![
            Line::Hunk {
                text: "@@@ -1,2 -1,2 +1,2 @@@".into()
            },
            Line::Meta {
                text: "€not-a-prefix".into()
            },
        ]
    );
}

#[test]
fn unified_diff_2_1_335_full_fixture_matrix() {
    // Mirrors `tests/unit/cc-parity-2.1.335-unified-diff.test.ts`:
    // suppressBlankEmpty vs default, multi-hunk, new/deleted/binary files,
    // omitted counts with header context, trailing blank context line, and
    // empty input.
    let sql_suppress = concat!(
        "diff --git a/q.sql b/q.sql\n",
        "index 2585a9b..c041cec 100644\n",
        "--- a/q.sql\n",
        "+++ b/q.sql\n",
        "@@ -1,6 +1,6 @@\n",
        " select 1;\n",
        "--- old sql comment\n",
        "\n",
        " select 2;\n",
        "-++ plus line\n",
        "+++ new plus\n",
        "+-- new sql comment\n",
        " keep\n",
    );
    let sql_default = sql_suppress.replace("--- old sql comment\n\n", "--- old sql comment\n \n");
    assert_eq!(
        parse_unified_diff(sql_suppress),
        parse_unified_diff(&sql_default)
    );
    assert_eq!(count_diff_lines(sql_suppress), (2, 2));
    assert_eq!(added_line_numbers(sql_suppress), vec![4., 5.]);
    assert_eq!(removed_line_numbers(sql_suppress), vec![2., 5.]);
    assert_eq!(
        removed_by_new_line(sql_suppress),
        vec![
            (4., vec!["++ plus line".into()]),
            (5., vec!["++ plus line".into()]),
        ]
    );
    let map = LineMap::new(sql_suppress, 6., 6.);
    assert_eq!(map.old_to_new(3.), 2.);
    assert_eq!(map.new_to_old(2.), 3.);
    assert_eq!(map.old_to_new(4.), 3.);

    let new_file = concat!(
        "diff --git a/new.txt b/new.txt\n",
        "new file mode 100644\n",
        "index 0000000..81113b0\n",
        "--- /dev/null\n",
        "+++ b/new.txt\n",
        "@@ -0,0 +1,3 @@\n",
        "+new 1\n",
        "+\n",
        "+new 3\n",
    );
    assert_eq!(count_diff_lines(new_file), (3, 0));
    assert_eq!(added_line_numbers(new_file), vec![1., 2., 3.]);

    let deleted_file = concat!(
        "diff --git a/del.txt b/del.txt\n",
        "deleted file mode 100644\n",
        "index a85183a..0000000\n",
        "--- a/del.txt\n",
        "+++ /dev/null\n",
        "@@ -1,2 +0,0 @@\n",
        "-gone 1\n",
        "-gone 2\n",
    );
    assert_eq!(count_diff_lines(deleted_file), (0, 2));
    assert_eq!(removed_line_numbers(deleted_file), vec![1., 2.]);

    let binary = concat!(
        "diff --git a/bin.dat b/bin.dat\n",
        "index 8352675..cfaefd9 100644\n",
        "Binary files a/bin.dat and b/bin.dat differ\n",
    );
    let bin_rows = parse_unified_diff(binary);
    assert_eq!(bin_rows.len(), 3);
    assert!(bin_rows.iter().all(|r| matches!(r, Line::Meta { .. })));
    assert_eq!(count_diff_lines(binary), (0, 0));

    let trailing_blank = concat!(
        "diff --git a/tail.txt b/tail.txt\n",
        "index bfdaa0f..0072c0b 100644\n",
        "--- a/tail.txt\n",
        "+++ b/tail.txt\n",
        "@@ -1,3 +1,3 @@\n",
        "-a\n",
        "+A\n",
        " b\n",
        "\n",
    );
    let tail_rows = parse_unified_diff(trailing_blank);
    assert_eq!(
        tail_rows.last(),
        Some(&Line::Ctx {
            text: "".into(),
            ln: 3.,
            rn: 3.,
        })
    );
    assert_eq!(count_diff_lines(trailing_blank), (1, 1));

    assert!(parse_unified_diff("").is_empty());
}

// ---- 2. Large-diff paging (f0dd86a2, 5b8a6057) -----------------------------

#[test]
fn diff_paging_counts_and_warning_thresholds() {
    assert_eq!(format_row_count(0), "0");
    assert_eq!(format_row_count(999), "999");
    assert_eq!(format_row_count(2000), "2,000");
    assert_eq!(format_row_count(25_000), "25,000");
    assert_eq!(format_row_count(1_234_567), "1,234,567");

    let mk = |n: usize| -> Vec<Line> {
        (0..n)
            .map(|i| Line::Add {
                text: format!("line {i}"),
                n: (i + 1) as f64,
            })
            .collect()
    };

    // Fits in one page: no footer.
    let small = mk(DIFF_ROW_PAGE);
    let p = page_diff_rows(&small, DIFF_ROW_PAGE);
    assert_eq!(p.shown.len(), DIFF_ROW_PAGE);
    assert_eq!(p.hidden, 0);
    assert!(!p.show_more);
    assert!(!p.warn_show_all);

    // <= 1 page hidden: no "Show 2,000 more", only "Show all".
    let mid = mk(DIFF_ROW_PAGE + 1500);
    let p = page_diff_rows(&mid, DIFF_ROW_PAGE);
    assert_eq!(p.shown.len(), 2000);
    assert_eq!(p.hidden, 1500);
    assert!(!p.show_more);
    assert!(!p.warn_show_all);
    assert_eq!(p.summary_text(), "Showing 2,000 of 3,500 rows.");
    assert_eq!(p.show_all_label(), "Show all 3,500 rows");

    // > 1 page hidden, <= 20,000 hidden: both buttons, no warning.
    let boundary = mk(DIFF_ROW_PAGE + DIFF_SHOW_ALL_WARN_THRESHOLD);
    let p = page_diff_rows(&boundary, DIFF_ROW_PAGE);
    assert_eq!(p.hidden, DIFF_SHOW_ALL_WARN_THRESHOLD);
    assert!(p.show_more);
    assert!(!p.warn_show_all);
    assert_eq!(p.show_more_label(), "Show 2,000 more");
    assert_eq!(p.summary_text(), "Showing 2,000 of 22,000 rows.");

    // > 20,000 hidden: warning appended to summary.
    let huge = mk(DIFF_ROW_PAGE + DIFF_SHOW_ALL_WARN_THRESHOLD + 1);
    let p = page_diff_rows(&huge, DIFF_ROW_PAGE);
    assert!(p.show_more);
    assert!(p.warn_show_all);
    assert_eq!(
        p.summary_text(),
        "Showing 2,000 of 22,001 rows. Showing all of them can take a few seconds."
    );
    assert_eq!(p.show_all_label(), "Show all 22,001 rows");
}

#[test]
fn diff_page_limit_survives_same_file_refresh_and_resets_on_other_file() {
    let (mut p, outs) = GitPage::new(scope());
    let st = ticket(&outs, |r| *r == Req::Status);
    p.reply(
        st,
        Reply::Status(
            Ok(status(
                "main",
                0.,
                0.,
                vec![
                    GitFileChange::new("a.lock", " ", "D"),
                    GitFileChange::new("b.lock", " ", "D"),
                ],
            )),
            1.,
        ),
    );

    let sel_a = DiffSelection::new("a.lock", DiffMode::Worktree);
    let outs = p.select_change(Some(sel_a.clone()));
    let d1 = ticket(
        &outs,
        |r| matches!(r, Req::Diff { path, .. } if path == "a.lock"),
    );
    p.reply(
        d1,
        Reply::Diff(Ok(DiffPayload {
            diff: "@@ -1,1 +0,0 @@\n-old\n".into(),
            binary: false,
        })),
    );
    assert_eq!(p.diff.row_limit, DIFF_ROW_PAGE);

    p.diff_show_more();
    assert_eq!(p.diff.row_limit, DIFF_ROW_PAGE * 2);

    // Same-file refresh preserves the raised limit.
    let outs = p.refresh_diff();
    let d2 = ticket(
        &outs,
        |r| matches!(r, Req::Diff { path, .. } if path == "a.lock"),
    );
    p.reply(
        d2,
        Reply::Diff(Ok(DiffPayload {
            diff: "@@ -1,2 +0,0 @@\n-old1\n-old2\n".into(),
            binary: false,
        })),
    );
    assert_eq!(p.diff.row_limit, DIFF_ROW_PAGE * 2);

    // Re-selecting the exact same (path, mode) is a no-op and preserves limit.
    assert!(p.select_change(Some(sel_a)).is_empty());
    assert_eq!(p.diff.row_limit, DIFF_ROW_PAGE * 2);

    // Selecting a different file resets the limit to DIFF_ROW_PAGE.
    p.select_change(Some(DiffSelection::new("b.lock", DiffMode::Worktree)));
    assert_eq!(p.diff.row_limit, DIFF_ROW_PAGE);

    // Raise again, then switch mode on the same path -> resets.
    p.diff_show_all(10_000);
    assert_eq!(p.diff.row_limit, 10_000);
    p.select_change(Some(DiffSelection::new("b.lock", DiffMode::Staged)));
    assert_eq!(p.diff.row_limit, DIFF_ROW_PAGE);

    // Clearing selection resets.
    p.diff_show_all(5000);
    p.select_change(None);
    assert_eq!(p.diff.row_limit, DIFF_ROW_PAGE);
}

// ---- 3. Branch-behind-base & PR-new-commits chips (01155ad0, 943dad22) -----

#[test]
fn base_divergence_label_and_serde_degrade_cleanly() {
    let one = BaseDivergence {
        base: "main".into(),
        base_ref: "origin/main".into(),
        behind: 1.,
        ahead: 0.,
        pr_has_new_commits: false,
    };
    let chip = base_divergence_label(&one);
    assert_eq!(chip.text, "↓1 behind main");
    assert_eq!(
        chip.title,
        "This branch is 1 commit behind origin/main, as of the last fetch. Merge or rebase onto main to catch up."
    );

    let many = BaseDivergence {
        base: "develop".into(),
        base_ref: "origin/develop".into(),
        behind: 4.,
        ahead: 2.,
        pr_has_new_commits: true,
    };
    let chip = base_divergence_label(&many);
    assert_eq!(chip.text, "↓4 behind develop");
    assert_eq!(
        chip.title,
        "This branch is 4 commits behind origin/develop, as of the last fetch. It has 2 commits the base doesn't. Merge or rebase onto develop to catch up."
    );

    // No remote ref was found, and a single commit of its own.
    let local = BaseDivergence {
        base: "dev".into(),
        base_ref: "dev".into(),
        behind: 3.,
        ahead: 1.,
        pr_has_new_commits: false,
    };
    let chip = base_divergence_label(&local);
    assert_eq!(chip.text, "↓3 behind dev");
    assert_eq!(
        chip.title,
        "This branch is 3 commits behind dev, as of the last fetch. It has 1 commit the base doesn't. Merge or rebase onto dev to catch up."
    );

    let zero = BaseDivergence { behind: 0., ..one };
    assert_eq!(base_divergence_chip(&zero), None);
    assert!(base_divergence_chip(&many).is_some());

    // Older backend without `base` field deserializes cleanly.
    let old_server: PrStatusPayload = serde_json::from_str(r#"{"badge":null}"#).unwrap();
    assert_eq!(old_server.badge, None);
    assert_eq!(old_server.base, None);

    // New backend with `base` field deserializes camelCase fields.
    let new_server: PrStatusPayload = serde_json::from_str(
        r#"{"badge":null,"base":{"base":"main","baseRef":"origin/main","behind":3,"ahead":1,"prHasNewCommits":true}}"#,
    )
    .unwrap();
    assert_eq!(
        new_server.base,
        Some(BaseDivergence {
            base: "main".into(),
            base_ref: "origin/main".into(),
            behind: 3.,
            ahead: 1.,
            pr_has_new_commits: true,
        })
    );
}

#[test]
fn pr_status_refreshes_on_explicit_refresh_upstream_move_and_minute_timer() {
    let (mut p, outs) = GitPage::new(scope());
    let st = ticket(&outs, |r| *r == Req::Status);
    let after = p.reply(st, Reply::Status(Ok(status("feat/x", 1., 0., vec![])), 1.));
    let pr1 = ticket(&after, |r| *r == Req::PrStatus);
    let (t1, ms) = pr_timer(&after).expect("arms 60s PR repoll");
    assert_eq!(ms, PR_STATUS_REPOLL_MS);

    let div1 = BaseDivergence {
        base: "main".into(),
        base_ref: "origin/main".into(),
        behind: 2.,
        ahead: 1.,
        pr_has_new_commits: false,
    };
    p.reply(
        pr1,
        Reply::Pr(PrStatusPayload {
            badge: None,
            base: Some(div1.clone()),
            ..Default::default()
        }),
    );
    assert_eq!(p.base_divergence, Some(div1.clone()));

    // Hidden tab: timer re-arms itself but does NOT fetch.
    let hidden_tick = p.pr_timer_fired(t1, false);
    assert!(reqs(&hidden_tick).is_empty());
    let (t2, ms) = pr_timer(&hidden_tick).expect("re-arms");
    assert_eq!(ms, PR_STATUS_REPOLL_MS);

    // Stale timer id does nothing.
    assert!(p.pr_timer_fired(t1, true).is_empty());

    // Visible tab: timer re-arms itself AND fetches pr-status.
    let vis_tick = p.pr_timer_fired(t2, true);
    let pr2 = ticket(&vis_tick, |r| *r == Req::PrStatus);
    let (t3, _) = pr_timer(&vis_tick).expect("re-arms");
    let div2 = BaseDivergence {
        pr_has_new_commits: true,
        ..div1.clone()
    };
    p.reply(
        pr2,
        Reply::Pr(PrStatusPayload {
            badge: None,
            base: Some(div2.clone()),
            ..Default::default()
        }),
    );
    assert_eq!(p.base_divergence, Some(div2.clone()));

    // Explicit refresh bumps pr_nonce and triggers pr-status right away.
    let refreshed = p.refresh();
    let pr3 = ticket(&refreshed, |r| *r == Req::PrStatus);
    let (t4, _) = pr_timer(&refreshed).expect("re-arms on explicit refresh");
    assert_ne!(t4, t3);

    // Upstream count move (behind 0 -> 1) on a status poll triggers pr-status
    // WITHOUT clearing the existing chip first.
    let st2 = ticket(&refreshed, |r| *r == Req::Status);
    let moved = p.reply(st2, Reply::Status(Ok(status("feat/x", 1., 1., vec![])), 1.));
    assert_eq!(p.base_divergence, Some(div2));
    let pr4 = ticket(&moved, |r| *r == Req::PrStatus);
    // Stale pr3 answer (from before upstream count moved) is dropped.
    p.reply(pr3, Reply::Pr(PrStatusPayload::default()));
    assert!(p.base_divergence.is_some());

    // Branch change clears both badge and base_divergence immediately.
    p.pr_badge = Some(PrBadge {
        host: "github".into(),
        number: 9.,
        url: String::new(),
        title: None,
        state: "open".into(),
        checks: "none".into(),
    });
    let outs = p.refresh();
    let st3 = ticket(&outs, |r| *r == Req::Status);
    let switched = p.reply(st3, Reply::Status(Ok(status("main", 0., 0., vec![])), 1.));
    assert_eq!(p.pr_badge, None);
    assert_eq!(p.base_divergence, None);
    assert!(reqs(&switched).contains(&Req::PrStatus));
    // Stale pr4 answer is dropped.
    p.reply(
        pr4,
        Reply::Pr(PrStatusPayload {
            badge: None,
            base: Some(div1),
            ..Default::default()
        }),
    );
    assert_eq!(p.base_divergence, None);
}

// ---- 4. Headless GPUI view & a11y tests (macOS) ----------------------------

#[cfg(target_os = "macos")]
mod view_tests {
    use std::sync::Arc;

    use claudius_a11y::{Role, probe};
    use claudius_git::changes::DiffMode;
    use claudius_git::data::GitData;
    use claudius_git::diff::DIFF_ROW_PAGE;
    use claudius_git::fixture::{FixtureGitData, Repo};
    use claudius_git::page::Scope;
    use claudius_git::types::{BaseDivergence, DiffPayload, GitFileChange, GitStatusPayload};
    use claudius_git::view::GitScreen;
    use claudius_gpui_theme::ThemeName;
    use gpui::{
        AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
        WindowOptions, px, size,
    };
    use gpui_apple::AppleTextSystem;

    const WS: &str = "wks_u47a_view";

    struct Ui {
        screen: Entity<GitScreen>,
        cx: VisualTestContext,
    }

    fn app() -> TestAppContext {
        let cx = TestAppContext::build_with_text_system(
            TestDispatcher::new(0),
            None,
            Arc::new(AppleTextSystem::new()),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(ThemeName::Dark, cx);
            claudius_git::view::bind(cx);
        });
        cx
    }

    fn open(app: &mut TestAppContext, data: FixtureGitData) -> Ui {
        probe::enable();
        let git: Arc<dyn GitData> = Arc::new(data);
        let (handle, screen) = app
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                    cx.new(|cx| GitScreen::new(git, cx))
                })
            })
            .unwrap();
        let mut cx = VisualTestContext::from_window(handle, app);
        cx.simulate_resize(size(px(1440.), px(900.)));
        cx.update(|_, cx| {
            screen.update(cx, |s, cx| {
                s.sync(
                    Some(Scope {
                        id: WS.into(),
                        name: "claudius".into(),
                        root_path: "/Users/demo/src/claudius".into(),
                        commit_prefix: None,
                    }),
                    ThemeName::Dark,
                    cx,
                );
            });
        });
        let mut ui = Ui { screen, cx };
        ui.settle();
        ui
    }

    impl Ui {
        fn settle(&mut self) {
            for _ in 0..3 {
                self.cx.run_until_parked();
                self.cx.update(|window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                });
            }
            self.cx.run_until_parked();
        }

        fn drawn(&mut self, selector: &'static str) -> bool {
            self.cx.debug_bounds(selector).is_some()
        }

        fn click(&mut self, selector: &'static str) {
            let b = self
                .cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("{selector:?} is not drawn"));
            self.cx.simulate_click(b.center(), Modifiers::default());
            self.settle();
        }

        fn find(&mut self, id: &str) -> probe::Snapshot {
            self.cx
                .update(|window, _| probe::find(window, id))
                .unwrap_or_else(|| panic!("{id} wasn't drawn"))
        }
    }

    #[test]
    fn header_renders_behind_base_and_pr_new_commits_chips() {
        let mut repo = Repo {
            status: GitStatusPayload {
                is_repo: true,
                repo_root: Some("/Users/demo/src/claudius".into()),
                branch: Some("feat/chips".into()),
                head: Some("abc1234".into()),
                ahead: Some(2.),
                behind: Some(0.),
                operation: None,
                more: Default::default(),
                files: vec![],
            },
            base_divergence: Some(BaseDivergence {
                base: "main".into(),
                base_ref: "origin/main".into(),
                behind: 3.,
                ahead: 2.,
                pr_has_new_commits: true,
            }),
            ..Repo::default()
        };
        let mut app1 = app();
        let mut ui = open(&mut app1, FixtureGitData::new(repo.clone()));
        assert!(ui.drawn("git-behind-base"));
        assert!(ui.drawn("git-pr-new-commits"));

        // When behind == 0 and pr_has_new_commits == false, neither chip draws.
        repo.base_divergence = Some(BaseDivergence {
            base: "main".into(),
            base_ref: "origin/main".into(),
            behind: 0.,
            ahead: 2.,
            pr_has_new_commits: false,
        });
        let mut app2 = app();
        let mut ui = open(&mut app2, FixtureGitData::new(repo));
        assert!(!ui.drawn("git-behind-base"));
        assert!(!ui.drawn("git-pr-new-commits"));
    }

    #[test]
    fn large_diff_pages_with_accessible_buttons_and_expands() {
        // Build a 4,500-row deleted-file diff (deleted files render the
        // read-only DiffViewer rather than FileEditor).
        let mut big_diff = String::from("@@ -1,4500 +0,0 @@\n");
        for i in 1..=4500 {
            big_diff.push_str(&format!("-row {i}\n"));
        }
        let mut repo = Repo {
            status: GitStatusPayload {
                is_repo: true,
                repo_root: Some("/Users/demo/src/claudius".into()),
                branch: Some("main".into()),
                head: Some("abc1234".into()),
                ahead: Some(0.),
                behind: Some(0.),
                operation: None,
                more: Default::default(),
                files: vec![GitFileChange::new("big.lock", " ", "D")],
            },
            ..Repo::default()
        };
        repo.diffs.insert(
            ("big.lock".into(), DiffMode::Worktree),
            DiffPayload {
                diff: big_diff,
                binary: false,
            },
        );
        let mut app = app();
        let mut ui = open(&mut app, FixtureGitData::new(repo));
        ui.click("change-row-worktree-big.lock");

        // Initial page: 2,000 rows drawn, footer with both buttons.
        assert!(ui.drawn("diff-row-0"));
        assert!(ui.drawn("diff-row-1999"));
        assert!(!ui.drawn("diff-row-2000"));
        assert!(ui.drawn("diff-truncated"));
        assert!(ui.drawn("diff-show-more"));
        assert!(ui.drawn("diff-show-all"));

        let more = ui.find("diff-show-more");
        assert_eq!(more.role(), Some(Role::Button));
        assert_eq!(more.name(), Some("Show 2,000 more"));
        let all = ui.find("diff-show-all");
        assert_eq!(all.role(), Some(Role::Button));
        assert_eq!(all.name(), Some("Show all 4,501 rows"));

        // Click "Show 2,000 more": 4,000 rows shown; only 501 left so
        // diff-show-more disappears while diff-show-all stays.
        ui.click("diff-show-more");
        let limit = ui
            .cx
            .read_entity(&ui.screen, |s, _| s.page().unwrap().diff.row_limit);
        assert_eq!(limit, DIFF_ROW_PAGE * 2);
        assert!(ui.drawn("diff-row-3999"));
        assert!(!ui.drawn("diff-row-4000"));
        assert!(ui.drawn("diff-truncated"));
        assert!(!ui.drawn("diff-show-more"));
        assert!(ui.drawn("diff-show-all"));

        // Click "Show all 4,501 rows": footer disappears and last row is drawn.
        ui.click("diff-show-all");
        assert!(!ui.drawn("diff-truncated"));
        assert!(ui.drawn("diff-row-4500"));
    }
}
