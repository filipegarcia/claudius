//! The context, skills and diff overlays' rules (U10b1), each against the
//! TS line it ports: `fmtTokens` (both), `colorForCategory`, the stacked
//! bar, the sorted sections and the "unused 7d" badge; the skills toggle's
//! guards and the overrides race; `lib/shared/diff-overlay.ts` (its
//! vitest cases ported) and the coalescing runner.

use claudius_git::changes::DiffMode;
use claudius_git::types::{DiffPayload, GitFileChange, GitStatusPayload};
use claudius_overlays::context::{
    ContextData, ContextModel, color_for_category, fmt_tokens, hash_index,
    is_context_window_exceeded, is_css_color, js_round, to_fixed,
};
use claudius_overlays::data::read_override_save;
use claudius_overlays::diff::{
    Body, DiffModel, Fetch, Pane, Runner, diff_refresh_token, display_path, mode_for, status_char,
    status_label,
};
use claudius_overlays::fixture::demo_context;
use claudius_overlays::skills::{self, SkillsModel};
use claudius_transport::Response;
use serde_json::json;

// ---- context ---------------------------------------------------------------

#[test]
fn fmt_tokens_steps_at_a_thousand_and_a_million() {
    assert_eq!(fmt_tokens(0.), "0");
    assert_eq!(fmt_tokens(999.), "999");
    assert_eq!(fmt_tokens(1000.), "1.0K");
    assert_eq!(fmt_tokens(1250.), "1.3K"); // toFixed rounds the tie up
    assert_eq!(fmt_tokens(68_470.), "68.5K");
    assert_eq!(fmt_tokens(999_999.), "1000.0K");
    assert_eq!(fmt_tokens(1_000_000.), "1.00M");
    assert_eq!(fmt_tokens(1_235_000.), "1.24M");
    assert_eq!(fmt_tokens(12.5), "12.5");
}

#[test]
fn to_fixed_rounds_ties_away_from_zero() {
    assert_eq!(to_fixed(0.25, 1), "0.3");
    assert_eq!(to_fixed(0.35, 1), "0.3"); // 0.35 is below the tie in binary
    assert_eq!(to_fixed(-1.25, 1), "-1.3");
    assert_eq!(to_fixed(2.5, 0), "3");
    assert_eq!(to_fixed(1.005, 2), "1.00");
    assert_eq!(to_fixed(f64::NAN, 1), "NaN");
    assert_eq!(to_fixed(1e21, 1), "1e+21");
}

#[test]
fn js_round_takes_halves_up() {
    assert_eq!(js_round(2.5), 3.);
    assert_eq!(js_round(-2.5), -2.);
    assert_eq!(js_round(-0.4), 0.);
    assert_eq!(js_round(99.49), 99.);
}

#[test]
fn the_window_is_exceeded_strictly_over_100() {
    assert!(!is_context_window_exceeded(100.));
    assert!(is_context_window_exceeded(100.01));
    assert!(!is_context_window_exceeded(99.5));
    assert!(!is_context_window_exceeded(f64::INFINITY));
    assert!(!is_context_window_exceeded(f64::NAN));
}

#[test]
fn css_colors_pass_tokens_map_and_others_hash() {
    for c in [
        "#abc",
        "#ABCD",
        "#aabbcc",
        "#aabbccdd",
        "rgb(1,2,3)",
        "RGBA(",
        "hsl(1",
        "hsla(",
    ] {
        assert!(is_css_color(c), "{c}");
    }
    for c in ["#ab", "#abcde", "#gggggg", "red", "promptBorder", ""] {
        assert!(!is_css_color(c), "{c}");
    }
    assert_eq!(color_for_category("x", Some("#123456")), "#123456");
    assert_eq!(color_for_category("x", Some("claude")), "#d97757");
    assert_eq!(color_for_category("x", Some("promptBorder")), "#3a3a44");
    // An unknown token and no color both hash the name.
    let h = color_for_category("Messages", Some("nope"));
    assert_eq!(h, color_for_category("Messages", None));
    assert_eq!(h, color_for_category("Messages", Some("")));
}

