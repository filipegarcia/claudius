//! CC 2.1.354 — "Improved /goal: … it says when only a limit such as 'or
//! stop after 20 turns' ended the goal". Port of the persistence half of the
//! TS `tests/unit/cc-parity-2.1.354-goal-limit.test.ts` (the banner half is
//! the native UI's).
//!
//! `report_goal_achieved` takes `outcome: "limit_reached"`; the end reason
//! is stored in migration 027's `goal_ended_by` and read back as
//! [`SessionGoal::ended_by`] (`endedBy`), reset with the other goal columns.

use std::path::PathBuf;
use std::sync::OnceLock;

use claudius_core::db::{self, Mode};
use claudius_core::paths;
use claudius_core::sessions_db::{
    GoalEndedBy, clear_session_goal, get_session_goal, goal_event, set_goal_achieved,
    set_session_goal,
};
use serde_json::json;

/// One `$HOME` per test binary; each test gets its own workspace cwd, so its
/// DB is its own.
fn home() -> &'static PathBuf {
    static H: OnceLock<PathBuf> = OnceLock::new();
    H.get_or_init(|| {
        let root = tempfile::tempdir().unwrap().keep();
        let home = root.join("home");
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        assert!(paths::set_home_override(home.clone()));
        assert!(paths::set_config_dir_override(home.join(".claude")));
        home
    })
}

fn cwd(name: &str) -> String {
    format!("{}/work/{name}", home().display())
}

#[test]
fn an_active_goal_has_no_end_reason() {
    let cwd = cwd("active");
    let set = set_session_goal(&cwd, "s1", "Ship it or stop after 20 turns").unwrap();
    assert_eq!(set.ended_by, None);
    assert_eq!(get_session_goal(&cwd, "s1").ended_by, None);
    assert_eq!(get_session_goal(&cwd, "nope").ended_by, None);
    // The stream event carries it as `endedBy: null`, after `achievedAt`.
    let ev = goal_event(&set);
    let keys: Vec<&str> = ev.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            "type",
            "goal",
            "achieved",
            "summary",
            "setAt",
            "achievedAt",
            "endedBy"
        ]
    );
    assert_eq!(ev["endedBy"], json!(null));
}

#[test]
fn the_default_end_is_achieved() {
    let cwd = cwd("default");
    set_session_goal(&cwd, "s1", "Ship it").unwrap();
    let done = set_goal_achieved(&cwd, "s1", "Shipped.", GoalEndedBy::Achieved).unwrap();
    assert!(done.achieved);
    assert_eq!(done.ended_by, Some(GoalEndedBy::Achieved));
    assert_eq!(done.summary.as_deref(), Some("Shipped."));
    assert_eq!(
        get_session_goal(&cwd, "s1").ended_by,
        Some(GoalEndedBy::Achieved)
    );
    assert_eq!(goal_event(&done)["endedBy"], "achieved");
}

#[test]
fn a_limit_end_can_later_be_upgraded_to_achieved() {
    let cwd = cwd("upgrade");
    set_session_goal(&cwd, "s1", "Fix the flaky test or stop after 20 turns").unwrap();
    set_goal_achieved(&cwd, "s1", "Stopped at 20 turns.", GoalEndedBy::Limit).unwrap();
    let done =
        set_goal_achieved(&cwd, "s1", "Fixed the retry path.", GoalEndedBy::Achieved).unwrap();
    assert!(done.achieved);
    assert_eq!(done.ended_by, Some(GoalEndedBy::Achieved));
    assert_eq!(done.summary.as_deref(), Some("Fixed the retry path."));
    assert_eq!(
        get_session_goal(&cwd, "s1").ended_by,
        Some(GoalEndedBy::Achieved)
    );
}

#[test]
fn a_limit_end_round_trips_with_its_summary() {
    let cwd = cwd("limit");
    set_session_goal(&cwd, "s1", "Fix the flaky test or stop after 20 turns").unwrap();
    let ended = set_goal_achieved(
        &cwd,
        "s1",
        "Stopped at 20 turns; narrowed it to the retry path.",
        GoalEndedBy::Limit,
    )
    .unwrap();
    assert!(ended.achieved);
    assert_eq!(ended.ended_by, Some(GoalEndedBy::Limit));
    assert_eq!(
        ended.summary.as_deref(),
        Some("Stopped at 20 turns; narrowed it to the retry path.")
    );
    assert!(ended.achieved_at.is_some());
    let read = get_session_goal(&cwd, "s1");
    assert_eq!(read.ended_by, Some(GoalEndedBy::Limit));
    assert_eq!(
        read.goal.as_deref(),
        Some("Fix the flaky test or stop after 20 turns")
    );
    assert_eq!(goal_event(&read)["endedBy"], "limit");
}

#[test]
fn replacing_or_clearing_a_goal_resets_the_end_reason() {
    let cwd = cwd("reset");
    set_session_goal(&cwd, "s1", "First").unwrap();
    set_goal_achieved(&cwd, "s1", "Limit hit.", GoalEndedBy::Limit).unwrap();
    let replaced = set_session_goal(&cwd, "s1", "Second").unwrap();
    assert_eq!(replaced.ended_by, None);
    assert_eq!(get_session_goal(&cwd, "s1").ended_by, None);

    set_goal_achieved(&cwd, "s1", "Limit hit again.", GoalEndedBy::Limit).unwrap();
    assert_eq!(clear_session_goal(&cwd, "s1").unwrap().ended_by, None);
    // A fresh goal on the same row isn't carrying the old reason.
    set_session_goal(&cwd, "s1", "Third").unwrap();
    set_goal_achieved(&cwd, "s1", "Done.", GoalEndedBy::Achieved).unwrap();
    assert_eq!(
        get_session_goal(&cwd, "s1").ended_by,
        Some(GoalEndedBy::Achieved)
    );
    // And a column left behind by a writer that didn't reset it doesn't
    // leak into an active goal.
    let db = db::open_db(&cwd, Mode::ReadWrite).unwrap();
    db.with(|c| {
        c.execute(
            "UPDATE sessions SET goal_achieved = 0, goal_ended_by = 'limit' WHERE id = 's1'",
            [],
        )
    })
    .unwrap();
    assert_eq!(get_session_goal(&cwd, "s1").ended_by, None);
}

#[test]
fn a_legacy_ended_row_reads_as_achieved() {
    let cwd = cwd("legacy");
    set_session_goal(&cwd, "s1", "Legacy goal").unwrap();
    let db = db::open_db(&cwd, Mode::ReadWrite).unwrap();
    db.with(|c| {
        c.execute(
            "UPDATE sessions SET goal_achieved = 1, goal_summary = 'Old win.', goal_achieved_at = 1, goal_ended_by = NULL WHERE id = ?",
            ["s1"],
        )
    })
    .unwrap();
    let read = get_session_goal(&cwd, "s1");
    assert!(read.achieved);
    assert_eq!(read.ended_by, Some(GoalEndedBy::Achieved));
}