#[test]
fn hash_index_is_the_ts_int32_hash() {
    // `h = (h * 31 + c) | 0`, then `Math.abs(h) % 10`.
    assert_eq!(hash_index("", 10), 0);
    assert_eq!(hash_index("a", 10), 7); // 97
    assert_eq!(hash_index("ab", 10), 5); // 97 * 31 + 98 = 3105
    // "Messages": wraps past i32 (computed with JS: -1,567,021,541 -> 1).
    let mut h: i64 = 0;
    for u in "Messages".encode_utf16() {
        h = ((h * 31 + i64::from(u)) as i32).into();
    }
    assert_eq!(hash_index("Messages", 10), (h.unsigned_abs() % 10) as usize);
    // A UTF-16 pair hashes as two units.
    assert_eq!(hash_index("\u{1F600}", 10), {
        let h = (0xD83Di64 * 31 + 0xDE00) as i32;
        (i64::from(h).unsigned_abs() % 10) as usize
    });
}

#[test]
fn the_bar_skips_free_space_and_sorts_biggest_first() {
    let d = ContextData::from_json(&demo_context());
    let bar = d.bar();
    let keys: Vec<&str> = bar.segments.iter().map(|s| s.key.as_str()).collect();
    assert_eq!(
        keys,
        [
            "messages",
            "system_tools",
            "mcp_tools",
            "system_prompt",
            "skills"
        ]
    );
    assert!((bar.segments[0].share - 41_900. / 200_000.).abs() < 1e-12);
    assert!(bar.free);
    assert_eq!(bar.used_pct, "34%");
    assert_eq!(bar.used_line, " used \u{b7} 68.5K / 200.0K tokens");
    assert_eq!(bar.free_line, "131.5K free");
    assert_eq!(bar.aria, "34 percent of context used");
}

#[test]
fn the_free_row_falls_back_to_its_id_then_its_name() {
    let v = json!({
        "categories": [
            { "id": "free_space", "name": "Libre", "tokens": 10 },
            { "name": "Free space", "tokens": 10 },
            { "kind": "free", "name": "x", "tokens": 10 },
            { "kind": "used", "id": "free_space", "name": "Free space", "tokens": 5 },
            { "name": "Zero", "tokens": 0 }
        ],
        "totalTokens": 5, "maxTokens": 5, "percentage": 100
    });
    let bar = ContextData::from_json(&v).bar();
    // `kind` wins over the id; a zero share draws nothing; CC 2.1.334 reads
    // free space from the `free` rows (10 + 10 + 10 = 30).
    assert_eq!(bar.segments.len(), 1);
    assert_eq!(bar.segments[0].key, "free_space");
    assert!(bar.free);
    assert_eq!(bar.free_line, "30 free");
    // Without free rows, free space falls back to `max - total - buffer`.
    let no_free = json!({
        "categories": [{ "kind": "used", "name": "Messages", "tokens": 5 }],
        "totalTokens": 5, "maxTokens": 5, "percentage": 100
    });
    let bar = ContextData::from_json(&no_free).bar();
    assert!(!bar.free);
    assert_eq!(bar.free_line, "0 free");
}

#[test]
fn the_bar_denominator_is_never_below_the_total_or_one() {
    let v = json!({ "categories": [{ "name": "A", "tokens": 300 }], "totalTokens": 300, "maxTokens": 200, "percentage": 150 });
    let d = ContextData::from_json(&v);
    let bar = d.bar();
    assert_eq!(bar.segments[0].share, 1.);
    assert_eq!(bar.used_pct, "100%");
    // Over the window: no negative free space.
    assert_eq!(bar.free_line, "0 free");
    assert_eq!(
        d.exceeded_headline().as_deref(),
        Some("Context window exceeded \u{2014} 150% full")
    );
    let empty = ContextData::from_json(&json!({}));
    assert_eq!(empty.bar().used_pct, "0%");
    assert_eq!(empty.exceeded_headline(), None);
}

#[test]
fn the_header_reads_the_reply() {
    let d = ContextData::from_json(&demo_context());
    assert_eq!(
        d.header_used(),
        ("68.5K".into(), " / 200.0K tokens \u{b7} 34%".into())
    );
    assert_eq!(d.raw_cap(), "raw cap 200.0K");
    let mut m = ContextModel::new();
    assert!(m.loading);
    assert_eq!(m.subtitle(), "/context \u{b7} ");
    m.settle(Ok(demo_context()));
    assert!(!m.loading);
    assert_eq!(m.subtitle(), "/context \u{b7} claude-opus-4-5");
    // A failed refetch keeps the data, and shows the error.
    m.settle(Err("HTTP 500".into()));
    assert_eq!(m.error.as_deref(), Some("HTTP 500"));
    assert!(m.data.is_some());
    m.settle(Ok(json!({ "model": "m" })));
    assert_eq!(m.error, None);
    // `Math.round(99.5)` is 100.
    let d = ContextData::from_json(&json!({ "percentage": 100.5 }));
    assert_eq!(
        d.exceeded_headline().as_deref(),
        Some("Context window exceeded \u{2014} 101% full")
    );
}

#[test]
fn sections_sort_biggest_first_and_flag_unused_skills() {
    let d = ContextData::from_json(&demo_context());
    let ins: Vec<String> = d
        .sorted_mcp_instructions()
        .into_iter()
        .map(|m| m.server_name)
        .collect();
    assert_eq!(ins, ["github", "linear"]);
    let ag: Vec<String> = d
        .sorted_agents()
        .into_iter()
        .map(|a| a.agent_type)
        .collect();
    assert_eq!(ag, ["planner", "reviewer"]);
    assert_eq!(d.agents[1].plugin_id.as_deref(), Some("tools@market"));
    let (heading, rows) = d.skills_section().expect("skills");
    assert_eq!(heading, "Skills (3/5 loaded \u{b7} 2.4K)");
    let names: Vec<(&str, bool)> = rows
        .iter()
        .map(|r| (r.skill.name.as_str(), r.unused))
        .collect();
    // "Release" was used (case-insensitive); the others weren't.
    assert_eq!(names, [("release", false), ("lint", true), ("pdf", true)]);
    assert!(d.has_weekly());
    // Unknown isn't unused.
    let mut v = demo_context();
    v["weeklyUsedSkills"] = json!(null);
    let d = ContextData::from_json(&v);
    assert!(!d.has_weekly());
    assert!(d.skills_section().unwrap().1.iter().all(|r| !r.unused));
    // No skills listed: no section.
    v["skills"]["skillFrontmatter"] = json!([]);
    assert!(ContextData::from_json(&v).skills_section().is_none());
}

#[test]
fn equal_costs_keep_their_order() {
    let v = json!({
        "agents": [
            { "agentType": "a", "source": "s", "tokens": 5 },
            { "agentType": "b", "source": "s", "tokens": 9 },
            { "agentType": "c", "source": "s", "tokens": 5 }
        ]
    });
    let d = ContextData::from_json(&v);
    let ag: Vec<String> = d
        .sorted_agents()
        .into_iter()
        .map(|a| a.agent_type)
        .collect();
    assert_eq!(ag, ["b", "a", "c"]);
}

#[test]
fn the_reply_reads_leniently() {
    let d = ContextData::from_json(&json!({
        "mcpTools": [{ "name": "t", "serverName": "s", "tokens": 1 }],
        "deferredBuiltinTools": [{ "name": "d", "tokens": 2, "isLoaded": true }],
        "agents": [{ "agentType": "x", "source": "y", "pluginId": "", "tokens": 1 }]
    }));
    assert!(d.memory_files.is_empty());
    assert!(!d.mcp_tools[0].is_loaded);
    assert!(d.deferred_builtin_tools[0].is_loaded);
    // `a.pluginId && …`: an empty id shows nothing.
    assert_eq!(d.agents[0].plugin_id, None);
    assert_eq!(d.skills, None);
}

// ---- skills ----------------------------------------------------------------

#[test]
fn skills_fmt_tokens_is_lower_case_k() {
    assert_eq!(skills::fmt_tokens(999.), "999");
    assert_eq!(skills::fmt_tokens(1000.), "1.0k");
    assert_eq!(skills::fmt_tokens(1250.), "1.3k");
    assert_eq!(skills::fmt_tokens(2_000_000.), "2000.0k");
}

fn model(cwd: Option<&str>) -> SkillsModel {
    SkillsModel::new(
        vec!["reviewer".into()],
        vec!["pdf".into(), "release".into(), "lint".into()],
        vec!["compact".into()],
        cwd.map(str::to_owned),
    )
}

#[test]
fn rows_join_the_frontmatter_and_overrides() {
    let mut m = model(Some("/repo"));
    assert_eq!(m.rows()[0].meta, None);
    m.context_settled(Ok(demo_context()));
    m.overrides_loaded(Some(
        json!({ "skillOverrides": { "pdf": "off", "lint": "on" } }),
    ));
    let rows = m.rows();
    assert_eq!(rows[0].name, "pdf");
    assert!(rows[0].off);
    assert_eq!(rows[0].meta.as_deref(), Some("userSettings \u{b7} 480"));
    assert_eq!(rows[0].title, "pdf is off \u{2014} click to turn on");
    assert_eq!(rows[1].meta.as_deref(), Some("projectSettings \u{b7} 1.3k"));
    assert!(!rows[2].off);
    assert_eq!(rows[2].title, "lint is on \u{2014} click to turn off");
    assert!(m.shows_note());
    assert_eq!(m.skills_heading(), "Skills \u{b7} 3");
    assert_eq!(skills::column_heading("Agents", 1), "Agents \u{b7} 1");
}

#[test]
fn a_failed_context_lists_no_frontmatter() {
    let mut m = model(Some("/repo"));
    m.context_settled(Err("HTTP 404".into()));
    assert_eq!(m.frontmatter, Some(vec![]));
    let mut m = model(Some("/repo"));
    m.context_settled(Ok(json!({ "skills": null })));
    assert_eq!(m.frontmatter, Some(vec![]));
    // A missing source draws nothing, missing tokens `undefined`.
    m.context_settled(Ok(
        json!({ "skills": { "skillFrontmatter": [{ "name": "pdf" }] } }),
    ));
    assert_eq!(m.rows()[0].meta.as_deref(), Some(" \u{b7} undefined"));
}

#[test]
fn the_last_frontmatter_of_a_name_wins_and_names_match_exactly() {
    let mut m = SkillsModel::new(
        vec![],
        vec!["pd".into(), "pdf".into()],
        vec![],
        Some("/r".into()),
    );
    m.context_settled(Ok(json!({ "skills": { "skillFrontmatter": [
        { "name": "pdf", "source": "a", "tokens": 1 },
        { "name": "pdf", "source": "b", "tokens": 2 }
    ] } })));
    let rows = m.rows();
    assert_eq!(rows[0].meta, None);
    assert_eq!(rows[1].meta.as_deref(), Some("b \u{b7} 2"));
}

#[test]
fn no_skills_no_toggle_note() {
    let m = SkillsModel::new(vec![], vec![], vec![], Some("/r".into()));
    assert!(!m.shows_note());
}

#[test]
fn without_a_cwd_nothing_toggles() {
    let mut m = model(None);
    assert!(!m.shows_note());
    assert!(m.rows().iter().all(|r| r.disabled));
    assert_eq!(
        m.rows()[0].title,
        "Workspace not resolved yet \u{2014} toggling isn't available"
    );
    assert_eq!(m.toggle("pdf"), None);
    assert!(!m.has_toggled);
    // An empty cwd is none.
    assert_eq!(model(Some("")).cwd, None);
}

#[test]
fn a_toggle_flips_and_serializes() {
    let mut m = model(Some("/repo"));
    m.overrides_loaded(Some(json!({ "skillOverrides": { "pdf": "off" } })));
    let t = m.toggle("pdf").expect("a POST");
    assert_eq!(
        (t.cwd.as_str(), t.name.as_str(), t.value),
        ("/repo", "pdf", "on")
    );
    assert!(m.toggle_pending);
    assert!(m.rows().iter().all(|r| r.disabled));
    // A second click while one is in flight does nothing.
    assert_eq!(m.toggle("lint"), None);
    m.toggle_settled(Ok(json!({ "ok": true, "skillOverrides": { "pdf": "on" } })));
    assert!(!m.toggle_pending);
    assert!(!m.rows()[0].off);
    let t = m.toggle("lint").expect("a POST");
    assert_eq!(t.value, "off");
    // A failed POST leaves the overrides.
    m.toggle_settled(Err("no".into()));
    assert_eq!(m.toggle_error.as_deref(), Some("no"));
    assert!(!m.toggle_pending);
    assert_eq!(m.overrides.get("pdf").map(String::as_str), Some("on"));
}

/// GF69: why a toggle wasn't saved (SkillsOverlay.tsx:95-123).
#[test]
fn a_toggle_that_wasnt_saved_says_why() {
    let reply = |status, body: &'static str| {
        Ok(Response {
            status,
            headers: Default::default(),
            body: body.as_bytes().to_vec().into(),
        })
    };
    let err = |r| read_override_save(r).unwrap_err();
    assert_eq!(err(reply(422, r#"{"error":"Not today"}"#)), "Not today");
    let http = "Not saved: couldn't update .claude/settings.json (HTTP 500).";
    for body in ["", "{}", r#"{"error":""}"#, r#"{"error":7}"#] {
        assert_eq!(err(reply(500, body)), http, "{body}");
    }
    assert_eq!(
        err(Err("Failed to fetch".into())),
        "Not saved: couldn't reach Claudius to update .claude/settings.json (Failed to fetch)."
    );
    assert!(read_override_save(reply(200, "{}")).is_ok());
}

#[test]
fn a_late_overrides_get_never_clobbers_a_toggle() {
    let mut m = model(Some("/repo"));
    m.toggle("pdf").expect("a POST");
    m.toggle_settled(Ok(json!({ "skillOverrides": { "pdf": "off" } })));
    m.overrides_loaded(Some(json!({ "skillOverrides": {} })));
    assert!(m.rows()[0].off);
    // Before any toggle, a non-ok GET reads as `{}`.
    let mut m = model(Some("/repo"));
    m.overrides_loaded(Some(json!({ "skillOverrides": { "pdf": "off" } })));
    m.overrides_loaded(None);
    assert!(m.overrides.is_empty());
}

// ---- diff (lib/shared/diff-overlay.test.ts) --------------------------------

fn file(path: &str, index: &str, worktree: &str) -> GitFileChange {
    GitFileChange::new(path, index, worktree)
}

fn renamed(old: &str, path: &str, index: &str, worktree: &str) -> GitFileChange {
    let mut f = file(path, index, worktree);
    f.old_path = Some(old.into());
    f
}

#[test]
fn mode_for_is_worktree_first() {
    assert_eq!(
        mode_for(&GitFileChange::untracked("n.txt")),
        DiffMode::Untracked
    );
    assert_eq!(mode_for(&file("a", "M", "M")), DiffMode::Worktree);
    assert_eq!(mode_for(&file("a", " ", "M")), DiffMode::Worktree);
    assert_eq!(mode_for(&file("a", "M", " ")), DiffMode::Staged);
    assert_eq!(mode_for(&file("a", "A", " ")), DiffMode::Staged);
}

#[test]
fn status_char_keeps_a_staged_rename_edited_again() {
    assert_eq!(status_char(&GitFileChange::untracked("n")), "?");
    assert_eq!(status_char(&file("a", "M", "M")), "M");
    assert_eq!(status_char(&file("a", "A", " ")), "A");
    assert_eq!(status_char(&file("a", " ", "D")), "D");
    assert_eq!(status_char(&renamed("o", "a", "R", "M")), "R");
    assert_eq!(status_char(&renamed("o", "a", "C", "T")), "C");
    assert_eq!(status_char(&renamed("o", "a", "R", "D")), "D");
    assert_eq!(status_char(&renamed("o", "a", "R", " ")), "R");
    assert_eq!(status_char(&file("a", "M", "T")), "T");
}

#[test]
fn display_path_arrows_a_rename_or_copy() {
    assert_eq!(
        display_path(&renamed("old.ts", "new.ts", "R", " ")),
        "old.ts \u{2192} new.ts"
    );
    assert_eq!(
        display_path(&renamed("old.ts", "new.ts", " ", "C")),
        "old.ts \u{2192} new.ts"
    );
    assert_eq!(
        display_path(&renamed("old.ts", "new.ts", "M", " ")),
        "new.ts"
    );
    assert_eq!(display_path(&file("a.ts", "R", " ")), "a.ts");
    let mut u = GitFileChange::untracked("u");
    u.old_path = Some("x".into());
    u.index = "R".into();
    assert_eq!(display_path(&u), "u");
}

#[test]
fn status_labels() {
    for (c, l) in [
        ("M", "Modified"),
        ("A", "Added"),
        ("D", "Deleted"),
        ("R", "Renamed"),
        ("C", "Copied"),
        ("U", "Unmerged"),
        ("?", "Untracked"),
        ("T", "Type changed"),
        (" ", "Changed"),
        ("!", "Changed"),
    ] {
        assert_eq!(status_label(c), l);
    }
}

#[test]
fn the_refresh_token_counts_edits_and_done() {
    assert_eq!(diff_refresh_token([]), "0:0");
    assert_eq!(diff_refresh_token([false, true, true]), "3:2");
}

fn status(files: Vec<GitFileChange>) -> GitStatusPayload {
    GitStatusPayload {
        is_repo: true,
        operation: None,
        more: Default::default(),
        files,
        ..Default::default()
    }
}

#[test]
fn the_body_branches_in_the_ts_order() {
    let (m, out) = DiffModel::open(None, "0:0");
    assert!(out.is_empty());
    assert_eq!(m.body(), Body::Unavailable);
    let (mut m, out) = DiffModel::open(Some("w".into()), "0:0");
    assert_eq!(
        out,
        [
            Fetch::Repos {
                ws: "w".into(),
                generation: 1
            },
            Fetch::Status {
                ws: "w".into(),
                repo: None,
                generation: 1
            }
        ]
    );
    assert_eq!(m.body(), Body::Loading);
    m.status_settled(1, 5., Err("boom".into()));
    assert_eq!(m.body(), Body::Error("boom".into()));
    let (mut m, _) = DiffModel::open(Some("w".into()), "0:0");
    m.status_settled(1, 5., Ok(GitStatusPayload::default()));
    // Waits for git/repos to settle before showing NotRepo.
    assert_eq!(m.body(), Body::Loading);
    m.repos_settled(1, Ok(Some(vec![])));
    assert_eq!(m.body(), Body::NotRepo);
    let (mut m, _) = DiffModel::open(Some("w".into()), "0:0");
    m.status_settled(1, 5., Ok(status(vec![])));
    assert_eq!(m.body(), Body::Empty);
}

#[test]
fn the_first_file_is_selected_and_its_diff_fetched() {
    let (mut m, _) = DiffModel::open(Some("w".into()), "0:0");
    let files = vec![file("a.rs", "M", " "), GitFileChange::untracked("b.rs")];
    let (out, follow) = m.status_settled(1, 5., Ok(status(files.clone())));
    assert_eq!(follow, None);
    assert_eq!(m.body(), Body::Files);
    assert_eq!(out.len(), 1);
    let Fetch::Diff {
        sel, generation, ..
    } = &out[0]
    else {
        panic!("a diff fetch")
    };
    assert_eq!((sel.path.as_str(), sel.mode), ("a.rs", DiffMode::Staged));
    assert_eq!(m.pane(), Pane::Loading);
    let rows = m.rows();
    assert!(rows[0].selected && !rows[1].selected);
    assert_eq!(rows[1].badge, "?");
    assert_eq!(rows[1].title, "b.rs \u{2014} Untracked");
    m.diff_settled(
        *generation,
        5.,
        Ok(DiffPayload {
            diff: "+x".into(),
            binary: false,
        }),
    );
    assert_eq!(
        m.pane(),
        Pane::Viewer {
            diff: "+x".into(),
            binary: false
        }
    );
    // A refresh keeps the selection.
    let out = m.refresh("1:0");
    assert_eq!(out.len(), 2);
    m.status_settled(
        2,
        5.,
        Ok(status(vec![
            GitFileChange::untracked("b.rs"),
            files[0].clone(),
        ])),
    );
    assert_eq!(m.selected.as_ref().unwrap().path, "a.rs");
    // Clicking the open file again refetches in place, keeping its diff.
    let out = m.select("a.rs", DiffMode::Staged);
    assert_eq!(out.len(), 1);
    assert!(matches!(m.pane(), Pane::Viewer { .. }));
    let Fetch::Diff { generation: g, .. } = out[0].clone() else {
        panic!("a diff fetch")
    };
    m.diff_settled(g, 5., Ok(DiffPayload::default()));
    // Picking another file resets the pane; its old answer is dropped.
    let out = m.select("b.rs", DiffMode::Untracked);
    assert_eq!(m.pane(), Pane::Loading);
    let Fetch::Diff { generation: g, .. } = out[0].clone() else {
        panic!("a diff fetch")
    };
    m.diff_settled(g - 1, 5., Ok(DiffPayload::default()));
    assert_eq!(m.pane(), Pane::Loading);
    m.diff_settled(g, 5., Err("HTTP 500".into()));
    assert_eq!(m.pane(), Pane::Error("HTTP 500".into()));
}

#[test]
fn the_runner_coalesces_requests_behind_a_run() {
    let mut r = Runner::default();
    let g = r.restart();
    assert_eq!(r.request(), None);
    assert_eq!(r.request(), None);
    // One follow-up, 3x the run's duration later.
    assert_eq!(r.settled(g, 100.,), (true, Some(300.)));
    assert_eq!(r.request(), None); // armed: still one
    let g2 = r.fire(g).expect("the follow-up");
    assert_eq!(r.settled(g2, 10.), (true, None));
    // Idle: a request starts at once.
    let g3 = r.request().expect("starts");
    // A stale answer is dropped; dispose drops the follow-up.
    assert_eq!(r.settled(g2, 1.), (false, None));
    r.request();
    r.dispose();
    assert_eq!(r.settled(g3, 1.), (false, None));
    assert_eq!(r.fire(g3), None);
}

#[test]
fn a_superseded_follow_up_timer_does_nothing() {
    let mut r = Runner::default();
    let g1 = r.restart();
    r.request();
    assert_eq!(r.settled(g1, 1.), (true, Some(3.)));
    // A new runner (another file) runs and queues its own follow-up.
    let g2 = r.restart();
    r.request();
    assert_eq!(r.settled(g2, 1.), (true, Some(3.)));
    // The first runner's timer fires late: dropped.
    assert_eq!(r.fire(g1), None);
    assert!(r.fire(g2).is_some());
}

#[test]
fn a_blank_status_draws_no_badge() {
    let (mut m, _) = DiffModel::open(Some("w".into()), "0:0");
    m.status_settled(1, 1., Ok(status(vec![file("odd", " ", " ")])));
    let rows = m.rows();
    assert_eq!(rows[0].badge, "");
    assert_eq!(rows[0].title, "odd \u{2014} Changed");
}

#[test]
fn a_token_change_requests_only_once_per_runner() {
    let (mut m, _) = DiffModel::open(Some("w".into()), "0:0");
    // The status run is in flight: the token queues one follow-up.
    assert!(m.refresh("1:0").is_empty());
    assert!(m.refresh("1:1").is_empty());
    let (_, follow) = m.status_settled(1, 2., Ok(status(vec![])));
    assert_eq!(follow, Some(6.));
    assert_eq!(
        m.fire_status(1),
        [Fetch::Status {
            ws: "w".into(),
            repo: None,
            generation: 2
        }]
    );
    // The same token again asks nothing.
    m.status_settled(2, 2., Ok(status(vec![])));
    assert!(m.refresh("1:1").is_empty());
}
